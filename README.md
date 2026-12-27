# lostcity-rs

The [LostCity](https://github.com/LostCityRS) client (revision 289) in Rust. One process runs as many
sessions as you like, and drawing them is optional.

    harness/setup.sh                        # the original client and engine, to compare with
    harness/world.sh start                  # a private world on 127.0.0.1
    cargo run --release -- play             # a window with the title screen to log in on
    cargo run --release -- play me my_alt   # the same, with these logged in; F1 to F12 choose which to play

`play` keeps every session in the game and draws the one you look at. The first F key that is not taken yet
opens another title screen. For another world, use `--host`,
`--web` and `--game`, and give the password in `LC_PASSWORD`. Without a display,
`cargo build --release --no-default-features` leaves the window out. `--mute` leaves out the sound, and so does
building with `--no-default-features --features window`; on Linux, sound takes `libasound2-dev` to build. Music needs
the instruments that the world's web server has for the original client.

| Crate | What it is |
| --- | --- |
| `lc-io` | Buffers, ciphers, archives |
| `lc-cache` | Game files. One copy serves every session |
| `lc-client` | A session: bytes and time go in, bytes and events come out. No sockets, threads or drawing |
| `lc-net` | One thread that connects many sessions, and downloads |
| `lc-render` | Software renderer for models and landscape |
| `lc-view` | The original screen, mouse and keyboard, for any session |
| `lc-script` | Lua scripts that play sessions. [docs/scripting.md](docs/scripting.md) is the guide, with the whole API |
| `lc-sound` | Sound effects, the same as the original's to the last sample, and music |
| `lc-cli` | The `lc` command: `play`, `run`, `mcp`, `check`, `swarm`, `shot` |

## Checking it

    cargo test --workspace                  # includes thousands of results recorded from the original
    lc check                                # plays: talks, trades items, walks, reconnects
    lc run scripts/tour.lua NAME NAME       # tries what scripts can do, and that bots can talk
    lc run scripts/goods.lua NAME NAME      # bank, shop, trade, food and equipment
    lc run scripts/crafts.lua NAME...       # crafts, fighting, prayer, chat; up to 5 names share the work
    harness/mcp.py                          # uses `lc mcp` as an agent would
    harness/scenes.sh DIR                   # plays the same scenes with both clients, compares pictures
    harness/same.sh                         # whether frames that leave out what stayed the same are right
    lc swarm 1500                           # what many sessions cost

`harness/scenes.sh` reports differing pixels for each part of the screen. Everything but the scene, the
map and turning figures should report 0; those have creatures and water that move on their own. The
pictures it leaves behind show where they differ.

1,500 wandering sessions took 77 KiB each and 8% of one core. 500 bots that ran Lua in one crowded place
took 215 to 290 KiB each, and per bot and game tick 18 us when idle, 34 us when searching for a tree and
an NPC every tick, and 52 us when walking about and searching; 1,500 of the latter took 58 us. 1,500 bots
walking from city to city took 25 to 41 us and 286 to 365 KiB, by how crowded it was: 6 to 10% of one core. A window showing one of three
sessions took about 73 MB and 9% of one core: it only draws what changed, 1.4 to 1.5 ms per frame with a still
camera.

## Not ported

- The filter for bad language.
- What the original reports or does against bots: mouse, camera and focus tracking, and its random
  drifting of the camera, the map and the map's symbols.
- The debug commands of the client itself, such as `::fps`.
- The server.
