# lostcity-rs

A RuneScape client and server for the game as it was on 17 January 2005, written in Rust. It is a port of
[LostCity](https://github.com/LostCityRS), which recreates that version (revision 289) in TypeScript.

![The client in Varrock square, with a group of bots around the fountain](docs/play.png)

You can use it to:

- **Play** several characters in one window and switch between them with the function keys.
- **Run a world.** The server uses the same content, database and saves as LostCity's, so you can switch between
  the two without converting anything.
- **Write bots** in Lua, or let an AI agent write and run them. Bots don't draw anything, so one process can run
  hundreds.

Each part also works with the original: the client can join a LostCity world, and the original client can join ours.

## Quick start

You need 64-bit Linux on x86, [Rust](https://rustup.rs), Git, curl, a C compiler and the ALSA headers. On Debian
or Ubuntu, this installs everything except Rust:

```sh
sudo apt install build-essential git curl xz-utils libasound2-dev
```

1. Download LostCity's engine and content, then build the content. This also downloads a private copy of Node.js,
   which the content compiler needs. Everything goes into `.harness/`.

   ```sh
   harness/setup.sh
   harness/world.sh build
   ```

2. Build the `lc` command. The first build takes several minutes.

   ```sh
   cargo build --release
   ```

3. Start a world. With `--ephemeral`, it keeps accounts and saves in memory and forgets them when you stop it.

   ```sh
   target/release/lc serve .harness/engine --ephemeral
   ```

4. In a second terminal, open the client and log in with any name and password. The world creates the account.

   ```sh
   target/release/lc play
   ```

The examples below shorten `target/release/lc` to `lc`.

## Play

To log characters in as the window opens, name them. They all use the password in `LC_PASSWORD`:

```sh
LC_PASSWORD=secret lc play anna ben
```

Press F1 to F12 to switch characters. The first unused key opens another title screen, where you can log in one
more. The characters you aren't looking at stay in the game.

To join a world somewhere else, give its address and ports before the command:

```sh
lc --host world.example.com --web 80 --game 43594 play
```

To turn off the sound, add `--mute`.

As in the original, the client reports your mouse, camera and window focus to the world, which records them if you are
reported for cheating. Bots have none of these and send nothing.

You can type these commands into the chat:

| Command | What it does |
| --- | --- |
| `::fpson`, `::fpsoff` | Shows or hides the frame rate and memory use |
| `::fps 20` | Limits the frame rate, up to 50 |
| `::lag` | Prints timing details to the terminal. Admins only |
| `::clientdrop` | Drops the connection to test reconnecting. Admins only |
| `::prefetchmusic` | Downloads all music. Admins only |

## Run a world

To keep accounts and saves, leave out `--ephemeral`:

```sh
lc serve .harness/engine
```

The world then uses the settings, database and saves in that folder. If you already run LostCity, stop it and give
the path of its engine folder instead.

[Running a world](docs/server.md) covers settings, SQLite and MySQL, several linked worlds, and the differences
from the original server.

## Write a bot

This script takes a new character out of the tutorial and chops trees until it has some logs. Save it as `hello.lua`:

```lua
bot.skipTutorial()

local result
repeat
    result = bot.chopTree()    -- walks to a tree and chops; fails if someone else fells it first
until result.success

print(result.message)
```

Then run it with a name for each character that should play it:

```sh
lc run hello.lua anna ben
```

[Writing scripts](docs/scripting.md) is a guide with recipes and the full API, and [`scripts/`](scripts) has longer
examples.

### Let an agent do it

`lc mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Through it, an agent can log
characters in, run Lua in them, read their logs and take screenshots. To add it to Claude Code, run this in the
repository:

```sh
claude mcp add lostcity -- "$PWD/target/release/lc" --cache "$PWD/.harness/cache" mcp
```

To run bots for many users in one process, see [Hosting](docs/host.md).

## What's missing

- **The content compiler.** Quests, shops and skills are RuneScript, which our server runs but can't compile. You
  need Node.js and LostCity's build whenever you change the content.
- **The idle timer.** The original logs you out after 90 seconds without input. Ours doesn't, so that characters you
  aren't playing stay in the game.
- **Checks against modified clients.** The original sends counters that show whether its code was changed. Ours doesn't.
  LostCity's server ignores them.

## Contributing

[Development](docs/development.md) describes the crates, build options, tests and performance measurements.

## License and credits

This project is a direct derivative of [LostCity](https://github.com/LostCityRS), whose authors wrote the original
engine and client, reverse-engineered the protocol and assembled the content. It uses the same [MIT License](LICENSE).

RuneScape and its assets belong to Jagex Ltd, and the license doesn't cover them. This project isn't affiliated with
Jagex or LostCity, and the repository doesn't include the game's files.
