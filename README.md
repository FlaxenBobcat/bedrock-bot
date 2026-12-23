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

To keep `online-mode=true`, each bot needs its own Microsoft account. On 1.26.70 and newer, this only works if the server is on the same PC as the bots.

## The console

- **Bots:** see each bot's health, food, position and current task. Open one for its inventory (laid out as in the game, with the bot in its skin and armour), queue and log.
- **Give a job:** choose one or more bots and a job, then start it now or add it to the queue. Jobs include farming an item, protecting or following a player, going somewhere, making gear, giving items and practice fights.
- **Map:** click a spot to send a bot there.

The pictures of items and armour come from [Mojang's samples on GitHub](https://github.com/Mojang/bedrock-samples). The console downloads each one the first time it's needed, keeps it, and gets it again when Mojang brings out a new version. They are subject to the [Minecraft licence](https://www.minecraft.net/en-us/eula), which you agree to by downloading them. Without internet, items are shown by name and armour as plain shapes.

You can run up to 48 bots at once. When you close the console, you can leave the bots playing.

The console puts up to 12 bots into one Node.js process, where they share the game data and the map. Each bot then takes about 40 MB of memory. If that process dies, its 12 bots leave together. For smaller groups, start the console with the environment variable `CONSOLE_GROUP` set to another number, for example `1` for a process per bot.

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
| `mine <block> [count]` | Mines wood, stone, ore, sand or dirt |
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

- Bots look after themselves: they eat, wear their best gear, fight off mobs, get out of lava, fire, deep water and falling sand, soften a fall, and rejoin after a disconnect.
- They dig, bridge, climb, swim and open wooden doors to get where they're going. They try not to damage anything that looks built.
- They only fight players who are on the list and ask for a duel.
- They can't fish yet.

## Run it from the code

This needs [Node.js](https://nodejs.org) 24 or newer.

1. Download this repository and run `npm install` in its folder.
2. Copy `config-local.json` to `config.json` and set your server's address. For 1.26.70 or 1.26.71, also add `"version": "1.26.70"`.
3. Run `node console.js` and open http://localhost:8440.

To run a single bot without the console, use `node bot.js`. Its own page is at http://localhost:8420.

`node build-app.js` builds the Windows program. GitHub also builds it: a new release for every change to `main`, and a test build for every pull request. To run the bots on a home server such as Unraid, see [Docker](docs/docker.md).

### Settings in `config.json`

| Setting | Meaning |
|---|---|
| `host`, `port` | The server's address |
| `version` | The game version, as above |
| `username` | The bot's name, when run without the console |
| `offline` | `false` to sign in with a Microsoft account. Keep the `auth-cache` folder this makes private. |
| `reconnectSeconds` | How long to wait before rejoining. `0` turns it off. After failed tries in a row the wait doubles, up to 2 minutes. |
| `joinSeconds` | How long each step of joining may take before the bot gives up and tries again, `45` unless you set it |
| `commandPrefix` | What orders in game chat start with. `!` unless you set it. |
| `listenTo` | The players who may give orders in game chat, such as `["Steve"]`. Nobody unless you set it. The console changes this for you. |
| `panelPort` | The port of the bot's own page, `8420` unless you set it. `false` turns the page off. |
| `autoRespawn` | `false` to stay dead after dying |
| `autoFood` | `false` to stop it stocking up on food ahead of time. It then hunts only during a job, when it is hungry and has nothing to eat. |
| `keepAway` | Places to leave alone, such as `[{ "x": 0, "z": 0, "r": 50 }]` |

## If something goes wrong

- **"Connection failed":** the server, your game and the bots all need matching versions. Check for a newer release after Minecraft updates.
- **A bot can't rejoin (`server_id_conflict`):** the server still thinks it's online. Type `kick <bot name>` in the server's console.

## Credits

Built on [bedrock-protocol](https://github.com/PrismarineJS/bedrock-protocol) by PrismarineJS. Some fighting ideas come from the AI PvP Bot by Ash Blast.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
