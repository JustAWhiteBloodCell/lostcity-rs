-- Checks what bots do with things, on a world that allows debug commands. Two of them trade with each
-- other: lc run scripts/goods.lua NAME1 NAME2
local failed = 0
local function check(what, result, more)
    local ok = result
    if type(result) == "table" then ok = result.success end
    if not ok then failed = failed + 1 end
    print(ok and "ok" or "FAILED", what, type(result) == "table" and result.message or "", type(result) == "table" and result.reason or "", more or "")
end
local function give(name, n) sdk.sendCommand(("give %s %d"):format(name, n)) end
local function soon(condition) return (pcall(sdk.waitForCondition, condition, 8000)) end
local function has(n, pattern) return soon(function() return sdk.countInventoryItems(pattern) == n end) end

bot.skipTutorial()
sdk.sendCommand("tele 0,49,53,49,44")
sdk.waitForTicks(3)
check("open the bank", bot.openBank())
bot.depositAll()
check("empty the backpack", #sdk.getInventory() == 0)
bot.closeBank()
give("coins", 5000) give("logs", 12) give("tinderbox", 1) give("bread", 2) give("bronze_sword", 1)
check("get things", has(12, "^logs$"))
check("open it again", bot.openBank())
check("deposit some", bot.depositItem("^logs$", 7), sdk.countInventoryItems("^logs$"))
check("which leaves five", sdk.countInventoryItems("^logs$") == 5)
check("deposit all", bot.depositItem("^logs$"))
check("deposit an odd number", bot.depositItem("^coins$", 1234))
check("which counts", sdk.countInventoryItems("^coins$") == 3766)
check("withdraw", bot.withdrawItem("^logs$", 3))
check("withdraw as notes", bot.withdrawItem("^logs$", 6, { asNote = true }))
check("notes stack", soon(function() return #sdk.getInventory() == 9 end))
check("refuse too many", not bot.withdrawItem("^logs$", "many").success)
check("close the bank", bot.closeBank())

check("wield", bot.equipItem("^bronze sword$"), sdk.findEquipmentItem("^bronze sword$") and "worn")
check("take off", bot.unequipItem("^bronze sword$"))
check("eat", bot.eatFood())
check("pray", sdk.sendTogglePrayer("thick_skin"))
check("which is on", soon(function() return sdk.getPrayerState().activePrayers.thick_skin end))
sdk.sendTogglePrayer("thick_skin")

-- The two trade.
local other
for _, name in ipairs(bots.list()) do if name ~= bots.name then other = name end end
if other then
    bots.set("at trade " .. bots.name, true)
    while not bots.get("at trade " .. other) do sdk.waitForTicks(1) end
    check("ask for a trade", bot.tradeWith("^" .. other .. "$"), sdk.getTradeState().partner)
    local first = bots.name < other
    if first then check("offer", bot.offerItem("^coins$", 100)) else check("offer", bot.offerItem("^bread$")) end
    check("see the offer", soon(function() local it = sdk.getTradeState().theirOffer[1] return it and (first or it.count == 100) end))
    check("accept", bot.acceptTrade())
    check("confirm", bot.acceptTrade())
    check("get it", has(first and 3666 or 3866, "^coins$"))
end

sdk.sendCommand("tele 0,50,50,14,46")
sdk.waitForTicks(3)
check("open a shop", bot.openShop("shop"))
check("buy", bot.buyFromShop("^pot$", 2))
check("sell", bot.sellToShop("^pot$", 2))
check("close the shop", bot.closeShop())
-- Not where the other one has a fire.
sdk.sendCommand(#sdk.getNearbyPlayers() > 0 and bots.name > other and "tele 0,50,50,28,18" or "tele 0,50,50,22,18")
sdk.waitForTicks(3)
local fire
for step = 1, 8 do
    fire = bot.burnLogs()
    if fire.reason ~= "cant_light" then break end
    local me = sdk.getPlayer()
    bot.walkTo(me.x, me.z + 1, 0)
end
check("burn logs", fire)
local fight = bot.attackNpc("^(man|woman|rat|giant rat|goblin|imp)$")
check("attack", fight.success or fight.reason == "already_in_combat", show(fight))
if failed > 0 then error(failed .. " checks failed") end
