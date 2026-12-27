-- Chops trees in Lumbridge, burns the logs when the backpack is full, and goes on until stopped.
--     lc run scripts/woodcutter.lua NAME...

local HOME = { x = 3222, z = 3230 }     -- a place with trees around it

bot.skipTutorial()

local failures, chopped = 0, 0

-- Does one thing, whatever is needed most, and returns what came of it.
local function step()
    local me = sdk.getPlayer()

    -- Someone wants something. Hear them out, or they get impatient.
    if sdk.getDialog().isOpen then
        local heard = bot.navigateDialog()                      -- reads on, to the end or a question
        return heard.reason == "needs_choice" and bot.navigateDialog({ 1 }) or heard
    end

    -- Far from the trees: after dying, or being taken somewhere.
    if math.max(math.abs(me.x - HOME.x), math.abs(me.z - HOME.z)) > 25 then
        return bot.walkTo(HOME.x, HOME.z)
    end

    -- A full backpack. Burn if there is a tinderbox, else drop.
    if #sdk.getInventory() == 28 then
        if sdk.findInventoryItem("^tinderbox$") then
            local burnt = bot.burnLogs()
            if burnt.success then return burnt end
        end
        return bot.dropItem("logs$")
    end

    -- Any of the nearest, so that not all bots go for the same one.
    local trees = sdk.findNearbyLocs("^tree$")
    local result = bot.chopTree(trees[math.random(math.max(1, math.min(6, #trees)))] or "^tree$")
    if result.success then
        chopped = chopped + 1
        if chopped % 10 == 0 then print(chopped .. " logs, level " .. sdk.getSkill("woodcutting").baseLevel) end
    end
    return result
end

while true do
    local result = step()
    failures = result.success and 0 or failures + 1
    if failures >= 5 then
        -- The same thing goes wrong again and again. Some other place may do better.
        print("Trouble: " .. result.message)
        bot.walkTo(HOME.x + math.random(-10, 10), HOME.z + math.random(-10, 10))
        failures = 0
    end
    sdk.waitForTicks(1)
end
