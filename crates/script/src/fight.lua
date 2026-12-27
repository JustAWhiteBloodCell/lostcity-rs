-- Fighting, spells and prayer. The numbers are those of components and variables of revision 289.
local native, prelude = ...
local Regex, TICK, sent, til, fail, said, targetOf = prelude.Regex, prelude.TICK, prelude.sent, prelude.til, prelude.fail, prelude.said, prelude.targetOf

local STYLE, ENERGY, SPECIAL, PRAYING, PRAYER_BUTTONS = 43, 300, 301, 83, 5609

------------------------------------------------------------------------------------------- Attacks

-- NPCs come before players, as in rs-sdk.
local function opponent(it)
    if type(it) == "table" and getmetatable(it) ~= Regex then return it end
    local best = sdk.findNearbyNpc(it, { withOption = "^attack" }) or sdk.findNearbyNpc(it)
    if not best then return sdk.findNearbyPlayer(it) end
    -- One that is free is as good, while others only let one watch.
    local function taken(npc) return npc.inCombat and not (npc.targetType == "player" and npc.targetIndex == native.index()) end
    if taken(best) then
        for _, npc in ipairs(sdk.findNearbyNpcs(it)) do if npc.name == best.name and npc.reachable and not taken(npc) then return npc end end
    end
    return best
end
local function again(who)
    if who.kind == "npc" then return sdk.getNearbyNpc(who.index) end
    for _, p in ipairs(sdk.getNearbyPlayers()) do if p.index == who.index then return p end end
end
-- What the server has against it, in rs-sdk's words.
local function refusal(since)
    if said(since, "can't reach") then return "out_of_reach", said(since, "can't reach") end
    local text = said(since, "already under attack") or said(since, "someone else") or said(since, "already fighting")
    if text then return "already_in_combat", text end
    text = said(since, "can't attack") or said(since, "deeper into the wilderness") or said(since, "attack options are not")
    if text then return "not_attackable", text end
end

-- Attacks, and waits until they fight. Without a timeout it takes as long as the way there does.
function bot.attack(it, timeout)
    bot.dismissBlockingUI()
    local who = opponent(it)
    if not who then return sent(false, "No such target nearby", "npc_not_found") end
    local since, result = sdk.getTick(), nil
    if who.kind == "npc" then
        result = prelude.useNpc(who, "^attack")
        if not result.success then fail(result, result.reason == "no_matching_option" and "no_attack_option" or "npc_not_found", result.message) end
    else
        prelude.approach(who)
        result = sdk.sendInteractPlayer(who.index, 2)
        if not result.success then fail(result, "npc_not_found", "They have left") end
    end
    result.targetType = who.kind
    result[who.kind] = who
    if not result.success then return result end
    local message
    local moved, x, z = since, nil, nil
    local how = til(timeout or 60000, function()
        local now = again(who)
        if not now then return "npc_not_found" end
        if sdk.getPlayer().isDead then return "died" end
        local why
        why, message = refusal(since)
        if why then return why end
        local me = sdk.getPlayer()
        -- An NPC that fights minds whom it fights with.
        local mine = now.kind == "player" or now.targetIndex == -1 or now.targetType == "player" and now.targetIndex == me.index
        if now.inCombat and mine and now.distance <= 10 and me.combat.targetIndex == who.index then return "fights" end
        if me.x ~= x or me.z ~= z then moved, x, z = sdk.getTick(), me.x, me.z end
        return not timeout and sdk.getTick() - moved > 8 and "timeout" or nil
    end)
    if how == "fights" then
        result.message = "Fighting " .. who.name
        return result
    end
    return fail(result, how or "timeout", message or "There is no fight")
end
function bot.attackNpc(it, timeout)
    local npc = opponent(it)
    if not npc or npc.kind ~= "npc" then return sent(false, "No such NPC", "npc_not_found") end
    return bot.attack(npc, timeout)
end
function bot.attackPlayer(it, timeout)
    local player = prelude.target(it, sdk.findNearbyPlayer)
    if not player then return sent(false, "No such player", "npc_not_found") end
    return bot.attack(player, timeout)
end

-------------------------------------------------------------------------------------------- Spells

Spells = {
    WIND_STRIKE = 1152, CONFUSE = 1153, WATER_STRIKE = 1154, ENCHANT_LVL1 = 1155, EARTH_STRIKE = 1156, WEAKEN = 1157, FIRE_STRIKE = 1158,
    BONES_TO_BANANAS = 1159, WIND_BOLT = 1160, CURSE = 1161, LOW_ALCHEMY = 1162, WATER_BOLT = 1163, VARROCK_TELEPORT = 1164, ENCHANT_LVL2 = 1165,
    EARTH_BOLT = 1166, LUMBRIDGE_TELEPORT = 1167, TELEKINETIC_GRAB = 1168, FIRE_BOLT = 1169, FALADOR_TELEPORT = 1170, CRUMBLE_UNDEAD = 1171,
    WIND_BLAST = 1172, SUPERHEAT = 1173, CAMELOT_TELEPORT = 1174, WATER_BLAST = 1175, ENCHANT_LVL3 = 1176, EARTH_BLAST = 1177, HIGH_ALCHEMY = 1178,
    CHARGE_WATER_ORB = 1179, ENCHANT_LVL4 = 1180, FIRE_BLAST = 1181, CHARGE_EARTH_ORB = 1182, WIND_WAVE = 1183, CHARGE_FIRE_ORB = 1184,
    WATER_WAVE = 1185, CHARGE_AIR_ORB = 1186, ENCHANT_LVL5 = 1187, EARTH_WAVE = 1188, FIRE_WAVE = 1189, BIND = 1572,
}
local function spellOf(it)
    if math.type(it) == "integer" then return it end
    return type(it) == "string" and rawget(Spells, (it:upper():gsub("[%s_-]+", "_"))) or nil
end

function sdk.sendSpellOnTarget(who, spell)
    if who.kind == "player" then return sdk.sendSpellOnPlayer(who.index, spell) end
    return sdk.sendSpellOnNpc(who.index, spell)
end
-- Casts on an NPC or player once. `hit` tells whether it did anything. A spell is a number or name.
function bot.castSpell(it, spell, timeout)
    local number = spellOf(spell)
    if not number then return sent(false, "No such spell: " .. tostring(spell), "unknown_spell") end
    bot.dismissBlockingUI()
    local who = opponent(it)
    if not who then return sent(false, "No such target nearby", "npc_not_found") end
    local since, xp, runes = sdk.getTick(), sdk.getSkillXp("Magic"), table.concat(native.items(native.BACKPACK), ",")
    local result = sdk.sendSpellOnTarget(who, number)
    result.targetType = who.kind
    if not result.success then return fail(result, "npc_not_found", result.message) end
    local message
    local how = til(timeout or 3000 + TICK * who.distance, function()
        message = said(since, "enough .* runes") or said(since, "do not have enough")
        if message then return "no_runes" end
        message = said(since, "level is not high")
        if message then return "level_too_low" end
        local why
        why, message = refusal(since)
        return why or sdk.getSkillXp("Magic") > xp and "hit" or nil
    end)
    result.xpGained = sdk.getSkillXp("Magic") - xp
    if how == "hit" then result.message, result.hit = "Hit " .. who.name, true return result end
    if how then return fail(result, how, message) end
    if table.concat(native.items(native.BACKPACK), ",") == runes then return fail(result, "out_of_reach", "It was not cast") end
    result.message, result.hit = "Splashed on " .. who.name, false
    return result
end
function bot.castSpellOnPlayer(it, spell, timeout)
    local player = prelude.target(it, sdk.findNearbyPlayer)
    if not player then return sent(false, "No such player", "npc_not_found") end
    return bot.castSpell(player, spell, timeout)
end

------------------------------------------------------------------------------- Styles and specials

-- The interface of the combat tab tells what kind of weapon it is. For each style there is its name, how
-- it is fought and what kind of damage it does, after the tables of rs-sdk.
local TRAINS = {
    Accurate = { "Attack" }, Aggressive = { "Strength" }, Controlled = { "Attack", "Strength", "Defence" }, Defensive = { "Defence" },
    Rapid = { "Ranged" }, Longrange = { "Ranged", "Defence" },
}
local A, S, C, D = "Accurate", "Aggressive", "Controlled", "Defensive"
local SHOT = { { "Accurate", A, "Ranged" }, { "Rapid", "Rapid", "Ranged" }, { "Longrange", "Longrange", "Ranged" } }
local TABS = {
    [5855] = { { "Punch", A, "Crush" }, { "Kick", S, "Crush" }, { "Block", D, "Crush" } },
    [2276] = { { "Stab", A, "Stab" }, { "Lunge", S, "Stab" }, { "Slash", S, "Slash" }, { "Block", D, "Stab" } },
    [2423] = { { "Chop", A, "Slash" }, { "Slash", S, "Slash" }, { "Lunge", C, "Stab" }, { "Block", D, "Slash" } },
    [4705] = { { "Chop", A, "Slash" }, { "Slash", S, "Slash" }, { "Smash", S, "Crush" }, { "Block", D, "Slash" } },
    [1698] = { { "Chop", A, "Slash" }, { "Hack", S, "Slash" }, { "Smash", S, "Crush" }, { "Block", D, "Slash" } },
    [425] = { { "Pound", A, "Crush" }, { "Pummel", S, "Crush" }, { "Block", D, "Crush" } },
    [5570] = { { "Spike", A, "Stab" }, { "Impale", S, "Stab" }, { "Smash", S, "Crush" }, { "Block", D, "Stab" } },
    [776] = { { "Reap", A, "Slash" }, { "Chop", S, "Stab" }, { "Jab", S, "Crush" }, { "Block", D, "Slash" } },
    [4679] = { { "Lunge", C, "Stab" }, { "Swipe", C, "Slash" }, { "Pound", C, "Crush" }, { "Block", D, "Stab" } },
    [3796] = { { "Pound", A, "Crush" }, { "Pummel", S, "Crush" }, { "Spike", C, "Stab" }, { "Block", D, "Crush" } },
    [7762] = { { "Chop", A, "Slash" }, { "Slash", S, "Slash" }, { "Lunge", C, "Stab" }, { "Block", D, "Slash" } },
    [8460] = { { "Jab", C, "Stab" }, { "Swipe", S, "Slash" }, { "Fend", D, "Stab" } },
    [328] = { { "Jab", A, "Crush" }, { "Pound", S, "Crush" }, { "Focus", D, "Crush" } },
    [1764] = SHOT, [1749] = SHOT, [4446] = SHOT,
}
function sdk.getCombatStyle()
    local tab, weapon, styles = native.place(0), sdk.getEquipmentItem(3), {}
    local known = TABS[tab]
    for i, style in ipairs(known or {}) do
        local trains = style[3] == "Ranged" and style[2] == A and { "Ranged" } or TRAINS[style[2]]
        styles[i] = { index = i - 1, name = style[1], type = style[2], trainsSkills = trains, damageType = style[3] }
    end
    for i = 0, known and -1 or 3 do
        if native.styleButton(i) then styles[#styles + 1] = { index = i, name = "Style " .. i, type = "Unknown", trainsSkills = {}, damageType = "Unknown" } end
    end
    return { currentStyle = native.varp(STYLE), weaponName = weapon and weapon.name or "Unarmed", styles = styles, tabInterfaceId = tab or -1, known = known ~= nil }
end
-- By number from 0, or by name or type such as "Aggressive". Which there are depends on the weapon.
function sdk.sendSetCombatStyle(style)
    if type(style) == "string" then
        for _, it in ipairs(sdk.getCombatStyle().styles) do
            if it.name:lower() == style:lower() or it.type:lower() == style:lower() then style = it.index break end
        end
    end
    local button = math.type(style) == "integer" and native.styleButton(style)
    if not button then return sent(false, "No such style with this weapon") end
    return prelude.answer(native.click(button), "choose style " .. style)
end

local BARS = {}
for _, id in ipairs({ 7462, 7487, 7512, 7537, 7562, 7587, 7612, 7637, 7662, 7687, 7712, 7737, 7788, 8481 }) do BARS[id] = true end
-- Switches the special attack on or off for the next hit. Only clicks if that changes it.
function sdk.sendSpecialAttack(on)
    on = on ~= false
    if (native.varp(SPECIAL) ~= 0) == on then return sent(true, on and "It is on already" or "It is off already") end
    local tab = native.place(0)
    for _, id in ipairs(tab and { native.buttons(tab) } or {}) do
        if BARS[id] then
            if on and native.varp(ENERGY) < 100 then return sent(false, "No energy for a special attack", "no_energy") end
            return prelude.answer(native.click(id), "switch the special attack")
        end
    end
    return sent(false, "This weapon has no special attack", "no_special")
end

-- Hits taken and dealt, oldest first, from the first call on.
function sdk.getCombatEvents()
    local list, numbers, now, me = {}, native.blows(), sdk.getTick(), sdk.getPlayer()
    local function side(number)
        if number == 0 then return "player", -1 end
        local kind, index = targetOf(number)
        return kind == "player" and "other_player" or kind, index
    end
    for i = 1, #numbers, 5 do
        local ago, from, to, damage, health = table.unpack(numbers, i, i + 4)
        local sourceType, sourceIndex = side(from)
        local targetType, targetIndex = side(to)
        local event = { tick = now - ago, type = to == 0 and "damage_taken" or "damage_dealt", damage = damage, targetType = targetType, targetIndex = targetIndex }
        -- The server does not say who hit the player, if nobody faces them.
        event.sourceType, event.sourceIndex = to == 0 and from == 0 and "unknown" or sourceType, sourceIndex
        list[#list + 1] = event
        if to ~= 0 and health == 0 then
            local kill = {}
            for k, v in pairs(event) do kill[k] = v end
            kill.type = "kill"
            list[#list + 1] = kill
        end
    end
    return list
end

-------------------------------------------------------------------------------------------- Prayer

local PRAYERS = {
    "thick_skin", "burst_of_strength", "clarity_of_thought", "rock_skin", "superhuman_strength", "improved_reflexes", "rapid_restore", "rapid_heal",
    "protect_items", "steel_skin", "ultimate_strength", "incredible_reflexes", "protect_from_magic", "protect_from_missiles", "protect_from_melee",
}
-- Its place in the list, by name or by number from 0.
local function placeOf(prayer)
    for i, name in ipairs(PRAYERS) do if prayer == name or prayer == i - 1 then return i end end
end
local function isOn(place) return native.varp(PRAYING - 1 + place) == 1 end
-- `activePrayers` tells by place, as well as by name.
function sdk.getPrayerState()
    local skill, active = sdk.getSkill("Prayer"), {}
    for i, name in ipairs(PRAYERS) do active[i] = isOn(i) active[name] = active[i] end
    return { activePrayers = active, prayerPoints = skill.level, prayerLevel = skill.baseLevel }
end
function sdk.isPrayerActive(prayer)
    local place = placeOf(prayer)
    return place ~= nil and isOn(place)
end
function sdk.getActivePrayers()
    local active = {}
    for i, name in ipairs(PRAYERS) do if isOn(i) then active[#active + 1] = name end end
    return active
end
function sdk.sendTogglePrayer(prayer)
    local place = placeOf(prayer)
    if not place then return sent(false, "No such prayer", "invalid_prayer") end
    return prelude.answer(native.click(PRAYER_BUTTONS - 1 + place), "switch " .. PRAYERS[place])
end
local function pray(on)
    return function(prayer)
        local place = placeOf(prayer)
        if not place then return sent(false, "No such prayer", "invalid_prayer") end
        if isOn(place) == on then return sent(false, on and "It is on already" or "It is off already", on and "already_active" or "already_inactive") end
        local skill = sdk.getSkill("Prayer")
        if on and skill.baseLevel < 3 * place - 2 then return sent(false, ("It needs a Prayer level of %d"):format(3 * place - 2), "level_too_low") end
        if on and skill.level == 0 then return sent(false, "No prayer points left", "no_prayer_points") end
        -- The client shows it at once. The server has the last word a tick or two later.
        local result = sdk.sendTogglePrayer(prayer)
        if result.success then sdk.waitForTicks(2) end
        return isOn(place) == on and result or fail(result, "timeout", "It did not change")
    end
end
bot.activatePrayer, bot.deactivatePrayer = pray(true), pray(false)
function bot.deactivateAllPrayers()
    for _, prayer in ipairs(sdk.getActivePrayers()) do
        local result = bot.deactivatePrayer(prayer)
        if not result.success and result.reason ~= "already_inactive" then return result end
    end
    return sent(true, "All off")
end
