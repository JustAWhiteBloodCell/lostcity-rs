-- What the libraries of whole jobs share. Loaded with the first of them.
local native, prelude = ...
local Regex, TICK, chat, optionOf, sent, til = prelude.Regex, prelude.TICK, prelude.chat, prelude.optionOf, prelude.sent, prelude.til
local tools = setmetatable({}, { __index = prelude })

function tools.fail(result, reason, message) result.success, result.reason, result.message = false, reason, message return result end

-- What chat has said since some tick, if it is about this.
-- What the server says about something asked for in tick `since` comes later than that.
function tools.said(since, pattern)
    for i = #chat, 1, -1 do
        if chat[i].tick <= since then return nil end
        if chat[i].type == 0 and chat[i].text:lower():find(pattern) then return chat[i].text end
    end
end
function tools.isPattern(it) return type(it) == "string" or type(it) == "function" or getmetatable(it) == Regex end

-- How many of an item there are in an inventory, and the first slot of them.
function tools.count(component, id)
    local n, first, numbers = 0, nil, native.items(component)
    for i = 1, #numbers, 3 do if numbers[i + 1] == id then n, first = n + numbers[i + 2], first or numbers[i] end end
    return n, first
end
-- An item of an inventory by slot, name, or as found there.
function tools.choose(find, at, it)
    if math.type(it) == "integer" then return at(it) end
    if type(it) == "table" and it.id then
        local same = it.slot and at(it.slot)
        return same and same.id == it.id and same or find(function(name) return name == it.name end)
    end
    return find(it)
end
function tools.carried(it) return tools.choose(sdk.findInventoryItem, sdk.getInventoryItem, it) end

-- What a target stands for: as found earlier, or by a pattern.
function tools.target(it, find, options)
    if type(it) == "table" and getmetatable(it) ~= Regex then return it end
    return find(it, options)
end
-- The server says so in chat when there is no way to something.
function tools.refused(since) return tools.said(since, "can't reach") and "cant_reach" or nil end

-- What is out of reach is behind something, so this gets near first. Whether that is enough is up to the
-- server: some let themselves be talked to across a counter.
function tools.approach(it)
    if it.reachable == false and it.distance > 3 then bot.walkTo(it.x, it.z, 2) end
end
local function use(find, missing, send, key)
    return function(it, option)
        local found = tools.target(it, find, { withOption = option })
        if not found then return sent(false, "Nothing like that nearby", missing) end
        local op = optionOf(found, option or 1)
        if not op then return sent(false, found.name .. " has no such option", "no_matching_option") end
        tools.approach(found)
        local result = send(found, op)
        result[key] = found
        return result
    end
end
-- These use an option and leave it to the caller to see what comes of it.
tools.useNpc = use(sdk.findNearbyNpc, "npc_not_found", function(npc, op) return sdk.sendInteractNpc(npc.index, op) end, "npc")
tools.useLoc = use(sdk.findNearbyLoc, "loc_not_found", function(loc, op) return sdk.sendInteractLoc(loc.x, loc.z, loc.id, op) end, "loc")

local function xp()
    local n = 0
    for _, skill in ipairs(sdk.getSkills()) do n = n + skill.experience end
    return n
end
-- Everything that changes when something comes of an action.
local function look()
    local level, _, _, _, _, _, anim = select(3, native.player())
    return table.concat({ level, anim, native.modal() or 0, native.chatModal() or 0, xp(), table.concat(native.items(native.BACKPACK), ",") }, " ")
end
-- Calls `act` and waits until anything comes of it, or until nothing has for a while since the player
-- stopped. `over` may know better.
function tools.effect(act, over, timeout)
    local since, before = sdk.getTick(), look()
    local result = act()
    if not result.success then return result end
    local x, z, still = nil, nil, 0
    local how = til(timeout or 60000, function()
        if tools.refused(since) then return "cant_reach" end
        if look() ~= before or tools.said(since, "") or over and over() then return "done" end
        local nx, nz = native.player()
        if x and math.max(math.abs(nx - x), math.abs(nz - z)) > 3 then return "done" end
        still = nx == x and nz == z and not native.moving() and still + 1 or 0
        x, z = nx, nz
        return still >= 4 and "timeout" or nil
    end)
    return how == "done" and result or tools.fail(result, how or "timeout", how == "cant_reach" and "Cannot reach it" or "Nothing came of it")
end

-- An amount of an item by the options 1, 5 and 10, and if there are such, all and a number to enter.
-- Returns the option for the most of it at once.
function tools.optionFor(left, have, first)
    if first == 1 and left >= have and left ~= 1 then return 4 end
    if left >= 10 and (first == 2 or left % 10 == 0 and left <= 30) then return first + 2 end
    if left > 10 then return 5 end
    return first + (left >= 5 and 1 or 0)
end
-- Presses the button for an amount once.
function tools.press(component, slot, option, amount)
    if not native.invButton(component, slot, option) then return false end
    return option ~= 5 or til(10 * TICK, function() return native.count(amount) end) or false
end

-- Moves items by the options 1, 5 and 10, and if there are such, all and a number to enter. What tells
-- that it worked is the amount in `watch`, as others may change the rest. Returns how many moved.
function tools.shift(from, id, amount, first, watch, watched)
    local moved, had = 0, tools.count(watch, watched)
    while moved < amount do
        local have, slot = tools.count(from, id)
        if not slot then break end
        local left, before = math.min(amount - moved, have), moved
        if not tools.press(from, slot, tools.optionFor(left, have, first), left) then break end
        til(6 * TICK, function() moved = math.abs(tools.count(watch, watched) - had) return moved > before end)
        if moved == before then break end
    end
    return moved
end

function tools.amountOf(amount, most)
    if amount == nil then return 1 end
    if amount == -1 or amount == "all" then return most end
    return math.type(amount) == "integer" and amount > 0 and amount or nil
end
-- Tells how a move of items went, by the names that rs-sdk has for it.
function tools.told(result, asked, moved, name, verb, key)
    result.requestedAmount, result[key] = asked, moved
    result.message = ("%s %d of %d %s"):format(verb, moved, asked, name)
    if moved < asked then
        result.success, result.partial, result.reason = false, moved > 0 or nil, moved > 0 and "partial_fill" or "timeout"
    end
    return result
end
-- Asks once for an amount, -1 for all, of what is in a slot, and leaves waiting to the caller.
function tools.ask(modal, component, first)
    return function(slot, amount)
        if native.modal() ~= modal then return sent(false, "It is not open", "not_open") end
        local item
        local numbers = native.items(component)
        for i = 1, #numbers, 3 do if numbers[i] == slot then item = numbers[i + 1] end end
        if not item then return sent(false, "Nothing in slot " .. slot, "item_not_found") end
        local have = tools.count(component, item)
        local wanted = tools.amountOf(amount, have)
        if not wanted then return sent(false, "Not an amount", "invalid_amount") end
        if first == 2 and wanted ~= 1 and wanted ~= 5 and wanted ~= 10 then return sent(false, "Shops take 1, 5 or 10 at a time", "invalid_amount") end
        return sent(tools.press(component, slot, tools.optionFor(wanted, have, first), wanted), "Asked for " .. wanted)
    end
end
-- What a dialogue complains about, such as a level that is too low.
function tools.refusal()
    if not native.isTalking() then return nil end
    local text = native.dialog().text
    local low = text:lower()
    if low:find("level") and low:find("need") then return "level_too_low", text end
    if low:find("you need") or low:find("you require") or low:find("you do not have") or low:find("don't have") or low:find("too full") then return "refused", text end
end
return tools
