-- What to do about random events. `events.rs` notices them, and the prelude lets everything else wait
-- while one is seen to. Numbers of components and types are those of revision 289.
local native, prelude = ...
local TICK, chat, sent, til, said, wait = prelude.TICK, prelude.chat, prelude.sent, prelude.til, prelude.said, prelude.wait

local LONG = 1000000
local solve, late = {}, {}
prelude.solver = {}

local function distance(ax, az, bx, bz) return math.max(math.abs(ax - bx), math.abs(az - bz)) end
local function here() local x, z = native.player() return x, z end
local function level() return (select(3, native.player())) end
local function trouble(name, about)
    local n, a = native.trouble()
    return n == name and (about == nil or a == about)
end
-- Closes whatever is open. Only if something is: the server closes what opens in the same tick too.
local function clear()
    bot.dismissBlockingUI()
    if native.modal() or native.isTalking() then native.close() wait() end
end
local function first(id)
    local _, slot = prelude.count(native.BACKPACK, id)
    return slot
end

-- Friendly ones can wait a while for what the script has open, as they take a minute to lose patience.
-- Returns whether to begin.
local PATIENT = { genie = true, ["old man"] = true, dwarf = true, plant = true, box = true, lamp = true, ["lost head"] = true }
function prelude.solver.ready(name)
    if not PATIENT[name] then return true end
    local now = sdk.getTick()
    if not late[name] or now > late[name] + 50 then
        -- Those who have just appeared have yet to choose whom they came for.
        late[name] = now + 40
        if name ~= "lamp" and name ~= "box" then return false end
    end
    if native.modal() and now < late[name] then return false end
    if now <= late[name] - 38 and name ~= "lamp" and name ~= "box" then return false end
    late[name] = nil
    return true
end
function prelude.solver.solve(name, about)
    local result = solve[name](about)
    if result and result.success == false and trouble(name, about) then native.ignore(name, about, 50) end
    return result
end

-- Drops items until there is room, does something, and takes them back.
local function withRoom(slots, act)
    local dropped = {}
    local items = sdk.getInventory()
    for i = #items, 1, -1 do
        if #items - #dropped + slots <= 28 then break end
        local it = items[i]
        -- Not what it is all about.
        if not it.name:lower():find("handle") and it.id ~= 2528 then
            sdk.sendDropItem(it.slot)
            til(4 * TICK, function() local now = sdk.getInventoryItem(it.slot) return not now or now.id ~= it.id end)
            dropped[#dropped + 1] = it
        end
    end
    local x, z = here()
    local result = act()
    for _, it in ipairs(dropped) do
        for _ = 1, 3 do
            local lies
            for _, g in ipairs(sdk.getGroundItems()) do if g.id == it.id and distance(g.x, g.z, x, z) <= 1 then lies = g break end end
            if not lies or bot.pickupItem(lies).success then break end
        end
    end
    return result
end

---------------------------------------------------------------------------------- Those who want company

-- Talks until they are content. `glad` is what they say then.
local function company(glad)
    return function(index)
        for _ = 1, 12 do
            local npc = sdk.getNearbyNpc(index)
            if not npc then return sent(true, "They left") end
            clear()
            if not sdk.sendInteractNpc(index, 1).success then return sent(true, "They left") end
            til((6 + npc.distance) * TICK, native.isTalking)
            local text = native.isTalking() and native.dialog().text:lower() or ""
            if text:gsub("%s+", " "):find(glad) then
                native.ignore("genie", index, 100) native.ignore("old man", index, 100) native.ignore("dwarf", index, 100)
                bot.dismissBlockingUI()
                return sent(true, "Talked to the " .. npc.name)
            end
            bot.dismissBlockingUI()
            wait()
        end
        return sent(false, "They would not talk", "timeout")
    end
end
solve.genie = company("so you are there")
solve["old man"] = company("so you are there")
solve.dwarf = company("were you matey")

function solve.plant(index)
    local since = sdk.getTick()
    while sdk.getTick() - since < 110 do
        local npc = sdk.getNearbyNpc(index)
        -- It has lost its patience, or someone else had it.
        if not npc or npc.id ~= 407 then return sent(not npc, npc and "It turned nasty" or "It is gone", "too_late") end
        local asked = sdk.getTick()
        sdk.sendInteractNpc(index, 1)
        local how = til(8 * TICK, function()
            return said(asked, "you pick the fruit") and "picked" or said(asked, "not here for you") and "other" or said(asked, "isn't ready") and "early"
        end)
        if how == "picked" then native.ignore("plant", index, 100) return sent(true, "Picked the fruit") end
        -- Somebody else's is no event of ours.
        if how == "other" then native.ignore("plant", index, 200) return nil end
        sdk.waitForTicks(2)
    end
    return sent(false, "It never got ripe", "timeout")
end

---------------------------------------------------------------------------------------- The strange box

local MODEL, BUTTON = { 6555, 6557, 6559 }, { 6562, 6563, 6564 }
local SHAPES = { "triangle", "square", "circle", "star", "halfmoon" }
local COLOURS = { "red", "blue", "yellow" }

function solve.box()
    local solved = 0
    for _ = 1, 200 do
        clear()
        local slot = first(3062)
        if not slot then return sent(true, ("Opened %d"):format(solved)) end
        local asked = sdk.getTick()
        sdk.sendUseItem(slot, 1)
        if til(8 * TICK, function() return native.modal() == 6554 end) then
            -- What it shows are items, by colour and shape.
            local question, right = (native.text(6561) or ""):lower(), nil
            for i, component in ipairs(MODEL) do
                local kind = ((native.object(component) or 0) - 3063) // 2
                local shape, colour = SHAPES[kind // 3 + 1], COLOURS[kind % 3 + 1]
                if kind >= 0 and shape and (question:find("colour") and question:find(shape) or question:find("shape") and question:find(colour)) then right = i end
            end
            local before = prelude.count(native.BACKPACK, 3062)
            asked = sdk.getTick()
            if right and native.click(BUTTON[right]) then
                til(8 * TICK, function() return prelude.count(native.BACKPACK, 3062) ~= before or said(asked, "completed this cube") end)
                if prelude.count(native.BACKPACK, 3062) < before then solved = solved + 1 end
            else
                native.close()
            end
        end
        wait()
    end
    return sent(false, "There is no end to them", "timeout")
end

------------------------------------------------------------------------------------------------ The lamp

local LAMP = {
    attack = 2812, strength = 2813, ranged = 2814, magic = 2815, defence = 2816, hitpoints = 2817, prayer = 2818, agility = 2819, herblore = 2820,
    thieving = 2821, crafting = 2822, runecraft = 2823, mining = 2824, smithing = 2825, fishing = 2826, cooking = 2827, firemaking = 2828,
    woodcutting = 2829, fletching = 2830,
}
function solve.lamp(about)
    if prelude.random.lamp == false then native.ignore("lamp", about, LONG) return nil end
    -- It gives more the higher the skill is. Two skills need a quest first.
    local wanted = {}
    for _, skill in ipairs(sdk.getSkills()) do
        local name = skill.name:lower()
        if LAMP[name] then wanted[#wanted + 1] = { name = name, rank = (name == "herblore" or name == "runecraft") and 0 or skill.baseLevel } end
    end
    local chosen = type(prelude.random.lamp) == "string" and prelude.random.lamp:lower()
    for _, w in ipairs(wanted) do if w.name == chosen then w.rank = 1000 end end
    table.sort(wanted, function(a, b) return a.rank > b.rank end)
    local tries = 0
    for _, w in ipairs(wanted) do
        for _ = 1, 3 do
            tries = tries + 1
            if tries > 9 then break end
            local slot = first(2528)
            if not slot then return sent(true, "It is gone") end
            clear()
            sdk.sendUseItem(slot, 1)
            if til(6 * TICK, function() return native.modal() == 2808 end) then
                local asked, xp, had = sdk.getTick(), sdk.getSkillXp(w.name), prelude.count(native.BACKPACK, 2528)
                native.click(LAMP[w.name])
                wait()
                native.click(2831)
                til(6 * TICK, function() return prelude.count(native.BACKPACK, 2528) < had or said(asked, "you need to") end)
                if prelude.count(native.BACKPACK, 2528) < had then
                    til(3 * TICK, function() return sdk.getSkillXp(w.name) > xp end)
                    til(3 * TICK, native.isTalking)
                    bot.dismissBlockingUI()
                    return sent(true, ("%d experience in %s"):format(sdk.getSkillXp(w.name) - xp, w.name))
                end
                if said(asked, "you need to") then break end
            end
        end
    end
    native.close()
    return sent(false, "No wish came true", "timeout")
end

---------------------------------------------------------------------------------------------- Elsewhere

local EMOTES = { [860] = 6546, [857] = 6547, [861] = 6548, [866] = 6549, [1130] = 6550, [1129] = 6551, [1128] = 6552, [1131] = 6553 }
local MIME = 1056

local function inSquare(sx, sz) local x, z = here() return x >> 6 == sx and z >> 6 == sz end

function solve.mime()
    local since, shown = sdk.getTick(), nil
    while sdk.getTick() - since < 1500 do
        if not inSquare(31, 74) then
            sdk.waitForTicks(2)
            bot.dismissBlockingUI()
            return sent(true, "Copied the mime")
        end
        for _, npc in ipairs(sdk.getNearbyNpcs()) do
            if npc.id == MIME and EMOTES[npc.animId] then shown = npc.animId end
        end
        if native.chatModal() == 6543 then
            -- Without having seen it there is nothing to win.
            if shown then
                native.click(EMOTES[shown])
                shown = nil
                til(5 * TICK, function() return native.chatModal() ~= 6543 end)
            end
        elseif native.isTalking() and not native.dialog().isWaiting then
            sdk.sendClickDialog(0)
        end
        wait()
    end
    return sent(false, "The mime is not content", "timeout")
end

function solve.maze()
    local walk
    local since = sdk.getTick()
    while sdk.getTick() - since < 1000 and inSquare(45, 71) do
        bot.dismissBlockingUI()
        local shrine = sdk.findNearbyLoc("^strange shrine$")
        if shrine and shrine.reachable then
            sdk.sendInteractLoc(shrine.x, shrine.z, shrine.id, 1)
            til((shrine.distance + 20) * TICK, function() return not inSquare(45, 71) end)
        else
            -- The way knows which walls open from which side.
            -- The last one has nothing but the shrine behind it, where no way goes.
            walk = bot.walkTo(2910, 4576, 0, { stay = true })
            if walk.success and native.useLoc(2910, 4576, 3628, { "op", 1 }) then
                til(8 * TICK, function() return here() == 2911 end)
            elseif not walk.success then
                -- A door that did not open is left alone for a while, and there is no other way.
                sdk.waitForTicks(5)
            end
        end
        wait()
    end
    if inSquare(45, 71) then return sent(false, "Lost in the maze: " .. (walk and walk.message or "?"), "timeout") end
    sdk.waitForTicks(2)
    bot.dismissBlockingUI()
    return sent(true, "Reached the middle of the maze")
end

---------------------------------------------------------------------------------------- Those who attack

-- They forget whom they are after once that is further from where they appeared than they go, and
-- vanish soon after. That is 13 tiles at most.
local FAR = 13

-- On the run there is no time to wait for what comes of it.
local function eat()
    local me = sdk.getPlayer()
    if me.hp * 2 >= me.maxHp then return end
    for _, it in ipairs(sdk.getInventory()) do if prelude.optionOf(it, "^eat$") then sdk.sendUseItem(it.slot, 1) return true end end
end
function solve.guardian(index)
    local npc = sdk.getNearbyNpc(index)
    if not npc then return nil end
    local name, ex, ez = npc.name, npc.x, npc.z
    local x, z = here()
    local floor, since, doors = level(), sdk.getTick(), 0
    clear()
    while sdk.getTick() - since < 80 do
        npc = sdk.getNearbyNpc(index)
        if not npc or npc.name ~= name then break end
        local me = sdk.getPlayer()
        if me.isDead then return sent(false, "Killed by the " .. name, "died") end
        if level() ~= floor then break end
        if (sdk.getTick() - since) % 3 == 2 then eat() end
        if distance(me.x, me.z, ex, ez) < FAR then
            if not native.moving() then
                local rx, rz, far = native.refuge(ex, ez, FAR)
                if rx and (far >= FAR or far > distance(me.x, me.z, ex, ez) and far >= 9) then
                    native.walk(rx, rz, 0, true)
                elseif doors < 4 then
                    -- Shut in. There may be a door.
                    local way = ({ { 0, -16 }, { 16, 0 }, { 0, 16 }, { -16, 0 } })[doors + 1]
                    doors = doors + 1
                    bot.walkTo(ex + way[1], ez + way[2], 3, { timeout = 15000, stay = true })
                else
                    bot.attackNpc(npc, 5000)
                end
            end
        elseif not trouble("guardian", index) and sdk.getTick() - since > 60 then
            break
        end
        wait()
    end
    local gone = not sdk.getNearbyNpc(index)
    if not gone then native.ignore("guardian", index, 20) end
    if level() == floor and distance(x, z, here()) > 1 then bot.walkTo(x, z, 1, { stay = true }) end
    return sent(gone or not trouble("guardian", index), "Got away from the " .. name, "timeout")
end

-- Takes a step to where one can stand, away from something. That also ends whatever one is doing.
local function stepAway(ex, ez, far)
    -- Whoever is held by what goes on does not walk yet, so this asks again.
    return til(15 * TICK, function()
        local x, z = here()
        if distance(x, z, ex, ez) >= far and not native.moving() then return true end
        if sdk.getTick() % 2 == 0 then return end
        local rx, rz = native.refuge(ex, ez, far)
        if rx then native.walk(rx, rz, 0, true) end
    end) or false
end
-- Things that look like what they are not, and break the tool of whoever goes on.
local function letGo(what)
    return function(about)
        local x, z = here()
        local ok = stepAway(x, z, 1)
        native.ignore(what, about, ok and 10 or 1)
        return sent(ok, "Left the " .. what .. " alone", "timeout")
    end
end
solve.ent = letGo("ent")
solve.whirlpool = letGo("whirlpool")
solve["gas rock"] = function(about)
    local result = letGo("gas rock")(about)
    -- It stays for a minute, and is no danger to those who only stand there.
    if result.success then native.ignore("gas rock", about, 65) end
    return result
end
solve["gas chest"] = function(about)
    local ok = stepAway(about >> 16, about & 0xffff, 3)
    return sent(ok, "Got out of the gas", "timeout")
end

----------------------------------------------------------------------------------------------- Lost tools

local function onGround(ids, x, z)
    for _, it in ipairs(sdk.getGroundItems()) do
        if ids(it.id) and distance(it.x, it.z, x, z) <= 12 then return it end
    end
end

-- It takes a net, rod or the like from the backpack and throws it near.
solve["big fish"] = function(index)
    local x, z = here()
    local function gear()
        local had = {}
        for _, it in ipairs(sdk.getInventory()) do had[it.id] = (had[it.id] or 0) + it.count end
        return had
    end
    local before, lost = gear(), nil
    til(20 * TICK, function()
        local now = gear()
        for id, n in pairs(before) do if (now[id] or 0) < n then lost = id end end
        return lost
    end)
    native.ignore("big fish", index, 20)
    -- It was after someone else's.
    if not lost then return nil end
    -- For a moment more one is too surprised to move.
    sdk.waitForTicks(2)
    for _ = 1, 4 do
        local lies = til(8 * TICK, function() return onGround(function(id) return id == lost end, x, z) end)
        if not lies then break end
        if bot.pickupItem(lies).success then return sent(true, "Took back the " .. lies.name) end
    end
    return sent(false, "The fish got it", "item_not_found")
end

-- The head of an axe or pickaxe flew off. In front of the heads there is one handle for all.
solve["lost head"] = function(about)
    local worn = about < 0
    local handle = worn and -about or (sdk.getInventoryItem(about) or {}).id
    if not handle then return nil end
    local x, z = here()
    local low, high = 480, 490
    if handle == 492 then low, high = 508, 520 end
    local function isHead(id) return id >= low and id <= high and id % 2 == 0 end
    local function carried() for _, it in ipairs(sdk.getInventory()) do if isHead(it.id) then return it end end end
    return withRoom(worn and 2 or 1, function()
        if not carried() then
            local lies = til(15 * TICK, function() return onGround(isHead, x, z) end)
            for _ = 1, 3 do
                if not lies or bot.pickupItem(lies).success then break end
                lies = onGround(isHead, x, z)
            end
        end
        local head = carried()
        if not head then native.ignore("lost head", about, LONG) return sent(false, "The head is nowhere", "item_not_found") end
        for _ = 1, 3 do
            if first(handle) then break end
            local slot
            for _, it in ipairs(sdk.getEquipment()) do if it.id == handle then slot = it.slot end end
            if slot then sdk.sendUseEquipmentItem(slot, 1) end
            til(5 * TICK, function() return first(handle) end)
        end
        local slot = first(handle)
        head = carried()
        if not slot or not head then return sent(false, "Could not take the handle off", "timeout") end
        sdk.sendUseItemOnItem(head.slot, slot)
        if not til(6 * TICK, function() return not first(handle) end) then return sent(false, "They do not fit", "timeout") end
        local tool = sdk.findInventoryItem(handle == 492 and "(^| )axe$" or "pickaxe$")
        if worn and tool then bot.equipItem(tool) end
        return sent(true, "Mended the " .. (tool and tool.name or "tool"))
    end)
end
