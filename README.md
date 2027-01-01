# Bedrock Bot

> [!IMPORTANT]
> **Not an official Minecraft product.** Not approved by or associated with Mojang or Microsoft.

Bots that join your Minecraft Bedrock server and help out. They gather, craft, build and farm, guard you from mobs, or fight you for practice. You control them from a web page on your PC or by typing in game chat.

Works with Bedrock 1.26.70 and 1.26.71.

## Get started on Windows

1. Download the BotConsole zip, which has the version in its name, from the [latest release](https://github.com/FlaxenBobcat/bedrock-bot/releases/latest).
2. Unpack the whole zip and open `BotConsole.exe`. Windows will probably warn you, because the program isn't signed. The `README.txt` in the zip explains this.
3. Enter your server's address, press **Test connection**, then **Save**.
4. Name a bot and press **Add bot**.

To run the bots on a home server such as Unraid, see [Docker](docs/docker.md).

## Setting up your server

You need a Bedrock Dedicated Server that you're allowed to bring bots to. In its `server.properties`:

- `online-mode=false` lets bots join without a Microsoft account.
- `player-idle-timeout=0` stops the server kicking bots that stand still.
- `max-players` needs room for the bots as well as you.
- If `allow-list=true`, add each bot's name to the allow list.

With `online-mode=true`, every bot needs its own Microsoft account, and the server has to run on the same PC as the bots to keep the sign-in safe.

## The console

The console shows each bot's health, food, position and what it's doing. 
Click a bot's name to see its inventory, queue, skin and log. The dots on its row have more, such as **Leave server** and **Work on its own**.

To give a job, tick one or more bots, pick a kind of job and then the job, and press **Start now**. The arrow beside it adds the job to the queue instead, or puts it on a schedule. To stop, start or send off several bots at once, tick them and use the buttons above the list.

At the top it says how many players are on the server and how many it allows. The server tells the console both.

Ten skins come with the bots: robot, miner, lumberjack, farmer, beekeeper, wizard, diver, fox, frog and astronaut. Each new bot gets one that few others wear. To change it, click the bot's name and pick another under **Skin**, or use a picture of your own. The bot wears it from the next time it joins.

If you quit the console the bots leave the server. When you start it again they come back and carry on.

### The map

The map shows the land the bots have seen, from above, with the bots and players on it. It fills in as they get about, and it's kept in the `bots` folder for the next time. Drag to move it and scroll to zoom.

- **Send bots somewhere:** tick them, then click a spot on the map.
- **Give them work on some land:** tick them, press **Mark out land** and drag over it. They can look it over, chop the trees, harvest the crops or clear it between two heights. Several bots share the land between them. They won't clear land with something built on it.

If you start a new world at the same address, press **View** above the map and then **Wipe map**.

## Talking to the bots

Bots ignore game chat until you add players in the console: press **Settings** and then **Game chat**. They only check the name.

Use ordinary sentences, with a bot's name or `#` in front:

- `Rex, get me some wood and meet me at the house`
- `#build me a tower 12 high and 5 wide out of oak`
- `Rex, this is the village`, and later `Rex, lead me to the village`
- `Rex why did you stop?`

The box under **Give a job** in the console takes the same sentences. If something isn't clear, the bot asks.

You can also use commands, such as `#come`, or `#Rex come` for one bot:

| Command | What it does |
|---|---|
| `come`, `follow [player]`, `stop` | Comes to you, follows someone, or stops |
| `goto <x> [y] <z>` | Goes to a place |
| `ride boat [<x> <z>]` | Crosses water in a boat: an empty one nearby, its own, or one it makes. Walks the rest. A place's name or `home` works too |
| `ride horse [<x> <z>]` | The same on a tame horse nearby. Give it a saddle if the horse has none |
| `ride minecart [<x> <z>]` | The same in a minecart, as far as the rails go |
| `ride off` | Gets off |
| `surface` | Digs up to open sky |
| `get <item> [count]` | Gets an item by mining, crafting, smelting, hunting or harvesting |
| `plan <item> [count]` | Says what getting an item would take |
| `mine <block> [count]` | Mines a block |
| `farm <item> [count]` | Keeps collecting an item and storing it in the home chest |
| `gear iron` or `gear diamond` | Makes and wears a full set of tools and armour |
| `area look <x> <z> <x> <z>` | Goes round the land between two corners until it has seen all of it. `area chop` chops the trees there and `area harvest` harvests the crops. |
| `area clear <x> <z> <x> <z> <y> <y>` | Digs out the land between two corners and two heights |
| `food` | Gathers whatever food is quickest to get, and cooks it: about 20 steaks' worth. **Gather food** in the console does the same |
| `harvest`, `plant <crop> [count]` | Harvests ripe crops and replants them, or plants new ones |
| `pen` | Marks the fenced pen you're standing in as one to look after. `pen forget` undoes it. |
| `breed [animal] [pairs]` | Feeds pairs of animals in the pen, so they have young |
| `tame [animal] [count]` | Tames a wolf, cat, parrot, horse, donkey, mule or llama, or whichever of them is nearest |
| `pets stay`, `pets follow` | Has the bot's own pets sit down where they are, or come along again |
| `fish [count]` | Fishes nearby |
| `sleep` | Sleeps until morning |
| `home [x y z]` | Sets the home chest: the one nearest you, or nearest that spot |
| `stock [item]` | Says what's in the chests at home, or how much of one thing and where |
| `bring <item> [count] [player]` | Takes something out of the chests at home and hands it over |
| `goals on`, `goals off` | Works on its own goals when it has no orders, or waits for orders. `goals` says what's still on its list. |
| `fill <item> <count>` | Gets an item until the chests at home hold that many, together with others who got the same order |
| `cook on`, `cook off` | Looks after the food for its shared home, or leaves that to whoever has lived there longest. `cook` says who does it now. |
| `settle` | Settles in a home with the other bots: joins one nearby that has room, or helps build one. `settle with <bot>` moves in with that bot, `settle leave` moves out, and `settle list` says who lives where. |
| `store` | Puts away what it doesn't need, in the chests at home |
| `chests` | Looks in all the chests at home again |
| `villagers` | Goes round the villagers nearby and remembers what each of them buys and sells |
| `trades [item]` | Says who sells or buys what. `trades mending` finds an enchanted book. |
| `buy <item> [count]`, `sell <item> [count]` | Trades with the villager that has the best price. Without a number it buys one lot, or sells all it carries. |
| `take <item> [count]`, `deposit` | Takes items from the nearest chest, or empties its bag into it |
| `give <item> [count] [player]` | Hands over items. `give gear` gives spare gear, `give all` nearly everything. |
| `return [player]` | Hands back what it picked up when you died |
| `place` | Lists the places it knows. Add `add`, `go` or `forget` and a name to save, visit or forget one. |
| `lead <place> [player]` | Shows you the way to a place |
| `build <plan> [at x y z]` | Builds from a plan file, with its lowest corner there. `build` alone lists the plans. Below the ground it digs out only the rooms, or everything if you add `clear-all` after the place. |
| `build <shape> <size> [material] [at x y z]` | Builds a `wall`, `floor`, `tower`, `bridge`, `stairs` or `house`, such as `build wall 10 3` |
| `build base` | Builds a starter house with a bed, a crafting table, a furnace, a smoker and a home chest |
| `light [blocks] [home]` | Puts torches wherever mobs could spawn, up to 16 blocks away or as far as you say (48 at most). Add `at x y z` for another place. |
| `nether`, `overworld` | Goes through a portal to the Nether, or back |
| `portal [at x y z]` | Builds a Nether portal near you, or near a place, and lights it. `portal go` goes through the nearest one, and `portal list` says which it knows. |
| `enchant <item> [with <enchantment>]` | Enchants an item at a table nearby or at home, with the best offer it has the levels for. Say `cheap` for the cheapest instead. |
| `repair [item]` | Repairs worn gear: all of it, one item, or your choice of `armour`, `tools` or `weapons` |
| `brew <potion> [long/strong] [splash] [count]` | Brews up to 12 potions at a brewing stand nearby or at home, such as `brew strong healing 3` |
| `guard [player]` | Protects a player from mobs |
| `guard home [blocks]` | Guards the home chest and 24 blocks around it, or as far as you say (4 to 48). `guard here`, `guard at <x> <y> <z>` and `guard place <name>` do the same for another spot |
| `raid` | Fights the raiders of a village nearby until the raid is over. `raid start` drinks an ominous bottle first, to bring one on. |
| `boss wither`, `boss dragon` | Fights the wither, or goes through an open End portal and fights the ender dragon. `boss wither summon [at x y z]` makes the wither first. |
| `duel [bot]` | Practice fight with you, or with another bot. Add `death` to fight to the death. |
| `status`, `pos`, `help` | Says how it is, where it is, or what it can do |
| `say <text>` | Says something in chat |

### Goals of its own

A bot normally waits for orders. In the console, press the dots on its row and then **Work on its own**, or say `goals on`, and without orders it works down this list. It takes the first thing that isn't true yet, and looks again each time, so a tool that breaks or a bed that's gone comes up again by itself.

1. It's home for the night, unless it has armour or can go mining for iron.
2. It has food with it, if there's some in the chests at home.
3. It has stone tools and a sword.
4. It has a house, with a chest and furnaces.
5. It has iron tools and armour.
6. Its loot is in the chests.
7. It has a bed in its shared home, with the bunkhouse and the big chests built.
8. There's food in the chests for everyone who lives there.
9. The chores are done, and the chests have logs, cobblestone, torches, coal and iron.
10. It has diamond tools and armour.

It goes for speed. It cuts the wood it needs before it sets off to build, builds the house of stone and goes on mining through the night, even if that gets it killed now and then. In a group, one bot in four builds the house while the others go for iron.

Your orders come first. It starts on its own goals again two minutes after your last one is done, and not at all after `stop`. When a goal comes to nothing, it goes on to the next and tries again after five minutes. Ask "what are you doing?" or "why?" and it tells you which goal it's on. The console shows it too.

### Shared homes

Tell the bots to `settle`, or tick them in the console and choose **Build** and then **A shared home**. The **Homes** tab shows who lives where. They share homes of up to 10, so a big group doesn't put up a house each. Bots that start together are split evenly: 15 make two homes, of 8 and 7. A home takes four more than it's for. With a fifth, the five newest move out and start another.

One of them picks the place, 100 to 250 blocks from where the first bot started and at least 150 from the next home. Then they build it together:

- A house with a crafting table, a furnace, a smoker, the home chest and a bed.
- A bunkhouse with room for 14 more beds. Each bot makes its own bed and sleeps in it.
- A floor with eight chests, which get sorted by kind. Say `settle` again when they're nearly full, and the bots add two more.

Bots with a shared home don't gather anything within 75 blocks of another group's home. To put bots together yourself, choose **All in one bot's home** in the console, or say `settle with <bot>`. If that bot already has a home chest, they use its home and add what's missing.

Bots with nothing to do also look after each other. One with better armour, a better sword or a better pickaxe than it needs brings it to a bot nearby that has worse, and shares its food with one that has next to none. Those from its own home come first, and the one with the least armour before the others. It keeps what it wears, enough to eat, and anything it's holding for a player. This is part of `autoChores`, and works between bots run from the same console.

**One bot for the food.** Of the bots in a home that have goals turned on, one looks after the food for all: it harvests, hunts, cooks and fills the chests. The others eat from those and don't go looking while there's some left. It's the one that has lived there longest, unless you say `cook on` to another, or open it in the console and choose **Look after the food** under **More**. When it leaves or gets an order, the next one takes over.

**Filling the chests together.** Say `fill iron_ingot 128` to several bots with the same home, or choose **Items** and then **Fill the chests** in the console. Each goes for a part of what's missing, until there are that many in the chests.

**Starting fresh.** A bot with goals turned on that's starving, with nothing to eat in its bag, the chests or a bot nearby, lets itself fall to its death close to the bed it last slept in, and comes back with a full stomach. Everything it has goes in the chests first, and it fetches it afterwards. It costs its experience levels. It never does this during an order, when mobs are close, or while it holds something for a player.

### Chests at home

Once a bot has a home chest, it keeps track of every chest and barrel within 16 blocks of it. When it's nearby with nothing to do, it looks in the ones it hasn't seen in the last hour. After two minutes with nothing to do, or sooner if its bag is filling up, it puts its loot away: with more of the same, with similar things, or in an empty chest.

It keeps its tools, weapons, armour, some food, torches, a stack of building blocks and anything it's holding for a player. It leaves trapped chests alone, puts nothing in a chest that touches a hopper, and never digs or builds to reach a chest. Your home chest is the exception: it uses that one whatever kind it is.

Ask "what's in the chests?" or "how much iron do we have?". When you say "get me 20 iron", it looks in the chests first and gets the rest itself. When it crafts, gears up or builds within 200 blocks of home, it also uses what the chests have before it goes out for more. For wood, dirt and cobblestone it only does that within 48 blocks. Bots run from the same console share what they know.

### Guarding a base

Say `Rex, guard the house`, or choose **Protect** and then **Guard a place** in the console. The bot walks around the place day and night and goes after any mob that comes near, until you tell it to stop. It wears iron armour or better for this. It takes that from the chests at home if there is any, and otherwise makes it first, which takes a while. Several bots guarding the same place spread out around it.

Players who come by are left alone. If one hits a bot or someone on your list of players to listen to, the bot tells them to stop. If they do it again within half a minute, it fights them until they die or leave. It never fights your own bots or anyone on that list, and it doesn't use crystals or TNT near your base.

It only goes after mobs it can see or that stand under open sky, so it won't dig for the ones in caves below.

### Trading with villagers

Take a bot to a village and say `Rex, look at the villagers`. It walks up to each one within 48 blocks and remembers what they buy and sell. Your other bots know it too, as long as they run from the same console.

Then say "buy 12 bread", "buy me a mending book" or "sell your wheat". The bot goes to the villager with the best price, and on to the next one if that one runs out. It pays with what it carries, and fetches the rest from the chests at home. It never uses anything enchanted or renamed as payment, or anything it's holding for a player. On its way to a villager's side it doesn't dig or build.

If nobody nearby sells the enchanted book you want, the bot asks a new librarian for other offers. It takes the lectern away and puts it back, over and over, until the book comes up, for up to 10 minutes. It needs a book and some emeralds before it starts, and it only does this by day, with a librarian nobody has traded with yet. A lectern inside a building your bots put up stays where it is.

Villagers don't trade while they sleep, and a baby or one without work has nothing to sell.

### Enchanting

Say `Rex, enchant your pickaxe with fortune`, or just `enchant your pickaxe` for the best offer. The bot uses an enchanting table within 48 blocks, or one near its home chest. It takes the item and up to 3 lapis lazuli from its bag or the chests at home, and pays with its own levels. It can enchant tools, weapons, armour and books, also armour it's wearing.

The table decides what's on offer. If it doesn't have the enchantment you asked for, the bot says what it does have. Enchanting something else first, such as a book with `enchant book cheap`, changes the offers.

### Repairing gear

Say `Rex, repair your gear`, or name something, as in `repair your diamond pickaxe`. Two worn ones of the same plain item become one, which costs nothing and can be done anywhere. For anything else the bot uses an anvil within 48 blocks, or one near its home chest. There it uses the material the item is made of, such as diamonds for a diamond pickaxe, from its bag or the chests at home, and pays with its own levels. As for any player, an anvil breaks after a while. An enchanted or named tool that's about to break is put away until it's repaired, and the bot makes a plain one to carry on with. Things like bows, tridents and fishing rods have no such material, so they need a second worn one.

Enchantments and names stay on the item. The bot never uses up anything enchanted, named or held for a player to repair something else. `repair` without a name leaves out what's hardly worn, and plain wooden and stone things. To get your own gear repaired, give it to the bot, have it do the repair and ask for it back.

A bot near its home chest also repairs its gear by itself when it has nothing to do, once something is half worn. It leaves out what's cheaper to make again, things with Mending, and anything that takes netherite.

### Brewing

Say `Rex, brew 3 healing potions`. The bot uses a brewing stand within 48 blocks, or one near its home chest. If another bot is brewing there, it waits for its turn. It takes the ingredients from its bag or the chests at home, with nether wart and glass bottles or water bottles, fills the bottles at water nearby, and waits at the stand until they're done. Each step takes 20 seconds. If something is missing, it says what before it starts. Tell it to stop and it takes its bottles back out.

It can brew healing, regeneration, strength, swiftness, fire resistance, night vision, water breathing, slow falling, leaping, invisibility, poison, weakness, harming and slowness. Add `long` (redstone) or `strong` (glowstone dust) where the game has such a potion, and `splash` (gunpowder) for ones to throw. The stand burns blaze powder: one is enough for 20 steps.

### Chores around home

After two minutes with nothing to do, a bot within 48 blocks of its home chest looks for something useful to do there. It only does this by day, and only when it's healthy and has room in its bag:

- **Worn gear:** repairs its own, as described above.
- **Crops:** harvests what's ripe within 32 blocks, plants it again and puts the harvest in the chests.
- **Dark spots:** puts up to 24 torches at a time where mobs could spawn, up to 16 blocks from the chest. It uses the torches it has or finds in the chests. If you take one away, it won't put another there until the console is restarted.
- **Running low:** gets more when the chests have fewer than 32 logs, 64 cobblestone or 16 torches. It gets those at least 40 blocks from home, so it leaves no holes in your garden.

Each chore is for one bot at a time, so the others don't all run after it. A bot drops its chore as soon as you give it an order. Tell it to stop, and it does no chores until its next order.

It doesn't break anything it can tell was built, and puts torches only on natural ground and rock. It does harvest your crops, so if you want a field left alone, add it to `keepAway`. To turn chores off, untick **Do chores around home** in **Settings**, under **When idle**.

### Jobs on a schedule

Choose a job in the console as usual, but instead of **Start now**, press the arrow beside it and then **Schedule**. That works for land marked out on the map too, so a bot can harvest your field every morning. Then say when: at set times on the days you choose, or every so often, from 5 minutes to 7 days.

- A bot that's busy finishes its job first, and then does the planned one before the rest of its queue. A job that never ends, such as following you, isn't finished by itself. Tick **Interrupt a job it's busy with** to have the bot break off and carry on afterwards. It won't break off a trade or a delivery halfway.
- A bot that isn't in the game skips that time. Tick **Join the server for it** and it joins, does the job and leaves again.
- Jobs with coordinates stay on the server and in the dimension you chose. The bot skips a run if it's somewhere else. If an older schedule has no saved server and dimension, remove it and make it again in the right world.
- The console has to be running. If it was closed at a set time, the bot does the job up to 15 minutes late, and after that skips it.
- “Stop job” also drops planned jobs that were waiting for that bot. They come round again at their next time.

The **Schedule** tab beside **Give a job** shows what's planned, when it's next and how it went the last time. Its dots let you start a job early, change its times, pause it or remove it.

Times are by the clock of the computer the console runs on. In Docker, set `TZ` to your time zone.

### Trees

A bot plants a tree again wherever it has cut one down. It does this once it has nothing else to do, so getting wood takes no longer, or as part of the job for `area chop` and for a `farm` without a number. If it has no sapling, it picks leaves until one drops. It doesn't plant within three blocks of its own buildings or on land it was told to clear, and it leaves out mangroves.

### Keeping animals

Stand in a pen that has a fence and a gate all the way round, and say `Rex, this is our pen`. All your bots look after it from then on:

- When a bot has nothing to do, it feeds pairs of animals until there are about ten of a kind. It uses wheat (cows and sheep), carrots, beetroot or potatoes (pigs), seeds (chickens) and dandelions or carrots (rabbits), from its bag or the chests at home.
- When it needs food it may take animals from the pen, but it always leaves two grown ones of each kind. It never takes young ones, or animals with a name.
- It waits until no animal is by the gate before it opens it, and shuts it again.

Animals in any other pen are left alone.

### Going to the Nether

Say `Rex, go to the Nether`, and the bot walks to the nearest portal it knows or can see and goes through. `Rex, go back to the Overworld` brings it home the same way. It remembers where each portal comes out, and bots run from the same console share that.

`Rex, build a portal` makes one near you: 10 obsidian, lit with flint and steel or a fire charge. What it doesn't have it takes from the chests at home or gets itself, and for obsidian that means a diamond pickaxe, so it's a lot quicker if you hand it some.

In the Nether it keeps away from lava and fire where there's room, doesn't jump over lava, and wears a piece of golden armour if it carries one, so piglins leave it alone. It doesn't gather anything there by itself yet.

### Taming animals

Say `Rex, tame a wolf`. The bot looks for one if there's none in sight.

- Wolves take bones, cats take raw cod or salmon, and parrots take seeds. The bot uses what's in its bag or the chests at home, and otherwise goes and gets some.
- Horses, donkeys, mules and llamas take no food. The bot gets on until they stop throwing it off. After that anyone can ride a horse, donkey or mule with a saddle.
- A wolf, cat or parrot belongs to the bot that tamed it, and the game has no way to pass it on to you. It follows that bot. Say `Rex, tell your pets to stay` to leave them somewhere. A parrot likes to sit on the bot's shoulder, and the bot steps down from two blocks of dirt or the like to get it off.

It leaves alone animals that are tame already, have a name, or are on a lead.

### Raids and bosses

Say `Rex, defend the village` when a raid is on, and the bot goes for the raiders until the raid is over. If it carries an ominous bottle, `Rex, start a raid` brings one on in the village it's in.

`Rex, fight the wither` and `Rex, fight the ender dragon` are for bots with good gear. A bot wants a full set of iron armour or better, an iron sword or better, a bow and 64 arrows, and says what it lacks. Add `anyway` to the exact command, as in `boss dragon anyway`, to send it regardless. Golden apples help a lot, and so does a second bot.

- **The wither.** Give the bot 4 soul sand and 3 wither skeleton skulls and say `Rex, summon the wither`. A wither blows up everything around it, so the bot won't make one within 100 blocks of its home or 24 blocks of anything built. It picks up the nether star afterwards.
- **The ender dragon.** Take the bot to an End portal that's already open. It shoots the crystals off their towers and then fights the dragon. It leaves the two crystals that have a cage around them. It needs building blocks to get over to the island, so give it a stack of cobblestone. It doesn't come home by itself: the way back is the portal in the middle.

### Building from a plan

Builders remember where they put scaffolding and what block they used. If they can't take it down, they try again when work resumes. They leave it alone if the block has changed type or an older save only recorded its position. If you replace a temporary block with another of the same type, the bots can't tell them apart.

Plans are `.schem`, `.schematic`, `.litematic` or `.mcstructure` files. Choose one in the console, or put it in the `plans` folder beside `config.json`. A file may be up to 256 MB, and a plan up to 2048 blocks long and wide, 512 high, and 200 million blocks of space in all, counting the empty ones. The bot gets the materials, clears the site and builds it in survival. Below the ground it digs out the rooms and leaves the rock around them, also where a plain block would be hidden behind the walls. To get to rooms that have no way in yet it digs tunnels, and it doesn't fill in the parts of them that lie outside the plan's walls. Several bots spread out to where the most work is left. The console shows how much of a plan counts as rooms, and you can have everything cleared instead. Give the same order again to repair the building or carry on with it.

When a bot's bag is filling up, it puts chests beside the building and takes there what it doesn't need. They stand in walls, six wide and three high, on the flattest land there, which it clears and levels. Stone and earth have walls of their own, and things there are few of share one. Bots run from the same console share them. It says where they are. When these walls are full, more go up behind and beside them for as long as the building needs them, up to about 20,000 chests, and if a bot can't make one, it throws rock and earth away. In front of every wall is a level floor, also of those that stand already: bots clear what lies there and fill the holes. They build around anything you've put there, leave it as it is, and use your furnaces, blast furnaces and crafting tables there instead of adding more. With `autoStore` set to `false` it makes no chests.

On a tall building everyone works on the same five layers, from the bottom up, and nobody starts on the next five until there's too little left to keep everyone busy. A few bots finish that. A bot that has finished its part helps the others there. When there's no room for one more, it clears up or fetches materials for the next layers. Blocks the bots can't get or can't place are left for later and tried again after 15 minutes. If nothing gets done for 3 minutes, they move up all the same.

When four or more bots build something at least 10 blocks deep, one of them digs stairs in the rock beside the pit, with openings into it on the way. They all use those stairs, and they stay when the building is done. Bots with ladders in their bags put one up on a steep wall of four blocks or more, and everyone nearby shares it. If it's too short, the next bot makes it longer. Bots with scaffolding in their bags use that instead: they put up a tower, climb it from the inside, and once they're back at the bottom they break the lowest block and pick up what comes down. Everyone nearby shares a tower too. Put scaffolding in the chests beside the building and the builders take some along when they fetch materials. Bots take back the blocks they stood on when they move on. A few of them clear up what's left: old pillars and bridges, and ladders that aren't in the plan and are one too many or haven't been used for ten minutes.

With four or more bots on a big build, a few of them work for the rest: they put up chests, make stone shovels and pickaxes, and bring food. Where there's water near the chests, the ones on food also sow a field beside it, with the potatoes, carrots and seeds from the chests. They harvest what's ripe, bake it and put it in the chests.

In the console the plan is also drawn on the map, at its real size. Click the map where its middle should go, and X, height and Z are filled in. The slider shows one layer at a time, and “Put this layer at ground level” sets the height by it, for a plan that has a cellar or lies underground.

“3D view” turns the map into the land with the building on it, as a see-through ghost that moves along when you change the numbers. The slider cuts it off at a layer, and “See through the ground” shows what’s below. Land is shown up to 32 chunks away, as far as the bots have seen it. W, A, S and D move you about, and “Full screen” lets you fly through it with the mouse to look around.

## Features

**Coded** means it's in the program. **Confirmed working** is filled in by hand, once we've watched a bot do it in the game. Blank means it hasn't been checked yet.

| Feature | Coded | Confirmed working |
|---|---|---|
| **Joining and control** | | |
| Joins, and rejoins after a restart | Yes | |
| Signs in with a Microsoft account | Yes | |
| Comes with ten skins, so bots don't look the same | Yes | |
| Up to 48 bots at once, or as many as you set | Yes | |
| Control from the console | Yes | |
| Draws a map of the land the bots have seen | Yes | |
| Sends bots to a spot clicked on the map | Yes | |
| Shows a building plan on the map before it's built | Yes | |
| Sorts what it digs up for a build into chests beside it | Yes | |
| Shows a building plan in 3D on the land | Yes | |
| Only takes chat orders from players you choose | Yes | |
| Understands ordinary sentences | Yes | |
| Runs in Docker | Yes | |
| **Staying alive** | | |
| Eats, and swaps worn armour | Yes | |
| Keeps a supply of food | Yes | |
| Gathers any food it can find when told to | Yes | |
| Cooks food in a smoker, and makes one when it has the wood | Yes | |
| Gets out of lava, fire, water and sand | Yes | |
| Breaks a long fall with water | Yes | |
| Survives the night without armour | Yes | |
| Sleeps in a bed | Yes | |
| Fetches its things after dying | Yes | |
| **Getting around** | | |
| Walks, digs, bridges and climbs | Yes | |
| Follows a player | Yes | |
| Turns its head smoothly, and looks around when idle | Yes | |
| Looks for a player it has lost sight of | Yes | |
| Remembers named places | Yes | |
| Leads you to a place | Yes | |
| Tries another way when it's stuck | Yes | |
| Uses boats, horses or minecarts | Yes | |
| Goes to the Nether and back by itself | Yes | |
| Builds and lights a Nether portal | Yes | |
| **Gathering and crafting** | | |
| Gets and crafts items from nothing | Yes | |
| Makes a full set of iron gear | Yes | |
| Makes a full set of diamond gear | Yes | |
| Works its way up to diamond gear by itself when idle | Yes | |
| Fishes | Yes | |
| Fills buckets and makes obsidian | Yes | |
| Lights the tunnels it works in | Yes | |
| Lights an area so mobs can't spawn | Yes | |
| Mines only ore it has seen | Yes | |
| Bots don't go for the same ore or tree | Yes | |
| Enchants gear at an enchanting table | Yes | |
| Brews potions at a brewing stand | Yes | |
| Repairs worn gear | Yes | |
| **Farming and storage** | | |
| Harvests and plants crops | Yes | |
| Collects an item and stores it in its chest | Yes | |
| Remembers what's in the chests at home | Yes | |
| Puts its loot away by itself | Yes | |
| Shares a home with other bots, each with its own bed | Yes | |
| Crafts and builds with what's in the chests before going out for more | Yes | |
| Away from home, drops junk and gear it has better of | Yes | |
| Brings you things from the chests | Yes | |
| Sorts items into different chests | Yes | |
| Chops, harvests or clears land marked out on the map | Yes | |
| Replants trees | Yes | |
| Breeds the animals in a pen, and only eats what's over two grown ones of each | Yes | |
| Tames wolves, cats, parrots, horses, donkeys, mules and llamas | Yes | |
| **Building** | | |
| Builds from a schematic | Yes | |
| Builds walls, floors, towers, bridges, stairs and houses | Yes | |
| Climbs on scaffolding, and takes it down again | Yes | |
| Builds a starter base | Yes | |
| Several bots build together | Yes | |
| Guards a base | Yes | |
| **Fighting** | | |
| Fights mobs, and leaves a fight it's losing | Yes | |
| A bot in good armour protects bots without any | Yes | |
| Takes down the walls it hid behind once it's safe | Yes | |
| Duels with a sword, a mace or crystals | Yes | |
| Duels with TNT minecarts or ender pearls | Yes | |
| Fights several players at once | Yes | |
| Fights raids and bosses | Yes | |
| **Helping players** | | |
| Guards a player from mobs | Yes | |
| Hands you items | Yes | |
| Joins in when you chop trees or dig ore, and stays near you | Yes | |
| Comes over and waves when you turn up, and crouches and jumps along with you | Yes | |
| Stops when you hit it, and leaves that tree, ore or mob alone | Yes | |
| Brings back your things after you die | Yes | |
| Offers food, a totem or a spare tool | Yes | |
| Buys from villagers and sells to them, at the best price it knows | Yes | |
| Warns you about danger you haven't seen, such as a creeper behind you | Yes | |
| Gives other bots armour, a sword, a pickaxe or food it can spare | Yes | |
| **Working alone** | | |
| Works through a queue of jobs | Yes | |
| Finds its own jobs when idle: food, sleep, gear and chores around home | Yes | |
| Works on its own goals: home, tools, iron gear, food, supplies and diamond gear | Yes | |
| Fills the chests together with other bots | Yes | |
| Has one bot look after the food for a shared home | Yes | |
| Starts fresh from its bed when it's starving | Yes | |
| Runs jobs on a schedule | Yes | |

## Run it from the code

You need [Rust](https://rustup.rs).

- `cargo run --release` starts the console at http://localhost:8440.
- `cargo run --release -- bot` starts one bot without the console, using `config.json`. Its page is at http://localhost:8420, and its chat commands start with `!` instead of `#`.
- `powershell -ExecutionPolicy Bypass -File tools\make-app.ps1` builds the Windows program.
- `cargo test` runs the tests. To test on a real server, see [the live test](docs/live-test.md). To see whether a change made the bots quicker, see [timing the bot](docs/benchmarks.md).

### Settings

Settings are in `config.json`, in the folder you start the program from. The console sets the main ones for you.

| Setting | Meaning |
|---|---|
| `host`, `port` | The server's address |
| `username` | The bot's name, when run without the console |
| `offline` | `false` to sign in with a Microsoft account. Keep the `auth-cache` folder this makes private. |
| `listenTo` | Players who may give orders in game chat, such as `["Steve"]` |
| `commandPrefix` | What chat commands start with, `!` unless you set it |
| `reconnectSeconds` | How long to wait before rejoining. `0` turns it off. |
| `joinSeconds` | How long joining may take before it tries again, `45` unless you set it |
| `panelPort` | The port of a single bot's page. `false` turns the page off. |
| `autoRespawn` | `false` to stay dead after dying |
| `autoFood` | `false` to stop it stocking up on food ahead of time |
| `autoStore` | `false` to stop it looking in chests and putting things away when it has nothing to do |
| `autoChores` | `false` to stop it doing chores around home when it has nothing to do. The console has this under **Settings**. |
| `homeSize` | How many bots share a home, `10` unless you set it and 10 at most. The console has this under **Settings**. |
| `autoGear` | `false` to stop it working on its own gear when it has nothing to do. The console has this under **Settings**. |
| `warnPlayers` | `false` to stop it warning the players it listens to or follows about danger they don't see. The console has this under **Settings**. |
| `replantTrees` | `false` to stop it planting trees again where it has cut them |
| `plansFolder` | Where the building plans are |
| `onlyOreInSight` | `false` to go straight to ore hidden in the rock, which is quicker. Otherwise it only mines ore it has seen, as a player has to. The console has this under **Settings**. |
| `maxBots` | How many bots may run at once, `48` unless you set it and 500 at most. The console has this under **Settings**. If the server gets so busy that bots don't get in, raise `joinSeconds` too. |
| `keepAway` | Places to leave alone, such as `[{ "x": 0, "z": 0, "r": 50 }]` |

These environment variables move things: `CONSOLE_PORT` (8440), `CONSOLE_CONFIG` (`config.json`), `CONSOLE_DATA` (`bots`) and `CONSOLE_SIGN_IN` (`auth-cache`). `CONSOLE_OUTSIDE=1`, which the Docker image sets, lets other computers on your network open the page.

## If something goes wrong

- **"Can't join":** the server, your game and the bots all need matching versions. Check for a newer release after Minecraft updates.
- **A bot can't rejoin (`server_id_conflict`):** the server still thinks it's online. Type `kick <bot name>` in the server's console.

## Helping out

Anyone can send changes. Start from the `dev` branch and open your pull request into `dev`, not `main`. [AGENTS.md](AGENTS.md) explains how the code is laid out.

Every change to `dev` makes a test version, marked **Pre-release** on the [releases page](https://github.com/FlaxenBobcat/bedrock-bot/releases). Once it has been tried in the game, it goes into `main` and becomes a normal release.

## Licence

Copyright (c) 2026 FlaxenBobcat and jwf-ctrl. Free software under version 3 of the [GNU General Public License](LICENSE): you may use, change and share it, and if you pass on your own version, its code has to be open under the same terms.

## Credits

The first bot was built on [bedrock-protocol](https://github.com/PrismarineJS/bedrock-protocol) by PrismarineJS. The game data comes from [minecraft-data](https://github.com/PrismarineJS/minecraft-data). Some of the fighting ideas come from the AI PvP Bot by Ash Blast. The ideas for the chest memory, for breeding animals, for enchanting, for brewing and for trading with villagers come from [BedrockBot](https://github.com/RAZKOM/BedrockBot) by RAZKOM. The 3D view is drawn with [three.js](https://threejs.org), and the idea for it comes from [prismarine-viewer](https://github.com/PrismarineJS/prismarine-viewer) by PrismarineJS. The ten skins were drawn for this project and have the same licence as the code.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
