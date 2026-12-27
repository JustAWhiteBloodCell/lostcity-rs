-- Whole jobs, which wait for how they end. The prelude passes what they need of it.
local native, prelude = ...
local Regex, TICK, chat, optionOf, sent, wait, til =
    prelude.Regex, prelude.TICK, prelude.chat, prelude.optionOf, prelude.sent, prelude.wait, prelude.til

local function fail(result, reason, message) result.success, result.reason, result.message = false, reason, message return result end

function bot.waitForIdle(timeout)
    til(timeout or 10000, function() return not native.moving() end)
end
function bot.walkTo(x, z, tolerance, options)
    tolerance = tolerance or 3
    local last = sdk.getTick() + math.ceil((options and options.timeout or 120000) / TICK)
    local still, px, pz = 0, nil, nil
    while sdk.getTick() < last do
        local me = sdk.getPlayer()
        if math.max(math.abs(me.x - x), math.abs(me.z - z)) <= tolerance then return sent(true, "Arrived") end
        if me.isDead then return sent(false, "Died on the way", "died") end
        still = (me.x == px and me.z == pz) and still + 1 or 0
        px, pz = me.x, me.z
        if not me.moving or still >= 3 then
            local ok, near = native.walk(x, z, tolerance, true)
            if not near then return sent(false, "Too far to see from here", "too_far") end
            if not ok then return sent(false, ("No way to (%d, %d)"):format(x, z), "cant_reach") end
            if still >= 8 then return sent(false, "Something is in the way", "stuck") end
        end
        wait()
    end
    return sent(false, "Walked for too long", "timeout")
end

local function target(it, find, options)
    if type(it) == "table" and getmetatable(it) ~= Regex then return it end
    return find(it, options)
end
-- The server says so in chat when there is no way to something.
local function refused(since)
    for i = #chat, 1, -1 do
        if chat[i].tick < since then return nil end
        if chat[i].type == 0 and chat[i].text:find("can't reach") then return "cant_reach" end
    end
end

function bot.interactNpc(it, option)
    local npc = target(it, sdk.findNearbyNpc, { withOption = option })
    if not npc then return sent(false, "No such NPC", "no_match") end
    local op = optionOf(npc, option or 1)
    if not op then return sent(false, npc.name .. " has no such option", "no_option") end
    local result = sdk.sendInteractNpc(npc.index, op)
    result.npc = npc
    return result
end
function bot.interactLoc(it, option)
    local loc = target(it, sdk.findNearbyLoc, { withOption = option })
    if not loc then return sent(false, "No such loc", "no_match") end
    local op = optionOf(loc, option or 1)
    if not op then return sent(false, loc.name .. " has no such option", "no_option") end
    local result = sdk.sendInteractLoc(loc.x, loc.z, loc.id, op)
    result.loc = loc
    return result
end
function bot.talkTo(it)
    local since = sdk.getTick()
    local result = bot.interactNpc(it, "^talk")
    if not result.success then return result end
    local how = til(30000, function() return native.isTalking() and "open" or refused(since) end)
    if how ~= "open" then return fail(result, how or "timeout", "No dialogue opened") end
    result.dialog = native.dialog()
    return result
end
function bot.pickupItem(it)
    local item = target(it, sdk.findGroundItem)
    if not item then return sent(false, "No such item", "no_match") end
    local had, since = sdk.countInventoryItems(function(n) return n == item.name end), sdk.getTick()
    local result = sdk.sendPickup(item.x, item.z, item.id)
    if not result.success then return result end
    local how = til(30000, function()
        return sdk.countInventoryItems(function(n) return n == item.name end) > had and "got" or refused(since)
    end)
    result.item = item
    return how == "got" and result or fail(result, how or "timeout", "Did not get it")
end
function bot.dropItem(it, amount)
    local dropped = 0
    amount = amount == nil and math.huge or amount == "all" and math.huge or amount
    while dropped < amount do
        local item = type(it) == "table" and getmetatable(it) ~= Regex and sdk.getInventoryItem(it.slot) or type(it) ~= "table" and sdk.findInventoryItem(it)
            or getmetatable(it) == Regex and sdk.findInventoryItem(it)
        if not item or type(it) == "table" and it.id and it.id ~= item.id then break end
        local slot, result = item.slot, sdk.sendDropItem(item.slot)
        if not result.success then return result end
        if not til(5000, function() local now = sdk.getInventoryItem(slot) return not now or now.id ~= item.id end) then
            return sent(false, "Still have it", "timeout")
        end
        dropped = dropped + 1
    end
    local result = sent(dropped > 0, "Dropped " .. dropped, "no_match")
    result.dropped = dropped
    return result
end
-- Gets a new character out of the tutorial, before which hardly anything works.
function bot.skipTutorial()
    if native.hasTab(3) then return sent(true, "Not in the tutorial") end
    sdk.sendAcceptCharacterDesign()
    sdk.waitForTicks(2)
    sdk.sendCloseModal()
    til(36000, function() return sdk.findNearbyNpc("^RuneScape Guide$") end)
    local talk = bot.talkTo("^RuneScape Guide$")
    if not talk.success then return talk end
    local out = til(30000, function()
        if native.hasTab(3) then return true end
        if not sdk.clickDialogByText("^Yes please").success then sdk.sendClickDialog(0) end
    end)
    return sent(out, out and "Skipped" or "Still in the tutorial", "timeout")
end
function bot.waitForInventoryItem(pattern, timeout)
    return til(timeout or 30000, function() return sdk.findInventoryItem(pattern) end) or error("waited too long for an item", 2)
end
function bot.chopTree(it)
    local since, xp = sdk.getTick(), sdk.getSkillXp("Woodcutting")
    local result = bot.interactLoc(it or "^tree$", "chop")
    if not result.success then return result end
    local how = til(60000, function() return sdk.getSkillXp("Woodcutting") > xp and "cut" or refused(since) end)
    return how == "cut" and result or fail(result, how or "timeout", "Got no logs")
end
