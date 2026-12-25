// More trials of chests and of handing things over. Run them with --file tools/trials-7.js; see docs/trials.md.

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const total = (chests, id) => chests.flatMap(b => b.items).filter(t => t.id === id).reduce((n, t) => n + t.n, 0)
const home = async (c, items = {}) => { await c.chest(0, 0, -6, items); c.home = c.at(0, 0, -6) }
const settleHome = async (c, who = c.bot) => { const said = await c.ask(`home ${c.home.join(' ')}`, /I'll use.*|I can't.*|no chest.*/i, who); if (!/I'll use/.test(said)) throw new Error('the chest is not there') }
const all = (c) => c.chests([-8, 0, -8], [8, 0, 0])
const rest = async (c) => { await sleep(1000); for (let i = 0; i < 90 && (await c.bot.state()).job; i++) await sleep(500) }
// Everyone here listens to the bots that play a person.
const LISTEN = { listenTo: Array.from({ length: 60 }, (_, i) => `Walker${i + 1}`) }
// `stock` lists everything as "In the 2 chests at home: 40 iron ingot, 3 bone."
const stock = async (c) => { const said = await c.ask('stock', /In [^\n]*?: \d[^\n]*|There's nothing in[^\n]*/); return Object.fromEntries([...said.matchAll(/(\d+) ([a-z][a-z ]*)/g)].filter(m => !/^chests?\b/.test(m[2])).map(m => [m[2].trim().replaceAll(' ', '_'), Number(m[1])])) }
const real = async (c) => (await all(c)).flatMap(b => b.items).reduce((o, t) => ({ ...o, [t.id]: (o[t.id] || 0) + t.n }), {})
const same = (a, b) => { const flat = (o) => JSON.stringify(Object.entries(o).sort()); return flat(a) === flat(b) }
const aside = (c, x = 6, z = 5) => c.run(`tp ${c.bots[1].name} ${c.at(x, 0, z).join(' ')}`)

module.exports = {
  farm: {
    about: 'Farms cobblestone: 64 of it in the home chest, and it goes on after that',
    kit: { stone_pickaxe: 4, bread: 16 }, seconds: 600, long: true, prepare: (c) => home(c), ready: (c) => settleHome(c), order: ['farm', 'cobblestone'],
    check: async (c) => { const n = total(await all(c), 'cobblestone'); return { ok: n >= 64, note: `${n} in the chest` } },
    after: async (c) => { await sleep(3000); if (!(await c.bot.state()).job) throw new Error('it stopped') }
  },
  remembers: {
    about: 'What it says is in the chests is what the server says, before and after others took from them and put things in',
    seconds: 90, long: true, prepare: async (c) => { await home(c, { iron_ingot: 40, bone: 12 }); await c.chest(4, 0, -6, { coal: 30, bone: 9 }) }, ready: (c) => settleHome(c),
    order: async (c) => {
      c.steps = []
      const look = async () => { await c.ask('chests'); await rest(c); const [a, b] = [await stock(c), await real(c)]; c.steps.push(same(a, b) ? 'same' : `said ${JSON.stringify(a)}, is ${JSON.stringify(b)}`) }
      await look()
      await c.chest(4, 0, -6, { diamond: 3 })
      await c.run(`replaceitem block ${c.at(0, 0, -6).join(' ')} slot.container 0 iron_ingot 7`)
      await look()
    },
    check: async (c) => ({ ok: c.steps.length === 2 && c.steps.every(s => s === 'same'), note: c.steps.join('; ') })
  },
  bringless: {
    about: 'Someone emptied most of the chest since it looked: it brings the 10 iron that are left, and none are lost',
    team: 2, seconds: 90, long: true, prepare: (c) => home(c, { iron_ingot: 40 }), ready: async (c) => { await settleHome(c); await aside(c) },
    order: async (c) => { await c.ask('chests'); await rest(c); await c.run(`replaceitem block ${c.home.join(' ')} slot.container 0 iron_ingot 10`); await c.order('bring', 'iron_ingot', '25', c.bots[1].name) },
    check: async (c) => { const n = await c.count('iron_ingot', c.bots[1]); return { ok: n === 10, note: `player ${n}, chest ${total(await all(c), 'iron_ingot')}, bot ${await c.count('iron_ingot')}` } }
  },
  selfstore: {
    about: 'Puts its loot away without being told, and keeps its sword and its bread',
    kit: { raw_iron: 64, bone: 40, string: 20, iron_sword: 1, bread: 8 }, seconds: 210, long: true, prepare: (c) => home(c), ready: (c) => settleHome(c),
    check: async (c) => { const b = await all(c); const n = ['raw_iron', 'bone', 'string'].map(i => total(b, i)); return { ok: n.join() === '64,40,20' && await c.count('iron_sword') === 1 && await c.count('bread') === 8, note: `${n} of 64,40,20 in the chest` } }
  },
  crowd: {
    about: 'Four bots put 64 iron each into the same chest at once: 256 in the chest',
    team: 4, kit: { raw_iron: 64 }, seconds: 90, long: true, prepare: (c) => home(c), ready: (c) => Promise.all(c.bots.map(b => settleHome(c, b))),
    order: (c) => Promise.all(c.bots.map(b => b.order('store'))),
    check: async (c) => { const n = total(await all(c), 'raw_iron'); return { ok: n === 256, note: `${n} of 256` } }
  },
  crowdtake: {
    about: 'Four bots take 16 iron each out of the same stack at once: 16 with each, none lost',
    team: 4, seconds: 60, long: true, prepare: (c) => home(c, { iron_ingot: 64 }),
    order: (c) => Promise.all(c.bots.map(b => b.order('take', 'iron_ingot', '16'))),
    check: async (c) => { const n = await Promise.all(c.bots.map(b => c.count('iron_ingot', b))); return { ok: n.join() === '16,16,16,16', note: `${n}, chest ${total(await all(c), 'iron_ingot')}` } }
  },
  nochestroom: {
    about: 'The only chest at home is full: whatever it does, its 64 iron are in its bag or in a chest',
    kit: { raw_iron: 64 }, seconds: 60, prepare: async (c) => { await home(c); const p = c.at(0, 0, -6).join(' '); await c.run(Array.from({ length: 27 }, (_, i) => `replaceitem block ${p} slot.container ${i} dirt 64`)) }, ready: (c) => settleHome(c),
    order: async (c) => { await c.order('store'); await rest(c); await sleep(2000) },
    check: async (c) => { const [bag, chest] = [await c.count('raw_iron'), total(await all(c), 'raw_iron')]; return { ok: bag + chest === 64, note: `bag ${bag}, chests ${chest}` } }
  },
  givefull: {
    about: 'The other one has no room for the bread: none of the 30 stay on the ground',
    team: 2, seconds: 60, long: true, ready: async (c) => { await c.run(`give ${c.bot.name} bread 30`, ...Array.from({ length: 36 }, (_, i) => `replaceitem entity ${c.bots[1].name} ${i < 9 ? 'slot.hotbar' : 'slot.inventory'} ${i < 9 ? i : i - 9} stone 64`)); await aside(c) },
    order: async (c) => { await c.order('give', 'bread', '10', c.bots[1].name); await rest(c); await sleep(3000) },
    check: async (c) => { const [a, b] = [await c.count('bread', c.bots[1]), await c.count('bread')]; return { ok: a + b === 30, note: `${a} there, ${b} with the bot` } }
  },
  afterdeath: {
    about: 'A player dies beside it: the player has everything again',
    team: 2, seconds: 120, long: true, person: true, settings: LISTEN, world: { rules: { keepinventory: false } },
    ready: async (c) => { await c.run(`spawnpoint ${c.bots[1].name} ${c.at(-14, 0, 8).join(' ')}`); await c.give({ diamond: 5, iron_ingot: 32, oak_log: 20, golden_apple: 2 }, c.bots[1]); await aside(c); await sleep(2000) },
    order: (c) => c.run(`kill ${c.bots[1].name}`),
    check: async (c) => { const n = await Promise.all(['diamond', 'iron_ingot', 'oak_log', 'golden_apple'].map(i => c.count(i, c.bots[1]))); return { ok: (await c.tally(c.bots[1])).deaths?.length === 1 && n.join() === '5,32,20,2' && /I'll get your things/.test(c.bot.log), note: `${n} of 5,32,20,2` } }
  }
}

// Offers what a player needs, and hands it over after a yes and not before.
const offers = (what, kit, ready, item) => ({
  about: `Offers ${what} to a player who needs it, and hands it over only after a yes`,
  team: 2, seconds: 60, long: true, person: true, settings: LISTEN,
  ready: async (c) => { await c.give(kit); await aside(c, 3, 2); await sleep(1500); await ready(c) },
  order: async (c) => {
    for (let i = 0; i < 60 && !/Offered /.test(c.bot.log); i++) await sleep(500)
    if (!/Offered /.test(c.bot.log)) throw new Error('it never offered')
    await sleep(4000)
    if (await c.count(item, c.bots[1])) throw new Error('it gave before the yes')
    await c.ask('say yes', /./, c.bots[1])
  },
  check: async (c) => { const n = await c.count(item, c.bots[1]); return { ok: n >= 1, note: `${n} ${item} with the player` } }
})
const hurt = (c) => c.run(`damage ${c.bots[1].name} 15 override`)
module.exports.offerfood = offers('food', { bread: 24 }, hurt, 'bread')
module.exports.offertotem = offers('a totem', { totem_of_undying: 2 }, hurt, 'totem_of_undying')
// The server tells others how worn a tool is when it's taken in the hand, so the player has to start using it.
module.exports.offertool = offers('a spare pickaxe', { iron_pickaxe: 1, stone_pickaxe: 1 }, async (c) => {
  await c.fill([2, 0, 4], [5, 1, 5], 'stone')
  await c.run(`replaceitem entity ${c.bots[1].name} slot.hotbar 3 iron_pickaxe 1 230`)
  await c.bots[1].order('mine', 'cobble', '3')
}, 'stone_pickaxe')
