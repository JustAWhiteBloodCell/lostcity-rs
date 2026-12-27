-- Checks the crafts, chat, fighting and what else is not in goods.lua, on a world that allows debug
-- commands: lc run scripts/crafts.lua NAME
local failed = 0
local function check(what, result, more)
    local ok = result
    if type(result) == "table" and result.success ~= nil then ok = result.success end
    if not ok then failed = failed + 1 end
    local told = type(result) == "table" and { result.message or "", result.reason or "" } or {}
    print(ok and "ok" or "FAILED", what, told[1] or "", told[2] or "", more or "")
end
local function soon(condition) return (pcall(sdk.waitForCondition, condition, 8000)) end
local function command(text) sdk.sendCommand(text) sdk.waitForTicks(1) end
local function go(x, z)
    -- Whoever is busy is not moved.
    for _ = 1, 5 do
        command(("tele 0,%d,%d,%d,%d"):format(x // 64, z // 64, x % 64, z % 64))
        sdk.waitForTicks(2)
        local me = sdk.getPlayer()
        if math.max(math.abs(me.x - x), math.abs(me.z - z)) < 5 then break end
    end
    soon(function(s) return #s.nearbyLocs > 0 end)
end
local function fresh(...)
    for i, it in ipairs(sdk.getInventory()) do
        sdk.sendDropItem(it.slot)
        if i % 4 == 0 then sdk.waitForTicks(1) end
    end
    soon(function(s) return #s.inventory == 0 end)
    for i, it in ipairs({ ... }) do sdk.sendCommand("give " .. it) if i % 4 == 0 then sdk.waitForTicks(1) end end
    sdk.waitForTicks(2)
end
local function set(skill, level) command(("setstat %s %d"):format(skill, level)) end

bot.skipTutorial()
for _, skill in ipairs({ "fletching", "crafting", "smithing", "mining", "magic", "prayer", "thieving", "hitpoints", "attack", "strength", "ranged" }) do set(skill, 60) end
bot.dismissBlockingUI()
local part = {}
function part.crafts()
    go(3222, 3212)
    fresh("knife 1", "logs 4", "oak_logs 1")
    check("arrow shafts", bot.fletchLogs("arrow shaft"))
    check("three short bows", bot.fletchLogs("short bow", 3), sdk.countInventoryItems("bow"))
    check("an oak long bow", bot.fletchLogs("oak long"))
    check("nothing left", bot.fletchLogs("short bow").reason == "item_not_found")
    fresh("needle 1", "thread 5", "leather 6", "hard_leather 1", "dragon_leather 3")
    check("leather gloves", bot.craftLeather("gloves"))
    check("five chaps", bot.craftLeather("chaps", 5))
    check("a hard one", bot.craftLeather("hard"))
    check("of a dragon", bot.craftLeather("vambraces"))
    fresh("unstrung_gold_amulet 1", "ball_of_wool 1", "sapphire_ring 1", "waterrune 5", "cosmicrune 2")
    check("string an amulet", bot.stringAmulet())
    check("enchant a ring", bot.enchantItem("sapphire ring", 1), sdk.findInventoryItem("recoil") and "it is one of recoil")
    check("no runes", bot.enchantItem("recoil", 2).reason)
end
function part.smith()
    go(3188, 3425)
    fresh("hammer 1", "bronze_bar 9")
    check("a dagger", bot.smithAtAnvil())
    check("three swords", bot.smithAtAnvil("^bronze sword$", { amount = 3 }), sdk.countInventoryItems("^bronze sword$"))
    check("a plate body", bot.smithAtAnvil("platebody"))
    check("too few bars", bot.smithAtAnvil("dagger").reason == "no_bars")
    go(3275, 3186)
    fresh("ring_mould 1", "amulet_mould 1", "gold_bar 4", "sapphire 1", "holy_symbol_mould 1", "silver_bar 1")
    check("a gold ring", bot.craftJewelry())
    check("a sapphire ring", bot.craftJewelry({ gem = "sapphire" }), sdk.findInventoryItem("sapphire ring") and "there it is")
    check("two amulets", bot.craftJewelry({ product = "amulet", amount = 2 }))
    check("no bar", bot.craftJewelry().reason == "no_bar")
    check("a symbol", bot.craftJewelry({ product = "saradomin" }))
end
function part.mine()
    go(3285, 3365)
    fresh("rune_pickaxe 1")
    check("rocks", #sdk.findRocks("copper|tin|iron") > 0, #sdk.findRocks())
    check("mine copper", bot.mineRock("copper"))
    check("mine tin", bot.mineRock("tin ore"))
    check("no such rock", bot.mineRock("runite").reason == "loc_not_found")
end
function part.fight()
    go(3222, 3218)
    fresh("bronze_sword 1", "magic_shortbow 1", "mindrune 20", "airrune 40", "bread 1")
    check("unknown spells", bot.castSpell("man", "abracadabra").reason == "unknown_spell")
    check("wield", bot.equipItem("^bronze sword$"))
    local style = sdk.getCombatStyle()
    check("styles", style.known and #style.styles == 4, style.styles[2].name .. " " .. style.weaponName)
    check("fight for strength", sdk.sendSetCombatStyle("Aggressive"))
    check("which it does", soon(function(s) return s.combatStyle.currentStyle == 1 end))
    check("no special", sdk.sendSpecialAttack().reason == "no_special")
    check("wield a better one", bot.equipItem("magic shortbow"))
    command("setvar sa_energy 1000")
    check("special", sdk.sendSpecialAttack())
    check("which is on", soon(function(s) return s.specialActive end), sdk.getState().specialEnergy)
    sdk.sendSpecialAttack(false)
    check("which is off", soon(function(s) return not s.specialActive end))
    check("pray", bot.activatePrayer("protect_from_melee"))
    check("not twice", bot.activatePrayer(14).reason == "already_active")
    check("active", sdk.isPrayerActive("protect_from_melee") and sdk.getActivePrayers()[1] == "protect_from_melee")
    check("stop praying", bot.deactivateAllPrayers())
    local pocket
    for _ = 1, 8 do
        pocket = bot.pickpocketNpc("^(man|woman)$")
        if pocket.success then break end
        sdk.waitForTicks(10)
    end
    check("pick a pocket", pocket)
    local cast
    for _ = 1, 5 do cast = bot.castSpell("^(man|woman|goblin|rat|spider|imp|giant spider)$", "wind strike", 8000) if cast.reason ~= "out_of_reach" then break end end
    check("cast a spell", cast, show(cast.hit) .. " " .. tostring(cast.targetType))
    bot.equipItem("^bronze sword$")
    sdk.getCombatEvents()
    local fight
    for _ = 1, 3 do fight = bot.attack("^(man|woman|goblin|rat|spider|imp|giant spider)$") if fight.success then break end end
    check("attack", fight, sdk.getPlayer().combat.targetType)
    check("hits", soon(function(s) return #s.combatEvents > 0 end), show(sdk.getCombatEvents()[1]))
end
function part.talk()
    go(3222, 3218)
    fresh("bread 1")
    sdk.getNewChat()
    for i, r in ipairs(sdk.say(("a long story "):rep(12))) do check("say " .. i, r) end
    sdk.waitForTicks(1)
    check("oneself is left out", #sdk.getNewChat() == 0)
    check("unless asked for", #sdk.getChat({ limit = 2 }) == 2, sdk.getChat({ limit = 1 })[1].text)
    local talk = bot.talkTo("^(hans|man|woman)$")
    check("talk", talk, talk.dialog and #talk.dialog.allComponents)
    sdk.getRecentDialogs()
    if talk.success then bot.navigateDialog() bot.closeInterface() end
    check("closed", not sdk.getDialog().isOpen)
    check("near things", #sdk.scanNearbyLocs(5) <= #sdk.scanNearbyLocs(), #sdk.scanNearbyLocs())
    local door = sdk.findNearbyLoc("door")
    if door then
        sdk.blockDoorTemporarily(door.level, door.x, door.z)
        check("block a door", sdk.isDoorTemporarilyBlocked(door.level, door.x, door.z))
    end
    local at, why = sdk.sendScreenshot()
    check("a picture", at ~= nil, at or why)
    local calls, stop = 0, nil
    stop = sdk.onStateUpdate(function(state) calls = calls + (state.tick > 0 and 1 or 0) end)
    sdk.waitForTicks(4)
    stop()
    check("updates", calls >= 3, calls)
    local state = sdk.getState()
    for _, key in ipairs({ "player", "skills", "inventory", "equipment", "nearbyNpcs", "nearbyPlayers", "nearbyLocs", "groundItems", "gameMessages",
        "recentDialogs", "dialog", "interface", "shop", "bank", "trade", "combatStyle", "combatEvents", "prayers", "opFeedback" }) do
        if type(state[key]) ~= "table" then check("state." .. key, false) end
    end
    check("state", state.modalOpen == false and state.isSkulled == false and state.autoRetaliateEnabled == true, show(state.opFeedback))
    local me = sdk.getPlayer()
    check("oneself", me.lifeId and me.combat.targetIndex, me.respawnCount)
    check("interact", bot.interactNpc("^(hans|man|woman)$", "talk"))
end
local order = { "crafts", "smith", "mine", "fight", "talk" }
-- With several bots each does a part, as that is faster.
local all, place = bots.list(), 1
table.sort(all)
for i, name in ipairs(all) do if name == bots.name then place = i end end
for i, name in ipairs(order) do
    if (i - 1) % #all + 1 == place then
        local ok, why = pcall(part[name])
        if not ok then check(name, false, why) end
    end
end
if failed > 0 then error(failed .. " checks failed") end
