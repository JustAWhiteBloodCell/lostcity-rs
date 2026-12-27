-- Tries most of what scripts can do, on a world that allows commands. It fails if something is off.
local function check(what, ok, more)
    if not ok then error(what .. ": " .. show(more), 0) end
    print("ok", what)
end

local skipped = bot.skipTutorial()
check("tutorial", skipped.success, skipped)
sdk.sendCloseModal()
sdk.sendCommand("tele 0,50,50,22,18")
sdk.waitForCondition(function(s) return s.player.x == 3222 and s.player.z == 3218 end, 10000)
sdk.waitForTicks(3)

local me = sdk.getPlayer()
check("see oneself", me.name:lower() == bots.name:lower() and me.maxHp >= 10, me)
check("skills", #sdk.getSkills() == 21 and sdk.getSkill("hp").name == "Hitpoints")

local trees = sdk.findNearbyLocs("^tree$")
check("find locs", #trees > 0 and trees[1].name == "Tree", trees[1])
check("nearest first", trees[1].distance <= trees[#trees].distance)
check("looked up once a tick", sdk.findNearbyLocs("^tree$") == trees and sdk.getNearbyNpcs() == sdk.getNearbyNpcs())
local all = 0
for _, l in ipairs(sdk.getNearbyLocs()) do if l.name:lower() == "tree" then all = all + 1 end end
check("index agrees with a full search", all == #trees, { all, #trees })
check("options", sdk.findNearbyLoc("tree", { withOption = "chop" }) ~= nil)
local function agree(find, pattern, options)
    local quick = find(pattern, options)
    local slow = find(function(name) return name:lower():find(pattern) ~= nil end, options)
    check("find " .. pattern .. " " .. show(options), (quick and quick.x) == (slow and slow.x) and (quick and quick.z) == (slow and slow.z)
        and (quick and quick.name) == (slow and slow.name) and (quick and quick.reachable) == (slow and slow.reachable), { quick, slow })
end
for _, pattern in ipairs({ "tree", "door", "a", "nothing of the kind" }) do
    for _, options in ipairs({ {}, { reachable = true }, { withOption = "^open" }, { withOption = 1, reachable = true } }) do
        agree(sdk.findNearbyLoc, pattern, options)
    end
    agree(sdk.findNearbyNpc, pattern, { reachable = true })
end
check("NPCs", #sdk.getNearbyNpcs() > 0 and sdk.getNearbyNpcs()[1].reachable ~= nil, sdk.getNearbyNpcs()[1])

local walk = bot.walkTo(3222, 3228, 0)
local p = sdk.getPlayer()
check("walk", walk.success and p.x == 3222 and p.z == 3228, { walk, p })
check("know when it is too far", bot.walkTo(3000, 3000).reason == "too_far")

-- Into a house in Varrock with a door, which may still be open from last time.
sdk.sendCommand("tele 0,50,53,13,32")
sdk.waitForCondition(function(s) return s.player.z > 3400 end, 10000)
sdk.waitForTicks(2)
local path = sdk.findPath(3203, 3400)
check("find a way", path.success and path.reachedDestination and #path.waypoints > 1, path)
check("find a long way", sdk.findPath(3222, 3218).reachedDestination and not sdk.findPath(2925, 3170).reachedDestination)
local inside = bot.walkTo(3203, 3400, 0)
p = sdk.getPlayer()
check("walk through a door", inside.success and p.x == 3203 and p.z == 3400, { inside, p })
sdk.sendCommand("tele 0,50,50,22,18")
sdk.waitForCondition(function(s) return s.player.x == 3222 and s.player.z == 3218 end, 10000)
sdk.waitForTicks(2)

sdk.sendCommand("give coins 7")
sdk.waitForCondition(function() return sdk.countInventoryItems("^coins$") >= 7 end, 10000)
local dropped = bot.dropItem("^coins$")
check("drop", dropped.success and sdk.countInventoryItems("^coins$") == 0, dropped)
sdk.waitForTicks(2)
local got = bot.pickupItem("coins")
check("pick up", got.success and sdk.countInventoryItems("^coins$") >= 7, got)

sdk.sendSay("testing " .. bots.name)
sdk.waitForTicks(2)

-- Bots of one run agree on a leader, who greets the others.
if bots.claim("leader", bots.name) then
    local others = #bots.list() - 1
    for _ = 1, others do
        local hello = bots.receive(60000)
        check("hear from " .. hello.from, type(hello.message.tile.x) == "number")
        bots.send(hello.from, "welcome")
    end
else
    bots.send(bots.get("leader"), { tile = { x = sdk.getPlayer().x } })
    check("get an answer", bots.receive(60000).message == "welcome")
end
