# Writing scripts

Scripts are Lua 5.4. They play characters without drawing anything, as many as you like in one process.

- [Your first script](#your-first-script)
- [How scripts run](#how-scripts-run)
- [Finding things](#finding-things)
- [Doing things](#doing-things)
- [A script that runs for hours](#a-script-that-runs-for-hours)
- [Recipes](#recipes)
- [Bots together](#bots-together)
- [Agents](#agents)
- [When something is off](#when-something-is-off)
- [The whole API](#the-whole-api)
- [Coming from rs-sdk](#coming-from-rs-sdk)

## Your first script

This needs the `lc` command and a world to play in:

    harness/setup.sh                        # once: fetches and builds a world of one's own
    harness/world.sh start
    cargo build --release                   # makes target/release/lc

Save this as `hello.lua`:

```lua
bot.skipTutorial()                          -- does nothing if the character is out of it already
local me = sdk.getPlayer()
print(me.name .. " is at", me.x, me.z)

local result = bot.chopTree()               -- walks there, chops, and waits for the logs
if result.success then
    print("Got " .. result.logs.name)
else
    print("No logs: " .. result.message .. " (" .. result.reason .. ")")
end
```

Run it, with one name for each character that is to play it:

    lc run hello.lua anna
    lc run hello.lua anna ben carl

The private world makes new characters by itself. Elsewhere, `LC_PASSWORD` is their
password, and `--host`, `--web` and `--game` before `run` choose the world. The program ends when the script has ended for all characters, and logs them out.

There are three things to know:

| | |
|---|---|
| `bot` | Whole jobs. `bot.walkTo(x, z)` comes back when the character is there, or cannot get there. |
| `sdk` | Looking, and single requests. Both come back at once. |
| `bots` | The other characters in the same process. |

## How scripts run

The server moves the game on in ticks of about 600 ms. Between two ticks nothing changes. A script runs
until it waits, and goes on after a tick.

```lua
sdk.waitForTicks(3)                                     -- some ticks
sdk.waitForCondition(function(state)                    -- until something holds
    return state.player.hp > 5
end, 10000)                                             -- an error if that takes over 10 seconds
```

- Every `bot` job waits by itself, for a tick at least. Only `bot.dismissBlockingUI` does not if there is
  nothing to dismiss. `sdk.send...` never waits: the server has the request, but what comes of it shows a
  tick or two later.
- **Times are in milliseconds**, and pass in ticks.
- **Do not count on time alone.** Wait for what you want to see, not for as long as it usually takes.
- All bots take turns. One that runs for a whole second without waiting is stopped with an error.
- There are no files, processes or network: no `io`, `os` or `require`.

Things can go on side by side:

```lua
local eater = spawn(function()                          -- runs next to the rest
    while true do
        if sdk.getPlayer().hp < 10 then bot.eatFood() end
        sdk.waitForTicks(1)
    end
end)
-- ...
eater.cancel()                                          -- eater.isDone() tells whether it is over
```

Two jobs at once get in each other's way, as a character does one thing at a time. Eating, talking and
watching are fine next to anything else.

`on(event, f)` calls `f` when something happens, and returns a function that ends that:

```lua
local stop = on("chat", function(message)
    if message.type == 3 then sdk.sendPrivateMessage(message.sender, "busy") end
end)
```

| Event | What `f` gets | When |
|---|---|---|
| `chat` | the message | anything new in chat |
| `mail` | `{ from, message }` | another bot sent something |
| `stat` | the number of the skill | experience or a level changed |
| `inventory` | the component | the items in it changed |
| `interfaces` | nothing | something opened or closed |
| `scene` | nothing | new surroundings loaded |
| `random` | a result with `event` and `ticks` | a random event is over |

A script ends when its main part does, even if something still runs on the side.

## Finding things

```lua
sdk.findNearbyNpc("goblin")                             -- the best one, or nil
sdk.findNearbyNpcs("goblin")                            -- all, nearest first
sdk.getNearbyNpcs()                                     -- everyone
sdk.findNearbyLoc("tree", { withOption = "chop" })      -- only what has such an option
sdk.findNearbyLoc("door", { reachable = true })         -- only what there is a way to
```

It works alike for NPCs, locs (trees, doors, booths: all that is part of the place), items on the ground,
players, and what is in the backpack, bank or shop.

**Patterns** are one of

- a string: a regular expression that ignores case. `"oak"` finds "Oak logs"; `"^oak$"` only "Oak";
  `"^(cow|cow calf)$"` either. `""` finds anything.
- `re("Oak")` minds case, `re("oak", "i")` does not.
- a function that gets a name and returns whether it will do. It has to look at every name, while
  strings use an index. Prefer strings.

**The best one** has the shortest name, then can be reached, then is the nearest. So `"goblin"` finds a
"Goblin" before a "Goblin guard" that is nearer. When only distance counts, take the first of the list.

**What you get is a picture of this tick.** Look again instead of keeping things for long. Asking twice
in a tick costs nothing, as answers are kept until the next. Answers are shared, so do not change them.

## Doing things

Whatever acts returns a table and does not throw:

```lua
local result = bot.openBank()
if not result.success then
    print(result.message)                               -- for people
    if result.reason == "cant_reach" then bot.walkTo(3185, 3436) end        -- for programs
end
```

For `bot`, `success` means that it happened. For `sdk.send...`, only that it was asked for.

Targets are a pattern, or what a search returned:

```lua
bot.talkTo("^hans$")
bot.talkTo(sdk.findNearbyNpcs("man")[1])
```

If there is no job for something, use an option of the thing itself. `bot.interactNpc` and
`bot.interactLoc` walk there, choose it, and wait until anything comes of it:

```lua
bot.interactLoc("spinning wheel", "spin")
bot.interactNpc("fishing spot", "net")
```

`print(show(sdk.findNearbyLoc("wheel")))` tells what there is to choose from: `show` writes out any table.

## A script that runs for hours

This one is in `scripts/woodcutter.lua`. It has what every long script needs: it looks at how things
**are** and decides what to do next, instead of assuming that the last step worked. Whatever happens in
between, it finds its way back.

```lua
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
```

The habits behind it:

1. **One step per round.** Look, decide, do one thing, start over. After dying, a full backpack or a
   lost way, the next round just decides anew.
2. **Always wait somewhere.** Every way through the loop has a `bot` job or `sdk.waitForTicks`.
3. **Mind failures.** If a step fails again and again, do something else, such as walking away.
4. **Leave the uninvited to the bot.** [Random events](#random-events) are seen to without the script. But
   whatever happened, `bot.walkTo` finds the way back, cellars and upper floors included.

## Random events

Now and then the game sends someone to see whether anybody is at home: a genie who wants to be talked to,
a tree that is none, a mime to copy. Those who do not react lose their tools, are taken far away or die.

**Scripts need not care.** Every bot sees to random events by itself. While it does, the script and all
that runs on its side stand still, and they go on from the same place afterwards. A job that was under way
may fail then, as with anything else that comes between: just try again.

| Event | What the bot does |
|---|---|
| `genie`, `old man`, `dwarf` | talks to them, and takes what they give |
| `lamp` | wishes for experience in the highest skill, or the one you choose |
| `box` | answers its questions until all are open |
| `plant` | waits until it is ripe, and picks the fruit |
| `mime` | copies what the mime does until let go |
| `maze` | finds the way to the shrine in the middle |
| `guardian` | runs from whatever attacks (a swarm, troll, golem, zombie, shade, watchman, tree spirit or the plant), waits until it is gone and comes back |
| `ent`, `gas rock`, `whirlpool` | lets go of what only looks like a tree, rock or fishing spot, before it breaks a tool |
| `gas chest` | gets out of the gas |
| `big fish` | fetches the net or rod that it threw away |
| `lost head` | fetches the head of an axe or pickaxe and puts it back on |

The first six wait up to 40 ticks for you to close the bank or whatever else is open. What only looks like
a tree, rock, chest or fishing spot is never found by a search, so scripts do not go back to it. A full
backpack is no trouble, but gifts then lie on the ground.

```lua
sdk.setRandomEvents({ lamp = "Mining" })                -- wishes go to mining
sdk.setRandomEvents({ lamp = false, maze = false })     -- keeps lamps, and leaves the maze to the script
sdk.setRandomEvents(false)                              -- leaves everything to the script

on("random", function(result)                           -- hears how each one ended
    print(result.event, result.success, result.message)
end)
```

`scripts/random.lua` brings about every one of them on a private world, and counts how many ended well.

## Recipes

Fight, eat, and pick up what falls:

```lua
while true do
    local me, loot = sdk.getPlayer(), sdk.findGroundItem("^(bones|coins)$", { reachable = true })
    if me.hp < me.maxHp // 2 then
        if not bot.eatFood().success then break end
    elseif me.combat.inCombat then
        sdk.waitForTicks(1)
    elseif loot and loot.distance < 6 then
        bot.pickupItem(loot)
    elseif not bot.attack("^goblin$").success then
        sdk.waitForTicks(3)
    end
end
```

Buy something:

```lua
bot.walkTo(3212, 3246)                                  -- Lumbridge general store
if bot.openShop("shop keeper").success then
    local bought = bot.buyFromShop("^tinderbox$", 1)
    print(bought.message)
    bot.closeShop()
end
```

Mine, smith, and bank:

```lua
bot.mineRock("copper")
bot.mineRock("tin")
bot.interactLoc("furnace", "smelt")                     -- next to one
bot.navigateDialog({ "bronze" })
bot.smithAtAnvil("dagger", { amount = 5 })              -- next to an anvil, with a hammer and bars
bot.openBank()
bot.depositAll("hammer|pickaxe")                        -- all but these
bot.withdrawItem("bronze bar", -1)                      -- all of them
bot.closeBank()
```

Go through a dialogue. Texts are choices; what is said before each is skipped:

```lua
if bot.talkTo("^cook$").success then bot.navigateDialog({ "what's wrong", "yes" }) end
bot.navigateDialog()                                    -- reads on until it ends or asks something
```

Cast spells:

```lua
bot.castSpell("goblin", "wind strike")                  -- or Spells.WIND_STRIKE
sdk.sendSpellOnItem(sdk.findInventoryItem("^bronze dagger$").slot, Spells.LOW_ALCHEMY)
sdk.sendClickComponent(Spells.VARROCK_TELEPORT)
```

Hand over goods from many workers to one bank character:

```lua
-- Worker:
bot.trade("^banker1$", { give = { { item = "logs", amount = -1 } } })
-- banker1, standing somewhere:
bot.serveTrades({ from = "^worker", timeout = 3600000, onTrade = function(t) print(t.message, show(t.received)) end })
```

## Bots together

Bots in one process can talk, without the server knowing. Values are copied: anything but functions.

```lua
bots.send("ben", { want = "logs", n = 5 })              -- to one
bots.send(nil, "hello")                                 -- to all others
local mail = bots.receive(5000, function(m) return m.from == "ben" end)
if mail then print(mail.message) end
```

`bots.set` and `bots.get` share values that all see at once. To agree on who does what, claim it. Only one
gets it, however many ask in the same tick:

```lua
for _, tree in ipairs(sdk.findNearbyLocs("^tree$")) do
    local key = ("tree %d,%d"):format(tree.x, tree.z)
    if bots.claim(key, bots.name) then
        bot.chopTree(tree)
        bots.set(key, nil)                              -- free again
        break
    end
end
```

The third value of `bots.claim` is what it has to be now to be taken; nothing means that nobody has it.

## Agents

`lc mcp` speaks the Model Context Protocol on standard input and output. To connect Claude Code:

    claude mcp add lostcity -- /path/to/lc --cache /path/to/.harness/cache mcp

| Tool | |
|---|---|
| `scripting_guide` | this text |
| `start_bot`, `stop_bot`, `list_bots` | log characters in and out |
| `run_lua` | runs code in a bot and answers with what it returns. Globals stay |
| `read_log` | what the bot printed since the last call |
| `stop_scripts` | stops everything that runs in a bot |
| `screenshot` | what a player would see |

A way of working that holds up:

1. Look before acting: `run_lua` with `sdk.getPlayer()`, `sdk.findNearbyLocs("booth")`,
   `screenshot` if in doubt.
2. Try each step by itself until it works: `return bot.openBank()`. An expression needs no `return`.
3. Put steps into global functions. They stay for later calls: `function goHome() return bot.walkTo(3222, 3218) end`
4. Let a loop run on the side, `spawn(work)`, and watch it with `read_log`. `run_lua` still works
   meanwhile, to look at things or change globals that the loop uses.
5. To change the loop, `stop_scripts`, define it anew and `spawn` it again.

Errors in a bot of an agent go to its log, and end only what had them.

## When something is off

| What you see | Why, mostly |
|---|---|
| `attempt to index a nil value` after a `find` | there was none. Check before using it |
| "ran for too long without waiting" | a loop with a way through it that never waits |
| "cannot wait here" | waiting inside a pattern function, or a condition |
| `cant_reach` | a wall or a closed door in between. `bot.walkTo` near it first: it opens doors |
| `no_matching_option` | `show` the thing: options are things like "Chop down" or "Trade" |
| `timeout` | nothing came of it. See what the chat says: `sdk.getChat({ types = { 0 } })` |
| nothing works, though nobody complains | something is open. `bot.dismissBlockingUI()`, `bot.closeInterface()` |
| slots seem wrong | they count from 0 and stay in place, and the places in a list do not. Use `item.slot` |
| the character is somewhere strange | see [company](#a-script-that-runs-for-hours) |

To see what is going on, `print` a lot, or take a look by `sdk.sendScreenshot()`. `lc play NAME` opens a window in
which you play the character yourself, once the script has ended.

## The whole API

`?` marks what may be left out. Times are in milliseconds. A *result* has `success`, `message` and, if it
failed, `reason`; what else it has is named. Any job can also fail with `timeout`.

### Oneself

| | |
|---|---|
| `sdk.getPlayer()` | [player](#player) |
| `sdk.getSkills()` | all 21 [skills](#skill) |
| `sdk.getSkill(name)` | one skill, or nil |
| `sdk.getSkillXp(name)` | its experience |
| `sdk.getInventory()` | what is in the backpack, as [items](#item) |
| `sdk.getInventoryItem(slot)` | the item in a slot, 0 to 27, or nil |
| `sdk.findInventoryItem(pattern)` | the item with the shortest name that matches, or nil |
| `sdk.countInventoryItems(pattern)` | how many, stacks added up |
| `sdk.getEquipment()` | what is worn. `bot.getEquipment()` is the same |
| `sdk.getEquipmentItem(slot)` | by place: 0 head, 1 cape, 2 neck, 3 weapon, 4 body, 5 shield, 7 legs, 9 hands, 10 feet, 12 ring, 13 ammunition |
| `sdk.findEquipmentItem(pattern)` | `bot.findEquippedItem(pattern)` is the same |
| `sdk.getTick()` | ticks since the script began |
| `sdk.getTime()` | the real time, in milliseconds since 1970 |
| `sdk.getClock(time?)` | the real time in UTC, or that time: `{ year, month, day, hour, minute, second }` |
| `sdk.matches(text, pattern)` | whether any text fits a pattern |
| `sdk.getState()` | [all of it](#state) |

### Surroundings

All of these see as far as the server tells about: some 15 tiles for people, NPCs and items, and the whole
loaded scene of 104 by 104 tiles for locs. `options` may have `withOption` (a pattern, or a number) and
`reachable = true`.

| | |
|---|---|
| `sdk.getNearbyNpcs()` | all [NPCs](#npc), nearest first |
| `sdk.findNearbyNpcs(pattern)` | those that match, nearest first |
| `sdk.findNearbyNpc(pattern, options?)` | the best one, or nil |
| `sdk.getNearbyNpc(index)` | one by its index, to see how it is now |
| `sdk.getNearbyPlayers()` | all other [players](#other-player), nearest first |
| `sdk.findNearbyPlayer(pattern, options?)` | the best one, or nil |
| `sdk.getNearbyLocs()` | all [locs](#loc) with a name, nearest first. There are thousands: prefer the next two |
| `sdk.findNearbyLocs(pattern)` | those that match, nearest first |
| `sdk.findNearbyLoc(pattern, options?)` | the best one, or nil |
| `sdk.getNearbyLoc(x, z, id)` | one in its place, or nil if it is gone |
| `sdk.getGroundItems()` | all [items on the ground](#item-on-the-ground), nearest first |
| `sdk.findGroundItems(pattern)` | those that match, nearest first |
| `sdk.findGroundItem(pattern, options?)` | the best one, or nil |
| `sdk.scanNearbyLocs(radius?)` | all locs within some tiles, 15 if not given |
| `sdk.scanFindNearbyLoc(pattern, radius?)` | the best one, if it is that near |
| `sdk.scanGroundItems(radius?)` | all items within some tiles |
| `sdk.scanFindGroundItem(pattern, radius?)` | the best one, if it is that near |
| `sdk.findRocks(ore?)` | rocks to mine, nearest first: locs with `ore`. Every rock is named "Rocks" here, so patterns do not tell them apart |

### Getting around

| | |
|---|---|
| `bot.walkTo(x, z, tolerance?, options?)` | any distance on a level, through doors and gates, to within `tolerance` tiles (3). `options.timeout`; without it there is as long as the way takes. Leaves doors alone that do not open, and looks for another way. From another floor or a cellar it takes the nearest stairs. Fails with `cant_reach`, `stuck`, `died`, `too_far` |
| `bot.openDoor(door?)` | the nearest, if not told which. Has `door`. Fails with `door_not_found`, `no_open_option`, `already_open` (which is a success), `open_failed`, `walk_failed` |
| `bot.waitForIdle(timeout?)` | until it stands still |
| `bot.skipTutorial(options?)` | gets a new character out of the tutorial. `options.randomizeAppearance` |
| `sdk.sendWalk(x, z, running?)` | walks to a tile in the loaded scene, without doors |
| `sdk.findPath(x, z, most?)` | the way `bot.walkTo` would take: `{ success, waypoints = { { x, z, level } }, reachedDestination, error }`. `sdk.sendFindPath` is the same |
| `sdk.blockDoorTemporarily(level, x, z, time?)` | makes both leave a door alone for a while, 30000 if not told |
| `sdk.isDoorTemporarilyBlocked(level, x, z)` | whether it is left alone now |

Ways come from a map of the whole world that all bots of the process share, and that loads in about a
second when first asked for. Going up to a floor is for the script: `bot.interactLoc("staircase", "climb-up")`.

### Using things

| | |
|---|---|
| `bot.interactNpc(npc, option?)` | chooses an option by number (1) or pattern, and waits until something comes of it. Has `npc`. Fails with `npc_not_found`, `no_matching_option`, `cant_reach` |
| `bot.interactLoc(loc, option?)` | the same for locs. Has `loc`. Fails with `loc_not_found`, … |
| `bot.pickupItem(item)` | has `item`. Fails with `item_not_found`, `cant_reach`, `inventory_full`, `taken_by_other` |
| `bot.dropItem(item, amount?)` | all that match, if not told how many. Has `slotsDropped` |
| `bot.equipItem(item)` | wears or wields it. Fails with `item_not_found`, `no_option` |
| `bot.unequipItem(item)` | takes it off |
| `bot.eatFood(item?)` | the first thing to eat, if not told what. Has `hpGained` |
| `bot.useItemOnLoc(item, loc, options?)` | such as fish on a range. `options.timeout` |
| `bot.useItemOnNpc(item, npc, options?)` | the same for NPCs |
| `bot.waitForInventoryItem(pattern, timeout?)` | returns the item, or throws |
| `sdk.sendInteractNpc(index, option?)` | |
| `sdk.sendTalkToNpc(index)` | option 1 |
| `sdk.sendInteractLoc(x, z, id, option?)` | |
| `sdk.sendInteractPlayer(index, option?)` | 2 attack, 3 follow, 4 trade |
| `sdk.sendPickup(x, z, id)` | |
| `sdk.sendUseItem(slot, option?, component?)` | of the backpack, or of another inventory by its component |
| `sdk.sendUseEquipmentItem(slot, option?)` | 1 takes it off |
| `sdk.sendDropItem(slot)` | |
| `sdk.sendUseItemOnItem(slot, slot)` | |
| `sdk.sendUseItemOnLoc(slot, x, z, id)` | |
| `sdk.sendUseItemOnNpc(slot, index)` | |

### Talking and interfaces

| | |
|---|---|
| `bot.talkTo(npc)` | until a dialogue opens. Has `dialog` |
| `bot.navigateDialog(choices?)` | goes through it: one choice for each page, a number (0 goes on) or a pattern. Pages before the question that a pattern is for are skipped. Without choices it reads on until the end or a question. Fails with `no_dialog`, `no_match`, `needs_choice` |
| `bot.dismissBlockingUI()` | reads away what is in the way, such as news of a level. Leaves questions |
| `bot.waitForDialogClose(timeout?)` | throws if it stays |
| `bot.closeInterface(timeout?)` | closes whatever is open |
| `sdk.getDialog()` | `isOpen`, `isWaiting` (for the server), `text`, `options = { { index, text, componentId } }`, `allComponents`. "Click here to continue" is an option too, so there is a question if there are at least two |
| `sdk.getRecentDialogs()` | the last 20: `{ text = { lines }, tick, interfaceId }`. Kept from the first call on |
| `sdk.sendClickDialog(option?)` | an option by its `index`, or 0 to go on |
| `sdk.clickDialogByText(pattern)` | |
| `sdk.sendCountDialog(number)` | answers "Enter amount" |
| `sdk.getInterface()` | what is open in the middle: `isOpen`, `interfaceId`, `options = { { index, text, componentId } }` |
| `sdk.clickInterfaceOption(option)` | one of those, or a pattern that only one matches |
| `sdk.sendClickInterfaceOption(place)` | by its place, **from 0** |
| `sdk.sendClickComponent(id)` | any button, spells that need no target included |
| `sdk.sendClickComponentWithOption(id, option?, slot?)` | an option of an item in an interface |
| `sdk.sendCloseModal()` | |
| `sdk.sendSetTab(tab)` | 0 combat, 1 skills, 2 quests, 3 backpack, 4 worn, 5 prayer, 6 magic, … |
| `sdk.sendAcceptCharacterDesign()` | the looks of a new character, as they are |
| `sdk.sendRandomizeCharacterDesign()` | or by chance |
| `sdk.sendScreenshot(timeout?)` | draws the screen. Returns the name of the file, in `screenshots/`, or nil and why |

### Chat

| | |
|---|---|
| `sdk.getChat(options?)` | what people said, [messages](#message) newest last. `limit` (50), `types`, `includeSelf` (true) |
| `sdk.getNewChat(options?)` | only what is new since the last call, and from others. The same options |
| `sdk.getChatFrom(name, options?)` | from someone by a part of the name. `limit` |
| `sdk.waitForChat(options?)` | the next message, or nil: `from` (part of a name), `matching` (pattern), `types`, `includeSelf`, `timeout` |
| `sdk.say(text, options?)` | any length, in pieces of up to 80 characters: `maxLen`, `delayTicks`. Returns a list of results |
| `sdk.dm(name, text, options?)` | the same in private |
| `sdk.sendSay(text)` | once. Has `data = { sent, truncated, finalText }` |
| `sdk.sendPrivateMessage(name, text)` | once, in private |
| `sdk.sendCommand(text)` | `"tele 0,50,50,22,18"`, where the world allows it |

Of all that comes in chat, 200 messages are kept. Texts from the game have type 0. What players say comes with stars for bad
language and addresses, as in the original client.

### Bank

| | |
|---|---|
| `bot.openBank(timeout?)` | the nearest booth or banker in sight. Fails with `no_bank_found`, `cant_reach` |
| `bot.closeBank(timeout?)` | |
| `bot.depositItem(item, amount?)` | all that match, if not told how many. Has `requestedAmount`, `amountDeposited`, `partial` |
| `bot.depositAll(except?)` | all but what matches the pattern |
| `bot.withdrawItem(item, amount?, options?)` | 1 if not told, -1 for all. `options.asNote`. Has `amountWithdrawn`, `item` |
| `sdk.isBankOpen()` | |
| `sdk.getBankItems()` | known while it is open |
| `sdk.getBankItem(slot)` | |
| `sdk.findBankItem(pattern)` | |
| `sdk.countBankItems(pattern)` | |
| `sdk.getBankState()` | `isOpen`, `items`, `noteMode` |
| `sdk.sendBankDeposit(slot, amount?)` | asks once, by slot of the backpack; -1 for all |
| `sdk.sendBankWithdraw(slot, amount?)` | asks once, by slot of the bank |

These fail with `bank_not_open`, `item_not_found`, `invalid_amount`, `partial_fill`.

### Shops

| | |
|---|---|
| `bot.openShop(npc?)` | the nearest who trades, if not told who |
| `bot.closeShop(timeout?)` | |
| `bot.buyFromShop(item, amount?)` | has `requestedAmount`, `amountBought`, `partial`, `item`. Fails with `shop_not_open`, `out_of_stock`, `no_inventory_space`, `partial_fill` |
| `bot.sellToShop(item, amount?)` | has `amountSold`, `rejected`. `"all"` for all |
| `sdk.isShopOpen()` | |
| `sdk.getShopItems()` | |
| `sdk.getShopItem(slot)` | |
| `sdk.findShopItem(pattern)` | |
| `sdk.getShopState()` | `isOpen`, `title`, `shopItems`, `playerItems`, with `baseCost`. Prices are up to the server: option 1 of an item asks for it, and the answer comes in chat |
| `sdk.sendShopBuy(slot, amount?)` | asks once for 1, 5 or 10 |
| `sdk.sendShopSell(slot, amount?)` | the same |
| `sdk.sendCloseShop()` | |

### Trades

| | |
|---|---|
| `bot.give(player, items, timeout?)` | hands over a list of `{ item, amount }` where trades are gifts (`--dealer`) |
| `bot.buyFromClerk(item, amount)` | buys from the `--dealer` |
| `bot.trade(player, options?)` | a whole trade. Options are below. Has `partner`, `gave`, `received`, `possiblyDropped`. Fails with `player_not_found`, `no_response`, `busy`, `declined`, `offer_failed`, `want_not_met`, `no_space` |
| `bot.serveTrades(options?)` | trades with whoever asks. Has `trades`, a list of what `bot.trade` returns, and `reason`: `until`, `max_trades` or `timeout` |
| `bot.tradeWith(player, timeout?, options?)` | asks, or accepts that the other asked, and waits for it to open. `options.retryOnBusy` |
| `bot.offerItem(item, amount?)` | -1 for all. Has `amountOffered` |
| `bot.offerTradeItems(items)` | several: `{ { item = pattern, amount = 5 } }` |
| `bot.acceptTrade(timeout?)` | one screen, until the other does so too. There are two |
| `bot.declineTrade()` | |
| `sdk.getTradeState()` | `isOpen`, `screen` (`"offer"` or `"confirm"`), `partner`, `myOffer`, `theirOffer`, `myAccepted`, `partnerAccepted` |
| `sdk.waitForTradeRequest(options?)` | who asks for a trade, or nil. `from`, `timeout` |
| `sdk.sendTradeRequest(index)` | |
| `sdk.sendOfferItem(slot, amount?)` | |
| `sdk.sendRetractItem(slot, amount?)` | |
| `sdk.sendAcceptTrade()` | |
| `sdk.sendDeclineTrade()` | |

Options of `bot.trade`: `give` and `want`, lists of `{ item, amount }`; `accept(theirOffer)`, which
decides instead of `want`; `timeout` (60000), `requestTimeout` (30000), `rejectAfterMs`, `retryOnBusy`. The
offer is looked at again on the last screen before accepting for good.
Options of `bot.serveTrades`: `from` (a pattern for names), `give`, `want`, `accept`, `rejectAfterMs`,
`onTrade(result)`, `maxTrades`, `tradeTimeout`, `timeout` (600000), and `["until"]`, a function that ends it
(`until` is a word of Lua, so it needs the brackets).

### Fighting

| | |
|---|---|
| `bot.attack(target, timeout?)` | an NPC or, if there is none of that name, a player; until they fight. Rather one that nobody else fights. Has `targetType`. Fails with `npc_not_found`, `no_attack_option`, `out_of_reach`, `already_in_combat`, `not_attackable`, `died` |
| `bot.attackNpc(npc, timeout?)` | NPCs only |
| `bot.attackPlayer(player, timeout?)` | players only |
| `bot.castSpell(target, spell, timeout?)` | once, from where one stands if possible, and without going around walls. `spell` is a number or a name. Has `hit`, `xpGained`, `targetType`. Fails with `no_runes`, `level_too_low`, `unknown_spell`, `not_attackable`, `out_of_reach` |
| `bot.castSpellOnPlayer(player, spell, timeout?)` | players only |
| `Spells` | numbers by name: `Spells.WIND_STRIKE`, `Spells.HIGH_ALCHEMY`, `Spells.LUMBRIDGE_TELEPORT`, … |
| `sdk.sendSpellOnTarget(target, spell)` | NPC or player, as found |
| `sdk.sendSpellOnNpc(index, spell)` | |
| `sdk.sendSpellOnPlayer(index, spell)` | |
| `sdk.sendSpellOnItem(slot, spell)` | |
| `sdk.sendSpellOnGroundItem(x, z, id, spell)` | |
| `sdk.sendSpellOnLoc(x, z, id, spell)` | |
| `sdk.getCombatStyle()` | `currentStyle`, `weaponName`, `styles = { { index, name, type, trainsSkills, damageType } }`, `tabInterfaceId`, `known` |
| `sdk.sendSetCombatStyle(style)` | by `index`, or by name or type: `"Aggressive"` |
| `sdk.sendSpecialAttack(on?)` | switches it, if that changes anything. Fails with `no_special`, `no_energy` |
| `sdk.getCombatEvents()` | the last 50 hits, from the first call on: `type` (`damage_taken`, `damage_dealt`, `kill`), `damage`, `tick`, `sourceType`, `sourceIndex`, `targetType`, `targetIndex` |

### Prayer

Prayers go by name, or by number from 0 in this order: `thick_skin`, `burst_of_strength`,
`clarity_of_thought`, `rock_skin`, `superhuman_strength`, `improved_reflexes`, `rapid_restore`,
`rapid_heal`, `protect_items`, `steel_skin`, `ultimate_strength`, `incredible_reflexes`,
`protect_from_magic`, `protect_from_missiles`, `protect_from_melee`.

| | |
|---|---|
| `bot.activatePrayer(prayer)` | fails with `level_too_low`, `no_prayer_points`, `already_active`, `invalid_prayer` |
| `bot.deactivatePrayer(prayer)` | fails with `already_inactive`, `invalid_prayer` |
| `bot.deactivateAllPrayers()` | |
| `sdk.isPrayerActive(prayer)` | |
| `sdk.getActivePrayers()` | names |
| `sdk.getPrayerState()` | `prayerPoints`, `prayerLevel`, `activePrayers` (by name, and as a list from 1) |
| `sdk.sendTogglePrayer(prayer)` | |

### Crafts

They make one if not told how many, and have `xpGained` and, if they make something, `product` and
`made`. A level gained on the way does not stop them. If they made fewer than asked for, that is a success
with a smaller `made`. All fail with `level_too_low`, or `refused` for what else the game says, which is in
`message`.

| | |
|---|---|
| `bot.chopTree(tree?)` | has `logs`. Fails with `rejected` if someone else felled it, `inventory_full` |
| `bot.burnLogs(logs?)` | needs a tinderbox. Fails with `cant_light` where there is no room |
| `bot.mineRock(rock?, options?)` | `"copper"`, `"coal"`, … or one of `sdk.findRocks`, else the nearest. Has `ore`, `oresMined`. Fails with `loc_not_found`, `inventory_full`, `rejected` if someone was faster |
| `bot.fletchLogs(product?, amount?)` | `"arrow shaft"`, `"short bow"`, `"oak long"`. Needs a knife |
| `bot.craftLeather(product?, amount?)` | `"gloves"`, `"boots"`, `"body"`, `"hard"`, … Has `itemsCrafted`. Fails with `no_needle`, `no_thread`, `no_leather` |
| `bot.smithAtAnvil(product?, options?)` | `"dagger"` if not told, or its place from 0. `barPattern`, `amount`, `timeout`. Has `itemsSmithed`. Fails with `no_hammer`, `no_bars`, `no_anvil` |
| `bot.craftJewelry(options?)` | `product` (`"ring"`, `"necklace"`, `"amulet"`, or a symbol of silver), `gem`, `barPattern`, `amount`, `timeout`. Fails with `no_bar`, `no_mould`, `no_gem`, `no_furnace` |
| `bot.enchantItem(item, level, options?)` | 1 sapphire, 2 emerald, 3 ruby, 4 diamond, 5 dragonstone |
| `bot.stringAmulet(amulet?, options?)` | fails with `no_amulet`, `no_string` |
| `bot.pickpocketNpc(npc)` | once. Fails with `stunned`: wait some seconds |
| `bot.waitForSkillLevel(name, level, timeout?)` | returns the skill, or throws |

### Waiting

| | |
|---|---|
| `sdk.waitForTicks(n?)` | returns the state |
| `sdk.sendWait(n?)` | the same, with a result |
| `sdk.waitForCondition(f, timeout?)` | until `f(state)` is true. Returns the state, or throws after 30000 or `timeout` |
| `sdk.waitForStateUpdate()` | one tick. `sdk.waitForStateChange()` is the same |
| `sdk.onStateUpdate(f)` | calls `f(state)` every tick. Returns a function that ends it |
| `spawn(f, ...)` | runs `f` on the side: `{ cancel(), isDone() }` |
| `on(event, f)` | see [How scripts run](#how-scripts-run) |

### Random events

See [above](#random-events).

| | |
|---|---|
| `sdk.setRandomEvents(options)` | `false` leaves them to the script, `true` does not. In a table, `lamp` is a skill for wishes or `false`, and other events by name with `false` are left alone |
| `sdk.getRandomEvent()` | the name of the one going on, or nil |

### Other bots

| | |
|---|---|
| `bots.name` | of this one |
| `bots.list()` | names of all in the process |
| `bots.send(name, value)` | nil as name for all others. Returns how many get it, at their next tick |
| `bots.receive(timeout?, accept?)` | the oldest `{ from, message }` that `accept(mail)` likes, or nil |
| `bots.get(key)` | a value that all share |
| `bots.set(key, value)` | |
| `bots.claim(key, value, was?)` | sets it if it still is `was`. Returns whether |

### The rest

| | |
|---|---|
| `print(...)` | to standard output, or the log of the bot |
| `bot.setStatus(text?)` | what the script is up to and why, for whoever looks on: `"Mining iron for the smith, 12 to go"`. One line of up to 120 letters. It stays until it is set again, or the script ends |
| `show(value)` | writes out any value as text |
| `re(text, flags?)` | a pattern that minds case |
| `sdk.logout()` | |

### What things have

#### Player

`name index combatLevel hp maxHp healthPercent isDead x z level runEnergy runWeight moving inCombat animId
spotanimId lifeId respawnCount lastDeathTick`, and `combat = { inCombat, targetType, targetIndex,
lastDamageTick }`. `worldX` and `worldZ` are the same as `x` and `z`. `level` is the floor, 0 on the ground.

#### NPC

`kind` ("npc") `index id name combatLevel size x z distance reachable hp maxHp healthPercent inCombat
targetType targetIndex lastCombatTick animId spotanimId options optionsWithIndex`. `index` is this one,
`id` its type. `hp`, `maxHp` and `healthPercent` are nil until it was hurt. `options` are texts,
`optionsWithIndex` have `text` and `opIndex`, the number to use.

#### Other player

`kind` ("player") `index name combatLevel x z distance reachable hp maxHp healthPercent inCombat
combatTargetType combatTargetIndex weaponId weaponName headicons animId spotanimId`

#### Loc

`id name x z level shape angle distance reachable options optionsWithIndex`

#### Item

`slot id name count optionsWithIndex`

#### Item on the ground

`id name count x z distance reachable optionsWithIndex`

#### Skill

`name level baseLevel experience`. `level` goes up and down with potions and the like.

#### Message

`type text sender tick fromSelf observationId`. Types: 0 game, 1 staff, 2 public, 3 private, 4 trade
request, 5 friends, 6 sent in private, 7 private from staff, 8 duel request. Numbers of `observationId` go
up by one with every message.

#### State

Every part is looked up when you first use it, so a state costs nothing by itself.

`tick player skills inventory equipment nearbyNpcs nearbyPlayers nearbyLocs groundItems gameMessages
dialog recentDialogs interface shop bank trade modalOpen modalInterface combatStyle combatEvents prayers
isSkulled autoRetaliateEnabled specialEnergy` (0 to 100) `specialActive inGame revision`, and
`opFeedback = { mapFlagUnsetCount, lastMapFlagUnsetTick, opRejectedCount, lastOpRejectedTick }`, which
tells how often the server stopped a walk, and how often it did so while standing still: a hint that it
refused something without a word.

## Coming from rs-sdk

Names, arguments and results are those of [rs-sdk](https://github.com/MaxBittker/rs-sdk), so its
TypeScript carries over line by line:

| TypeScript | Lua |
|---|---|
| `await bot.walkTo(3222, 3218)` | `bot.walkTo(3222, 3218)` |
| `/^oak$/i`, `/Oak/` | `"^oak$"`, `re("Oak")` |
| `sdk.getInventory().length` | `#sdk.getInventory()` |
| `null`, `undefined` | `nil` |
| `list[0]`, `for (const x of list)` | `list[1]`, `for _, x in ipairs(list) do` |
| `try { await f() } catch {}` | `local ok, why = pcall(f)` |

What differs:

- **Lists count from 1.** Slots, tabs and combat styles still count from 0, as they are numbers of the game.
- Strings are regular expressions everywhere, also in trades. `(`, `.` and the like need a `\\`.
- A tick takes 600 ms, not 300. Chat takes 80 characters at a time.
- `sdk.sendScreenshot` returns the name of a file.
- Rocks have no ores in their names; see `sdk.findRocks`.
- `shopConfig`, `buyPrice` and `sellPrice` of shops are not known.
- This game has no Grand Exchange, so there is nothing named after it or the market, and `state.ge` is nil.

A script runs inside of the client, and only while it is in the game. What rs-sdk has for its connection is
there so that scripts run as they are. These do nothing: `sdk.connect()`, `sdk.disconnect()`,
`sdk.launchBrowser()`, `sdk.waitForConnection()`, `sdk.waitForBotConnection()`,
`sdk.onConnectionStateChange()`. These tell that all is well: `sdk.isConnected()`,
`sdk.isAuthenticated()`, `sdk.isBotConnected()`, `sdk.getConnectionState()`, `sdk.getConnectionMode()`,
`sdk.getReconnectAttempt()`, `sdk.getStateReceivedAt()`, `sdk.getStateAge()`, `sdk.checkBotStatus()`,
`sdk.waitForReady()`.
