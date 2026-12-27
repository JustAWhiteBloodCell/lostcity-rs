-- Jobs with things: banks, shops, trades, what is worn, eaten and prayed for. The numbers are those of
-- components of revision 289.
local native, prelude = ...
local TICK, chat, optionOf, sent, til, holder =
    prelude.TICK, prelude.chat, prelude.optionOf, prelude.sent, prelude.til, prelude.holder

local BANK, BANK_HAS, BANK_SIDE, AS_NOTE, AS_ITEM = 5292, 5382, 2006, 5386, 5387
local SHOP, SHOP_HAS, SHOP_SIDE = 3824, 3900, 3823
local TRADE, TRADE_MINE, TRADE_THEIRS, TRADE_SIDE, TRADE_NAME, TRADE_ACCEPT, TRADE_STATUS = 3323, 3415, 3416, 3322, 3417, 3420, 3431
local CONFIRM, CONFIRM_ACCEPT, CONFIRM_STATUS = 3443, 3546, 3535

local function fail(result, reason, message) result.success, result.reason, result.message = false, reason, message return result end
-- What chat has said since some tick, if it is about this.
local function said(since, pattern)
    for i = #chat, 1, -1 do
        if chat[i].tick < since then return nil end
        if chat[i].type == 0 and chat[i].text:lower():find(pattern) then return chat[i].text end
    end
end

-- How many of an item there are, and the first slot of them.
local function count(component, id)
    local n, first, numbers = 0, nil, native.items(component)
    for i = 1, #numbers, 3 do if numbers[i + 1] == id then n, first = n + numbers[i + 2], first or numbers[i] end end
    return n, first
end

-- Moves items by the options 1, 5 and 10, and if there are such, all and a number to enter. What tells
-- that it worked is the amount in `watch`, as others may change the rest. Returns how many moved.
local function shift(from, id, amount, first, watch, watched)
    local moved, had = 0, count(watch, watched)
    while moved < amount do
        local have, slot = count(from, id)
        if not slot then break end
        local left, before = math.min(amount - moved, have), moved
        local option
        if first == 1 and left == have and left ~= 1 then option = 4
        elseif left >= 10 and (first == 2 or left % 10 == 0 and left <= 30) then option = first + 2
        elseif left > 10 and first == 1 then option = 5
        else option = first + (left >= 5 and 1 or 0) end
        native.invButton(from, slot, option)
        if option == 5 then
            if not til(10 * TICK, function() return native.count(left) end) then break end
        end
        til(6 * TICK, function() moved = math.abs(count(watch, watched) - had) return moved > before end)
        if moved == before then break end
    end
    return moved
end

local function amountOf(amount, most)
    if amount == nil then return 1 end
    if amount == -1 or amount == "all" then return most end
    return math.type(amount) == "integer" and amount > 0 and amount or nil
end
-- Tells how a move of items went, by the names that rs-sdk has for it.
local function told(result, asked, moved, name, verb, key)
    result.requestedAmount, result[key] = asked, moved
    result.message = ("%s %d of %d %s"):format(verb, moved, asked, name)
    if moved < asked then
        result.success, result.partial, result.reason = false, moved > 0 or nil, moved > 0 and "partial_fill" or "timeout"
    end
    return result
end
-- An item of an inventory by slot, name, or as found there.
local function choose(find, at, it)
    if math.type(it) == "integer" then return at(it) end
    if type(it) == "table" and it.id then
        local same = it.slot and at(it.slot)
        return same and same.id == it.id and same or find(function(name) return name == it.name end)
    end
    return find(it)
end

---------------------------------------------------------------------------------------------- Banks

sdk.getBankItems, sdk.getBankItem, sdk.findBankItem, sdk.countBankItems = holder("bank", BANK_HAS)
local _, sideAt, sideFind = holder("bank side", BANK_SIDE)
function sdk.isBankOpen() return native.modal() == BANK end

-- The nearest bank there is to see. Walking to a town with one comes first.
function bot.openBank(timeout)
    if sdk.isBankOpen() then return sent(true, "The bank is open already") end
    if native.modal() then native.close() end
    local since = sdk.getTick()
    local booth = sdk.findNearbyLoc("bank booth|bank chest", { withOption = "^bank|use.quickly" })
    local result
    if booth then result = bot.interactLoc(booth, "^bank|use.quickly")
    else
        local banker = sdk.findNearbyNpc("banker", { withOption = "^bank" })
        if not banker then return sent(false, "No bank nearby", "no_bank_found") end
        result = bot.interactNpc(banker, "^bank")
    end
    if not result.success then return fail(result, "no_bank_option", result.message) end
    local how = til(timeout or 20000, function() return sdk.isBankOpen() and "open" or said(since, "can't reach") and "cant_reach" end)
    if how ~= "open" then return fail(result, how or "timeout", "The bank did not open") end
    result.message = "The bank is open"
    return result
end
local function close(which, what)
    return function(timeout)
        if native.modal() ~= which then return sent(true, "Not open") end
        native.close()
        return sent(til(timeout or 5000, function() return native.modal() ~= which end), what .. " closed", "timeout")
    end
end
bot.closeBank = close(BANK, "Bank")

-- All of it without an amount, and with a pattern everything that matches.
function bot.depositItem(it, amount)
    if not sdk.isBankOpen() then return sent(false, "The bank is not open", "bank_not_open") end
    if amount == nil then amount = -1 end
    local all, asked, moved, name = amount == -1 or amount == "all", 0, 0, nil
    while true do
        local item = choose(sideFind, sideAt, it)
        if not item then break end
        local have = count(BANK_SIDE, item.id)
        local wanted = amountOf(amount, have)
        if not wanted then return sent(false, "Not an amount", "invalid_amount") end
        local got = shift(BANK_SIDE, item.id, wanted, 1, BANK_SIDE, item.id)
        name, asked, moved = name or item.name, asked + wanted, moved + got
        if not all or got < wanted or type(it) == "number" or type(it) == "table" and it.id then break end
    end
    if not name then return sent(false, "No such item", "item_not_found") end
    return told(sent(true, ""), asked, moved, name, "Deposited", "amountDeposited")
end
-- Everything carried, except what matches.
function bot.depositAll(except)
    if not sdk.isBankOpen() then return sent(false, "The bank is not open", "bank_not_open") end
    local kept, asked, moved = {}, 0, 0
    if except then for _, it in ipairs(sdk.getInventory()) do kept[it.id] = native.matches(it.name, except, false) end end
    for _, it in ipairs(sdk.getInventory()) do
        if kept[it.id] == nil or kept[it.id] == false then
            kept[it.id] = true
            local have = count(BANK_SIDE, it.id)
            asked, moved = asked + have, moved + shift(BANK_SIDE, it.id, have, 1, BANK_SIDE, it.id)
        end
    end
    return told(sent(true, ""), asked, moved, "items", "Deposited", "amountDeposited")
end
function bot.withdrawItem(it, amount, options)
    if not sdk.isBankOpen() then return sent(false, "The bank is not open", "bank_not_open") end
    local item = choose(sdk.findBankItem, sdk.getBankItem, it)
    if not item then return sent(false, "Not in the bank", "item_not_found") end
    local wanted = amountOf(amount, item.count)
    if not wanted then return sent(false, "Not an amount", "invalid_amount") end
    native.click(options and options.asNote and AS_NOTE or AS_ITEM)
    local result = told(sent(true, ""), wanted, shift(BANK_HAS, item.id, wanted, 1, BANK_HAS, item.id), item.name, "Withdrew", "amountWithdrawn")
    result.item = sdk.findInventoryItem(function(name) return name == item.name end)
    return result
end

---------------------------------------------------------------------------------------------- Shops

sdk.getShopItems, sdk.getShopItem, sdk.findShopItem = holder("shop", SHOP_HAS)
local _, saleAt, saleFind = holder("shop side", SHOP_SIDE)
function sdk.isShopOpen() return native.modal() == SHOP end

function bot.openShop(it)
    if sdk.isShopOpen() then return sent(true, "The shop is open already") end
    if native.modal() then native.close() end
    local since = sdk.getTick()
    local result = bot.interactNpc(it or sdk.findNearbyNpc("", { withOption = "^trade" }), "^trade")
    if not result.success then return result end
    local how = til(20000, function() return sdk.isShopOpen() and "open" or said(since, "can't reach") and "cant_reach" end)
    return how == "open" and result or fail(result, how or "timeout", "The shop did not open")
end
bot.closeShop = close(SHOP, "Shop")
function bot.buyFromShop(it, amount)
    if not sdk.isShopOpen() then return sent(false, "No shop is open", "shop_not_open") end
    local item = choose(sdk.findShopItem, sdk.getShopItem, it)
    if not item then return sent(false, "Not sold here", "item_not_found") end
    local wanted, since = amountOf(amount, item.count), sdk.getTick()
    if not wanted then return sent(false, "Not an amount", "invalid_amount") end
    if item.count == 0 then return sent(false, item.name .. " is out of stock", "out_of_stock") end
    local result = told(sent(true, ""), wanted, shift(SHOP_HAS, item.id, wanted, 2, SHOP_SIDE, item.id), item.name, "Bought", "amountBought")
    if not result.success then
        result.message = said(since, "enough") or said(since, "space") or result.message
        if said(since, "space") then result.reason = "no_inventory_space" end
    end
    result.item = sdk.findInventoryItem(function(name) return name == item.name end)
    return result
end
function bot.sellToShop(it, amount)
    if not sdk.isShopOpen() then return sent(false, "No shop is open", "shop_not_open") end
    local item = choose(saleFind, saleAt, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    local wanted, since = amountOf(amount, count(SHOP_SIDE, item.id)), sdk.getTick()
    if not wanted then return sent(false, "Not an amount", "invalid_amount") end
    local result = told(sent(true, ""), wanted, shift(SHOP_SIDE, item.id, wanted, 2, SHOP_SIDE, item.id), item.name, "Sold", "amountSold")
    local no = not result.success and said(since, "can't sell")
    if no then result.message, result.reason, result.rejected = no, "rejected", true end
    return result
end

--------------------------------------------------------------------------------------------- Trades

local mine, theirs = holder("trade mine", TRADE_MINE), holder("trade theirs", TRADE_THEIRS)
local _, offerAt, offerFind = holder("trade side", TRADE_SIDE)
-- On the last screen the offers are those of the one before, as nothing can be changed any more.
function sdk.getTradeState()
    local modal = native.modal()
    local screen = modal == TRADE and "offer" or modal == CONFIRM and "confirm" or nil
    if not screen then return { isOpen = false, myOffer = {}, theirOffer = {}, myAccepted = false, partnerAccepted = false } end
    local status = (native.text(screen == "offer" and TRADE_STATUS or CONFIRM_STATUS) or ""):lower()
    return {
        isOpen = true, screen = screen, partner = (native.text(TRADE_NAME) or ""):match(":%s*(.-)%s*$"), myOffer = mine(), theirOffer = theirs(),
        myAccepted = status:find("waiting") ~= nil, partnerAccepted = status:find("has accepted") ~= nil,
    }
end
-- Asks for a trade, which also accepts one that the other asked for, and waits for it to open.
function bot.tradeWith(it, timeout)
    local player = type(it) == "table" and it.index and it or sdk.findNearbyPlayer(it)
    if not player then return sent(false, "No such player nearby", "player_not_found") end
    local last = sdk.getTick() + math.ceil((timeout or 30000) / TICK)
    repeat
        local result = sdk.sendInteractPlayer(player.index, 4)
        if not result.success then return fail(result, "player_not_found", "The player has left") end
        if til(6 * TICK, function() return native.modal() == TRADE end) then return sent(true, "Trading with " .. player.name) end
    until sdk.getTick() >= last
    return sent(false, player.name .. " does not trade", "no_response")
end
function bot.offerItem(it, amount)
    if native.modal() ~= TRADE then return sent(false, "No trade is open", "not_open") end
    local item = choose(offerFind, offerAt, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    local wanted = amountOf(amount, count(TRADE_SIDE, item.id))
    if not wanted then return sent(false, "Not an amount", "invalid_amount") end
    return told(sent(true, ""), wanted, shift(TRADE_SIDE, item.id, wanted, 1, TRADE_SIDE, item.id), item.name, "Offered", "amountOffered")
end
-- Accepts one screen, and waits until the other does so too. The first leads to one more.
function bot.acceptTrade(timeout)
    local modal, since = native.modal(), sdk.getTick()
    if modal ~= TRADE and modal ~= CONFIRM then return sent(false, "No trade is open", "not_open") end
    native.click(modal == TRADE and TRADE_ACCEPT or CONFIRM_ACCEPT)
    if not til(timeout or 30000, function() return native.modal() ~= modal end) then return sent(false, "The other has not accepted", "timeout") end
    -- Between the two screens there may be none for a moment.
    if modal == TRADE then til(2 * TICK, function() return native.modal() == CONFIRM end) end
    if native.modal() == CONFIRM then return sent(true, "Offers accepted, one more to confirm") end
    local no = said(since, "decline") or said(since, "space")
    return sent(not no, no or "Traded", "declined")
end
function bot.declineTrade()
    native.close()
    return sent(true, "Declined")
end

---------------------------------------------------------------------------------- Worn, eaten, used

-- Uses an option of an item carried, and waits until it is gone from its slot.
local function use(it, option, what)
    local item = choose(sdk.findInventoryItem, sdk.getInventoryItem, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    local op = optionOf(item, option)
    if not op then return sent(false, ("Cannot %s %s"):format(what, item.name), "no_option") end
    local result = sdk.sendUseItem(item.slot, op)
    if not result.success then return result end
    local gone = til(5000, function() local now = sdk.getInventoryItem(item.slot) return not now or now.id ~= item.id end)
    if not gone then return fail(result, "timeout", ("Did not %s %s"):format(what, item.name)) end
    result.message, result.item = item.name, item
    return result
end
function bot.equipItem(it)
    local result = use(it, "^(wield|wear|equip)", "wear")
    if result.success then til(5 * TICK, function() return count(native.WORN, result.item.id) > 0 end) end
    return result
end
function bot.unequipItem(it)
    local item = choose(sdk.findEquipmentItem, sdk.getEquipmentItem, it)
    if not item then return sent(false, "Not worn", "item_not_found") end
    sdk.sendUseEquipmentItem(item.slot, 1)
    return sent(til(5000, function() return not sdk.getEquipmentItem(item.slot) end), "Took off " .. item.name, "timeout")
end
-- The first thing to eat, if not told what.
function bot.eatFood(it)
    if it == nil then
        for _, item in ipairs(sdk.getInventory()) do if optionOf(item, "^eat") then it = item break end end
        if it == nil then return sent(false, "Nothing to eat", "item_not_found") end
    end
    local hp = sdk.getPlayer().hp
    local result = use(it, "^(eat|drink)", "eat")
    result.hpGained = result.success and math.max(0, sdk.getPlayer().hp - hp) or 0
    return result
end
function bot.useItemOnLoc(it, loc, options)
    local item = choose(sdk.findInventoryItem, sdk.getInventoryItem, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    loc = type(loc) == "table" and loc.id and loc or sdk.findNearbyLoc(loc)
    if not loc then return sent(false, "No such loc", "loc_not_found") end
    if loc.reachable == false and loc.distance > 3 then bot.walkTo(loc.x, loc.z, 2) end
    return sdk.sendUseItemOnLoc(item.slot, loc.x, loc.z, loc.id)
end
function bot.useItemOnNpc(it, npc)
    local item = choose(sdk.findInventoryItem, sdk.getInventoryItem, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    npc = type(npc) == "table" and npc.index and npc or sdk.findNearbyNpc(npc)
    if not npc then return sent(false, "No such NPC", "npc_not_found") end
    return sdk.sendUseItemOnNpc(item.slot, npc.index)
end
function bot.burnLogs(it)
    local tinderbox, logs = sdk.findInventoryItem("^tinderbox$"), choose(sdk.findInventoryItem, sdk.getInventoryItem, it or "logs$")
    if not tinderbox or not logs then return sent(false, tinderbox and "No logs" or "No tinderbox", "item_not_found") end
    local since, xp = sdk.getTick(), sdk.getSkillXp("Firemaking")
    local result = sdk.sendUseItemOnItem(tinderbox.slot, logs.slot)
    local how = til(60000, function() return sdk.getSkillXp("Firemaking") > xp and "lit" or said(since, "can't light") and "cant_light" or said(since, "need a") and "level" end)
    result.xpGained = sdk.getSkillXp("Firemaking") - xp
    return how == "lit" and result or fail(result, how or "timeout", said(since, "can't light") or said(since, "need a") or "It does not burn")
end

--------------------------------------------------------------------------------- Fighting and prayer

-- Attacks an NPC and waits until they fight.
function bot.attackNpc(it, timeout)
    local since = sdk.getTick()
    local result = bot.interactNpc(it, "^attack")
    if not result.success then return fail(result, result.reason == "no_option" and "no_attack_option" or "npc_not_found", result.message) end
    local index = result.npc.index
    local how = til(timeout or 30000, function()
        local npc = sdk.getNearbyNpc(index)
        if not npc then return "npc_not_found" end
        if npc.inCombat and npc.distance <= 2 then return "fights" end
        if sdk.getPlayer().isDead then return "died" end
        return said(since, "can't reach") and "out_of_reach" or said(since, "already under attack") and "already_in_combat"
            or said(since, "someone else") and "already_in_combat"
    end)
    return how == "fights" and result or fail(result, how or "timeout", "There is no fight")
end

local PRAYERS = {
    "thick_skin", "burst_of_strength", "clarity_of_thought", "rock_skin", "superhuman_strength", "improved_reflexes", "rapid_restore", "rapid_heal",
    "protect_items", "steel_skin", "ultimate_strength", "incredible_reflexes", "protect_from_magic", "protect_from_missiles", "protect_from_melee",
}
function sdk.getPrayerState()
    local skill, active = sdk.getSkill("Prayer"), {}
    for i, name in ipairs(PRAYERS) do active[name] = native.varp(82 + i) == 1 end
    return { activePrayers = active, prayerPoints = skill.level, prayerLevel = skill.baseLevel }
end
-- By name, or by number from 0.
function sdk.sendTogglePrayer(prayer)
    for i, name in ipairs(PRAYERS) do
        if prayer == name or prayer == i - 1 then return sent(native.click(5608 + i), "Toggled " .. name) end
    end
    return sent(false, "No such prayer")
end
