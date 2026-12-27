-- The world as scripts see it. `sdk` looks and acts at once; `bot` does whole jobs and waits for how
-- they end. Names and results are those of rs-sdk, so that its scripts carry over line by line.
-- Times are in milliseconds, as there, and pass in game ticks of about 600.
local native, main = ...
local TICK = 600

-- Compiled code could break out of here, so only text loads.
local loadText = load
function load(chunk, name, _, ...) return loadText(chunk, name, "t", ...) end

sdk, bot, bots = {}, {}, {}
local tick, tasks, handlers, chat = 0, {}, {}, {}

-- Patterns: a string is a regular expression that ignores case, `re(text, flags)` one that only does
-- with the flag "i", and a function gets a name and decides.
local Regex = {}
function re(text, flags) return setmetatable({ text = text, case = not (flags or ""):find("i") }, Regex) end

-- The text, and whether case matters.
local function parts(pattern)
    if type(pattern) == "string" then return pattern, false end
    if getmetatable(pattern) == Regex then return pattern.text, pattern.case end
    error("a name pattern must be a string, re(...) or a function, not " .. type(pattern), 3)
end
local function matches(pattern, name)
    if type(pattern) == "function" then return pattern(name) end
    return native.matches(name, parts(pattern))
end

-- What was looked up stays until the next tick, as nothing around the player changes before.
-- Results are shared: scripts should not change them.
local memo = {}
local function once(key, make, ...)
    local known = memo[key]
    if known == nil then
        known = make(...)
        memo[key] = known
    end
    return known
end

-- Searches have numbers: names and options are compared with those of all types once, not every time.
local searches, count = {}, 0
local function keyOf(pattern)
    if pattern == nil then return false end
    if type(pattern) == "string" or type(pattern) == "number" then return pattern end
    local text, case = parts(pattern)
    return (case and "\0=" or "\0~") .. text
end
local function within(list, key)
    local inner = list[key]
    if not inner then inner = {} list[key] = inner end
    return inner
end
local function search(what, pattern, with)
    local key = keyOf(pattern)
    if type(key) == "number" then parts(pattern) end
    local known = within(within(searches, what), keyOf(with))
    local id = known[key]
    if id then return id end
    if count >= 1000 then
        native.forget()
        searches, count, memo = {}, 0, {}
        return search(what, pattern, with)
    end
    local text, case, option, optionCase = nil, false, with, false
    if pattern ~= nil then text, case = parts(pattern) end
    if with ~= nil and type(with) ~= "number" then option, optionCase = parts(with) end
    id = native.query(what, text, case, option, optionCase)
    known[key], count = id, count + 1
    return id
end

-- The shortest name wins, then what can be reached, then what is nearest.
local function best(list, options)
    local any, near
    for _, it in ipairs(list) do
        if not any or #it.name < #any.name then any = it end
        if it.reachable ~= false and (not near or #it.name < #near.name) then near = it end
    end
    if options and options.reachable then return near end
    return near or any
end

local function optionOf(thing, wanted)
    for _, o in ipairs(thing.optionsWithIndex or {}) do
        if o.opIndex == wanted or type(wanted) ~= "number" and matches(wanted, o.text) then return o.opIndex end
    end
end

-- Names and options belong to types. This forgets those that have not been of use for a while.
local kinds = {}
for _, what in ipairs({ "npcs", "locs", "objs", "held" }) do kinds[what] = setmetatable({}, { __mode = "v" }) end
local function kindOf(what, id)
    local known = kinds[what][id]
    if not known then
        local name, options, combat, size = native.kind(what, id)
        known = { name = name, options = options, combat = combat, size = size }
        kinds[what][id] = known
    end
    return known
end

-- What native code finds comes as numbers. These make tables of them.
local function makeNpc(id, x, z, distance, reachable, index, hp, max, fights, anim, spot)
    local kind, known = kindOf("npcs", id), max > 0
    return {
        kind = "npc", id = id, name = kind.name, x = x, z = z, distance = distance, reachable = reachable == 1, index = index,
        optionsWithIndex = kind.options, combatLevel = kind.combat, size = kind.size, hp = known and hp or nil, maxHp = known and max or nil,
        healthPercent = known and hp * 100 / max or nil, inCombat = fights == 1, animId = anim, spotanimId = spot,
    }
end
local function makePlayer(index, x, z, distance, reachable, hp, max, fights, anim, spot, combat, icons)
    local known = max > 0
    return {
        kind = "player", index = index, x = x, z = z, distance = distance, reachable = reachable == 1, optionsWithIndex = {},
        combatLevel = combat, headicons = icons, hp = known and hp or nil, maxHp = known and max or nil,
        healthPercent = known and hp * 100 / max or nil, inCombat = fights == 1, animId = anim, spotanimId = spot,
    }
end
local function makeLoc(id, x, z, distance, reachable, level, shape, angle, shown)
    local kind = kindOf("locs", shown)
    return {
        id = id, name = kind.name, x = x, z = z, level = level, distance = distance, reachable = reachable == 1,
        optionsWithIndex = kind.options, shape = shape, angle = angle,
    }
end
local function makeGroundItem(id, x, z, distance, reachable, count)
    local kind = kindOf("objs", id)
    return { id = id, name = kind.name, x = x, z = z, distance = distance, reachable = reachable == 1, count = count, optionsWithIndex = kind.options }
end
local function makeItem(slot, id, count)
    local kind = kindOf("held", id)
    return { slot = slot, id = id, name = kind.name, count = count, optionsWithIndex = kind.options }
end
local function makeAll(make, numbers, width)
    local list = {}
    for i = 1, numbers and #numbers or 0, width do list[#list + 1] = make(table.unpack(numbers, i, i + width - 1)) end
    return list
end

-- `look` finds with an index. Functions have to see every name.
local function finder(what, look, make)
    local function one(id, ...) return id and make(id, ...) or false end
    local function list(pattern)
        local id = search(what, pattern)
        local found = memo[id * 4]
        if not found then
            found = makeAll(make, look(id), 12)
            memo[id * 4] = found
        end
        return found
    end
    local function all() return list(nil) end
    local function select(pattern)
        if type(pattern) ~= "function" then parts(pattern) return list(pattern) end
        local found = {}
        for _, it in ipairs(all()) do if pattern(it.name) then found[#found + 1] = it end end
        return found
    end
    -- The one that is wanted is picked before any table is made.
    local function find(pattern, options)
        local with, reachable = options and options.withOption, options and options.reachable or false
        if type(pattern) == "function" or type(with) == "function" then
            local able = {}
            for _, it in ipairs(select(pattern)) do if not with or optionOf(it, with) then able[#able + 1] = it end end
            return best(able, options)
        end
        if pattern == nil then parts(pattern) end
        local id = search(what, pattern, with or nil)
        local key = id * 4 + (reachable and 2 or 1)
        local found = memo[key]
        if found == nil then
            -- nil cannot be kept, so false stands for it.
            found = one(look(id, reachable))
            memo[key] = found
        end
        return found or nil
    end
    return all, find, select
end

local function named(list, pattern)
    local found = {}
    for _, it in ipairs(list) do if it.name and matches(pattern, it.name) then found[#found + 1] = it end end
    return found
end
local function where(list, key, value)
    for _, it in ipairs(list) do if it[key] == value then return it end end
end

sdk.getNearbyNpcs, sdk.findNearbyNpc, sdk.findNearbyNpcs = finder("npcs", native.npcs, makeNpc)
sdk.getNearbyLocs, sdk.findNearbyLoc, sdk.findNearbyLocs = finder("locs", native.locs, makeLoc)
sdk.getGroundItems, sdk.findGroundItem, sdk.findGroundItems = finder("objs", native.groundItems, makeGroundItem)
function sdk.getNearbyPlayers() return once("players", function()
    local numbers, names = native.players()
    local list = makeAll(makePlayer, numbers, 12)
    for i, p in ipairs(list) do p.name = names[i] end
    return list
end) end
function sdk.findNearbyPlayer(pattern, options) return best(named(sdk.getNearbyPlayers(), pattern), options) end
function sdk.getNearbyNpc(index) return where(sdk.getNearbyNpcs(), "index", index) end
function sdk.getNearbyLoc(x, z, id)
    for _, l in ipairs(sdk.getNearbyLocs()) do if l.x == x and l.z == z and l.id == id then return l end end
end

local function holder(what, component)
    local function all() return once(what, function() return makeAll(makeItem, native.items(component), 3) end) end
    local function at(slot) return where(all(), "slot", slot) end
    local function find(pattern)
        if type(pattern) == "function" then return best(named(all(), pattern)) end
        if pattern == nil then parts(pattern) end
        local found = native.item(component, search("objs", pattern))
        return found and makeItem(found[1], found[2], found[3]) or nil
    end
    local function tally(pattern)
        if type(pattern) ~= "function" then return native.tally(component, search("objs", pattern)) end
        local n = 0
        for _, it in ipairs(named(all(), pattern)) do n = n + it.count end
        return n
    end
    return all, at, find, tally
end
sdk.getInventory, sdk.getInventoryItem, sdk.findInventoryItem, sdk.countInventoryItems = holder("backpack", native.BACKPACK)
sdk.getEquipment, sdk.getEquipmentItem, sdk.findEquipmentItem = holder("worn", native.WORN)

local display
local function me()
    if (display or "") == "" then display = native.display() end
    local x, z, level, hp, max, health, full, fights, anim, spot, energy, weight, moving, combat = native.player()
    return {
        name = display, combatLevel = combat, x = x, z = z, worldX = x, worldZ = z, level = level, hp = hp, maxHp = max, isDead = hp == 0,
        healthPercent = full > 0 and health * 100 / full or nil, inCombat = fights == 1, animId = anim, spotanimId = spot,
        runEnergy = energy, runWeight = weight, moving = moving == 1,
    }
end
sdk.getPlayer = me
function sdk.getSkills() return once("skills", native.skills) end
function sdk.getSkill(name)
    name = name:lower()
    if name == "hp" or name == "hitpoint" then name = "hitpoints" end
    local level, base, xp = native.skill(name)
    return level and { name = name:sub(1, 1):upper() .. name:sub(2), level = level, baseLevel = base, experience = xp } or nil
end
function sdk.getSkillXp(name)
    local skill = sdk.getSkill(name)
    return skill and skill.experience
end
function sdk.getDialog() return native.dialog() end
function sdk.getTick() return tick end
function sdk.getChat(options)
    options = options or {}
    local found = {}
    for i = #chat, 1, -1 do
        if #found >= (options.limit or 50) then break end
        table.insert(found, 1, chat[i])
    end
    return found
end

-- Everything at once, each part made when it is first asked for.
local looks = {
    tick = sdk.getTick, player = sdk.getPlayer, skills = sdk.getSkills, inventory = sdk.getInventory,
    equipment = sdk.getEquipment, nearbyNpcs = sdk.getNearbyNpcs, nearbyPlayers = sdk.getNearbyPlayers,
    nearbyLocs = sdk.getNearbyLocs, groundItems = sdk.getGroundItems, gameMessages = sdk.getChat,
    dialog = sdk.getDialog, modalInterface = native.modal, inGame = function() return true end,
}
local lazy = { __index = function(state, key)
    local value = looks[key] and looks[key]()
    rawset(state, key, value)
    return value
end }
function sdk.getState() return setmetatable({}, lazy) end

local function sent(ok, message, reason)
    return { success = ok, message = message, reason = not ok and (reason or "not_available") or nil }
end
local function answer(ok, what) return sent(ok, ok and what or "Cannot: " .. what) end

function sdk.sendWalk(x, z, running)
    local ok, near = native.walk(x, z, 0, running ~= false)
    return sent(ok, ("Walk to (%d, %d)"):format(x, z), near and "cant_reach" or "too_far")
end
function sdk.sendInteractNpc(index, option) return answer(native.useNpc(index, { "op", option or 1 }), "use option of NPC " .. index) end
function sdk.sendTalkToNpc(index) return sdk.sendInteractNpc(index, 1) end
function sdk.sendInteractPlayer(index, option) return answer(native.usePlayer(index, { "op", option or 2 }), "use option of player " .. index) end
function sdk.sendInteractLoc(x, z, id, option) return answer(native.useLoc(x, z, id, { "op", option or 1 }), "use option of loc " .. id) end
function sdk.sendPickup(x, z, id) return answer(native.useGroundItem(x, z, id, { "op", 3 }), "pick up item " .. id) end
function sdk.sendUseItem(slot, option) return answer(native.useHeld(slot, { "op", option or 1 }), "use item in slot " .. slot) end
function sdk.sendUseEquipmentItem(slot, option) return answer(native.invButton(native.WORN, slot, option or 1), "use worn item in slot " .. slot) end
function sdk.sendDropItem(slot) return answer(native.useHeld(slot, { "op", 5 }), "drop item in slot " .. slot) end
function sdk.sendUseItemOnItem(from, to) return answer(native.useHeld(to, { "item", from }), "use items on each other") end
function sdk.sendUseItemOnLoc(slot, x, z, id) return answer(native.useLoc(x, z, id, { "item", slot }), "use item on loc " .. id) end
function sdk.sendUseItemOnNpc(slot, index) return answer(native.useNpc(index, { "item", slot }), "use item on NPC " .. index) end
function sdk.sendSpellOnNpc(index, spell) return answer(native.useNpc(index, { "spell", spell }), "cast on NPC " .. index) end
function sdk.sendSpellOnPlayer(index, spell) return answer(native.usePlayer(index, { "spell", spell }), "cast on player " .. index) end
function sdk.sendSpellOnItem(slot, spell) return answer(native.useHeld(slot, { "spell", spell }), "cast on item in slot " .. slot) end
function sdk.sendSpellOnGroundItem(x, z, id, spell) return answer(native.useGroundItem(x, z, id, { "spell", spell }), "cast on item " .. id) end
function sdk.sendSpellOnLoc(x, z, id, spell) return answer(native.useLoc(x, z, id, { "spell", spell }), "cast on loc " .. id) end
function sdk.sendClickComponent(id) return answer(native.click(id), "click component " .. id) end
function sdk.sendClickComponentWithOption(id, option, slot) return answer(native.invButton(id, slot or 0, option or 1), "use option of component " .. id) end
function sdk.sendClickDialog(option)
    if (option or 0) == 0 then return answer(native.resume(), "continue the dialogue") end
    local chosen = native.dialog().options[option]
    return answer(chosen ~= nil and native.click(chosen.componentId), "choose option " .. option)
end
function sdk.clickDialogByText(pattern)
    for _, o in ipairs(native.dialog().options) do
        if matches(pattern, o.text) then return answer(native.click(o.componentId), "choose '" .. o.text .. "'") end
    end
    return sent(false, "No such option in the dialogue", "no_match")
end
function sdk.sendCountDialog(n) return answer(native.count(n), "enter " .. n) end
function sdk.sendCloseModal() native.close() return sent(true, "Closed") end
function sdk.sendAcceptCharacterDesign() native.design(false) return sent(true, "Chosen") end
function sdk.sendSetTab(tab) return answer(native.tab(tab), "open tab " .. tab) end
function sdk.sendSay(text) native.say(text) return sent(true, "Said") end
function sdk.sendPrivateMessage(name, text) native.tell(name, text) return sent(true, "Sent") end
-- Not in rs-sdk: commands for worlds that allow them.
function sdk.sendCommand(text) native.command(text) return sent(true, "Sent") end
function sdk.logout() return answer(native.logout(), "log out") end

-- Waiting. The coroutine that waits goes on at a later tick: the next, or the one it says.
local function wait(til)
    if not coroutine.isyieldable() then error("cannot wait here", 3) end
    -- Never nothing: that is what a script yields that was put aside for running too long.
    coroutine.yield(til or 0)
end
function sdk.waitForTicks(n)
    local til = tick + (n or 1)
    repeat wait(til) until tick >= til
    return sdk.getState()
end
function sdk.sendWait(n) sdk.waitForTicks(n) return sent(true, "Waited") end
function sdk.waitForStateUpdate() return sdk.waitForTicks(1) end
-- Returns what the condition returned, or nil when time is up.
local function til(timeout, condition)
    local last = tick + math.ceil((timeout or 30000) / TICK)
    while true do
        local found = condition()
        if found then return found end
        if tick >= last then return nil end
        wait()
    end
end
function sdk.waitForCondition(condition, timeout)
    if not til(timeout, function() return condition(sdk.getState()) end) then error("waited too long for a condition", 2) end
    return sdk.getState()
end

local function traced(e) return native.traceback(tostring(e)) end
-- Runs a function on the side. Handlers run the same way, so both may wait.
function spawn(f, ...)
    local task = { thread = coroutine.create(function(...)
        local ok, why = xpcall(f, traced, ...)
        if not ok then error(why, 0) end
    end), args = table.pack(...) }
    tasks[#tasks + 1] = task
    return { cancel = function() task.cancelled = true end, isDone = function() return coroutine.status(task.thread) == "dead" end }
end
-- Events: "chat", "mail", "stat", "inventory", "interfaces" and "scene". Returns how to stop.
function on(event, f)
    native.listen(event)
    local list = within(handlers, event)
    list[#list + 1] = f
    return function() for i, g in ipairs(list) do if g == f then table.remove(list, i) return end end end
end
-- Writes any value out, tables as Lua would read them.
function show(value, depth)
    if type(value) == "string" then return ("%q"):format(value) end
    if type(value) ~= "table" then return tostring(value) end
    if (depth or 0) >= 6 then return "{...}" end
    local shown, keys = {}, {}
    for i, v in ipairs(value) do shown[i] = show(v, (depth or 0) + 1) end
    for k in pairs(value) do
        if not (math.type(k) == "integer" and k >= 1 and k <= #shown) then keys[#keys + 1] = k end
    end
    table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
    for _, k in ipairs(keys) do
        local name = type(k) == "string" and k:find("^[%a_][%w_]*$") and k or "[" .. show(k, 6) .. "]"
        shown[#shown + 1] = name .. " = " .. show(value[k], (depth or 0) + 1)
    end
    return "{ " .. table.concat(shown, ", ") .. " }"
end
function print(...)
    local words = table.pack(...)
    for i = 1, words.n do words[i] = tostring(words[i]) end
    native.print(table.concat(words, " "))
end

-- Other bots in the same process. Values are copied, so they can be anything but functions.
local inbox = {}
bots.name = native.name
bots.list = native.bots
-- To one bot by name, or with nil to all others. Returns how many get it, at their next tick.
function bots.send(to, message) return native.send(to, message) end
-- Takes the oldest message as { from, message }, waiting for one that `accept` returns true for.
function bots.receive(timeout, accept)
    local last = tick + math.ceil((timeout or 0) / TICK)
    while true do
        for i, mail in ipairs(inbox) do if not accept or accept(mail) then return table.remove(inbox, i) end end
        if tick >= last then return nil end
        -- Mail wakes everyone up.
        wait(last)
    end
end
-- Values by name that every bot sees at once.
function bots.get(key) return native.get(key) end
function bots.set(key, value) native.set(key, value) end
-- Sets a value only if it still is what it was, to agree on who does what. nil means unset.
function bots.claim(key, value, was) return native.claim(key, value, was) end

local function fail(result, reason, message) result.success, result.reason, result.message = false, reason, message return result end

function bot.waitForIdle(timeout)
    til(timeout or 10000, function() return not native.moving() end)
end
function bot.walkTo(x, z, tolerance, options)
    tolerance = tolerance or 3
    local last = tick + math.ceil((options and options.timeout or 120000) / TICK)
    local still, px, pz = 0, nil, nil
    while tick < last do
        local me = me()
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
    local since = tick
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
    local had, since = sdk.countInventoryItems(function(n) return n == item.name end), tick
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
    local since, xp = tick, sdk.getSkillXp("Woodcutting")
    local result = bot.interactLoc(it or "^tree$", "chop")
    if not result.success then return result end
    local how = til(60000, function() return sdk.getSkillXp("Woodcutting") > xp and "cut" or refused(since) end)
    return how == "cut" and result or fail(result, how or "timeout", "Got no logs")
end

local program = main and spawn(main)
local function run(task)
    local args = task.args
    task.args = nil
    local ok, why
    if args then ok, why = coroutine.resume(task.thread, table.unpack(args, 1, args.n)) else ok, why = coroutine.resume(task.thread) end
    task.wake = ok and math.type(why) == "integer" and why or 0
    local late = why == nil and native.late()
    if late then ok, why = false, late end
    if not ok then
        -- A bot that takes orders goes on; a program ends.
        if program then error(why, 0) end
        if task.eval then native.result(task.eval, false, why) else native.print("error: " .. tostring(why)) end
        return false
    end
    return coroutine.status(task.thread) ~= "dead"
end
local function start(event, ...)
    for _, f in ipairs(handlers[event] or {}) do spawn(f, ...) end
end

-- Called with whatever happens at which tick. Returns whether there is more to do, and when.
return function(event, now, value, more)
    tick = now
    if event == "tick" then
        if next(memo) ~= nil then memo = {} end
        local mails = value and native.mail()
        for _, mail in ipairs(mails or {}) do
            inbox[#inbox + 1] = mail
            if #inbox > 1000 then table.remove(inbox, 1) end
            start("mail", mail)
        end
        local list = tasks
        tasks = {}
        for _, task in ipairs(list) do
            if not task.cancelled and (not mails and (task.wake or 0) > tick or run(task)) then tasks[#tasks + 1] = task end
        end
    elseif event == "eval" then
        spawn(function()
            local result = table.pack(xpcall(more, traced))
            local shown = {}
            for i = 2, result.n do shown[#shown + 1] = show(result[i]) end
            native.result(value, result[1], table.concat(shown, "\n"))
        end)
        tasks[#tasks].eval = value
    elseif event == "stop" then
        tasks, handlers = {}, {}
    elseif event == "chat" then
        value.tick = tick
        chat[#chat + 1] = value
        if #chat > 200 then table.remove(chat, 1) end
        start("chat", value)
    else
        start(event, value)
    end
    local wake = math.maxinteger
    for _, task in ipairs(tasks) do wake = math.min(wake, task.wake or 0) end
    return program == nil or not program.isDone(), wake
end
