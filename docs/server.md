# Running a world

`lc serve DIR` runs a world of revision 289. DIR is the folder of the original server,
[Engine-TS](https://github.com/LostCityRS/Engine-TS), and everything in it stays as it is: the settings, the
saves, the database and the content. Stop the one and start the other, in either direction, and nobody has
lost anything.

    lc serve engine                 # the world, by the settings in engine/data/config/world.json
    lc serve engine setup           # a page to change the settings on first, on port 8898
    lc serve engine --ephemeral     # a world for tests, which is forgotten when it ends

What the game is made of is still RuneScript: quests, shops, skills and fights are the scripts of the content.
The server runs them as the original's build compiles them, so that build is still needed, once and after each change
of the content:

    cd engine && npm install && npm run build

What was TypeScript in the original is Rust here: the interpreter of the scripts, walking, who sees what, the
connections, the accounts.

## For tests

With `--ephemeral`, accounts, saves, friends and logs are only in the memory of this one process. A world starts without any, lets
anybody log in with a new name and password, and forgets everything when it ends, however that happens. The database
and the saves in the folder are neither read nor changed. The world brings its own login, friend and logger servers
on ports of their own, so it can run next to others from the same folder, such as the real one:

    lc --web 0 --game 0 serve engine --ephemeral

`--web` and `--game` replace the ports of the settings for this once. With 0, the system picks free ones, and
the world prints them. Then, for example:

    lc --web 41903 --game 34355 check
    lc --web 41903 --game 34355 run script.lua somebody

Unless `node.production` is set, everybody may use the test commands, such as `::give coins 100`,
`::tele 0,50,50,22,18`, `::setstat mining 60` and `::speed 60`, which makes ticks ten times as fast
(run scripts with `--tick 60` then).

## The servers behind a world

Accounts, friends across worlds and logs are kept by three servers, which any number of worlds can share. They speak
the same as those of the original, so each part can be from either.

| Part | Port | What it does |
| --- | --- | --- |
| `lc serve DIR login` | 43500 | Accounts, saves, hiscores, bans |
| `lc serve DIR friend` | 45099 | Friends, ignored names, private chat, requests of staff |
| `lc serve DIR logger` | 43501 | Keeps what players did |

`easyStartup` runs them inside the world. Without a login server there are no passwords, and characters are only
files in `data/players`.

**These three listen on every interface and trust whoever connects**, like those of the original. Keep their ports
behind a firewall. They do refuse web pages.

## The database

The settings choose SQLite (`db.sqlite`) or MySQL. The tables are those of the original, made from the files in
its `prisma` folder and noted where Prisma notes them, so that its tools work with either. A file of SQLite is made
and brought up to date by itself. MySQL waits to be asked:

    lc serve engine migrate

## What differs from the original

- The website only gives out `data/pack`, not all of `data`, where the key, the settings and the saves are.
- The map editor, the content and the settings are only for computers in the same network.
- Saves are replaced in one go, so that a crash cannot leave half of one. A save that is damaged or older than the
  one that is there is kept as `NAME.sav.rejected`.
- Nothing is built. `::reload` loads what the original's build made, and the files are not watched.
- The numbers at `/prometheus` are those of the game, without those about Node.
- A world that ends while the login server is away waits a minute for it. Then it puts the last saves next to the others
  as `NAME.sav.unsent`. Rename them to `NAME.sav` to use them.
- Only as many passwords are checked at once as there are processors; others wait in line.
- A friend server that comes back hears from its worlds who is on.
- Names that have no letter or digit are turned away.

## What it costs

An empty world took 107 MB. With 1,500 wandering players it was 167 MB and 13% of one core, and a tick took 114 ms on
average, on a machine with two cores that were busy with other work too.
