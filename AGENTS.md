# Working on this repository

Helper bots for Minecraft Bedrock servers, in Rust: one program holds the console, its pages, the game's data and the bots. `README.md` is for players, this file is for whoever changes the code. Which folder holds what is in the README under "Where things are".

## Commands

Run these in the repository's folder, with the newest stable [Rust](https://rustup.rs).

| For | Command | Notes |
|---|---|---|
| Test | `cargo test` | No server needed. The first time it also compiles all packages, which takes minutes. |
| One test file | `cargo test --test reference` | |
| Lint | `cargo clippy --all-targets` | GitHub runs this too, on Windows. |
| Run | `cargo run --release` | The console, at http://localhost:8440. With `-- bot` a single bot, as `config.json` says. Joins a real server. |
| Try on a real server | `node tools/live-test.js --server <server folder>` | After `cargo build --release`. Uses a copy of the server with a new world. See [docs/live-test.md](docs/live-test.md). |
| Build | `powershell -ExecutionPolicy Bypass -File tools\make-app.ps1` | Makes `dist\BotConsole.zip`. 64-bit Windows only. `.github/workflows/windows-program.yml` runs it for pull requests, and makes a release for every change to `main`. |
| The game's data | `npm install --prefix tools`, `node tools/gen-data.js`, `node tools/gen-pictures.js` | Only for a new version of the game. |

Before finishing, run `cargo test` and `cargo clippy`, and report what they printed. They don't join a server, so also run the live test for a change that a server would notice.

## Protected: do not refactor

Change these only when a failing test shows a bug in them, and then change as little as possible. Moving or tidying counts as a change.

| Where | What it does |
|---|---|
| `src/net` | The connection, the handshake, encryption and signing in, and the rule that a Microsoft sign-in never goes to another computer |
| `src/proto` | Reading and writing the game's messages |
| `src/bot/run.rs` | Joining, the 20 ticks a second, and joining again |
| `src/game/world.rs` | Reading the map, and sharing it between bots |
| `tests/reference.json.gz` | Made with the older JavaScript version. It can't be made again just to get a test to pass. |

## Things that go wrong easily

- Several bots share a thread. Nothing in a tick may wait or take long: there are 50 ms for all of the bots on it. A job is a script that waits for the next tick.
- Don't keep a cell borrowed across an `await`. Clippy refuses it.
- The pages, the data and the tactics are built into the program, so a change to them needs a new build.

## Rules

- One slice per branch and pull request.
- No addresses, names, passwords or tokens in the code or tests. Settings come from `config.json` (or the file in `BOT_CONFIG`) and the environment. In tests use `127.0.0.1`, `*.test` or `192.0.2.x`.
- Never open, print or commit `config.json`, `.env`, `auth-cache/`, `sign-in/` or `bots/`.
- New actions check their input, have a time limit, and answer with a result or an error, never silence.
- Tests never join a server.
