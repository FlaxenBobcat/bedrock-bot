# Trying features side by side

`tools/trial.js` puts many bots into one test server, gives each a task, and asks the server what came of it. With several builds of the bot it runs them side by side, on the same land, and says which does better. Like [the live test](live-test.md) it needs the server's program and [Node.js](https://nodejs.org) 22 or newer.

```
cargo build --release
node tools/trial.js wood,eat,wall --bots 8 --server <server folder>
node tools/trial.js wood --bots 8 --builds old=<program>,new=<program> --server <server folder>
```

The first command tries three things at eight places each, so 24 bots at once. The second gives each build a server of its own with the same world. `--list` shows the trials there are, and they're all in `tools/trials.js`.

The first run makes two worlds and keeps them, one of flat grass in seconds and one of ordinary land in about three minutes. Every run starts with a fresh copy of them.

## Where the answers come from

A bot can be wrong about what it did, so its word doesn't count. `tools/witness` is a small behaviour pack that runs inside the test server. It counts what each player breaks, places, eats and kills, and it can read bags, chests, enchantments, blocks and light. It's only put into the copy of the server that the test makes.

## What the results mean

| Result | Meaning |
|---|---|
| done | The server says it's true |
| stopped short | The bot ended its job, but the server says it isn't true |
| spoiled | Done, but something was lost or broken, or the bot died |
| out of time | Not true when the time was up |
| failed | Something went wrong on the way, and the note says what |
| not set up | The place wasn't ready, so this says nothing about the bot |

A build is called better if it succeeds at 30% more of the places. If both succeed about as often, it has to be over 10% better at three quarters of the places. With fewer than five places there's no verdict.

If it says that the server didn't manage 20 ticks a second, use fewer bots: the times are too long then. A computer with four cores takes about 48 bots in all.

## Writing a trial

A trial is an entry in `tools/trials.js`, or in a file of your own that you name with `--file`.

| Field | Meaning |
|---|---|
| `about` | What has to be true in the world |
| `land` | `true` for ordinary land. Otherwise it's flat grass, with stone from four blocks down. |
| `pad` | `{ half: 20, floor: 'stone' }` lays a floor of another kind, so many blocks each way |
| `kit`, `wear` | What the bot starts with in its bag and on its body |
| `prepare` | Changes the place before the bot stands in it |
| `ready` | The last touches, when the bot stands there |
| `order` | What the bot is told, such as `['mine', 'wood', '16']`, or a function |
| `check` | Asked again and again until it's true. Returns `true`, or `{ ok, note, score }`. |
| `after` | Runs once it's done, and throws if something was lost or broken |
| `seconds` | How long it may take, 120 unless you say so |
| `team` | How many bots work together at each place |
| `person` | `true` if the last of the team plays a player. The bots don't take it for one of theirs. Its name starts with `Walker`. |
| `long` | `true` if it isn't over when the bot has nothing more to do |
| `higher` | `true` or `false`: whether a higher `score` is better. The score is compared instead of the time. |
| `world` | `{ time, rules, properties }` for a server of its own, such as one at night with monsters |
| `settings` | For the bot's `config.json` |

The functions get one thing, `c`. Places count from where the bot stands: `c.put(4, 0, 0, 'chest')` is four blocks to the east. `c.see` asks the witness, `c.count(item)` is what the server has in the bot's bag, and `c.order` gives the bot an order. The rest is in `lane` in `tools/trial.js`.

A trial has to be able to fail. Run a new one without its order first.

## Asking by hand

With `--hold` everything stays running afterwards, and it prints an address to ask:

```
curl -d 'see player "TestBot1"' http://127.0.0.1:<port>/
curl -d 'bot TestBot1 get iron_pickaxe' http://127.0.0.1:<port>/
curl -d 'server time set midnight' http://127.0.0.1:<port>/
curl -d 'stop' http://127.0.0.1:<port>/
```

With several builds, put the build's name after the last slash.
