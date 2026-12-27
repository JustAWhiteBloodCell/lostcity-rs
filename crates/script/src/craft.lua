-- Making things, and getting what they are made of. The numbers are those of components and locs of
-- revision 289.
local native, prelude = ...
local Regex, TICK, optionOf, sent, til, fail, said, matches, carried, refused, refusal =
    prelude.Regex, prelude.TICK, prelude.optionOf, prelude.sent, prelude.til, prelude.fail, prelude.said, prelude.matches, prelude.carried,
    prelude.refused, prelude.refusal

local LEATHER, SMITHING, JEWELLERY = 2311, 994, 4161
-- Dialogues that ask what to make of two to five things: the button that makes one of the first. Those
-- for 5, 10 and any number come before it, and those of the next thing after it.
local CHOICES = { [8866] = { 2, 8874 }, [8880] = { 3, 8889 }, [8899] = { 4, 8909 }, [8938] = { 5, 8949 } }

local function plain(text) return (text:lower():gsub("\\n", ""):gsub("[^%w]", "")) end
-- Whether a name is what is wanted. Spaces do not count, as in "Oak Short Bow".
local function isWanted(product, name)
    if product == nil then return true end
    if type(product) == "string" and plain(name):find(plain(product), 1, true) then return true end
    return matches(product, (name:gsub("\\n", " ")))
end
-- Things in the backpack that were not in it before.
local function news(before)
    local was = {}
    for i = 1, #before, 3 do was[before[i + 1]] = (was[before[i + 1]] or 0) + before[i + 2] end
    for _, it in ipairs(sdk.getInventory()) do
        was[it.id] = (was[it.id] or 0) - it.count
        if was[it.id] < 0 then return it end
    end
end

-- Chooses in such a dialogue. Returns nil if there is none, or false if nothing in it is wanted.
local function pick(product, amount)
    local shape = CHOICES[native.chatModal() or 0]
    if not shape then return nil end
    for i = 0, shape[1] - 1 do
        local one = shape[2] + 4 * i
        if isWanted(product, native.text(one) or "") then
            if amount == 1 then return native.click(one) end
            if amount == 5 then return native.click(one - 1) end
            if amount == 10 then return native.click(one - 2) end
            return native.click(one - 3) and til(10 * TICK, function() return native.count(amount) end) or false
        end
    end
    return false
end

-- Makes `amount` of something. `start` opens what there is to open and chooses, and returns true, or why
-- not. This counts by the experience gained, and starts again when something such as a new level ends it.
local function make(skill, amount, start, timeout)
    amount = amount == "all" and 28 or amount or 1
    local result, xp, before = sent(true, ""), sdk.getSkillXp(skill), native.items(native.BACKPACK)
    local made, last, idle = 0, sdk.getTick() + math.ceil((timeout or 20000 + 5000 * amount) / TICK), 0
    local why, message
    while made < amount and sdk.getTick() < last and idle < 2 do
        bot.dismissBlockingUI()
        local had, since = made, sdk.getTick()
        local ok
        ok, message = start(amount - made)
        if ok ~= true then why = ok break end
        local known, quiet = sdk.getSkillXp(skill), sdk.getTick()
        til(math.huge, function()
            local now = sdk.getSkillXp(skill)
            if now > known then known, made, quiet = now, made + 1, sdk.getTick() end
            if made >= amount then return true end
            why, message = refusal()
            if why then return true end
            message = said(since, "you need") or said(since, "don't have enough") or said(since, "run out of")
            if message then why = "refused" return true end
            return sdk.getTick() - quiet > 10 or native.isTalking() and not CHOICES[native.chatModal()] or sdk.getTick() >= last
        end)
        if why then break end
        idle = made == had and idle + 1 or 0
    end
    result.xpGained, result.product = sdk.getSkillXp(skill) - xp, news(before)
    result.made = made
    if made > 0 then
        result.message = ("Made %d%s"):format(made, result.product and " " .. result.product.name or "")
        -- All of it may be fewer than there was room for.
        return result
    end
    return fail(result, why or "timeout", message or "Nothing was made")
end

-- Asks for something to open, and again if nothing comes of it: who is still busy is not listened to.
-- Returns whether it opened, or else why not.
local function open(send, ready)
    for _ = 1, 4 do
        local since, px, pz, still = sdk.getTick(), nil, nil, 0
        local result = send()
        if not result.success then return false, result.reason, result.message end
        local how = til(60000, function()
            if ready() then return "open" end
            local x, z = native.player()
            still = x == px and z == pz and not native.moving() and still + 1 or 0
            px, pz = x, z
            return refusal() and "refused" or refused(since) or still >= 4 and "again"
        end)
        if how == "open" then return true end
        if how == "refused" then return false, refusal() end
        if how ~= "again" then return false, how, "Cannot reach it" end
    end
    return false, "interface_not_opened", "It did not ask what to make"
end
local function asks() return CHOICES[native.chatModal() or 0] ~= nil end

-- Things of the bank and shops are in the way of the backpack.
local function isBusy() return sdk.isBankOpen() or sdk.isShopOpen() end

-- Cuts logs with a knife: "arrow shaft", "short bow", "long bow". One batch if not told how many.
function bot.fletchLogs(product, amount)
    if isBusy() then return sent(false, "Close the bank or shop first", "interface_open") end
    return make("Fletching", amount, function(left)
        local knife, logs = sdk.findInventoryItem("^knife$"), sdk.findInventoryItem("logs$")
        -- "oak long bow" is about oak logs.
        for _, it in ipairs(type(product) == "string" and sdk.getInventory() or {}) do
            local wood = it.name:lower():match("^(%a+) logs$")
            if wood and product:lower():find(wood) then logs = it end
        end
        if not knife or not logs then return "item_not_found", knife and "No logs" or "No knife" end
        local opened, why, message = open(function() return sdk.sendUseItemOnItem(knife.slot, logs.slot) end, asks)
        if not opened then return why, message end
        if not pick(product, left) then return "no_such_product", "That cannot be made of it" end
        return true
    end)
end

local PIECES = { body = 8635, armour = 8635, gloves = 8638, boots = 8641, vambraces = 8644, chaps = 8647, coif = 8650, cowl = 8653 }
-- Sews with needle and thread: "gloves", "boots", "body"..., of hard leather if there is no other.
function bot.craftLeather(product, amount)
    if isBusy() then return sent(false, "Close the bank or shop first", "interface_open") end
    local result = make("Crafting", amount, function(left)
        local needle = sdk.findInventoryItem("^needle$")
        if not needle then return "no_needle", "No needle" end
        if not sdk.findInventoryItem("^thread$") then return "no_thread", "No thread" end
        local hard = type(product) == "string" and product:lower():find("hard")
        local leather = sdk.findInventoryItem(hard and "^hard leather$" or "^leather$") or sdk.findInventoryItem("^(dragon |hard )?leather$")
        if not leather then return "no_leather", "No leather" end
        local function sew() return sdk.sendUseItemOnItem(needle.slot, leather.slot) end
        -- That is all it takes to make a hard one.
        if leather.name == "Hard leather" then sew() return true end
        local opened, why, message = open(sew, function() return native.modal() == LEATHER or asks() end)
        if not opened then return why, message end
        if native.modal() ~= LEATHER then
            if not pick(product, left) then return "no_such_product", "That cannot be made of it" end
            return true
        end
        local button = not product and PIECES.gloves
        for name, id in pairs(PIECES) do if product and isWanted(name, tostring(product)) then button = id end end
        if not button then native.close() return "no_such_product", "That cannot be made of it" end
        native.click(button - (left >= 10 and 2 or left >= 5 and 1 or 0))
        return true
    end)
    result.itemsCrafted = result.made
    return result
end

local COLUMNS = { 1119, 1120, 1121, 1122, 1123, 8430 }
-- Hammers bars at an anvil: "dagger", "platebody"... `options` has barPattern, amount and timeout.
function bot.smithAtAnvil(product, options)
    options = options or {}
    product = product or "dagger"
    local result = make("Smithing", options.amount, function(left)
        if not sdk.findInventoryItem("^hammer$") then return "no_hammer", "No hammer" end
        local bar = sdk.findInventoryItem(options.barPattern or "bar$")
        if not bar then return "no_bars", "No bars" end
        local anvil = sdk.findNearbyLoc("^anvil$")
        if not anvil then return "no_anvil", "No anvil nearby" end
        prelude.approach(anvil)
        local opened, why, message = open(function() return sdk.sendUseItemOnLoc(bar.slot, anvil.x, anvil.z, anvil.id) end, function() return native.modal() == SMITHING end)
        if not opened then return why, message end
        -- What there is to make comes a moment later.
        til(3 * TICK, function() return #native.items(COLUMNS[1]) > 0 end)
        local place, best = 0, nil
        for _, column in ipairs(COLUMNS) do
            local numbers = native.items(column)
            for i = 1, #numbers, 3 do
                local name = native.kind("held", numbers[i + 1])
                if product == place or type(product) ~= "number" and isWanted(product, name) then
                    if not best or #name < #best.name then best = { column = column, slot = numbers[i], name = name } end
                end
                place = place + 1
            end
        end
        if not best then native.close() return "no_such_product", "That cannot be made of it" end
        native.invButton(best.column, best.slot, left >= 10 and 3 or left >= 5 and 2 or 1)
        return true
    end, options.timeout)
    result.itemsSmithed = result.made
    return result
end

local JEWELS = { ring = 4233, necklace = 4239, amulet = 4245 }
local GEMS = { gold = 0, sapphire = 1, emerald = 2, ruby = 3, diamond = 4, dragonstone = 5 }
-- Makes "ring", "necklace" or "amulet" of gold at a furnace, with a `gem` such as "ruby" if there is to be
-- one, or symbols of silver. `options` has product, gem, barPattern, amount and timeout.
function bot.craftJewelry(options)
    options = options or {}
    local product = (options.product or "ring"):lower()
    local kind = product:find("neck") and "necklace" or product:find("amulet") and "amulet" or product:find("ring") and "ring" or nil
    local gem = options.gem and options.gem:lower()
    for name in pairs(GEMS) do if not gem and product:find(name) then gem = name end end
    return make("Crafting", options.amount, function(left)
        local bar = sdk.findInventoryItem(options.barPattern or (kind and "gold bar$" or "^silver bar$"))
        if not bar then return "no_bar", "No bar" end
        if not sdk.findInventoryItem(kind and "^" .. kind .. " mould$" or "mould$") then return "no_mould", "No mould for it" end
        if gem and gem ~= "gold" and not sdk.findInventoryItem("^" .. gem .. "$") then return "no_gem", "No " .. gem end
        local furnace = sdk.findNearbyLoc("furnace", { withOption = "^smelt" }) or sdk.findNearbyLoc("furnace")
        if not furnace then return "no_furnace", "No furnace nearby" end
        prelude.approach(furnace)
        local opened, why, message = open(function() return sdk.sendUseItemOnLoc(bar.slot, furnace.x, furnace.z, furnace.id) end, function()
            return native.modal() == JEWELLERY or asks()
        end)
        if not opened then return why, message end
        if asks() then
            if pick(options.product, left) then return true end
            return "no_such_product", "That cannot be made of it"
        end
        til(3 * TICK, function() return #native.items(JEWELS[kind or "ring"]) > 0 end)
        if not native.invButton(JEWELS[kind or "ring"], GEMS[gem or "gold"] or 0, left >= 10 and 3 or left >= 5 and 2 or 1) then
            native.close()
            return "no_such_product", "That cannot be made of it"
        end
        return true
    end, options.timeout)
end

-- Casts the enchantment of a level, 1 for sapphire to 5 for dragonstone, on jewellery.
function bot.enchantItem(it, level, options)
    local item, spell = carried(it), Spells["ENCHANT_LVL" .. tostring(level)]
    if not item then return sent(false, "No such item", "item_not_found") end
    if not spell then return sent(false, "Levels go from 1 to 5", "invalid_level") end
    bot.dismissBlockingUI()
    local since, xp = sdk.getTick(), sdk.getSkillXp("Magic")
    local result = sdk.sendSpellOnItem(item.slot, spell)
    if not result.success then return result end
    local message
    local how = til(options and options.timeout or 10000, function()
        if sdk.getSkillXp("Magic") > xp then return "done" end
        message = said(since, "do not have enough")
        if message then return "no_runes" end
        message = said(since, "level is not high")
        if message then return "level_too_low" end
        message = said(since, "")
        return message and "refused"
    end)
    result.xpGained, result.product = sdk.getSkillXp("Magic") - xp, sdk.getInventoryItem(item.slot)
    if how == "done" then result.message = "Enchanted " .. item.name return result end
    return fail(result, how or "timeout", message or "Nothing came of it")
end

-- Puts a ball of wool on an amulet that has no string yet, which cannot be worn before.
function bot.stringAmulet(it, options)
    local amulet = it and carried(it)
    if not it then
        for _, item in ipairs(sdk.getInventory()) do if item.name:lower():find("amulet") and not optionOf(item, "^wear") then amulet = item break end end
    end
    if not amulet then return sent(false, "No amulet to string", "no_amulet") end
    local wool = sdk.findInventoryItem("^ball of wool$")
    if not wool then return sent(false, "No ball of wool", "no_string") end
    bot.dismissBlockingUI()
    local xp, before = sdk.getSkillXp("Crafting"), native.items(native.BACKPACK)
    local result = sdk.sendUseItemOnItem(wool.slot, amulet.slot)
    if not result.success then return result end
    local strung = til(options and options.timeout or 10000, function() return sdk.getSkillXp("Crafting") > xp or refusal() end)
    result.xpGained, result.product = sdk.getSkillXp("Crafting") - xp, news(before)
    if strung == true then return result end
    return fail(result, strung or "timeout", "Nothing came of it")
end

-- Every rock is called "Rocks", so what is in them goes by their numbers. Those that smoke are left out.
local ORES = {
    copper = { 2090, 2091, 4976, 4977, 4978 }, tin = { 2094, 2095, 4979, 4980, 4981 }, iron = { 2092, 2093, 4982, 4983, 4984 },
    coal = { 2096, 2097, 4985, 4986, 4987 }, mithril = { 2102, 2103, 4988, 4989, 4990 }, adamantite = { 2104, 2105, 4991, 4992, 4993 },
    runite = { 2106, 2107 }, gold = { 2098, 2099 }, silver = { 2100, 2101 }, clay = { 2108, 2109, 4994, 4995, 4996 }, blurite = { 2110 }, gem = { 2111 },
    ["rune essence"] = { 2491 },
}
local ORE_OF = {}
for ore, ids in pairs(ORES) do for _, id in ipairs(ids) do ORE_OF[id] = ore end end
-- Rocks with ore in them, nearest first, each with its `ore`. Not in rs-sdk, whose rocks have names.
function sdk.findRocks(pattern)
    local found = {}
    for _, loc in ipairs(sdk.findNearbyLocs("^(rocks|rune essence)$")) do
        local ore = ORE_OF[loc.id]
        if ore and (pattern == nil or matches(pattern, ore) or matches(pattern, ore .. " ore") or matches(pattern, loc.name)) then
            local rock = { ore = ore }
            for k, v in pairs(loc) do rock[k] = v end
            found[#found + 1] = rock
        end
    end
    return found
end
-- Mines until there is one more ore. "copper", "copper ore" and so on, or the nearest rock of any kind.
function bot.mineRock(it, options)
    bot.dismissBlockingUI()
    local rock = type(it) == "table" and getmetatable(it) ~= Regex and it or nil
    for _, one in ipairs(rock and {} or sdk.findRocks(it)) do if one.reachable then rock = one break end rock = rock or one end
    if not rock then return sent(false, "No such rock nearby", "loc_not_found") end
    if #sdk.getInventory() >= 28 then return sent(false, "The backpack is full", "inventory_full") end
    local since, xp, before = sdk.getTick(), sdk.getSkillXp("Mining"), native.items(native.BACKPACK)
    local result = prelude.useLoc(rock, "^mine")
    result.oresMined, result.xpGained = 0, 0
    if not result.success then return result end
    local why, message
    til(options and options.timeout or 60000, function()
        if sdk.getSkillXp("Mining") > xp then return true end
        why, message = refusal()
        if message and message:find("full") then why = "inventory_full" end
        if not why then why = refused(since) end
        if not why and (said(since, "no ore") or not native.hasLoc(rock.x, rock.z, rock.id)) then why, message = "rejected", "Someone else was faster" end
        return why
    end)
    result.xpGained, result.ore = sdk.getSkillXp("Mining") - xp, news(before)
    if result.xpGained > 0 then
        result.oresMined, result.message = 1, "Mined " .. (result.ore and result.ore.name or "something")
        return result
    end
    return fail(result, why or "timeout", message or "Got no ore")
end

-- Tries once. Being caught is reason "stunned", after which nothing works for some seconds.
function bot.pickpocketNpc(it)
    bot.dismissBlockingUI()
    local since, xp = sdk.getTick(), sdk.getSkillXp("Thieving")
    local result = prelude.useNpc(it, "^pickpocket")
    if not result.success then
        return result.reason == "no_matching_option" and fail(result, "no_pickpocket_option", result.message) or result
    end
    local message
    local how = til(15000 + 2 * TICK * result.npc.distance, function()
        if sdk.getSkillXp("Thieving") > xp then return "done" end
        message = said(since, "stunned") or said(since, "you fail to pick")
        if message then return "stunned" end
        message = said(since, "can't pickpocket")
        if message then return "rejected" end
        local why
        why, message = refusal()
        return why or refused(since)
    end)
    result.xpGained = sdk.getSkillXp("Thieving") - xp
    if how == "done" then result.message = "Picked the pocket" return result end
    return fail(result, how or (said(since, "you attempt") and "timeout" or "not_started"), message or "Nothing came of it")
end
