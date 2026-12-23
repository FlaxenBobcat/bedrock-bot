# Bedrock Bot

Helper bots for Minecraft **Bedrock** servers. Each bot joins as its own player, and you run them all from one web page. They find their own way around, gather and craft items, protect players and practise fighting.

Works with Bedrock 1.26.70 and 1.26.71.

## Get started on Windows

1. Download `BotConsole.zip` from the [latest release](https://github.com/FlaxenBobcat/bedrock-bot/releases/latest).
2. Unpack the whole zip and open `BotConsole.exe`. There's nothing to install.
3. Enter your server's address, press **Test connection**, then **Save**.
4. Name a bot and press **Add bot**.

The program isn't signed, so Windows may warn you the first time. `README.txt` in the zip explains this, and where your files are kept.

## Your server

You need a Bedrock Dedicated Server that you're allowed to bring bots to. In its `server.properties`:

- `online-mode=false` lets bots join without a Microsoft account. Only use this on a server that isn't open to the internet, because anyone could then join under any name.
- `player-idle-timeout=0` stops the server kicking bots that stand still.
- `max-players` needs room for the bots as well as you.
- If `allow-list=true`, add each bot's name to the allow list.

To keep `online-mode=true`, each bot needs its own Microsoft account, and the server has to be on the same PC as the bots. The connection to a server isn't protected, so the sign-in could otherwise be read on the way.

## The console

- **Bots:** see each bot's health, food, position and current task. Open one to see it in its skin and armour, with its inventory, queue and log.
- **Give a job:** choose one or more bots and a job, then start it now or add it to the queue. Jobs include farming an item, protecting or following a player, going somewhere, making gear, giving items and practice fights.
- **Map:** click a spot to send a bot there.

The pictures of the items belong to Mojang, so they aren't part of this program. It gets each one from [Mojang's own repository](https://github.com/Mojang/bedrock-samples) when a page first shows it, and keeps it in `bots/.pictures`. Without internet access you see the items' names instead.

You can run up to 48 bots at once. When the console closes, the bots leave the server. When it starts again, they come back and go on with what they were doing.

## Chat commands

Bots ignore orders in game chat until you say who they should listen to. In the console, add players under **Who can give orders in game chat**. A change counts within a few seconds, also for bots that are already playing. The bots go by name only, and on a server with `online-mode=false` anyone can join under any name, so only use the list where you trust everyone who can join.

Players on the list type their orders in chat. Bots added in the console answer to `#`, so type `#come`. A bot named HelperBot answers to `!`. To talk to just one bot, put its name first: `#Rex come`.

| Command | What it does |
|---|---|
| `help` | Lists the commands |
| `come` | Comes to you |
| `follow [player]` | Follows you or another player |
| `goto <x> <z>` or `goto <x> <y> <z>` | Goes to a place. `~` counts from where the bot is. |
| `surface` | Digs up to open sky |
| `stop` | Stops what it's doing |
| `get <item> [count]` | Gets an item by mining, crafting, smelting, hunting or harvesting |
| `plan <item> [count]` | Says what getting an item would take |
| `mine <block> [count]` | Mines anything that can be dug |
| `farm <item> [count]` | Keeps collecting an item and storing it in the home chest. With a count it stops after that many. |
| `home [x y z]` | Sets the home chest: the one nearest you, or nearest that spot |
| `harvest` | Harvests ripe crops and replants them |
| `plant <crop> [count]` | Plants wheat, carrots, potatoes or beetroot |
| `gear iron` or `gear diamond` | Makes and wears a full set of tools and armour |
| `give <item> [count]` or `give gear` | Gives you items, or spare gear |
| `take <item> [count]` | Takes items from the nearest chest |
| `deposit` | Empties its bag into the nearest chest |
| `guard [player]` | Protects a player from mobs |
| `duel [bot]` | Practice fight with you, or with another bot. Add `death` to fight to the death. |
| `status`, `pos` | Says how it is, or where it is |
| `say <text>` | Says something in chat |

## Good to know

- Bots look after themselves: they keep food with them and eat, wear their best gear, fight off mobs, and rejoin and go on after a disconnect.
- They dig, bridge, climb, swim, dive and open wooden doors to get where they're going. They try not to damage anything that looks built.
- They only fight players who are on the list and ask for a duel.
- In a fight to the death they use what they carry: totems, golden apples, a mace with wind charges, end crystals with obsidian, TNT minecarts with rails and a Flame bow, and ender pearls.
- They can't fish yet.

## Run it from the code

This needs [Rust](https://rustup.rs) and nothing else.

- `cargo run --release` opens the console at http://localhost:8440. Say in its settings which server to join.
- `cargo run --release -- bot` runs a single bot without the console, as `config.json` says. Its page is at http://localhost:8420.
- `powershell -ExecutionPolicy Bypass -File tools\make-app.ps1` builds the Windows program. GitHub also builds it: a new release for every change to `main`, and a test build for every pull request.
- To run the bots on a home server such as Unraid, see [Docker](docs/docker.md).

`cargo test` checks the parts that need no server. To try the bots on a real one, see [the live test](docs/live-test.md).

### Settings

They're in `config.json`, in the folder the program is started from.

| Setting | Meaning |
|---|---|
| `host`, `port` | The server's address |
| `username` | The bot's name, when run without the console |
| `offline` | `false` to sign in with a Microsoft account. Keep the `auth-cache` folder this makes private. |
| `reconnectSeconds` | How long to wait before rejoining. `0` turns it off. After failed tries in a row the wait doubles, up to 2 minutes. |
| `joinSeconds` | How long joining may take before the bot gives up and tries again, `45` unless you set it |
| `listenTo` | The players who may give orders in game chat, such as `["Steve"]`. Nobody unless you set it. The console changes this for you. |
| `commandPrefix` | What orders in game chat start with. `!` unless you set it. |
| `panelPort` | The port of the bot's own page, when run without the console. `false` turns the page off. |
| `autoRespawn` | `false` to stay dead after dying |
| `autoFood` | `false` to stop it stocking up on food ahead of time (animals, crops, berries, its home chest). It then gets some only during a job, when it is hungry and has nothing to eat. |
| `keepAway` | Places to leave alone, such as `[{ "x": 0, "z": 0, "r": 50 }]` |

These environment variables put things elsewhere: `CONSOLE_PORT` (8440), `CONSOLE_CONFIG` (`config.json`), `CONSOLE_DATA` (`bots`) and `CONSOLE_SIGN_IN` (`auth-cache`).

### Where things are

| Folder | What's in it |
|---|---|
| `src/net` | The connection: signing in, the handshake, encryption |
| `src/proto` | The game's messages |
| `src/game` | Blocks, items and recipes, and the map as the server sends it |
| `src/path` | Movement and finding routes |
| `src/bot` | A bot: what it senses, decides and does |
| `src/console` | The console: the bots and their queues |
| `pages` | The web pages |
| `data` | The game's data, made by `tools/gen-data.js`, and which picture shows which item, made by `tools/gen-pictures.js` |

Each bot runs on one thread and shares nothing with the others but the game's data. A job is written as a plain sequence of steps that wait for the next tick.

## Coming from the JavaScript version

Bots used to run on Node.js. This version reads the same settings, queues and homes, so keep your `config.json`, `bots` and `auth-cache`, or the `data` folder of the Windows program. The old code is at the tag [v0.1.4](https://github.com/FlaxenBobcat/bedrock-bot/tree/v0.1.4). For a server in Docker, see [Docker](docs/docker.md#coming-from-the-javascript-version).

## If something goes wrong

- **"Can't join":** the server, your game and the bots all need matching versions. Check for a newer release after Minecraft updates.
- **A bot can't rejoin (`server_id_conflict`):** the server still thinks it's online. Type `kick <bot name>` in the server's console.

## Credits

Began as a rewrite of a JavaScript version, which was built on [bedrock-protocol](https://github.com/PrismarineJS/bedrock-protocol) by PrismarineJS. The game's data comes from [minecraft-data](https://github.com/PrismarineJS/minecraft-data). Some fighting ideas come from the AI PvP Bot by Ash Blast.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
