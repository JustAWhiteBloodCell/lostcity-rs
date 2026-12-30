# Development

This page is for people who change the code. To play or run a world, start with the [README](../README.md).

## Crates

| Crate | What it does |
| --- | --- |
| `lc-io` | Buffers, ciphers and archives |
| `lc-cache` | Reads the game files. All sessions share one copy |
| `lc-client` | One client session. Takes bytes and time, returns bytes and events; has no sockets, threads or drawing |
| `lc-net` | Connects many sessions on one thread, and downloads the game files |
| `lc-render` | Draws models and landscape in software |
| `lc-view` | The game's screen, mouse and keyboard for any session |
| `lc-script` | Runs Lua scripts that play sessions |
| `lc-sound` | Sound effects and music |
| `lc-server` | The game world: runs RuneScript, players, creatures and combat; has no sockets or save files |
| `lc-serve` | Connections, accounts, friends, logs, the database and the website |
| `lc-cli` | The `lc` command |

## Build options

The default build includes everything. To leave parts out, turn off the default features and name the ones you want:

| Feature | What it adds | What it needs |
| --- | --- | --- |
| `window` | `lc play` | |
| `sound` | Sound in the window. Includes `window` | `libasound2-dev` on Linux |
| `server` | `lc serve` | A C compiler |

For example, this builds a client without sound or server:

```sh
cargo build --release --no-default-features --features window
```

With no features at all, `lc` can still run bots, on a machine without a display.

## Tests

The tests compare our results with thousands that were recorded from the original. Record the server's answers once,
then run the tests:

```sh
harness/setup.sh
harness/world.sh build
harness/answers.sh
cargo test --workspace
```

The other checks play the game. They need a release build and a world on the default ports. `harness/world.sh start`
runs the original server there, and `lc serve .harness/engine --ephemeral` runs ours. Only one can use the ports at a
time.

| Command | What it checks |
| --- | --- |
| `lc check [PART]` | Talking, trading, walking and reconnecting |
| `lc run scripts/tour.lua NAME NAME` | The scripting API, and messages between bots |
| `lc run scripts/goods.lua NAME NAME` | Banks, shops, trade, food and equipment |
| `lc run scripts/crafts.lua NAME...` | Skills, fighting, prayer and chat. Up to five characters share the work |
| `lc run scripts/random.lua NAME...` | Random events |
| `harness/mcp.py` | `lc mcp`, used the way an agent does |
| `harness/scenes.sh DIR` | Our pictures against the original client's |
| `harness/same.sh` | That redrawing only what changed gives the same picture as redrawing everything |
| `lc swarm 1500` | Memory and processor use of many sessions |

`harness/scenes.sh` prints how many pixels differ in each part of the screen, and leaves the pictures in `DIR`. Expect
0 everywhere except the scene, the map and turning figures. Those contain creatures and water that move on their own.

## Performance

We measured these on a two-core machine that was also doing other work, so treat them as rough.

| What ran | Memory | Processor |
| --- | --- | --- |
| 1,500 wandering sessions | 63 KiB per session | 6% of one core |
| 500 Lua bots in one crowded place | 215 to 290 KiB per bot | 18 to 52 µs per bot and tick |
| 1,500 Lua bots walking between cities | 286 to 365 KiB per bot | 6 to 10% of one core |
| A window showing one of three sessions | 73 MB | 9% of one core |
| The server with 1,500 players | 167 MB | 13% of one core |

A game tick is 600 ms. A bot costs 18 µs per tick when idle, 34 µs when it searches for a tree and an NPC every tick,
and 52 µs when it also walks.
