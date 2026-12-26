# Trying the bot on a real server

`tools/live-test.js` starts a Bedrock Dedicated Server, sends four bots into it, and checks with the server that they do what they say. It takes about a minute and a half and isn't part of `cargo test`, because it needs the server's program. It needs [Node.js](https://nodejs.org) 22 or newer, and no packages.

```
cargo build --release
node tools/live-test.js --server "C:\path\to\bedrock-server-1.26.71.1"
```

Setting the environment variable `BDS` to the server's folder does the same as `--server`.

## Trying another branch

The script needn't be on that branch. Point it at the program that was built there:

```
node tools/live-test.js --server <server folder> --bot ../lasting-food/target/release/bedrock-bot.exe
```

Two runs can go side by side. Each takes its own ten ports, from 19150 up. More at once makes a laptop so busy that checks run out of time.

## What it leaves alone

It only reads from the server folder you name. The run uses a copy in `bedrock-bot-live` in your user folder (about 310 MB for each run that goes on at the same time), with a new world every time, the same seed, and none of your worlds, allow list or permissions. It uses neither port 19132 nor the LAN, so it can run next to your own server and game. It only stops programs it started. You can delete `bedrock-bot-live` whenever no run is going.

## What it checks

| Check | How |
|---|---|
| Connects and spawns | Four bots, with health and inventory |
| Reads the map, walks to a place | The server's position for the bot has to match the bot's |
| Mines wood, crafts a pickaxe | From nothing, and the server has to see the pickaxe |
| Eats when hungry | After a hunger effect |
| Respawns after dying, goes to the Nether and back | And can walk afterwards |
| Takes orders in chat | Two other bots type. The bot has to keep to its list of who may give orders, also when the list changes. |
| Rejoins after a server restart | With the usual wait of 10 seconds |
| Rejoins if it tried while the server was still starting | Two bots connect the moment the server accepts connections, with a limit of 15 seconds on joining. The result says how many bots the server left without an answer; if that is 0, the run missed the moment and proves nothing here. |
| Leaves cleanly, no errors in the logs | The server has to see them go |

The exit code is 0 if all passed, 1 if some failed and 2 if the run broke off. The logs of the server and of each bot are in `bedrock-bot-live/logs`.

## Other ways to run it

- `--light` sends in one bot, puts it in a dark hall, counts the monsters that come up there, has it light the hall and counts again.
- `--food 300` sends in one bot with nothing to do, puts animals around it, and reports for 300 seconds how much food it lays in.
- `--gather` sends in one bot, puts animals and ripe carrots around it, and tells it to gather food without saying which. It has to get more than one kind, cook the meat and stop by itself. It takes up to about ten minutes.
- `--smoker` gives one bot raw meat and what a smoker takes. It has to make the smoker, cook in it and take it along, then walk to one that's standing there, and still smelt iron in a furnace. It takes about four minutes.
- `--pens` sends in one bot and a pen of cows, and checks that it breeds them, shuts the gate, and leaves two grown ones however hungry it is. It takes about four minutes.
- `--nether` sends in one bot, which builds a portal, goes to the Nether and back, and walks past lava there. It takes about two minutes.
- `--tame` sends one bot into a field with wild animals for about two and a half minutes. It has to tame a wolf, a cat, a parrot, two horses, a donkey and a llama, and its pets have to come along or stay as told.
- `--trees` sends in one bot to cut trees, and checks that it plants them again, but not on land it was told to clear. It takes a few minutes.
- `--duels crystals,carts,mace,pearls` only fights: pairs of bots to the death, in the styles you name. It passes if the server let them use those things, whoever wins.
  - `--rounds 10 --pairs 6` is ten rounds with six pairs at a time, the styles shared out among the pairs. It counts who won.
  - After each round it says how many of its 20 ticks a second the server managed. Below about 19, use fewer pairs, or lag decides the fights.
- `--villagers` puts two farmers and four librarians in the air, and has one bot look at what they sell, sell a crop, and buy bread and an enchanted book. The server has to see what it got. It takes about 40 seconds. What a villager offers is up to the game, so now and then nobody sells a book.
- `--rides` sends one bot across a lake in a boat, over a field on a horse and along a railway in a minecart. It takes about two minutes.
- `--chests` sends one bot into a storeroom for a minute or two. It has to look in the chests by itself, put its loot away, bring things to a player, and notice a chest that has gone.
- `--build` sends one bot with a full bag to dig out and build a cellar. It has to finish, with what it dug sorted into chests beside it. It takes up to ten minutes.
- `--enchant` sends one bot into a room with an enchanting table and bookshelves. It has to take the best and the cheapest offer, enchant what it wears, fetch things from a chest, and lose nothing when it's told to stop halfway.
- `--repair` sends four bots into a room with an anvil, and one of them does most of it. It has to repair things with their material and out of two, keep their enchantments, do what it wears and what's in its other hand, fetch the material from a chest, lose nothing when it's told to stop, and see to its gear by itself. It takes about four minutes.
- `--brew` sends one bot into a room with a brewing stand and some water. It has to say what's missing, fill bottles, brew potions, have a meal while it waits, take its bottles back when it's told to stop, and leave a stand alone that's in use. It takes about three minutes.
- `--chores` sends one bot to a home with a ripe field and a dark garden, and tells it nothing. It has to harvest, put up torches, fetch wood from farther off, drop that for an order, and leave what's built alone. It takes about seven minutes.
- `--aid` sends in a bot with nothing and one in diamond armour. Alone, the first has to hide behind walls and take them down once it's safe. With the other close by, that one has to come and fight for it. It takes about two minutes.
- `--warn` sends in four bots, a player they listen to and one they don't, with creepers, husks and lava where the player does and doesn't look. Exactly one bot has to say something, and only when it's needed. It takes about three minutes.
- `--raid` puts two bots in a small village on flat land. One of them drinks an ominous bottle, and they have to win the raid. It takes about four minutes.
- `--wither` has one bot make a wither, and two fight it. It takes up to nine minutes.
- `--dragon` sends two bots through an End portal, to shoot the crystals and kill the dragon. It takes up to twenty minutes.
- `--guard` has two bots guard a place for about three minutes. They have to go round it, kill the mobs that come up at its edge, leave a visitor alone, and fight a player who attacks one of them.
- `--restart` only tries the restart of the server, in under a minute.
- `--keep` leaves everything running after the checks, so you can join `127.0.0.1` at the port it prints. Ctrl+C ends it.
- `--seed <number>` makes a different world, `--home <folder>` puts the copy somewhere else.

## Joining a server that is still starting

A server accepts connections 2 to 3 seconds before it has finished starting. A bot that connects in that time gets no answer to its login. It gives up after `joinSeconds` and tries again.

## On Linux

The two checks that restart the server can fail there: Linux keeps the server's port for a minute after it stops, so the restarted server can't be reached.

## Not covered

Microsoft sign-in, servers on another computer, the console, fights against people, and anything that takes hours.
