-- The world as scripts see it. `sdk` looks and acts at once; `bot` does whole jobs and waits for how
-- they end. Names and results are those of rs-sdk, so that its scripts carry over line by line.
-- Times are in milliseconds, as there, and pass in game ticks.
local native, main = ...
local TICK = native.TICK

-- Compiled code could break out of here, so only text loads.
local loadText = load
function load(chunk, name, _, ...) return loadText(chunk, name, "t", ...) end

sdk, bot, bots = {}, {}, {}
local tick, tasks, handlers, chat, heard = 0, {}, {}, {}, 0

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
-- For any text, such as what someone said.
function sdk.matches(text, pattern) return matches(pattern, text) end

-- The real clock, in milliseconds since 1970, and what it reads in UTC.
function sdk.getTime() return native.time() end
function sdk.getClock(time)
    local seconds = (time or native.time()) // 1000
    local days, rest = seconds // 86400, seconds % 86400
    -- Years begin in March here, so that a leap day is the last of them.
    local z = days + 719468
    local era = z // 146097
    local doe = z % 146097
    local yoe = (doe - doe // 1460 + doe // 36524 - doe // 146096) // 365
    local doy = doe - (365 * yoe + yoe // 4 - yoe // 100)
    local mp = (5 * doy + 2) // 153
    local month = mp < 10 and mp + 3 or mp - 9
    return { year = yoe + era * 400 + (month <= 2 and 1 or 0), month = month, day = doy - (153 * mp + 2) // 5 + 1,
        hour = rest // 3600, minute = rest // 60 % 60, second = rest % 60 }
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
        local texts = {}
        for i, o in ipairs(options) do texts[i] = o.text end
        known = { name = name, options = options, texts = texts, combat = combat, size = size }
        kinds[what][id] = known
    end
    return known
end

-- What native code finds comes as numbers. These make tables of them.
-- Someone comes as one number: from 1 on for NPCs, from -1 down for players.
local function targetOf(number)
    if number > 0 then return "npc", number - 1 end
    if number < 0 then return "player", -number - 1 end
    return "none", -1
end
-- `hit` is how many ticks ago someone was hit last, or -1.
local function fights(hit) return hit >= 0 and hit < 10 end
local function makeNpc(id, x, z, distance, reachable, index, hp, max, hit, anim, spot, target)
    local kind, known = kindOf("npcs", id), max > 0
    local targetType, targetIndex = targetOf(target)
    return {
        kind = "npc", id = id, name = kind.name, x = x, z = z, tileX = x, tileZ = z, distance = distance, reachable = reachable == 1, index = index,
        options = kind.texts, optionsWithIndex = kind.options, combatLevel = kind.combat, size = kind.size, hp = known and hp or nil, maxHp = known and max or nil,
        healthPercent = known and hp * 100 / max or nil, inCombat = fights(hit), animId = anim, spotanimId = spot,
        targetType = targetType, targetIndex = targetIndex, lastCombatTick = hit >= 0 and tick - hit or nil,
    }
end
local function makePlayer(index, x, z, distance, reachable, hp, max, hit, anim, spot, combat, more)
    local known, weapon = max > 0, (more >> 8 & 0xffff) - 1
    local targetType, targetIndex = targetOf((more >> 24) - 0x10000)
    return {
        kind = "player", index = index, x = x, z = z, worldX = x, worldZ = z, distance = distance, reachable = reachable == 1, optionsWithIndex = {},
        combatLevel = combat, headicons = more & 0xff, hp = known and hp or nil, maxHp = known and max or nil,
        healthPercent = known and hp * 100 / max or nil, inCombat = fights(hit), animId = anim, spotanimId = spot,
        weaponId = weapon >= 0 and weapon or nil, weaponName = weapon >= 0 and kindOf("held", weapon).name or nil,
        combatTargetType = targetType, combatTargetIndex = targetIndex,
    }
end
local function makeLoc(id, x, z, distance, reachable, level, shape, angle, shown)
    local kind = kindOf("locs", shown)
    return {
        id = id, name = kind.name, x = x, z = z, level = level, distance = distance, reachable = reachable == 1,
        options = kind.texts, optionsWithIndex = kind.options, shape = shape, angle = angle,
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
-- What is rarely asked about oneself.
local person = { __index = function(self, key)
    if key == "index" then return native.index() end
    if key == "combat" then
        local hit, target = select(8, native.player()), select(15, native.player())
        local targetType, index = targetOf(target)
        return { inCombat = self.inCombat, targetType = targetType, targetIndex = index, lastDamageTick = hit >= 0 and tick - hit or -1 }
    end
    if key ~= "lifeId" and key ~= "respawnCount" and key ~= "lastDeathTick" then return nil end
    local deaths, respawns, died = native.record()
    if key == "lastDeathTick" then return died and tick - died end
    return key == "lifeId" and deaths + respawns or respawns
end }
local function me()
    if (display or "") == "" then display = native.display() end
    local x, z, level, hp, max, health, full, hit, anim, spot, energy, weight, moving, combat = native.player()
    return setmetatable({
        name = display, combatLevel = combat, x = x, z = z, worldX = x, worldZ = z, level = level, hp = hp, maxHp = max, isDead = hp == 0,
        healthPercent = full > 0 and health * 100 / full or nil, inCombat = fights(hit), animId = anim, spotanimId = spot,
        runEnergy = energy, runWeight = weight, moving = moving == 1,
    }, person)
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
-- `allComponents` is for those who want to see the texts one by one.
local page = { __index = function(_, key) return key == "allComponents" and native.pages() or nil end }
function sdk.getDialog() return setmetatable(native.dialog(), page) end
function sdk.getTick() return tick end
local TALK = { 1, 2, 3, 6, 7 }
-- What people said, or what else there is by its types. Newest last.
function sdk.getChat(options)
    options = options or {}
    local found, wanted = {}, {}
    for _, kind in ipairs(options.types or TALK) do wanted[kind] = true end
    for i = #chat, 1, -1 do
        if #found >= (options.limit or 50) then break end
        if wanted[chat[i].type] and (options.includeSelf ~= false or not chat[i].fromSelf) then found[#found + 1] = chat[i] end
    end
    for i = 1, #found // 2 do found[i], found[#found + 1 - i] = found[#found + 1 - i], found[i] end
    return found
end

-- Everything at once, each part made when it is first asked for.
local looks = {
    tick = sdk.getTick, player = sdk.getPlayer, skills = sdk.getSkills, inventory = sdk.getInventory,
    equipment = sdk.getEquipment, nearbyNpcs = sdk.getNearbyNpcs, nearbyPlayers = sdk.getNearbyPlayers,
    nearbyLocs = sdk.getNearbyLocs, groundItems = sdk.getGroundItems, gameMessages = function() return table.move(chat, 1, #chat, 1, {}) end,
    dialog = sdk.getDialog, modalInterface = native.modal, inGame = function() return true end,
    modalOpen = function() return native.modal() ~= nil end, revision = sdk.getTick,
    prayers = function() return sdk.getPrayerState() end, trade = function() return sdk.getTradeState() end,
    shop = function() return sdk.getShopState() end, bank = function() return sdk.getBankState() end, interface = function() return sdk.getInterface() end,
    combatStyle = function() return sdk.getCombatStyle() end, combatEvents = function() return sdk.getCombatEvents() end,
    recentDialogs = function() return sdk.getRecentDialogs() end, isSkulled = function() return native.varp(78) ~= 0 end,
    autoRetaliateEnabled = function() return native.varp(172) == 0 end, specialEnergy = function() return native.varp(300) // 10 end,
    specialActive = function() return native.varp(301) ~= 0 end,
    opFeedback = function()
        local _, _, _, stops, stopped, refusals, refused = native.record()
        return {
            mapFlagUnsetCount = stops, lastMapFlagUnsetTick = stopped and tick - stopped or -1,
            opRejectedCount = refusals, lastOpRejectedTick = refused and tick - refused or -1,
        }
    end,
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
-- The corners of the way to a tile on the same level, doors included. Without `reachedDestination` it
-- ends at the nearest tile there is a way to.
function sdk.findPath(x, z, most)
    local numbers, why = native.path(x, z, 100, tick)
    while why == "loading" and coroutine.isyieldable() do
        coroutine.yield(0)
        numbers, why = native.path(x, z, 100, tick)
    end
    local list = {}
    if not numbers then return { success = false, waypoints = list, error = why == "loading" and "The map of the world is still loading" or "No way there" } end
    local level = me().level
    for i = 1, math.min(#numbers, 2 * (most or 500)), 2 do list[#list + 1] = { x = numbers[i], z = numbers[i + 1], level = level } end
    return { success = true, waypoints = list, reachedDestination = numbers[#numbers - 1] == x and numbers[#numbers] == z }
end
sdk.sendFindPath = sdk.findPath
function sdk.sendInteractNpc(index, option) return answer(native.useNpc(index, { "op", option or 1 }), "use option of NPC " .. index) end
function sdk.sendTalkToNpc(index) return sdk.sendInteractNpc(index, 1) end
function sdk.sendInteractPlayer(index, option) return answer(native.usePlayer(index, { "op", option or 2 }), "use option of player " .. index) end
function sdk.sendInteractLoc(x, z, id, option) return answer(native.useLoc(x, z, id, { "op", option or 1 }), "use option of loc " .. id) end
function sdk.sendPickup(x, z, id) return answer(native.useGroundItem(x, z, id, { "op", 3 }), "pick up item " .. id) end
-- Of the backpack, or of another inventory given as its component.
function sdk.sendUseItem(slot, option, component)
    if component and component ~= native.BACKPACK then return answer(native.invButton(component, slot, option or 1), "use item in slot " .. slot) end
    return answer(native.useHeld(slot, { "op", option or 1 }), "use item in slot " .. slot)
end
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
function sdk.sendRandomizeCharacterDesign()
    native.design(math.random(2) == 1, math.random(0, 0x7fffffff))
    return sent(true, "Chosen by chance")
end
function sdk.sendSetTab(tab) return answer(native.tab(tab), "open tab " .. tab) end
-- The game carries 80 characters, some worlds more. For longer texts there are `say` and `dm`.
local function spoken(text)
    local result, most = sent(true, "Sent"), native.longest()
    result.data = { sent = math.min(#text, most), truncated = #text > most, finalText = text:sub(1, most) }
    return result
end
function sdk.sendSay(text) native.say(text) return spoken(text) end
function sdk.sendPrivateMessage(name, text) native.tell(name, text) return spoken(text) end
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
    local last = tick + (timeout == math.huge and timeout or math.ceil((timeout or 30000) / TICK))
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
-- What the script is up to, for whoever looks on. It stays until it is set again. Without a text there is none.
function bot.setStatus(text) native.doing(text == nil and "" or tostring(text)) end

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

-- Notes that all characters of the same user can read and write, and that stay.
shared = { get = native.note, set = native.setNote }

-- Loads something from the library: what it returns. It runs once for each script.
local modules, loading = {}, {}
function use(name)
    if modules[name] == nil then
        local code = native.module(name)
        if not code then error(("there is no %q in the library"):format(tostring(name)), 2) end
        if loading[name] then error(("%q loads itself"):format(name), 2) end
        local chunk, why = load(code, "@" .. name .. ".lua")
        if not chunk then error(why, 2) end
        loading[name] = true
        local result = chunk()
        loading[name] = nil
        modules[name] = result == nil and true or result
    end
    return modules[name]
end

-- Tells whoever watches over scripts of what fails. What jobs ask of other jobs does not count.
local busy = setmetatable({}, { __mode = "k" })
local function ended(name, thread, ok, first, ...)
    busy[thread] = nil
    if not ok then
        native.failed(name, tostring(first))
        error(first, 0)
    end
    if type(first) == "table" and first.success == false then native.failed(name, tostring(first.message or first.reason or "")) end
    return first, ...
end
local function watched(name, job)
    if not native.failed then return job end
    return function(...)
        local thread = coroutine.running()
        if busy[thread] then return job(...) end
        busy[thread] = true
        return ended(name, thread, pcall(job, ...))
    end
end

-- Whole jobs are many, and most scripts use few or none, so they load when a name is first asked for.
-- Every job takes a tick at least, so that a script which tries again and again does not hold up all bots.
local passed = {
    Regex = Regex, TICK = TICK, chat = chat, optionOf = optionOf, sent = sent, answer = answer, wait = wait, til = til, holder = holder,
    matches = matches, targetOf = targetOf,
}
local function took(since, ...)
    if tick == since then wait() end
    return ...
end
local function bring(name)
    if not passed.tools then passed.tools = native.library("tools")(native, passed) end
    local known = {}
    for job in next, bot do known[job] = true end
    native.library(name)(native, passed.tools)
    for key, job in next, bot do
        -- What only looks is no job, and most jobs begin by reading away what is in the way.
        if not known[key] and not key:find("^get") and not key:find("^find") and key ~= "dismissBlockingUI" then bot[key] = watched("bot." .. key, function(...) return took(tick, job(...)) end) end
    end
end
local function lazy(place, prefix)
    setmetatable(place, { __index = function(_, name)
        local library = native.holder(prefix .. tostring(name))
        if library then bring(library) end
        return rawget(place, name)
    end })
end
lazy(bot, "bot.")
lazy(sdk, "sdk.")
-- The numbers of spells, by their names.
setmetatable(_G, { __index = function(_, name) if name == "Spells" then bring("fight") return rawget(_G, name) end end })

-- Random events come before everything else: while one is seen to, all other tasks stand still.
-- `guard` is what does so.
local guard, guarded, solver
local random = {}
-- `false` leaves them to the script. `lamp` is the skill to put the wish of a genie into, `false` to keep
-- the lamp. Kinds of events by name with `false` are left alone too.
function sdk.setRandomEvents(options)
    random = type(options) == "table" and options or {}
    passed.random = random
    native.watch(options ~= false)
    return sent(true, options == false and "Left to the script" or "Seen to")
end
-- The name of the one that is going on.
function sdk.getRandomEvent() return guarded or native.trouble() or nil end
passed.random = random

-- Requests that scripts make by themselves count as well.
if native.failed then
    local requests = {}
    for name, f in next, sdk do if name:find("^send") or name:find("^wait") then requests[name] = f end end
    for name, f in next, requests do sdk[name] = watched("sdk." .. name, f) end
end

-- Scripts that run alone start where everything works: every new character is on Tutorial Island.
local function onIsland()
    local p = me()
    return p.x > 3050 and p.x < 3160 and p.z > 3050 and p.z < 3135
end
local program = main and spawn(native.failed and function()
    for _ = 1, 4 do
        if not onIsland() then break end
        local result = bot.skipTutorial()
        sdk.waitForTicks(6)
        print("--- leaving Tutorial Island: " .. (onIsland() and result.message or "done"))
    end
    main()
end or main)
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

-- Sees to random events. Returns whether one is keeping everything else waiting.
local function attend()
    if not guard then
        local name, about = native.trouble()
        if not name then return false end
        if random[name] == false then native.ignore(name, about, 100) return false end
        if not solver then bring("events") solver = passed.tools.solver end
        -- Some can wait for whatever the script has open.
        if not solver.ready(name, about) then return false end
        guarded = name
        guard = { thread = coroutine.create(function()
            busy[coroutine.running()] = true
            local since = tick
            local ok, result = xpcall(solver.solve, traced, name, about)
            if not ok then result = sent(false, result, "error") native.ignore(name, about, 100) end
            if result then
                result.event, result.ticks = result.event or name, tick - since
                start("random", result)
            end
        end) }
    end
    local ok, why = coroutine.resume(guard.thread)
    if native.late() then ok, why = false, "ran for too long" end
    guard.wake = ok and math.type(why) == "integer" and why or 0
    if not ok or coroutine.status(guard.thread) == "dead" then guard, guarded = nil, nil end
    return guard ~= nil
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
        if attend() then return true, guard.wake end
        local list = tasks
        tasks = {}
        for _, task in ipairs(list) do
            if not task.cancelled and (not mails and (task.wake or 0) > tick or run(task)) then tasks[#tasks + 1] = task end
        end
    elseif event == "eval" then
        spawn(function()
            local result = table.pack(xpcall(more, traced))
            local shown = {}
            for i = 2, result.n do shown[#shown + 1] = result[1] and show(result[i]) or tostring(result[i]) end
            native.result(value, result[1], table.concat(shown, "\n"))
        end)
        tasks[#tasks].eval = value
    elseif event == "stop" then
        tasks, handlers, guard, guarded = {}, {}, nil, nil
    elseif event == "past" then
        heard = heard + 1
        value.tick, value.observationId = 0, heard
        chat[#chat + 1] = value
    elseif event == "chat" then
        heard = heard + 1
        -- Comes ahead of the tick that it belongs to, in which scripts can see it first.
        value.tick, value.observationId = tick + 1, heard
        if value.type == 1 or value.type == 2 then
            if (display or "") == "" then display = native.display() end
            value.fromSelf = value.sender == display
        end
        chat[#chat + 1] = value
        if #chat > 200 then table.remove(chat, 1) end
        start("chat", value)
    else
        start(event, value)
    end
    local wake = guard and guard.wake or math.maxinteger
    for _, task in ipairs(tasks) do wake = math.min(wake, task.wake or 0) end
    return program == nil or not program.isDone(), wake
end
