# Scripting

Scripts are Lua 5.4. They play a character without drawing anything:

    lc run scripts/tour.lua NAME...     # one script, any number of characters
    lc mcp                              # lets an agent start bots and run Lua in them

Names, arguments and results are those of [rs-sdk](https://github.com/MaxBittker/rs-sdk), so its
TypeScript carries over line by line: `await bot.walkTo(3222, 3218)` becomes `bot.walkTo(3222, 3218)`.
What is not here yet is listed at the end.

## How scripts run

The server moves the game on in ticks of about 600 ms. A script runs until it waits, and goes on
after a tick. Everything that takes time waits by itself, and so do these:

    sdk.waitForTicks(n)
    sdk.waitForCondition(function(state) return state.player.hp > 5 end, timeout)   -- error if too late

- Timeouts are in milliseconds.
- `spawn(f, ...)` runs a function on the side. It returns `{ cancel(), isDone() }`.
- `on(event, f)` calls `f` when something happens, and may wait too. It returns a function that stops
  it. Events: `chat` (message), `mail` (from other bots), `stat` (skill number), `inventory`
  (component), `interfaces`, `scene` (new surroundings).
- A program ends when its main part does, even if something runs on the side.
- Running for a second without waiting is an error, as other bots wait for it.
- There is no access to files, processes or the network: no `io`, `os` or `require`.
- `print(...)` prints, and `show(value)` writes out a table.

## Results

What acts returns `{ success, message, reason }`. `reason` is for programs: `no_match`, `no_option`,
`cant_reach`, `too_far`, `timeout`, `stuck`, `died`, `not_available`. Check `success`: nothing throws
because the game said no. For `sdk.send...`, success means that the request was sent, not that the
server did it; for `bot...`, that it happened.

## Finding things

    sdk.findNearbyNpc("goblin")                             -- the best one, or nil
    sdk.findNearbyNpcs("goblin")                            -- all, nearest first
    sdk.getNearbyNpcs()                                     -- everything, nearest first
    sdk.findNearbyLoc("tree", { withOption = "chop", reachable = true })

The same for `Loc` (trees, doors, booths), `GroundItem(s)` (without `Nearby`) and, except for finding
all, `NearbyPlayer`. A pattern is a regular expression that ignores case (`"^oak$"`), one with flags
(`re("Oak")`, `re("oak", "i")`), or a function of the name. `find` prefers the shortest name, then what
can be reached, then the nearest.

Use strings when you can. They are looked up in indexes, and results are kept until the next tick, so
that asking again costs nothing. Functions look at every name. As results are shared, do not change
them.

| What | Fields |
|---|---|
| NPC | `index id name combatLevel size x z distance reachable hp maxHp healthPercent inCombat animId spotanimId optionsWithIndex` |
| player | `index name combatLevel headicons x z distance reachable hp maxHp healthPercent inCombat animId spotanimId` |
| loc | `id name x z level shape angle distance reachable optionsWithIndex` |
| ground item | `id name count x z distance reachable` |
| item | `slot id name count optionsWithIndex` |

`hp` is nil until the server has shown it. Options are `{ text, opIndex }`.

## Yourself

    sdk.getPlayer()      -- name combatLevel hp maxHp isDead x z level runEnergy runWeight moving inCombat animId
    sdk.getSkills() getSkill(name) getSkillXp(name)          -- name level baseLevel experience
    sdk.getInventory() getInventoryItem(slot) findInventoryItem(pattern) countInventoryItems(pattern)
    sdk.getEquipment() getEquipmentItem(slot) findEquipmentItem(pattern)
    sdk.getDialog()      -- isOpen isWaiting text options = { { index, text, componentId } }
    sdk.getChat({ limit })                                   -- type text sender tick fromSelf
    sdk.getTick()
    sdk.getState()       -- all of it: tick player skills inventory equipment nearbyNpcs nearbyPlayers
                         -- nearbyLocs groundItems gameMessages dialog modalInterface

Chat types: 0 game, 1 staff, 2 public, 3 private, 4 trade request, 5 friends, 6 sent, 7 private staff,
8 duel request. Slots count from 0.

## Doing whole jobs

    bot.skipTutorial()                          -- new characters can do little before this
    bot.walkTo(x, z, tolerance, { timeout })    -- any distance on the same level, through doors and gates
    bot.openDoor(door)                          -- the nearest one without a door given
    bot.talkTo(npc)                             -- result.dialog
    bot.interactNpc(npc, option)                -- option by number, or pattern such as "attack"
    bot.interactLoc(loc, option)
    bot.pickupItem(item)
    bot.dropItem(item, amount)
    bot.chopTree(tree)
    bot.waitForIdle(timeout)
    bot.waitForInventoryItem(pattern, timeout)

Targets are patterns, or what a search returned.

`walkTo` arrives within `tolerance` tiles (3 if not given). It leaves doors that do not open alone for a
while and looks for another way. Its `reason`, if it fails, is `cant_reach` (no way, or it only gets
near), `stuck`, `timeout`, `died` or `too_far`. Without a `timeout` it has as long as the way takes.

    sdk.findPath(x, z, most)    -- { success, waypoints, reachedDestination }, without walking

The way is looked up in a map of the whole world, which all bots of a process share and which loads in
about a second when first asked for. It knows the world as it is at the start: what players or quests
change on the way is found out by walking there. From another floor or a cellar `walkTo` looks for the
nearest stairs down or up if there is no way otherwise; going to a floor above is for the script, with
`interactLoc`.

The world tests who plays now and then: someone turns up and wants to be talked to. Left alone, they
send the character to some far place, cellars included, so a script that runs for hours should
look for NPCs that call its name in `sdk.getChat()`.

## Things

    bot.openBank() bot.closeBank()              -- the nearest booth or banker in sight
    bot.depositItem(item, amount)               -- all without an amount
    bot.depositAll(except)                      -- all that is carried, but what matches the pattern
    bot.withdrawItem(item, amount, { asNote })  -- one without an amount, -1 for all
    sdk.isBankOpen() sdk.getBankItems() sdk.findBankItem(pattern) sdk.countBankItems(pattern)

    bot.openShop(npc) bot.closeShop()           -- the nearest who trades
    bot.buyFromShop(item, amount) bot.sellToShop(item, amount)
    sdk.isShopOpen() sdk.getShopItems() sdk.findShopItem(pattern)

    bot.tradeWith(player, timeout)              -- both ask, by this
    bot.offerItem(item, amount)
    bot.acceptTrade(timeout)                    -- once for the offers, once more to confirm
    bot.declineTrade()
    sdk.getTradeState()                         -- isOpen screen partner myOffer theirOffer myAccepted partnerAccepted

    bot.equipItem(item) bot.unequipItem(item) bot.eatFood(item)
    bot.useItemOnLoc(item, loc) bot.useItemOnNpc(item, npc) bot.burnLogs(logs)
    bot.attackNpc(npc, timeout)                 -- until they fight
    sdk.getPrayerState() sdk.sendTogglePrayer("thick_skin")

Those that move an amount tell `requestedAmount` and what became of it, such as `amountDeposited`, and
succeed only if all of it moved. `scripts/goods.lua` shows them all at work.

## Single requests

    sdk.sendWalk(x, z, running)
    sdk.sendInteractNpc(index, option) sendTalkToNpc(index) sendInteractPlayer(index, option)
    sdk.sendInteractLoc(x, z, id, option) sendPickup(x, z, id)
    sdk.sendUseItem(slot, option) sendUseEquipmentItem(slot, option) sendDropItem(slot)
    sdk.sendUseItemOnItem(slot, slot) sendUseItemOnLoc(slot, x, z, id) sendUseItemOnNpc(slot, index)
    sdk.sendSpellOnNpc(index, spell) sendSpellOnPlayer(index, spell) sendSpellOnItem(slot, spell)
    sdk.sendSpellOnGroundItem(x, z, id, spell) sendSpellOnLoc(x, z, id, spell)
    sdk.sendClickDialog(option)                 -- 0 or nothing to continue
    sdk.clickDialogByText(pattern) sendCountDialog(number)
    sdk.sendClickComponent(id) sendClickComponentWithOption(id, option, slot)
    sdk.sendCloseModal() sendSetTab(tab) sendAcceptCharacterDesign()
    sdk.sendSay(text) sendPrivateMessage(name, text)
    sdk.sendCommand(text)                       -- "tele 0,50,50,22,18", where the world allows it
    sdk.logout()

Components and spells have the numbers of revision 289, which differ from those in rs-sdk.

## Bots together

Bots in one process can talk, without the server knowing. Values are copied: anything but functions.

    bots.name                                   -- of this one
    bots.list()                                 -- names of all
    bots.send(name, value)                      -- nil as name for all others; returns how many get it
    bots.receive(timeout, accept)               -- { from, message }, or nil; accept(mail) may refuse
    bots.set(key, value) bots.get(key)          -- shared by all at once
    bots.claim(key, value, was)                 -- sets it if it still is `was` (nil: unset); returns whether

`claim` is how bots agree: `if bots.claim("tree " .. x .. "," .. z, bots.name) then ... end`

## Agents

`lc mcp` speaks the Model Context Protocol on standard input and output. To connect Claude Code:

    claude mcp add lostcity -- /path/to/lc --cache /path/to/.harness/cache mcp

Put `--host`, `--web` and `--game` before `mcp` for another world than the private one. Its tools:
`scripting_guide` (this text), `start_bot`, `list_bots`, `run_lua`, `read_log`, `stop_scripts`,
`screenshot` and `stop_bot`. Bots started this way share one process, so they can talk.

A way of working: try calls one by one with `run_lua`, define functions as globals, then `spawn` a
loop and watch it with `read_log` and `screenshot`.

## Not here yet

From rs-sdk: combat styles, spells as whole jobs, serving trades, and the crafting jobs. Its Grand
Exchange does not exist in this game.
