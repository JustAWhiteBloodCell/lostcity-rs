-- Walks about for a minute, looking for things on every tick: what a simple bot costs.
bot.skipTutorial()
local home = sdk.getPlayer()
for tick = 1, 80 do
    local tree = sdk.findNearbyLoc("^tree$", { withOption = "chop" })
    local man = sdk.findNearbyNpc("^(wo)?man$", { reachable = true })
    if tick % 8 == 0 then
        local to = tick % 16 == 0 and tree or man or home
        sdk.sendWalk(to.x + math.random(-3, 3), to.z + math.random(-3, 3))
    end
    sdk.waitForTicks(1)
end
