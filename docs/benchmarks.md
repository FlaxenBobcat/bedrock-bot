# Timing the bot at its jobs

`tools/bench.js` gives bots the same jobs on the same land every time, and writes down how long they took, what they got and what went wrong. Run it before and after a change, and it shows whether the bot got better.

It uses a Bedrock Dedicated Server like [the live test](live-test.md) does: a copy with a new world, never your own. It needs [Node.js](https://nodejs.org) 22 or newer.

```
cargo build --release
node tools/bench.js --server "C:\path\to\bedrock-server-1.26.71.1" --name before
```

Then make the change, build again, and:

```
node tools/bench.js --server "C:\path\to\bedrock-server-1.26.71.1" --name after
node tools/bench.js --compare before,after
```

To time a program from somewhere else, such as a release, add `--bot <path to bedrock-bot.exe>`.

## The jobs

| Job | What the bot is told | What it starts with | Most time it gets |
|---|---|---|---|
| `wood` | `mine wood 16` | Stone tools | 4 minutes |
| `cobble` | `mine cobble 32` | Stone tools | 4 minutes |
| `coal` | `mine coal 16` | Stone tools | 5 minutes |
| `iron` | `mine iron 8` | Stone tools | 7 minutes |
| `diamond` | `mine diamond 2` | Iron tools | 10 minutes |
| `pickaxe` | `get iron_pickaxe` | Nothing | 10 minutes |
| `harvest` | `harvest` | Nothing, beside a field of 80 ripe wheat | 5 minutes |
| `chest` | `deposit` | 20 stacks of 16, beside an empty chest | 1 minute |
| `walk` | `goto`, 100 to 180 blocks away | Nothing | 4 minutes |

`--jobs wood,iron` does only those. Everything together takes about 15 minutes.

## How it's kept fair

- Every job gets a new world with the same seed, so nothing is left over from the job before.
- Five bots do the job at the same time, each on its own spot, far from the others. The spots are the same every time: grass, a beach, a forest, a mountain and a shore.
- It's always noon and dry, there are no monsters and nobody gets hungry.
- The time runs from the order until the bot says it's done, so for mining it includes coming back up.
- If the server can't keep up with 20 ticks a second, it says so. Those times are too long, so close other programs and try again.

The same bot still takes a little longer one time than another. `--rounds 3` does everything three times, for when a difference is small.

## Reading the results

After a run there is a line for each job: how many of the five finished, the usual time (the middle one), the quickest and slowest, how much it would get in an hour, and what it spent its time on. For a spot where it went wrong, the bot's own words say why.

`--compare` puts two runs side by side. It only calls a job quicker or slower if the usual difference is 10% or more and at least four out of five spots agree. Otherwise it says "about the same".

The results are in `bedrock-bot-live/bench` in your user folder, one file for each name, and the logs of the server and the bots are in `bedrock-bot-live/logs`.

## Adding a job

Add a line to `JOBS` in `tools/bench.js`: the order, the item to count, and how long it may take. If the job needs something in the world, write a function for it like `field` or `chest`.

The spots only fit the seed they were picked for. If a new version of the game makes different land, the script says that a bot isn't at its spot, and new ones have to be picked.
