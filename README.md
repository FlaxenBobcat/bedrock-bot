# HelperBot: a minimal Bedrock bot

This bot joins a Bedrock server as a player, so you can see it in game. It logs chat to the console and answers a few chat commands. It's built on [PrismarineJS/bedrock-protocol](https://github.com/PrismarineJS/bedrock-protocol), and the game version is detected automatically.

## 1. Set up the server

1. Download **Bedrock Dedicated Server** for Windows from minecraft.net and unzip it.
2. Open `server.properties` in the server folder and change these lines:
   ```
   online-mode=false
   player-idle-timeout=0
   ```
   - `online-mode=false` lets the bot join without a Microsoft account. Only do this on a server that isn't open to the internet.
   - `player-idle-timeout=0` stops the server from kicking the bot for standing still. The default is a kick after 30 minutes.
   - If `allow-list=true`, add `HelperBot` to the allow list too.
3. Run `bedrock_server.exe` and wait for `Server started.`

## 2. Run the bot

In this folder:

```powershell
node bot.js
```

You should see `Spawned. The bot should now be visible in game.` and the bot says hello in chat.

To make it leave, press **Ctrl+C**, or create an empty file named `STOP` in this folder. Either way it says goodbye to the server first. If the bot is killed without saying goodbye, for example by closing its window, the server can keep a leftover HelperBot online and refuse to let it back in (`server_id_conflict`). In that case, type `kick HelperBot` in the server window.

Check that only one copy is running. Two copies with the same name keep kicking each other off the server.

## 3. Join yourself

In Minecraft, open **Play → Servers**. Your server usually appears on its own under **LAN Games** or **Friends**. If it doesn't, add a server with address `127.0.0.1` and port `19132`.

If the game can't reach `127.0.0.1`, use your PC's LAN IP instead. You can find it with `ipconfig`; it looks like `192.168.x.x`.

## Chat commands

| Command | What it does |
|---|---|
| `!help` | Lists the commands |
| `!pos` | The bot says its coordinates |
| `!goto <x> <z>` or `!goto <x> <y> <z>` | Finds a path there, around walls and up steps. `~` means relative to the bot, so `!goto ~5 ~0` is 5 blocks east. With `y`, it aims for that height too (the block its feet end up in). |
| `!come` | Walks to the block you're standing in, or one next to it, at your height |
| `!follow [name]` | Keeps following you (or the named player) until `!stop` |
| `!mine <what> [count]` | Finds, digs to and collects `wood`, `cobble`, `coal`, `iron`, `copper`, `gold`, `redstone`, `lapis`, `diamond`, `emerald`, `sand` or `dirt` |
| `!get <item> [count]` | Gets any reasonable survival item, from nothing if need be: mines, crafts, smelts, hunts and harvests whatever it takes. Says why when it can't. |
| `!plan <item> [count]` | Says what getting something would take, without doing it |
| `!home` or `!home <x> <y> <z>` | Chooses the chest to fill: the one nearest to you, or to that spot |
| `!farm <item> [per trip]` | Keeps collecting something until `!stop`, emptying its bag into the home chest whenever it's full (or holds that many) |
| `!take <item> [count]` | Takes something out of the chest nearest to you, or the home chest |
| `!harvest` | Harvests every ripe crop it can see and plants it again |
| `!plant wheat\|carrot\|potato\|beetroot [count]` | Makes a field beside water and plants it |
| `!gear iron` or `!gear diamond` | Makes and wears a full set: pickaxe, sword and armour, starting from nothing if need be |
| `!guard [name]` | Stays with a player and attacks any mob near them. Makes iron gear first if it has none. Digs its way to them if it can't walk there. |
| `!give gear` or `!give <item> [count]` | Throws you spare armour, swords and pickaxes, or anything else it carries |
| `!deposit` | Puts everything except its armour and best sword in the chest nearest to you |
| `!surface` | Digs a staircase up to open sky |
| `!stop` | Stops walking or following |
| `!status` | Says its health, hunger, armour and what it's carrying |
| `!map` | Says how many chunks it has mapped and what block it's standing on |
| `!say <text>` | The bot repeats `<text>` in chat |

The bot jumps when it's blocked, which gets it up one-block steps. A wall two or more blocks high stops it: after 3 seconds without progress it says it's stuck. There's no pathfinding around obstacles yet.

You can also give commands without the game: write one into a file named `CMD` in this folder, for example `goto ~5 ~0`. The bot runs it within a second and deletes the file.

## Settings (`config.json`)

| Setting | Meaning |
|---|---|
| `host`, `port` | The server address. Defaults to this PC, port 19132. |
| `username` | The bot's name in offline mode |
| `offline` | Set to `false` if your server keeps `online-mode=true`. The bot then prints a code to enter at microsoft.com/link, and you sign in with the account the bot should use. A spare account is best. The sign-in is cached in `auth-cache/`, which you shouldn't share. |
| `reconnectSeconds` | How long to wait before rejoining after a disconnect. `0` turns rejoining off. |
| `autoRespawn` | Respawns automatically after dying. Set to `false` to leave it dead. |
| `commandPrefix` | The character that starts a command. Defaults to `!`. |

## How it behaves as a player

- When it spawns, it tells the server loading is finished. Before that, newer servers treat it as still loading: it can't be hit and mobs ignore it.
- It sends an input packet 20 times a second, the same rate as the game's ticks. The server runs movement and only updates a player when its input arrives.
- When it dies, it respawns in three steps: client ready (state 2), then the server's ready (state 1), then the respawn action. It counts as alive only once the server sends health above zero.
- Set `DEBUG_PACKETS=1` before starting it to log the name of every packet it receives.

- Walking: each tick it pushes towards the next point, and `physics.js` works out where that takes it: momentum, gravity, jumps and collisions, as in the game. The server does the same sums and corrects the bot if they differ by more than `player-position-acceptance-threshold` (0.5 blocks by default). In the air, the bot predicts where it will land and eases off so it doesn't overshoot. Set `BOT_TRACE=1` before starting it to log every tick.
- Buttons such as forward and jump are sent as a list in `input_data`, which 1.26.60 accepts. Setting `"buttonFormat": "bitset"` in `config.json` sends them as one packed number instead. 1.26.60 drops the connection when they're sent that way.

## Staying alive

`survival.js` and `inventory.js` run all the time, before any walking orders. Set `"survival": false` in `config.json` to turn them off.

- **Gear:** wears the best armour it has and holds the best weapon. Throw items at its feet to give it some. It compares materials only, not enchantments or wear.
- **Fighting:** attacks hostile mobs it can see within 7 blocks (12 for ones that shoot). It hits creepers and then backs off, and only backs off if it has no weapon or is badly hurt. Endermen, piglins and polar bears are left alone unless it gets hurt with one right beside it. It never attacks players.
- **Eating:** eats at 14 hunger or less, or sooner when hurt. Rotten flesh and raw chicken are only for emergencies.
- **Picking up:** when idle, walks to useful items within 8 blocks.

The bot logs in with fixed ids made from its name, so the server remembers its items and position. Changing `username` starts it afresh.

## Gathering and crafting

`worker.js` runs jobs. Getting to a block uses the same planner as walking, digging or building where that's faster than going round.

- `planner.js` works out what any item takes: which blocks give it, the server's own crafting and smelting recipes, and which animals drop it. It adds up the whole job first (tools, fuel and furnaces included), takes off what's already in the bag, and picks the cheapest way. `jobs.js` does one part, then plans again from what it now has.
- It gathers for all the steps together and goes for whatever costs the least time next. Stone usually comes by itself on the way to the ore.
- It leaves at least two of each animal in an area, never hunts babies, and only harvests crops that are ripe.
- It leaves trees and plants alone within 3 blocks of something built. To keep it out of whole places, add them to `config.json`: `"keepAway": [{ "x": 0, "z": 0, "r": 50 }]`.
- When it has nothing to do and little to eat, it hunts and cooks. Set `"autoFood": false` to turn that off.
- At night, hurt (10 health or less) and without proper gear, it digs in and covers the hole until it has recovered or it's light.
- It finds ore from the map the server sends, so it sees through walls, and picks the vein that costs the least time for each ore.
- It only digs natural blocks, and never next to water or lava.
- It makes a sword first, keeps its pickaxe from running out, smelts in up to four furnaces at once, and takes its furnaces along. It takes its crafting table too when it goes mining.
- If it can't see what it needs, it explores until it can.
- If it dies during a job, it goes back for its things and carries on.
- Servers either time digs themselves or leave that to the player (`server-authoritative-block-breaking`). The bot handles both.
- Set `BOT_DEBUG=1` before starting it to log every dig and route.

## Choosing a server

`config.json` says which server to join. Set `version` (such as `"1.26.70"`) for one that isn't visible on the LAN. `config-local.json` is the old setup for a server on this PC: copy it over `config.json` to switch back.

## Pathfinding

- `world.js` keeps a map of the blocks around the bot. On 1.26 servers each chunk arrives empty with a "highest section" number, and the bot then asks for those 16-block-tall sections (`subchunk_request`). Block changes (`update_block`) keep the map current. `!map` shows the counts.
- `router.js` plans over that map (an A* search, with every move costed in game ticks). It walks, steps up one block, drops up to three (or any height into water), jumps gaps of 1 to 3 blocks, swims, climbs ladders and vines, digs through natural blocks, and bridges or pillars with blocks it carries. It avoids lava, fire, cactus and similar, and leaves anything near a building alone when only walking somewhere. If the target can't be reached, it goes as close as it can.
- `mover.js` follows the route, plans the next part while walking, and plans again when something changes. `pathfinder.js` uses the same planner for short walks in fights. `node test-moves.js` tests it all offline.
- If it gets stuck, it plans again (up to 4 times, or indefinitely while following).

## What it can't do yet

It can't dive, open doors, climb ladders, bridge gaps or fish. `!goto` and `!follow` don't dig yet.

## Updating Minecraft

The game, the server and the bot all have to speak the same protocol version. When Windows updates the game, download the matching Bedrock Dedicated Server, copy over `worlds`, `allowlist.json` and your `server.properties` changes, and update `bedrock-protocol` and `minecraft-data` here. A mismatch shows up in the game as "connection failed", even though the world is still listed.

`http-signalling.js` handles the connection handshake used by servers from 1.26.70 on, which `bedrock-protocol` 3.62.0 doesn't support yet.

## Gladiator arena

`node arena.js [bots] [minutes]` puts 12 bots (by default) in enchanted netherite against growing waves of mobs, and ranks them by how long they last. Close the server and HelperBot first: the script runs the server itself and stops it at the end. Results go to `arena.log`, and each fighter's own log to the `arena` folder. Create a file named `ARENA_STOP` to end early.

## Swarm console

`node console.js`, then open http://localhost:8440. One page runs all the bots, up to 12 of them. It needs a `config.json` for the server to join, and works only from this PC.

- **Bots** shows everyone's task, health, food, position and warnings: low health, no food, gear nearly worn out, bag full, stuck. It finds any bot running on this PC (ports 8420 to 8439), however it was started. "Open" shows one bot's inventory, gear, queue and live log.
- **Add bot** starts another. "Leave server" says goodbye to the server properly. The names are fixed, because bots only treat each other as friends under those names.
- **Skin**, under "Open": give a bot its own skin from a PNG of 64 by 64 pixels (or 64 by 32), with wide or slim arms. Others see it from the next time the bot joins. Players who have "Only allow trusted skins" on in their game won't see it. If a skin can't be used, the bot joins with the default one and its log says why.
- **Give a job**: tick one or more bots, choose the job, then "Start now" or "Add to queue". The next job starts when the last one ends. Protecting and following never end by themselves, so press "Next job" to move on. "Stop job" puts the rest of the queue on hold.
- **Map** is seen from above, north up. Click a spot to fill it in as a place to go.

Closing the console leaves the bots in the game and saves their queues, in the `bots` folder. Each bot it starts has its settings and log there too. After a disconnect a bot goes back to its job.

Set "Players allowed on the server" to match `max-players` in `server.properties`. The console warns you before starting a bot when the server looks full, and shows when the server has turned one away.

What a bot can be asked depends on its version. Bots that don't know `get` can only farm what `!mine` knows, and those started by a version from before the console have to be stopped with their own `STOP` file.

`node fake-swarm.js` runs the console with pretend bots at http://localhost:8441, without Minecraft. `node console-test.js` checks it, in about a minute. The code is in `console.js` (the server), `swarm-jobs.js` (what jobs are and when they end) and `console.html`, `console-page.js` and `console.css` (the page).

## In Docker

[docs/docker.md](docs/docker.md) sets up the console and the bots in a container, for Unraid.

## Portable program

`node build-app.js` makes `dist/BotConsole.zip`: the console, the bots and Node.js in one folder, for any 64-bit Windows PC. Unpack it and double-click `BotConsole.exe`. It asks for the server on a setup page, keeps everything it writes in a `data` folder next to it, and stops by itself when the window is closed and no bots are running. It has its own ports (8450 and up), so it doesn't mix with the console above. `app/README.txt` is what people get with it, and `node app-test.js` checks this side of the console with pretend bots.

## Control panel

(One bot's own page. The swarm console above does more.)


While the bot runs, open http://localhost:8420 to see its health, hunger, gear with durability, inventory, current task and recent activity, and to make it follow or go to a nearby player, go to coordinates, or stop. Orders given there get their replies there, not in game chat. It only works from this PC. Change the port with `panelPort` in `config.json`, or set it to `false` to turn the panel off. The code is in `panel.js` and `panel.html`.

## Fighting style

Against one or two opponents the bot backs off while only they can hit, then steps in and strikes first. The numbers behind that (`TACTICS` in `survival.js`) came from `sparring.js`, which plays a few thousand duels a second using the bot's own fighting code and physics. `node sparring.js` checks the current style, and `node sparring.js 60` spends a minute looking for a better one. Check any winner in real duels on flat ground: uneven ground decides them by itself.

The best numbers so far are in `combat-settings.json`, which goes over the defaults in `survival.js`. With shields up on both sides the bot waits for the other to swing first, and hits while their shield is down.

These parts can do more, and are off unless `combat-settings.json` turns them on: `smash.js` (mace and wind charges), `crystal.js` (end crystals), `cart.js` (TNT minecarts) and `press.js` (ender pearls, pressing after a totem, punishing eating). Some of their ideas come from the AI PvP Bot by Ash Blast; the code is our own.

`!duel` spars with you, and `!duel <bot>` with another of the bots, until one is down to 7 health. They won't fight anyone who hasn't asked.

## Bodyguards

The swarm console does this too, and more. `node guards.js <player> [how many]` starts extra bots that gear up and guard someone. Their panels are at http://localhost:8421 and up, and they answer to `#` in chat instead of `!`. Create a file named `GUARDS_STOP` to send them home.
