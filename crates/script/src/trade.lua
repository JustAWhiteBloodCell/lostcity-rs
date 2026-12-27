-- Trades between players. The numbers are those of components of revision 289.
local native, prelude = ...
local TICK, chat, sent, til, holder, fail, said, count, choose, matches, isPattern =
    prelude.TICK, prelude.chat, prelude.sent, prelude.til, prelude.holder, prelude.fail, prelude.said, prelude.count, prelude.choose, prelude.matches,
    prelude.isPattern

local TRADE, TRADE_MINE, TRADE_THEIRS, TRADE_SIDE, TRADE_NAME, TRADE_ACCEPT, TRADE_STATUS = 3323, 3415, 3416, 3322, 3417, 3420, 3431
local CONFIRM, CONFIRM_ACCEPT, CONFIRM_STATUS = 3443, 3546, 3535
-- The last screen has inventories of its own, one for few items and one for many.
local FINAL_MINE, FINAL_THEIRS = { 3542, 3538 }, { 3532, 3539 }
local REQUEST = 4

local mine, theirs = holder("trade mine", TRADE_MINE), holder("trade theirs", TRADE_THEIRS)
local _, offerAt, offerFind = holder("trade side", TRADE_SIDE)
local function isOpen() local modal = native.modal() return modal == TRADE or modal == CONFIRM end
local function final(places)
    local few, many = holder("final " .. places[1], places[1])(), holder("final " .. places[2], places[2])()
    return #few > 0 and few or many
end
function sdk.getTradeState()
    local modal = native.modal()
    local screen = modal == TRADE and "offer" or modal == CONFIRM and "confirm" or nil
    if not screen then return { isOpen = false, myOffer = {}, theirOffer = {}, myAccepted = false, partnerAccepted = false } end
    local status = (native.text(screen == "offer" and TRADE_STATUS or CONFIRM_STATUS) or ""):lower()
    return {
        isOpen = true, screen = screen, partner = (native.text(TRADE_NAME) or ""):match(":%s*(.-)%s*$"), 
        myOffer = screen == "offer" and mine() or final(FINAL_MINE), theirOffer = screen == "offer" and theirs() or final(FINAL_THEIRS),
        myAccepted = status:find("waiting") ~= nil, partnerAccepted = status:find("has accepted") ~= nil,
    }
end

-- Also accepts a request of the other.
function sdk.sendTradeRequest(index) return sdk.sendInteractPlayer(index, 4) end
sdk.sendOfferItem, sdk.sendRetractItem = prelude.ask(TRADE, TRADE_SIDE, 1), prelude.ask(TRADE, TRADE_MINE, 1)
function sdk.sendAcceptTrade()
    if not isOpen() then return sent(false, "No trade is open", "not_open") end
    return sent(native.click(native.modal() == TRADE and TRADE_ACCEPT or CONFIRM_ACCEPT), "Accepted")
end
function sdk.sendDeclineTrade()
    if not isOpen() then return sent(false, "No trade is open", "not_open") end
    return sdk.sendCloseModal()
end
-- Waits for someone to ask, and returns who. `from` is part of a name.
function sdk.waitForTradeRequest(options)
    local asked = sdk.waitForChat({ from = options and options.from, types = { REQUEST }, timeout = options and options.timeout })
    return asked and asked.sender
end

-- Asks for a trade, which also accepts one that the other asked for, and waits for it to open.
function bot.tradeWith(it, timeout, options)
    local player = prelude.target(it, sdk.findNearbyPlayer)
    if not player then return sent(false, "No such player nearby", "player_not_found") end
    prelude.approach(player)
    local last = sdk.getTick() + math.ceil((timeout or 30000) / TICK)
    repeat
        local since = sdk.getTick()
        local result = sdk.sendTradeRequest(player.index)
        if not result.success then return fail(result, "player_not_found", "The player has left") end
        local busy
        til(6 * TICK, function() busy = said(since, "is busy") return busy or native.modal() == TRADE end)
        if native.modal() == TRADE then return sent(true, "Trading with " .. player.name) end
        if busy and not (options and options.retryOnBusy) then return sent(false, busy, "busy") end
        if busy then sdk.waitForTicks(5) end
    until sdk.getTick() >= last
    return sent(false, player.name .. " does not trade", "no_response")
end
function bot.offerItem(it, amount)
    if native.modal() ~= TRADE then return sent(false, "No trade is open", "not_open") end
    local item = choose(offerFind, offerAt, it)
    if not item then return sent(false, "No such item", "item_not_found") end
    local carried = count(TRADE_SIDE, item.id)
    local wanted = prelude.amountOf(amount, carried)
    if not wanted then return sent(false, "Not an amount", "invalid_amount") end
    wanted = math.min(wanted, carried)
    return prelude.told(sent(true, ""), wanted, prelude.shift(TRADE_SIDE, item.id, wanted, 1, TRADE_SIDE, item.id), item.name, "Offered", "amountOffered")
end
-- Several, each { item, amount } with -1 for all.
function bot.offerTradeItems(items)
    for _, it in ipairs(items) do
        local result = bot.offerItem(it.item, it.amount)
        if not result.success then return result end
    end
    return sent(true, "Offered " .. #items)
end
-- Accepts one screen, and waits until the other does so too. The first leads to one more.
function bot.acceptTrade(timeout)
    local modal, since = native.modal(), sdk.getTick()
    local result = sdk.sendAcceptTrade()
    if not result.success then return result end
    if not til(timeout or 30000, function() return native.modal() ~= modal end) then return sent(false, "The other has not accepted", "timeout") end
    -- Between the two screens there may be none for a moment.
    if modal == TRADE then til(2 * TICK, function() return native.modal() == CONFIRM end) end
    if native.modal() == CONFIRM then return sent(true, "Offers accepted, one more to confirm") end
    local no = said(since, "decline") or said(since, "space")
    return sent(not no, no or "Traded", "declined")
end
function bot.declineTrade()
    if isOpen() then native.close() end
    return sent(true, "Declined")
end

-- Items by id, with name and count.
local function tally(items)
    local all = {}
    for _, it in ipairs(items) do
        local known = all[it.id]
        if known then known.count = known.count + it.count else all[it.id] = { id = it.id, name = it.name, count = it.count } end
    end
    return all
end
-- What `after` has more than `before`.
local function gained(before, after)
    local list = {}
    for id, it in pairs(after) do
        local n = it.count - (before[id] and before[id].count or 0)
        if n > 0 then list[#list + 1] = { id = id, name = it.name, count = n } end
    end
    table.sort(list, function(a, b) return a.id < b.id end)
    return list
end
local function satisfies(want, offer)
    for _, it in ipairs(want or {}) do
        local n = 0
        for _, has in ipairs(offer) do if matches(it.item, has.name) then n = n + has.count end end
        if n < (it.amount or 1) then return false end
    end
    return true
end
local function same(a, b)
    if #a ~= #b then return false end
    for i, it in ipairs(a) do if it.id ~= b[i].id or it.count ~= b[i].count then return false end end
    return true
end

-- Sees an open trade through: offers, accepts once the other's offer will do, looks again on the last
-- screen, and tells by the backpack what changed hands.
local function deal(options)
    local start, before = sdk.getTick(), tally(sdk.getInventory())
    local result, last = { success = false, partner = sdk.getTradeState().partner, gave = {}, received = {} }, start + math.ceil((options.timeout or 60000) / TICK)
    local fair = options.accept or function(offer) return satisfies(options.want, offer) end
    local offer = {}
    local function out(reason, message)
        bot.declineTrade()
        return fail(result, reason, message)
    end
    for _, it in ipairs(options.give or {}) do
        local given = bot.offerItem(it.item, it.amount)
        if not given.success then
            if not isOpen() then return fail(result, "declined", "The other declined") end
            return out("offer_failed", given.message)
        end
    end
    local decided, good, looked, accepted, confirming = nil, false, -100, false, nil
    while true do
        local state = sdk.getTradeState()
        if not state.isOpen then
            -- Between the screens there may be none for a moment.
            if not til(3 * TICK, function() return isOpen() or said(start, "decline") or said(start, "accepted trade") end) or not isOpen() then break end
            state = sdk.getTradeState()
        end
        if sdk.getTick() >= last then return out("timeout", "It took too long") end
        -- The offer may be about something that changes, so it is looked at every few ticks at least.
        if not decided or not same(decided, state.theirOffer) or sdk.getTick() - looked >= 4 then
            decided, looked = state.theirOffer, sdk.getTick()
            good = fair(decided) and true or false
        end
        offer = decided
        if state.screen == "confirm" then
            -- What is offered shows a moment after the screen.
            confirming = confirming or sdk.getTick()
            if not good and sdk.getTick() - confirming >= 3 then return out("want_not_met", "The offer is not what it was") end
            if good and accepted ~= "confirm" then sdk.sendAcceptTrade() accepted = "confirm" end
        elseif good then
            -- Changes of an offer take back what was accepted.
            if not state.myAccepted then sdk.sendAcceptTrade() end
        elseif options.rejectAfterMs and (sdk.getTick() - start) * TICK >= options.rejectAfterMs then
            return out("want_not_met", "Their offer is not enough")
        end
        sdk.waitForTicks(1)
    end
    -- The items may come a moment later.
    if accepted == "confirm" then til(3 * TICK, function() return next(gained(before, tally(sdk.getInventory()))) or next(gained(tally(sdk.getInventory()), before)) end) end
    local after = tally(sdk.getInventory())
    result.gave, result.received = gained(after, before), gained(before, after)
    local no = said(start, "decline")
    if no and #result.gave == 0 and #result.received == 0 then return fail(result, "declined", "The trade was declined") end
    if accepted ~= "confirm" then return fail(result, said(start, "space") and "no_space" or "declined", said(start, "space") or "The trade closed") end
    local lacks = gained(tally(result.received), tally(offer))
    if #lacks > 0 and #result.received < #offer then result.possiblyDropped = lacks end
    result.success, result.message = true, "Traded"
    return result
end

-- Some worlds have made trades gifts: the screen opens for the giver alone, and accepting hands over the
-- goods, whatever the other does. Only with one character, the dealer, trades still go both ways.
local function isGift(it)
    local dealer = native.dealer
    if not dealer or native.display():lower() == dealer then return false end
    if it == nil then return true end
    if type(it) == "table" and it.name then return it.name:lower() ~= dealer end
    return not matches(it, dealer)
end
local ONE_WAY = "Trades are one-way here: "
local function hand(options)
    local start, before = sdk.getTick(), tally(sdk.getInventory())
    local result = { success = false, partner = sdk.getTradeState().partner, gave = {}, received = {} }
    for _, it in ipairs(options.give) do
        local offered = bot.offerItem(it.item, it.amount)
        if not offered.success then
            bot.declineTrade()
            return fail(result, "offer_failed", offered.message)
        end
    end
    sdk.sendAcceptTrade()
    local function word() return said(start, "accepted trade") or said(start, "enough inventory space") or said(start, "too far away") or said(start, "no longer here") end
    til(options.timeout or 30000, function() return word() or not isOpen() end)
    local why = til(3 * TICK, word)
    if isOpen() then bot.declineTrade() end
    -- What was offered and not taken comes back a moment later.
    til(2 * TICK, function() return not isOpen() end)
    sdk.waitForTicks(1)
    result.gave = gained(tally(sdk.getInventory()), before)
    if not why or not why:lower():find("accepted trade") then
        local full = why and why:find("space")
        return fail(result, full and "no_space" or "declined", why or "The trade closed")
    end
    local list = {}
    for i, it in ipairs(result.gave) do list[i] = it.count .. " " .. it.name end
    result.success, result.message = true, "Gave " .. table.concat(list, ", ")
    return result
end

-- All of a trade with one player: `give` and `want` are lists of { item, amount }, or `accept` decides
-- by their offer. See `give` for -1.
function bot.trade(it, options)
    options = options or {}
    local gift = isGift(it)
    if gift then
        local why = options.want and #options.want > 0 and "you can only give. Ask them to give you their part with a trade of their own, and leave out `want`"
            or not (options.give and #options.give > 0) and "say what to give. To receive something you do nothing, it lands in your backpack"
        if why then
            sdk.waitForTicks(1)
            return { success = false, message = ONE_WAY .. why, reason = "want_not_met", gave = {}, received = {} }
        end
    end
    bot.dismissBlockingUI()
    local asked = bot.tradeWith(it, options.requestTimeout, options)
    if not asked.success then
        asked.gave, asked.received = {}, {}
        return asked
    end
    return gift and hand(options) or deal(options)
end
-- Gives items to someone nearby, who need not do anything for it: `items` is a list of { item, amount }.
function bot.give(it, items, timeout) return bot.trade(it, { give = items, timeout = timeout or 30000, requestTimeout = timeout or 30000 }) end
-- Buys what the dealer has in stock. It answers "buy 5 coal" with a price.
function bot.buyFromClerk(item, amount)
    local function no(message, reason) return { success = false, message = message, reason = reason or "no_response", gave = {}, received = {} } end
    local dealer = native.dealer
    if not dealer then return no("There is no clerk in this world") end
    if not sdk.findNearbyPlayer("^" .. dealer .. "$") then return no(dealer .. " is not nearby. It stands at the east bank in Varrock (3253, 3421).", "player_not_found") end
    local start, name = sdk.getTick(), native.display():lower() .. ": "
    sdk.sendSay(("buy %d %s"):format(math.max(1, math.floor(amount or 1)), item:lower()))
    local answer = til(60000, function()
        for i = #chat, 1, -1 do
            local m = chat[i]
            if m.tick <= start then return nil end
            if m.sender:lower() == dealer and m.text:lower():sub(1, #name) == name then return m.text end
        end
    end)
    if not answer then return no(dealer .. " did not answer. It may be busy with someone else: try again in a moment.") end
    local count, what, price = answer:match(": (%d+) (.+) for (%d+) coins")
    if not count then return no(dealer .. " said: " .. answer) end
    count, price = math.tointeger(tonumber(count)), math.tointeger(tonumber(price))
    local coins = sdk.countInventoryItems("^coins$")
    if coins < price then return no(("%d %s cost %d coins, and you carry %d."):format(count, what, price, coins), "offer_failed") end
    return bot.trade("^" .. dealer .. "$", {
        give = { { item = "^coins$", amount = price } }, retryOnBusy = true, requestTimeout = 20000, timeout = 30000,
        accept = function(theirs)
            local n = 0
            for _, it in ipairs(theirs) do n = n + it.count end
            return n >= count
        end,
    })
end
-- Trades with whoever asks, until there is enough of it.
function bot.serveTrades(options)
    options = options or {}
    if isGift(nil) then
        sdk.waitForTicks(5)
        return { success = false, reason = "error", trades = {}, message = ONE_WAY .. "there is nothing to serve. What others give you lands in your backpack by itself. To give something, use bot.give(name, { { item = pattern, amount = n } })" }
    end
    local last, trades, done = sdk.getTick() + math.ceil((options.timeout or 600000) / TICK), {}, 0
    local function over(reason) return { success = true, message = ("%d trades, %d completed"):format(#trades, done), trades = trades, reason = reason } end
    local function welcome(name) return not options.from or matches(options.from, name) end
    while true do
        if options["until"] and options["until"]() then return over("until") end
        if options.maxTrades and done >= options.maxTrades then return over("max_trades") end
        if sdk.getTick() >= last then return over("timeout") end
        local state = sdk.getTradeState()
        if state.isOpen and not welcome(state.partner or "") then
            bot.declineTrade()
        elseif not state.isOpen then
            -- Whoever has something open counts as busy.
            bot.dismissBlockingUI()
            local name = sdk.waitForTradeRequest({ timeout = math.min(15000, (last - sdk.getTick()) * TICK) })
            local player = name and welcome(name) and sdk.findNearbyPlayer(function(n) return n == name end)
            if player then
                sdk.sendTradeRequest(player.index)
                til(10000, isOpen)
            end
        end
        if isOpen() and welcome(sdk.getTradeState().partner or "") then
            local result = deal({
                give = options.give, want = options.want, accept = options.accept, rejectAfterMs = options.rejectAfterMs,
                timeout = math.min(options.tradeTimeout or 60000, math.max(TICK, (last - sdk.getTick()) * TICK)),
            })
            trades[#trades + 1] = result
            if result.success then done = done + 1 end
            if options.onTrade then options.onTrade(result) end
        end
    end
end
