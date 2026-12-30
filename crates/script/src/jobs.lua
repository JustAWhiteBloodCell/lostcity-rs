-- Getting around, and doing things to what is around. The prelude passes what they need of it.
local native, prelude = ...
local Regex, TICK, optionOf, sent, wait, til, fail, target, refused, approach, effect =
    prelude.Regex, prelude.TICK, prelude.optionOf, prelude.sent, prelude.wait, prelude.til, prelude.fail, prelude.target, prelude.refused,
    prelude.approach, prelude.effect

function bot.waitForIdle(timeout)
    til(timeout or 10000, function() return not native.moving() end)
end

-- Something is over: the server said no, or a dialogue wants to know more.
local function open(x, z, id, op, steps)
    -- What was said before is not about this.
    bot.dismissBlockingUI()
    if native.isTalking() then native.close() end
    local since = sdk.getTick()
    if not native.useLoc(x, z, id, { "op", op }) then return "gone" end
    return til((steps + 6) * TICK, function()
        if not native.hasLoc(x, z, id) then return "open" end
        return refused(since) or native.isTalking() and "asks" or nil
    end) or "stuck"
end

local function distance(ax, az, bx, bz) return math.max(math.abs(ax - bx), math.abs(az - bz)) end

-- To where the way goes on: down from a floor, up from a cellar, which lie 6400 tiles north of what is
-- above them. Characters get to such places when they leave random events alone. Returns whether it went.
local function climb(z)
    local me = sdk.getPlayer()
    local how = me.level > 0 and "down" or me.z >= 6400 and z < 6400 and "up"
    local stairs, op
    -- The nearest that can be reached, or else the nearest.
    for _, it in ipairs(how and sdk.findNearbyLocs("ladder|stair|rope|trap") or {}) do
        local down = (not stairs or it.reachable and not stairs.reachable) and optionOf(it, "^climb.?" .. how)
        if down then stairs, op = it, down end
    end
    if not op then return false end
    -- It may be behind a door.
    if not stairs.reachable then bot.walkTo(stairs.x, stairs.z, 1, { stay = true }) end
    if not native.useLoc(stairs.x, stairs.z, stairs.id, { "op", op }) then return false end
    return til((stairs.distance + 10) * TICK, function()
        local now = sdk.getPlayer()
        return now.level ~= me.level or math.abs(now.z - me.z) > 3000
    end) or false
end

-- Any distance on one level, opening doors on the way. Doors that do not open are left alone for half a
-- minute, in favour of another way.
function bot.walkTo(x, z, tolerance, options)
    if math.type(x) ~= "integer" or math.type(z) ~= "integer" then error("walkTo needs the numbers of a tile", 3) end
    tolerance = tolerance or 3
    local limit = options and options.timeout
    local last = sdk.getTick() + math.ceil((limit or 120000) / TICK)
    local best, worse, stuck, px, pz = math.huge, 0, 0, nil, nil
    local planned, climbs = false, options and options.stay and 6 or 0
    local function away()
        climbs = climbs + 1
        return climbs <= 6 and climb(z)
    end
    while sdk.getTick() < last do
        local me = sdk.getPlayer()
        if distance(me.x, me.z, x, z) <= tolerance then return sent(true, "Arrived") end
        if me.isDead then return sent(false, "Died on the way", "died") end
        if not planned then
            local how, steps, ex, ez = native.depart(x, z, math.max(tolerance, 10), sdk.getTick())
            if how == "ok" then
                if steps == 0 or distance(ex, ez, x, z) > tolerance and distance(me.x, me.z, ex, ez) == 0 then
                    if away() then goto again end
                    return sent(false, ("No way to (%d, %d) from here"):format(x, z), "cant_reach")
                end
                -- Without a limit of the caller's there is time for the way at half of walking pace.
                if not limit and best == math.huge then last = math.max(last, sdk.getTick() + 2 * steps) end
                -- Plans that do not get any shorter lead nowhere.
                worse = steps < best and 0 or worse + 1
                best = math.min(best, steps)
                if worse > 8 then return sent(false, "Something is in the way", "stuck") end
                planned = true
            elseif how ~= "loading" then
                -- The map does not know everything, such as what is made for one player.
                local ok, near = native.walk(x, z, tolerance, true)
                if not ok and away() then goto again end
                if not ok then return sent(false, ("No way to (%d, %d)"):format(x, z), near and "cant_reach" or "too_far") end
                bot.waitForIdle()
                me = sdk.getPlayer()
                local there = distance(me.x, me.z, x, z) <= tolerance
                return sent(there, there and "Arrived" or "Something is in the way", "stuck")
            end
        end
        local wake
        if planned then
            local what, a, b, c, d = native.follow(true)
            if what == "there" then
                if away() then planned = false goto again end
                return sent(false, ("No way to (%d, %d), only near it"):format(x, z), "cant_reach")
            elseif what == "lost" then
                planned = false
            elseif what == "door" then
                local how = open(a, b, c, d, distance(me.x, me.z, a, b))
                if how ~= "open" and how ~= "gone" then
                    if how == "asks" then native.close() end
                    native.avoid(a, b, sdk.getTick() + 50)
                    planned = false
                end
            elseif what == "walk" then
                -- Look again shortly before it gets there, so that it never stands still.
                stuck = (me.x == px and me.z == pz) and stuck + 1 or 0
                px, pz = me.x, me.z
                if stuck >= 4 then planned, stuck = false, 0 end
                local left = distance(me.x, me.z, x, z) - tolerance
                wake = sdk.getTick() + math.max(1, math.min(a - 4, left) // (me.runEnergy > 0 and 2 or 1))
            end
        end
        wait(wake)
        ::again::
    end
    return sent(false, "Walked for too long", "timeout")
end

-- A door by name or as found, or the nearest.
function bot.openDoor(it)
    local door = target(it or "door|gate", sdk.findNearbyLoc)
    if not it then door = sdk.findNearbyLoc("door|gate", { withOption = "^open$" }) or door end
    if not door then return sent(false, "No door found nearby", "door_not_found") end
    local op = optionOf(door, "^open$")
    local result = sent(false, door.name .. " has no such option", "no_open_option")
    result.door = door
    if not op then
        if optionOf(door, "^close$") then result.success, result.message, result.reason = true, "It is open already", "already_open" end
        return result
    end
    if door.distance > 15 then
        local walk = bot.walkTo(door.x, door.z, 2)
        if not walk.success then return fail(result, "walk_failed", walk.message) end
    end
    local how = open(door.x, door.z, door.id, op, door.distance)
    if how ~= "open" and how ~= "gone" then return fail(result, how == "stuck" and "timeout" or "open_failed", "It did not open") end
    result.success, result.message, result.reason = true, "Opened", nil
    return result
end

-- Uses an option, by its number or text, and waits until something comes of it.
function bot.interactNpc(it, option) return effect(function() return prelude.useNpc(it, option) end) end
function bot.interactLoc(it, option)
    local loc
    return effect(function()
        local result = prelude.useLoc(it, option)
        loc = result.loc
        return result
    end, function() return not native.hasLoc(loc.x, loc.z, loc.id) end)
end
function bot.talkTo(it)
    local since = sdk.getTick()
    local result = prelude.useNpc(it, "^talk")
    if not result.success then return result end
    local how = til(30000, function() return native.isTalking() and "open" or refused(since) end)
    if how ~= "open" then return fail(result, how or "timeout", "No dialogue opened") end
    result.dialog = sdk.getDialog()
    return result
end
function bot.pickupItem(it)
    local item = target(it, sdk.findGroundItem)
    if not item then return sent(false, "No such item", "item_not_found") end
    approach(item)
    local function same(name) return name == item.name end
    local had, since = sdk.countInventoryItems(same), sdk.getTick()
    local result = sdk.sendPickup(item.x, item.z, item.id)
    if not result.success then return fail(result, "taken_by_other", "It is gone") end
    local how = til(30000, function()
        if sdk.countInventoryItems(same) > had then return "got" end
        if prelude.said(since, "space") then return "inventory_full" end
        for _, other in ipairs(sdk.getGroundItems()) do
            if other.id == item.id and other.x == item.x and other.z == item.z then return refused(since) end
        end
        -- It goes a moment before it arrives.
        sdk.waitForTicks(1)
        return sdk.countInventoryItems(same) > had and "got" or "taken_by_other"
    end)
    result.item = item
    return how == "got" and result or fail(result, how or "timeout", "Did not get it")
end
-- Every one of them if not told how many.
function bot.dropItem(it, amount)
    if amount == nil or amount == "all" or amount == -1 then amount = math.huge end
    if type(amount) ~= "number" or amount <= 0 then return sent(false, "Not an amount", "invalid_amount") end
    if not prelude.carried(it) then return sent(false, "Nothing like that in the backpack", "item_not_found") end
    local dropped = 0
    while dropped < amount do
        local item = prelude.carried(it)
        if not item then break end
        local slot, result = item.slot, sdk.sendDropItem(item.slot)
        if not result.success then return result end
        if not til(5000, function() local now = sdk.getInventoryItem(slot) return not now or now.id ~= item.id end) then
            result = sent(false, "Still have it", "timeout")
            result.slotsDropped = dropped
            return result
        end
        dropped = dropped + 1
        if math.type(it) == "integer" then break end
    end
    local result = sent(dropped > 0 and (amount == math.huge or dropped == amount), "Dropped " .. dropped, "item_not_found")
    result.slotsDropped = dropped
    return result
end
-- Gets a new character out of the tutorial, before which hardly anything works. Where one is tells it
-- best: tabs come and go in the first moments.
local function inTutorial()
    local x, z = native.player()
    if z > 6400 then z = z - 6400 end
    return x >= 3053 and x <= 3156 and z >= 3056 and z <= 3136
end
function bot.skipTutorial(options)
    if not inTutorial() then return sent(true, "Not in the tutorial") end
    if options and options.randomizeAppearance then sdk.sendRandomizeCharacterDesign() else sdk.sendAcceptCharacterDesign() end
    sdk.waitForTicks(2)
    sdk.sendCloseModal()
    til(36000, function() return sdk.findNearbyNpc("^RuneScape Guide$") end)
    -- He walks about, and may be out of reach for a moment.
    local talk
    for _ = 1, 5 do
        talk = bot.talkTo("^RuneScape Guide$")
        if talk.success then break end
        sdk.waitForTicks(2)
    end
    if not talk.success then return talk end
    local out = til(30000, function()
        if not inTutorial() then return true end
        if not sdk.clickDialogByText("^Yes please").success then sdk.sendClickDialog(0) end
    end)
    -- What one gets along comes a moment later.
    til(5 * TICK, function() return native.hasTab(3) and #sdk.getInventory() > 0 end)
    return sent(out, out and "Skipped" or "Still in the tutorial", "timeout")
end
function bot.waitForInventoryItem(pattern, timeout)
    return til(timeout or 30000, function() return sdk.findInventoryItem(pattern) end) or error("waited too long for an item", 3)
end
function bot.waitForSkillLevel(name, level, timeout)
    return til(timeout or 60000, function() local skill = sdk.getSkill(name) return skill and skill.baseLevel >= level and skill end) or error("waited too long for a level", 3)
end
function bot.chopTree(it)
    bot.dismissBlockingUI()
    local since, xp = sdk.getTick(), sdk.getSkillXp("Woodcutting")
    local result = prelude.useLoc(it or "^tree$", "chop")
    if not result.success then return result end
    local tree = result.loc
    local why, message
    local how = til(60000, function()
        if sdk.getSkillXp("Woodcutting") > xp then return "cut" end
        why, message = prelude.refusal()
        if why then return why end
        message = prelude.said(since, "too full")
        if message then return "inventory_full" end
        return refused(since) or not native.hasLoc(tree.x, tree.z, tree.id) and "rejected" or nil
    end)
    if how ~= "cut" then return fail(result, how or "timeout", message or how == "rejected" and "Someone else was faster" or "Got no logs") end
    result.logs, result.message = sdk.findInventoryItem("logs$"), "Chopped " .. tree.name
    return result
end
