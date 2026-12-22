# Working on this repository

Helper bots for Minecraft Bedrock servers: plain CommonJS JavaScript, no build step to run it. `README.md` is for players, this file is for whoever changes the code. The plan for splitting the code up is in [docs/refactor-plan.md](docs/refactor-plan.md).

## Commands

Run these in the repository's folder, with Node.js 24.

| For | Command | Notes |
|---|---|---|
| Install | `npm ci` | Use this rather than `npm install`, so the protocol packages stay at the versions in `package-lock.json`. |
| Syntax | `npm run check` | Parses every `.js` file. Runs none of them. |
| Test | `npm test` | No server needed. Half a minute to a minute, depending on the PC, most of it in `test/fighting.test.js`. |
| One test file | `node --test test/replay.test.js` | |
| Try on a real server | `node test/live.js --server <server folder>` | About a minute and a half. Uses a copy of the server with a new world. See [docs/live-test.md](docs/live-test.md). |
| Lint | none yet | The style is that of [standard](https://standardjs.com): no semicolons, two spaces, a space before the brackets of a function. |
| Typecheck | none yet | |
| Build | `node build-app.js` | Makes the Windows program in `dist/`. 64-bit Windows only. `.github/workflows/windows-program.yml` runs it for pull requests, and makes a release for every change to `main`. |
| Run | `node console.js` or `node bot.js` | Joins a real server, the one in `config.json`. |

Before finishing, run `npm run check` and `npm test`, and report what they printed. `npm test` doesn't join a server, so also run `test/live.js` for a change that a server would notice.

## Protected: do not refactor

Change these only when a failing test shows a bug in them, and then change as little as possible. Moving or tidying counts as a change.

| Where | What it does |
|---|---|
| `http-signalling.js` | The handshake with 1.26.70 and newer, and the rule that a Microsoft sign-in never goes to another computer |
| `lean.js` | Replaces parts of the library's packing, unpacking and packet reading |
| `bot.js`: `patchInputFlags`, `detectVersion`, `stableId`, `connect` | Version, identity, sign-in and the client's options |
| `bot.js`: `authInput`, `startTicking`, `runTick` | The movement packet, 20 times a second |
| `bot.js`: `requestRespawn`, `sendRespawnAction`, `confirmRespawn`, and the handlers in `connect` for `spawn`, `respawn` and `change_dimension` | Exchanges that the server expects in this order |
| `bot.js`: `shutdown` | Says goodbye first, or the server keeps a ghost of the bot |
| `world.js`: `gameOf`, `onLevelChunk`, `onSubChunk`, `loadSection`, `setState` | Reading the map, and sharing it between bots |
| `inventory.js`: the handlers in the constructor, `move`, `send`, `onResponse`, `finish` | Inventory requests and their answers |
| `skin.js`: `forLogin` | The skin fields of the login |
| `server-check.js`: `GAME`, `ping`, `http` | The game version, and looking for a server |
| `package.json`, `package-lock.json`: `bedrock-protocol`, `minecraft-data`, `prismarine-chunk`, `prismarine-registry` | Updating one of these is a change of its own |
| `test/fixtures/join-*.json` | Don't make it again just to get a test to pass |

`test/replay.test.js`, `test/reconnect.test.js`, `test/signalling.test.js`, `test/inventory.test.js`, `test/world.test.js` and `test/sections.test.js` guard this part.

## Things that go wrong easily

- **Two files are shared between bots.** `group.js` runs up to 12 bots in one process and gives each its own copy of our code, except `lean.js` and `world.js` (`SHARED`). Anything those two, or a package, remember at the top of the file is remembered for all of the bots.
- `group.js` hands modules their own `process`, `console` and timers. Use those, not `globalThis.setTimeout` or `require('node:timers')`, or a timer outlives its bot.
- The console reads the bots' log lines and answers (`outcome` and `readReply` in `orders.js`, `explain` in `server-check.js`). Changing the words of a message can break the console.
- `build-app.js` finds files by the text of each `require('...')`. A path put together at run time is left out of the Windows program.
- A job in `worker.js` or `jobs.js` is a generator that runs one step a tick. Nothing in a tick may wait or take long: there are 50 ms for all of the bots in the process.

## Rules

- One slice per branch and pull request.
- No addresses, names, passwords or tokens in the code, tests or fixtures. Settings come from `config.json` (or the file in `BOT_CONFIG`) and the environment. In tests use `127.0.0.1`, `*.test` or `192.0.2.x`.
- Never open, print or commit `config.json`, `.env`, `auth-cache/`, `sign-in/` or `bots/`.
- New state changes are pure functions with a test. New actions check their input, have a time limit, and answer with a result or an error, never silence.
- Tests use pretend clients (`EventEmitter`) and never join a server.
