# Refactor plan

Where the code stands, and how to get to `protocol/`, `state/`, `tools/` and `agent/` in small steps without disturbing the connection. Phase 1 (this document, `AGENTS.md` and the tests around the existing behaviour) moves no code. Line numbers are as of commit `0f84fe3`.

## What there is

**Programs**

| File | What it is |
|---|---|
| `bot.js` | One bot. Connects as soon as it's loaded. |
| `console.js` | The web console (port 8440): starts bots, gives them jobs and queues |
| `group.js` | Up to 12 bots in one process, started by the console |
| `docker/start.js` | Runs the console in a container |
| `guards.js`, `arena.js`, `cmd.js` | Bodyguards, arena fights, and one order from the command line |
| `build-app.js`, `app/BotConsole.cs` | The Windows program |

**Packages (installed versions):** `bedrock-protocol` 3.62.0, `minecraft-data` 3.120.0, for game version 1.26.70. Without a `version` setting, bots use RakNet in plain JavaScript (`jsp-raknet`). With one they use NetherNet, with our own HTTP handshake.

**Settings in `config.json`:** `host`, `port`, `version`, `username`, `offline`, `reconnectSeconds`, `autoRespawn`, `commandPrefix`, `panelPort`, `autoFood`, `keepAway`, `listenTo`. Not in the README: `buttonFormat`, `buttons`, `survival`, and `namesFile`, `listenFile`, `skinFile`, `signInFolder`, which the console fills in.

**Environment**

- Bot: `BOT_CONFIG`, `BOT_COMMANDS`, `BOT_DEBUG`, `BOT_TRACE`, `BOT_TACTICS`, `BOT_BENCH`, `DEBUG_PACKETS`, `DIG_SLACK`
- Console: `CONSOLE_PORT`, `CONSOLE_BOT_PORTS`, `CONSOLE_GROUP`, `CONSOLE_CONFIG`, `CONSOLE_DATA`, `CONSOLE_BOT_SCRIPT`, `CONSOLE_APP`, `CONSOLE_DEBUG`
- Docker: `MC_HOST`, `MC_PORT`, `MC_VERSION`, `PANEL_HOSTS`, `BOT_ROOT`, `BOT_DIR`, `PUID`, `PGID`, `TZ`
- `arena.js`: `BDS`, `PROFILE`. `sparring.js` has about twenty more, for tuning fights.

**Orders** (`commands`, `bot.js:501`): `help`, `pos`, `map`, `status`, `say`, `move`, `goto`, `come`, `follow`, `gear`, `mine`, `get`, `plan`, `farm`, `home`, `take`, `harvest`, `plant`, `guard`, `surface`, `give`, `deposit`, `duel`, `skill`, `bench`, `stop`. They come in by game chat (`handleChat`), the bot's page (`panelCommand`), or a file named `CMD`.

**Packet handlers:** `bot.js:1158-1301` (joining, position, death, players, chat, closing), `world.js:49-72` (map), `inventory.js:81-110` (items), `survival.js:180-263` (creatures, health, effects), `worker.js:47-73` (digging, animals, recipes, time).

## Gaps

Those marked **seen** were reproduced with a pretend client. The rest come from reading the code.

| # | Gap | Where |
|---|---|---|
| 1 | **Seen.** Rejoining always waits the same time: no growing wait, no spread between bots, no limit. After a server restart all bots come back on the same beat. | `scheduleReconnect`, `bot.js:1313` |
| 2 | **Seen.** If making the client throws, the bot's process ends (code 1) instead of trying again. | `connect`, `bot.js:999` |
| 3 | No time limit between "connected" and "spawned". The library's own limit stops counting once the connection is open. | `connect` |
| 4 | Orders in chat only count from players in `listenTo` (`listeners` in `names.js`), but there's no limit on how often. | `handleChat` in `bot.js` |
| 5 | **Seen.** A `CMD` file that can't be read ends the bot. | `bot.js:1347` |
| 6 | Orders are checked one by one inside each command, and answer with a sentence. The console works out the result by matching those sentences. | `bot.js:501`, `swarm-jobs.js` |
| 7 | An error thrown by an order from chat has no `catch` of its own, so it goes up through the library's packet reading. | `handleChat` |
| 8 | Logs are plain text without a level or a reason code. Some failures are swallowed: block changes that can't be stored (`world.js:166`), damaged `combat-settings.json` (`survival.js:98`), damaged `homes.json` (`jobs.js:884`, which then writes a new one over it). | |
| 9 | State lives in about 25 variables at the top of `bot.js`, which any function can change. | `bot.js:33-130` |
| 10 | `config.json` isn't checked. A wrong type shows up later as an odd error. | `bot.js:10` |
| 11 | No linter, type checking or CI. `lean.js` needs `protodef`, which `package.json` doesn't name. | |
| 12 | The README asks for Node 24, the Docker image uses 22. `arena.js:13` has a folder from one PC as its default. | |

## Where it should go

```
protocol/   connection, sign-in, packet adapters: http-signalling, lean, the client's options, authInput, respawn and dimension exchanges
state/      connection (joining, playing, waiting, stopped), position, players, inventory, world. Pure: (state, event) -> state
tools/      one file per action: input schema, permission, rate limit, time limit, result { ok, value } or { ok: false, code, message }
agent/      optional planner or chat model. Sees snapshots from state/ and calls tools/. May not require protocol/ or see a packet
bot.js      puts the four together
```

Movement, digging and fighting (`mover.js`, `router.js`, `worker.js`, `jobs.js`, `survival.js` and so on) are the skills that tools call. They stay where they are.

Requires only go one way: `agent` to `tools` to `state` and the skills, and `bot.js` to all. A test can hold that rule.

"Idempotent" for tools means that each call carries an id. The same id again gives the first call's answer and doesn't start the job twice.

## Steps

Each is one pull request that leaves `npm test` green. The protected list is in `AGENTS.md`.

1. **Let `group.js` handle folders.** It only gives each bot its own copy of files in the root. **Seen:** two bots shared a list kept in a subfolder. `openGroups` in `console.js:443` also only looks at the root for changed code. This has to come first, or `state/` would mix up the bots.
2. **`state/connection.js`.** A pure state machine for joining, playing, waiting and stopped, with a growing, spread-out wait. `bot.js` asks it when to rejoin. Fixes gaps 1 to 3. The connection code itself stays the same.
3. **`tools/` with its first three actions:** `goto`, `stop`, `status`. Chat, page and `CMD` file go through the same check. Fixes gaps 4 to 7 for those, and keeps the sentences the console reads.
4. **The other orders,** a few at a time.
5. **`state/` for position and players,** out of `bot.js`.
6. **`agent/`,** if wanted, on top of `tools/`.
7. **`protocol/` last,** as plain moves with nothing rewritten, after a try on a real server. It gains the least and risks the most.

Type checking fits best from step 2 on: JSDoc types with `tsc --checkJs`, only for the new folders.

## What the tests don't cover

- Nothing here joins a real server. Before releasing a change near the connection, join one, walk, die and respawn, change dimension, restart the server, and stop the bot.
- The replay packets are written by the library, not recorded. They catch a change in how the same bytes are read, not a server that sends something new. `start_game` isn't among them. A recording from a test server would be better, with names and ids taken out.
- Microsoft sign-in and refreshing its token happen in `prismarine-auth`, and no test touches them. Only the rule about where a sign-in may be sent is tested.
