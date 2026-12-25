# Working on this repository

Helper bots for Minecraft Bedrock servers, in Rust: one program holds the console, its pages, the game's data and the bots. `README.md` is for players, this file is for whoever changes the code.

## Commands

Run these in the repository's folder, with the newest stable [Rust](https://rustup.rs).

| For | Command | Notes |
|---|---|---|
| Test | `cargo test` | No server needed. The first time it also compiles all packages, which takes minutes. |
| One test file | `cargo test --test reference` | |
| Make the reference again | `cargo test --release --test reference -- --ignored make_reference` | Only after a change that's meant to alter how blocks, movement or routes work, or for a new version of the game. |
| Lint | `cargo clippy --all-targets` | GitHub runs this too, on Windows. |
| Run | `cargo run --release` | The console, at http://localhost:8440. With `-- bot` a single bot, as `config.json` says. Joins a real server. |
| Try on a real server | `node tools/live-test.js --server <server folder>` | After `cargo build --release`. Uses a copy of the server with a new world. See [docs/live-test.md](docs/live-test.md). |
| Try features with many bots at once | `node tools/trial.js wood,eat --bots 8 --server <server folder>` | After `cargo build --release`. The server says what came of it, and with `--builds` two versions run side by side. See [docs/trials.md](docs/trials.md). |
| Time the bot at its jobs | `node tools/bench.js --server <server folder> --name before` | After `cargo build --release`. Then the same with `--name after`, and `--compare before,after`. See [docs/benchmarks.md](docs/benchmarks.md). |
| Build | `powershell -ExecutionPolicy Bypass -File tools\make-app.ps1` | Makes `dist\BotConsole.zip`, with the version in its name if `BOT_VERSION` is set. 64-bit Windows only. `.github/workflows/windows-program.yml` runs it for pull requests, makes a beta for every change to `dev`, and a release for every change to `main`. |
| What a new version changes | `node tools/compare-protocol.js --latest` | Lists the changes in the messages the bot reads and sends, and where the code for each is. Changes nothing itself. Needs [Node.js](https://nodejs.org). |
| The game's data | `npm install --prefix tools`, `node tools/gen-data.js`, `node tools/gen-pictures.js` | Only for a new version of the game. |
| The 3D library | `npm install --prefix tools`, `node tools/gen-three.js` | Only for a new version of three.js, or when `assets/pages/solid.js` needs more of it. |

Before finishing, run `cargo test` and `cargo clippy`, and report what they printed. They don't join a server, so also run the live test for a change that a server would notice.

## Protected: do not refactor

Change these only when a failing test shows a bug in them, and then change as little as possible. Moving or tidying counts as a change.

| Where | What it does |
|---|---|
| `src/net` | The connection, the handshake, encryption and signing in, and the rule that a Microsoft sign-in never goes to another computer |
| `src/proto` | Reading and writing the game's messages |
| `src/bot/run.rs` | Joining, the 20 ticks a second, and joining again |
| `src/game/world.rs` | Reading the map, and sharing it between bots |
| `tests/reference.json.gz` | The answers that `tests/reference.rs` compares with. Don't make it again just to get a test to pass. |

## Things that go wrong easily

- Several bots share a thread. Nothing in a tick may wait or take long: there are 50 ms for all of the bots on it. A job is a script that waits for the next tick.
- Don't keep a cell borrowed across an `await`. Clippy refuses it.
- The pages, the data and the tactics are built into the program, so a change to them needs a new build.

## Rules

- One slice per branch and pull request. Start from `dev` and open the pull request into `dev`.
- `main` only gets `dev`, once it has been tried in the game. Use a merge commit, not a squash, so the two branches don't drift apart.
- No addresses, names, passwords or tokens in the code or tests. Settings come from `config.json` (or the file in `BOT_CONFIG`) and the environment. In tests use `127.0.0.1`, `*.test` or `192.0.2.x`.
- Never open, print or commit `config.json`, `.env`, `auth-cache/`, `sign-in/` or `bots/`.
- New actions check their input, have a time limit, and answer with a result or an error, never silence.
- Tests never join a server.

## Where things are

| Folder | What's in it |
|---|---|
| `src/net` | The connection: signing in, the handshake, encryption |
| `src/proto` | The game's messages |
| `src/game` | Blocks, items and recipes, and the map as the server sends it |
| `src/path` | Movement and finding routes |
| `src/bot` | A bot: what it senses, decides and does |
| `src/console` | The console: the bots, their queues and the map |
| `assets/pages` | The web pages. `three.js` in it is packed by `tools/gen-three.js`: don't change it by hand. |
| `assets/data` | The game's data, made by `tools/gen-data.js`, and which picture shows which item and each block's colour on the map, made by `tools/gen-pictures.js` |
| `assets/skins` | The ten skins that come with the bots: original drawings, PNGs of 64 by 64 pixels |
| `assets/windows` | The Windows program's icon, and the readme that goes in its zip |
| `tests` | Tests that need more than one part of the code, and their example files |
| `tools` | Scripts for packing the Windows program, making the game's data and trying the bots on a real server |
| `docker` | For running the bots in a container. See [docs/docker.md](docs/docker.md). |
| `docs` | Longer guides |

Each bot runs on one thread and shares nothing with the others but the game's data. A job is written as a plain sequence of steps that wait for the next tick.
