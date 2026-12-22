# Refactor plan

Where the code stands, and how to get to fewer files with clear borders in small steps, without disturbing the connection. Line numbers are as of commit `0f84fe3`.

## What there is

**Programs**

| File | What it is |
|---|---|
| `bot.js` | One bot. Connects as soon as it's loaded. |
| `console.js` | The web console (port 8440): starts bots, gives them jobs and queues |
| `group.js` | Up to 12 bots in one process, started by the console |
| `docker/start.js` | Runs the console in a container |
| `dev.js` | Tools for development: bodyguards, arena fights, timed trips, and one order from the command line |
| `build-app.js`, `app/BotConsole.cs` | The Windows program |

**Packages (installed versions):** `bedrock-protocol` 3.62.0, `minecraft-data` 3.120.0, for game version 1.26.70. Without a `version` setting, bots use RakNet in plain JavaScript (`jsp-raknet`). With one they use NetherNet, with our own HTTP handshake.

**Settings in `config.json`:** `host`, `port`, `version`, `username`, `offline`, `reconnectSeconds`, `autoRespawn`, `commandPrefix`, `panelPort`, `autoFood`, `keepAway`, `listenTo`. Not in the README: `buttonFormat`, `buttons`, `survival`, and `namesFile`, `listenFile`, `skinFile`, `signInFolder`, which the console fills in.

**Environment**

- Bot: `BOT_CONFIG`, `BOT_COMMANDS`, `BOT_DEBUG`, `BOT_TRACE`, `BOT_TACTICS`, `BOT_BENCH`, `DEBUG_PACKETS`, `DIG_SLACK`
- Console: `CONSOLE_PORT`, `CONSOLE_BOT_PORTS`, `CONSOLE_GROUP`, `CONSOLE_CONFIG`, `CONSOLE_DATA`, `CONSOLE_BOT_SCRIPT`, `CONSOLE_APP`, `CONSOLE_DEBUG`
- Docker: `MC_HOST`, `MC_PORT`, `MC_VERSION`, `PANEL_HOSTS`, `BOT_ROOT`, `BOT_DIR`, `PUID`, `PGID`, `TZ`
- `dev.js arena`: `BDS`, `PROFILE`. `dev.js spar` has more, for tuning fights.

**Orders** (`commands`, `bot.js:501`): `help`, `pos`, `map`, `status`, `say`, `move`, `goto`, `come`, `follow`, `gear`, `mine`, `get`, `plan`, `farm`, `home`, `take`, `harvest`, `plant`, `guard`, `surface`, `give`, `deposit`, `duel`, `skill`, `bench`, `stop`. They come in by game chat (`handleChat`), the bot's page (`panelCommand`), or a file named `CMD`.

**Packet handlers:** `bot.js:1158-1301` (joining, position, death, players, chat, closing), `world.js:49-72` (map), `inventory.js:81-110` (items), `survival.js:180-263` (creatures, health, effects), `worker.js:47-73` (digging, animals, recipes, time).

## Gaps

Those marked **seen** were reproduced with a pretend client. The rest come from reading the code.

| # | Gap | Where |
|---|---|---|
| 1 | **Fixed.** The wait before rejoining grows after failed tries, with some spread between bots. | `rejoinWait` in `server-check.js` |
| 2 | **Fixed.** If making the client throws, the bot tries again. | `join` in `bot.js` |
| 3 | **Fixed.** Each step of joining has a time limit (`joinSeconds`). | `limitJoining` in `bot.js` |
| 4 | Orders in chat only count from players in `listenTo` (`listeners` in `orders.js`), but there's no limit on how often. | `handleChat` in `bot.js` |
| 5 | **Seen.** A `CMD` file that can't be read ends the bot. | `bot.js:1347` |
| 6 | Orders are checked one by one inside each command, and answer with a sentence. The console works out the result by matching those sentences. | `bot.js:501`, `orders.js` |
| 7 | An error thrown by an order from chat has no `catch` of its own, so it goes up through the library's packet reading. | `handleChat` |
| 8 | Logs are plain text without a level or a reason code. Some failures are swallowed: block changes that can't be stored (`world.js:166`), damaged `combat-settings.json` (`survival.js:98`), damaged `homes.json` (`jobs.js:884`, which then writes a new one over it). | |
| 9 | State lives in about 25 variables at the top of `bot.js`, which any function can change. | `bot.js:33-130` |
| 10 | `config.json` isn't checked. A wrong type shows up later as an odd error. | `bot.js:10` |
| 11 | No linter, type checking or CI. `lean.js` needs `protodef`, which `package.json` doesn't name. | |
| 12 | The README asks for Node 24, the Docker image uses 22. The arena in `dev.js` has a folder from one PC as its default. | |

## Fewer files

The aim is half as many files. What was measured, in the 38 `.js` files the root had:

- **Files: 38 became 20,** 47% fewer, by moving code and not rewriting it. The protected code is unchanged. Going further would mean files of 2,000 to 4,000 lines (`worker.js` with `jobs.js`, `inventory.js` with `survival.js`), which are harder to work in, for people and for AI tools.
- **Lines: half isn't realistic without losing features.** There are 10,779 lines of code. A search for repeated blocks of six lines or more found 18 lines, and one for functions nobody calls found 2 (`floatable` in `router.js`, `recipeFor` in `worker.js`). Merging files moves lines, it doesn't remove them.

| New file | Made of | Files saved |
|---|---|---|
| `combat.js` | `smash.js`, `press.js`, `crystal.js`, `cart.js` | 3 |
| `router.js` | and `pathfinder.js`, `tunnel.js` | 2 |
| `planner.js` | and `common.js` | 1 |
| `mover.js` | and `moves.js`, `walk.js`, `physics.js` | 3 |
| `dev.js` | `arena.js`, `guards.js`, `trips.js`, `cmd.js`, `skin-samples.js`, `sparring.js`, as `node dev.js arena` and so on | 5 |
| `world.js` | and `blocks.js` | 1 |
| `worker.js` | and `bench.js` | 1 |
| `orders.js` | `swarm-jobs.js`, `names.js`, `panel.js` | 2 |

Watch out for: `group.js` shares `lean.js` and `world.js` between bots by name, so nothing that remembers a bot may be merged into those. Nothing the bots or the console need may go into `dev.js`, or the Windows program would carry the developer's tools along.

**The special fighting styles stay.** Crystals, TNT minecarts, the mace, pearls and the technique around them used to be off everywhere, and only `BOT_TACTICS` turned them on. They are now a layer, `when.oneDeath` in `combat-settings.json`, that `pickTactics` puts on top of the usual settings when it's one against one to the death. Each style looks for its own items in the bag and leaves the fight to sword, shield and bow without them. Friendly duels, several opponents and mobs don't get the layer.

On the test server (22 December 2026, diamond armour, three totems each), against a bot with the same things that fights the ordinary way:

| Style | Won | Lost | Out of time |
|---|---|---|---|
| Mace | 9 | 0 | 0 |
| Crystals | 13 | 20 | 0 |
| TNT carts | 2 | 0 | 5 |
| Pearls | 0 | 0 | 7 |

With crystals the bot hurts itself too much, and that needs tuning. A duel stops after two minutes, and two fights that never reported an end aren't in the table.

## Where it should go

Single files instead of the folders planned at first, for the same separation with fewer files:

```
http-signalling.js, lean.js   the protocol side. Protected, stay as they are
state.js    connection (joining, playing, waiting, stopped), position, players. Pure: (state, event) -> state
tools.js    the actions: input schema, permission, rate limit, time limit, result { ok, value } or { ok: false, code, message }
agent.js    only if a planner or chat model is wanted. Sees snapshots and calls tools, may not see a packet
bot.js      puts them together
```

Movement, digging and fighting are the skills that tools call. Requires go one way: `agent` to `tools` to `state` and the skills, and `bot.js` to all. A test can hold that rule.

"Idempotent" for tools means that each call carries an id. The same id again gives the first call's answer and doesn't start the job twice.

## Steps

Each is one pull request that leaves `npm test` green. The protected list is in `AGENTS.md`.

1. **Done: `group.js` handles folders.** Two bots in one process used to share whatever a file in a folder remembered. The console now also sees changed code in folders. The new layout hardly needs this, but nobody can fall into it any more.
2. **Done: files merged** as in the table, on top of the branches for who may command the bots and for food.
3. **`state.js` for the connection,** if still wanted: gaps 1 to 3 are fixed without it.
4. **`tools.js`,** a few orders at a time, starting with `goto`, `stop` and `status`. Fixes gaps 5 to 7 and keeps the sentences the console reads.
5. **Position and players** out of `bot.js` into `state.js`.
6. **`agent.js`,** if wanted.

Type checking fits best from step 3 on: JSDoc types with `tsc --checkJs`, only for the new files.

## What the tests don't cover

- Nothing here joins a real server. Before releasing a change near the connection, join one, walk, die and respawn, change dimension, restart the server, and stop the bot.
- The replay packets are written by the library, not recorded. They catch a change in how the same bytes are read, not a server that sends something new. `start_game` isn't among them. A recording from a test server would be better, with names and ids taken out.
- Microsoft sign-in and refreshing its token happen in `prismarine-auth`, and no test touches them. Only the rule about where a sign-in may be sent is tested.
