-- Jobs with things: banks, shops, and what is worn, eaten and used. The numbers are those of
-- components of revision 289.
local native, prelude = ...
local TICK, optionOf, sent, til, holder, fail, said, count, choose, shift, amountOf, told, ask =
    prelude.TICK, prelude.optionOf, prelude.sent, prelude.til, prelude.holder, prelude.fail, prelude.said, prelude.count, prelude.choose,
    prelude.shift, prelude.amountOf, prelude.told, prelude.ask

local BANK, BANK_HAS, BANK_SIDE, AS_NOTE, AS_ITEM = 5292, 5382, 2006, 5386, 5387
local SHOP, SHOP_HAS, SHOP_SIDE, SHOP_TITLE = 3824, 3900, 3823, 3901

---------------------------------------------------------------------------------------------- Banks

sdk.getBankItems, sdk.getBankItem, sdk.findBankItem, sdk.countBankItems = holder("bank", BANK_HAS)
local _, sideAt, sideFind = holder("bank side", BANK_SIDE)
function sdk.isBankOpen() return native.modal() == BANK end
function sdk.getBankState() return { isOpen = sdk.isBankOpen(), items = sdk.getBankItems(), noteMode = native.varp(115) == 1 } end

-- The nearest bank there is to see. Walking to a town with one comes first.
function bot.openBank(timeout)
    if sdk.isBankOpen() then return sent(true, "The bank is open already") end
    if native.modal() then native.close() end
    local since = sdk.getTick()
    local booth = sdk.findNearbyLoc("bank booth|bank chest", { withOption = "^bank|use.quickly" })
    local result
    if booth then result = prelude.useLoc(booth, "^bank|use.quickly")
    else
        local banker = sdk.findNearbyNpc("banker", { withOption = "^bank" })
        if not banker then return sent(false, "No bank nearby", "no_bank_found") end
        result = prelude.useNpc(banker, "^bank")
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
local saleAll, saleAt, saleFind = holder("shop side", SHOP_SIDE)
function sdk.isShopOpen() return native.modal() == SHOP end
-- Prices are up to the server: ask it with option 1 of an item, and read the chat. This knows the worth.
function sdk.getShopState()
    local function worth(items)
        local list = {}
        for i, it in ipairs(items) do list[i] = { slot = it.slot, id = it.id, name = it.name, count = it.count, baseCost = native.cost(it.id) } end
        return list
    end
    local open = sdk.isShopOpen()
    return {
        isOpen = open, title = open and native.text(SHOP_TITLE) or "", shopItems = worth(open and sdk.getShopItems() or {}), playerItems = worth(open and saleAll() or {}),
    }
end

function bot.openShop(it)
    if sdk.isShopOpen() then return sent(true, "The shop is open already") end
    if native.modal() then native.close() end
    local since = sdk.getTick()
    local result = prelude.useNpc(it or sdk.findNearbyNpc("", { withOption = "^trade" }), "^trade")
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

---------------------------------------------------------------------------------- Worn, eaten, used

-- Uses an option of an item carried, and waits until it is gone from its slot.
local function use(it, option, what, worn)
    local item = prelude.carried(it)
    if not item then return sent(false, "No such item", "item_not_found") end
    local op = optionOf(item, option)
    if not op then return sent(false, ("Cannot %s %s"):format(what, item.name), "no_option") end
    local result = sdk.sendUseItem(item.slot, op)
    if not result.success then return result end
    local gone = til(5000, function() local now = sdk.getInventoryItem(item.slot) return not now or now.id ~= item.id or worn and count(native.WORN, item.id) > 0 end)
    if not gone then return fail(result, "timeout", ("Did not %s %s"):format(what, item.name)) end
    result.message, result.item = item.name, item
    return result
end
-- What of the backpack can be worn, by its options.
function bot.equipItem(it)
    local result = use(it, "^(wield|wear|equip)", "wear", true)
    if result.success then
        til(5 * TICK, function() return count(native.WORN, result.item.id) > 0 end)
        -- What it changes, such as styles of fighting, comes after it.
        sdk.waitForTicks(2)
    end
    return result
end
function bot.unequipItem(it)
    local item = choose(sdk.findEquipmentItem, sdk.getEquipmentItem, it)
    if not item then return sent(false, "Not worn", "item_not_found") end
    sdk.sendUseEquipmentItem(item.slot, 1)
    local result = sent(til(5000, function() return not sdk.getEquipmentItem(item.slot) end), "Took off " .. item.name, "timeout")
    result.item = item
    return result
end
bot.getEquipment, bot.findEquippedItem = sdk.getEquipment, sdk.findEquipmentItem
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
    local item = prelude.carried(it)
    if not item then return sent(false, "No such item", "item_not_found") end
    loc = type(loc) == "table" and loc.id and loc or sdk.findNearbyLoc(loc)
    if not loc then return sent(false, "No such loc", "loc_not_found") end
    prelude.approach(loc)
    return prelude.effect(function() return sdk.sendUseItemOnLoc(item.slot, loc.x, loc.z, loc.id) end, nil, options and options.timeout)
end
function bot.useItemOnNpc(it, npc, options)
    local item = prelude.carried(it)
    if not item then return sent(false, "No such item", "item_not_found") end
    npc = type(npc) == "table" and npc.index and npc or sdk.findNearbyNpc(npc)
    if not npc then return sent(false, "No such NPC", "npc_not_found") end
    prelude.approach(npc)
    return prelude.effect(function() return sdk.sendUseItemOnNpc(item.slot, npc.index) end, nil, options and options.timeout)
end
function bot.burnLogs(it)
    bot.dismissBlockingUI()
    local tinderbox, logs = sdk.findInventoryItem("^tinderbox$"), prelude.carried(it or "logs$")
    if not tinderbox or not logs then return sent(false, tinderbox and "No logs" or "No tinderbox", "item_not_found") end
    local since, xp = sdk.getTick(), sdk.getSkillXp("Firemaking")
    local result = sdk.sendUseItemOnItem(tinderbox.slot, logs.slot)
    local how = til(60000, function() return sdk.getSkillXp("Firemaking") > xp and "lit" or said(since, "can't light") and "cant_light" or said(since, "need a") and "level" end)
    result.xpGained = sdk.getSkillXp("Firemaking") - xp
    return how == "lit" and result or fail(result, how or "timeout", said(since, "can't light") or said(since, "need a") or "It does not burn")
end

------------------------------------------------------------------------------ Requests by slot

sdk.sendBankDeposit, sdk.sendBankWithdraw = ask(BANK, BANK_SIDE, 1), ask(BANK, BANK_HAS, 1)
sdk.sendShopBuy, sdk.sendShopSell = ask(SHOP, SHOP_HAS, 2), ask(SHOP, SHOP_SIDE, 2)
function sdk.sendCloseShop() return sdk.sendCloseModal() end
