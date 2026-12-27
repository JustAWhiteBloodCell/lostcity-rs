# Many users in one process

`lc host DIR GUIDE` plays the characters of any number of users in one process, and lets go of none of them:
it logs in again after the world was away. It does nothing by itself. A *keeper* connects to
`DIR/control.sock` and tells it who plays and which script; the user's agent connects to
`DIR/USER/play.sock`, which speaks the Model Context Protocol and only knows that user's characters:

    claude mcp add game -- lc relay DIR/USER/play.sock

GUIDE is the text that agents get from `scripting_guide`. `crates/cli/src/host.rs` lists the messages.

    lc --rs-sdk --tick 300 --dealer theclerk --web 8888 --game 43594 --cache DIR host DIR GUIDE

- Every character has one script, which starts from the top after a crash of the world or when its user
  lets go of it. `bots`, `shared` and `use` only reach the characters of the same user.
- A script may take 0.3 s without waiting and 32 MB. One that hangs the process all the same is named in
  `DIR/froze`, and the process ends, to be started again.
- `--rs-sdk` is for worlds of [rs-sdk](https://github.com/MaxBittker/rs-sdk): levels, chat of 400 letters
  and from the whole world, and types that depend on a variable.
- `--dealer` is for worlds where trades are gifts, except with this one character.
