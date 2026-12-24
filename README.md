# Bedrock Bot

Bots that join your Minecraft Bedrock server and help out. They can gather and craft items, farm, guard you from mobs, or fight you for practice. You control them from a web page on your PC, or by typing in game chat.

Works with Bedrock 1.26.70 and 1.26.71.

## Get started on Windows

1. Download `BotConsole.zip` from the [latest release](https://github.com/FlaxenBobcat/bedrock-bot/releases/latest).
2. Unpack the whole zip and open `BotConsole.exe`.
3. Enter your server's address, press **Test connection**, then **Save**.
4. Name a bot and press **Add bot**.

Windows will probably warn you the first time you open it, because the program isn't signed. The `README.txt` in the zip has more on that.

## Joining servers

You can run a Bedrock Dedicated Server that you're allowed to bring bots to. In its `server.properties`:

- `online-mode=false` lets bots join without a Microsoft account. Recommended to not have this publicly facing.
- `player-idle-timeout=0` stops the server kicking bots that stand still.
- `max-players` needs room for the bots as well as you.
- If `allow-list=true`, add each bot's name to the allow list.

If you want to keep `online-mode=true`, every bot needs its own Microsoft account, and the server has to run on the same PC as the bots. That's because the connection isn't protected, and someone could steal the sign-in on the way.

## The console

The console is the page you run the bots from. It shows each bot's health, food, position and what it's doing. Click a bot to see its inventory, queue and log.

To give a job, pick one or more bots, pick the job, and either start it now or add it to the queue. You can also click the map to send a bot somewhere.

You can run up to 48 bots at once. If you quit the console the bots leave the server, and when you start it again they come back and carry on.

Item pictures are downloaded from [Mojang's GitHub](https://github.com/Mojang/bedrock-samples) the first time you see them. If you're offline you'll see item names instead.

## Chat commands

Bots ignore game chat until you tell them who to listen to. Add players in the console under **Who can give orders in game chat**.

Be careful with this if your server has `online-mode=false`. Bots only check the name, and anyone who can join could use a name on your list.

Start a command with `#`, like `#come`. To talk to one bot, put its name first, like `#Rex come`. If you run a single bot without the console, use `!` instead of `#`.

| Command | What it does |
|---|---|
| `help` | Lists the commands |
| `come` | Comes to you |
| `follow [player]` | Follows you or another player. Out of sight, it goes to where it last saw them and looks around. |
| `goto <x> <z>` or `goto <x> <y> <z>` | Goes to a place. `~` counts from where the bot is. |
| `surface` | Digs up to open sky |
| `stop` | Stops what it's doing |
| `get <item> [count]` | Gets an item by mining, crafting, smelting, hunting or harvesting. Also `water_bucket`, `lava_bucket`, `milk_bucket` and `obsidian`, which it makes by pouring water over lava. |
| `plan <item> [count]` | Says what getting an item would take |
| `mine <block> [count]` | Mines anything that can be dug |
| `farm <item> [count]` | Keeps collecting an item and storing it in the home chest. With a count it stops after that many. |
| `home [x y z]` | Sets the home chest: the one nearest you, or nearest that spot |
| `place add <name>` | Remembers where you stand by that name, such as `village` |
| `place` | Lists the places it knows |
| `place go <name>` or `place forget <name>` | Goes there, or forgets it |
| `lead <place> [player]` | Shows you the way to a place or `home`, and waits when you fall behind |
| `harvest` | Harvests ripe crops and replants them |
| `sleep` | Sleeps until morning, in a bed close by or in its own |
| `plant <crop> [count]` | Plants wheat, carrots, potatoes or beetroot |
| `fish [count]` | Fishes from open water nearby, for so many catches or until told to stop. It makes its own rod. |
| `build <plan> [at x y z]` | Builds from a plan file and gets the materials itself. Without a place it takes free ground in front of you. `build` alone lists the plans. |
| `build <shape> <size> [material] [at x y z]` | Builds `wall <length> <height>`, `floor <width> <depth>`, `tower <width> <height>`, `bridge <length> [width]`, `stairs <steps> [width]` or `house` |
| `build base` | Builds a starter house with a bed, a crafting table, two furnaces and a chest. The chest becomes its home chest. |
| `gear iron` or `gear diamond` | Makes and wears a full set of tools and armour, with a shield |
| `give <item> [count] [player]` | Gives you items. `give gear` gives spare gear, `give all` everything but one weapon and what it wears. |
| `return [player]` | Hands back what it picked up when you died |
| `take <item> [count]` | Takes items from the nearest chest |
| `deposit` | Empties its bag into the nearest chest |
| `guard [player]` | Protects a player from mobs |
| `duel [bot]` | Practice fight with you, or with another bot. Add `death` to fight to the death. |
| `status`, `pos` | Says how it is, or where it is |
| `say <text>` | Says something in chat |

## Talking to them

You don't have to use the commands. Say it the way you'd say it to a friend, with the bot's name or a `#` in front:

- `Rex, get me some wood and meet me at the house`
- `#could you grab a stack of cobble`
- `Rex what are you doing?`

The box under **Give a job** in the console takes the same sentences for the bots you've ticked.

- They know the things the commands above do, small typing mistakes, and two or three things in a row, which they do one after the other.
- "Get me wood" brings it to you. "Get wood" keeps it.
- "The house" and "home" mean the chest you set with `home`. Stand by it and say "this is home".
- Name other places the same way: "this is the village" or "remember this place as mine". Then "go to the village", "lead me to the village", "what places do you know?" and "forget the village". The bots of one console share them.
- If something isn't clear they ask one short question. Just answer it, for example "oak" or "yes".
- Only the bot you name answers. Without a name one of them does.
- Ask "why did you stop?", "where are you?" or "what do you have?" and they'll tell you. "Get 4 dirt and then tell me where you are" works too.
- "Give me your sword" hands over the one they have. "Drop your stuff" gives everything but the armour they wear and one weapon.
- From the console's box they can't tell who you are in the game, so "get me wood" then means get it and keep it.

## Building

Give a bot a plan and it builds it in survival. Plans are `.schem`, `.schematic`, `.litematic` or `.mcstructure` files, as you find them on schematic sharing sites. Choose one in the console or on the bot's page, or put it in the folder `plans` beside `config.json`.

- The bot says what it needs, gets it, clears trees and hills out of the way and builds from the bottom up.
- A plan wider than what the bot can see is built a piece of ground at a time, so big schematics work too.
- Give the same order again and it repairs what's broken or blown up.
- If it dies on the way, it goes back for its things while they're still there, and goes on building.
- It won't build into something you built, and once a building stands no bot digs into it.
- It leaves out blocks nobody can get in survival, and tells you which.
- Several bots with the same plan share the work.

It also builds simple shapes and houses without a file. They face the way you're looking, and a bridge or stairs starts right in front of you. You can name a material such as `cobblestone`, `planks` or a kind of wood. Sentences work too: "build me a tower 12 high and 5 wide out of oak".

`build base` gives a bot a home for its first night. At night it comes back to the bed from up to 150 blocks away. The bed needs three sheep, and the bot always leaves two alive. If it sees enough of them when it starts, it gets the wool first. If there are fewer than five around, it leaves the bed out, and `build base` adds it later.

## Good to know

- Bots eat, put on their best gear and fight off mobs without being told. If they get disconnected they rejoin and carry on.
- When a bot hands you something it looks whether you picked it up. If you didn't, it takes it back, tries once from closer, and tells you.
- A bot offers food, a totem or a spare tool to a player it's with who runs low, if it can spare it. Say yes or no.
- If a player it follows, guards or listens to dies close by, it picks up their things and gives them back.
- A bot that's losing a fight gets away, walls itself in and heals, then goes on with its job.
- At night they sleep if they have a bed or there's one close by. The game skips the night once everyone sleeps.
- They'll dig, bridge, climb and swim to get somewhere, but try not to break anything that looks built.
- Underground they put up torches, so that monsters don't come up behind them. They make them from coal and sticks they carry.
- A bot that gets nowhere for 30 seconds tries another way. If nothing helps, it gives up and says why.
- With a water bucket they break a long fall and take the water back. With milk they cure poison and withering.
- They only fight players who are on the list and ask for a duel.
- In a fight to the death they use everything they have, including totems, golden apples, maces, end crystals, TNT minecarts and ender pearls.
- A rod takes sticks and 2 string. They get the string from spiders or cobwebs close by, so give it to them where there are none.
- They also fish for a meal when there's water close by and nothing else to eat.

## Run it from the code

You need [Rust](https://rustup.rs).

- `cargo run --release` starts the console at http://localhost:8440.
- `cargo run --release -- bot` starts one bot without the console, using `config.json`. Its page is at http://localhost:8420.
- `powershell -ExecutionPolicy Bypass -File tools\make-app.ps1` builds the Windows program.
- `cargo test` runs the tests. To test on a real server, see [the live test](docs/live-test.md).

To run the bots on a home server such as Unraid, see [Docker](docs/docker.md).

### Settings

Settings are in `config.json`, in the folder you start the program from.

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
| `plansFolder` | Where the building plans are, `plans` beside `config.json` unless you set it |
| `onlyOreInSight` | `true` makes the bots go only for ore they have seen, as a player has to. With none in sight they look into caves, then dig a lit mine at the right height. It's slower. By default, `false`, they walk straight to the nearest ore on their map, also when it's hidden in rock. |
| `keepAway` | Places to leave alone, such as `[{ "x": 0, "z": 0, "r": 50 }]` |

You can move things with these environment variables: `CONSOLE_PORT` (8440), `CONSOLE_CONFIG` (`config.json`), `CONSOLE_DATA` (`bots`) and `CONSOLE_SIGN_IN` (`auth-cache`).

## Coming from the JavaScript version

The bots used to run on Node.js. Your old settings, queues and homes still work, so keep your `config.json`, `bots` and `auth-cache`. If you used the Windows program, keep its `data` folder. If you used Docker, read [this first](docs/docker.md#coming-from-the-javascript-version). The old code is still at [v0.1.4](https://github.com/FlaxenBobcat/bedrock-bot/tree/v0.1.4).

## If something goes wrong

- **"Can't join":** the server, your game and the bots all need matching versions. Check for a newer release after Minecraft updates.
- **A bot can't rejoin (`server_id_conflict`):** the server still thinks it's online. Type `kick <bot name>` in the server's console.

## Helping out

Anyone can send changes. Start from the `dev` branch and open your pull request into `dev`, not `main`. [AGENTS.md](AGENTS.md) explains how the code is laid out.

Every change to `dev` makes a test version, marked **Pre-release** on the [releases page](https://github.com/FlaxenBobcat/bedrock-bot/releases). Once it has been tried in the game, it goes into `main` and becomes a normal release.

## Credits

This started as a JavaScript bot built on [bedrock-protocol](https://github.com/PrismarineJS/bedrock-protocol) by PrismarineJS. The game data comes from [minecraft-data](https://github.com/PrismarineJS/minecraft-data). Some of the fighting ideas come from the AI PvP Bot by Ash Blast.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
