# Trying the bot on a real server

`test/live.js` starts a Bedrock Dedicated Server, sends four bots into it, and checks with the server that they do what they say. It takes about a minute and a half and isn't part of `npm test`, because it needs the server's program.

```
node test/live.js --server "C:\path\to\bedrock-server-1.26.71.1"
```

Setting the environment variable `BDS` to the server's folder does the same as `--server`.

## Trying another branch

The script needn't be on that branch. Point it at the folder where the branch is checked out, after `npm ci` there:

```
node test/live.js --server <server folder> --bot ../lasting-food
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
| Takes orders in chat | Two pretend players type. If the branch has a list of who may give orders, the bot has to keep to it, also when the list changes. |
| Rejoins after a server restart | With the usual wait of 10 seconds |
| Rejoins if it tried while the server was still starting | Two bots connect the moment the server accepts connections, with a limit of 15 seconds on each step of joining. The result says how many bots the server left without an answer; if that is 0, the run missed the moment and proves nothing here. |
| Leaves cleanly, no errors in the logs | The server has to see them go |

The exit code is 0 if all passed, 1 if some failed and 2 if the run broke off. The logs of the server and of each bot are in `bedrock-bot-live/logs`.

## Other ways to run it

- `--food 300` sends in one bot with nothing to do, puts animals around it, and reports for 300 seconds how much food it lays in.
- `--duels crystals,carts,mace,pearls` only fights: pairs of bots to the death, in the styles you name. It passes if the server let them use those things, whoever wins.
  - `--rounds 10 --pairs 6` is ten rounds with six pairs at a time, the styles shared out among the pairs. It counts who won.
  - `--tactics '{"cartBehind":1}'` changes the fighting settings of the first of each pair, `--against '{"gear":0}'` those of the other. So you can see whether a change helps.
  - After each round it says how many of its 20 ticks a second the server managed. Below about 19, use fewer pairs, or lag decides the fights.
- `--restart` only tries the restart of the server, in under a minute.
- `--keep` leaves everything running after the checks, so you can join `127.0.0.1` at the port it prints. Ctrl+C ends it.
- `--seed <number>` makes a different world, `--home <folder>` puts the copy somewhere else.

## Joining a server that is still starting

A server accepts connections 2 to 3 seconds before it has finished starting. A bot that connects in that time gets no answer to its login, and the library's own time limit no longer counts then. Bots used to hang there. Now they give up after `joinSeconds` and try again.

## Not covered

Microsoft sign-in, servers on another computer, the console (`console.js`) and groups of bots in one process, fights against people, and anything that takes hours.
