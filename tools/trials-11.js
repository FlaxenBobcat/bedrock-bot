// Trials of enchanting, brewing and trading: a real village, and many bots at one villager, table or stand.
//   node tools/trial.js crowdbuy,village --file tools/trials-11.js

const sum = (list) => list.reduce((n, x) => n + x, 0)

// Closed in, so that nobody wanders off.
async function pen (c, jobs) {
  await c.fill([-14, 0, -14], [14, 1, -14], 'glass'); await c.fill([-14, 0, 14], [14, 1, 14], 'glass')
  await c.fill([-14, 0, -14], [-14, 1, 14], 'glass'); await c.fill([14, 0, -14], [14, 1, 14], 'glass')
  for (const [i, [job, block]] of jobs.entries()) {
    const x = i * 5 - 5
    await c.put(x, 0, 10, block)
    await c.summon('villager', x, 0, 8, `minecraft:become_${job}`)
  }
}

async function shares (c, item, each, paid) {
  const have = await Promise.all(c.bots.map(b => c.count(item, b)))
  const left = await Promise.all(c.bots.map(b => c.count(paid[0], b)))
  return { ok: have.every(n => n === each) && left.every(n => n === paid[1]), note: `${item} ${have}, ${paid[0]} left ${left}` }
}

const everyone = (...order) => async (c) => { await Promise.all(c.bots.map(b => b.order(...order))) }

// A village of the world itself, at an hour: the bot looks round it, then sells to and buys from whoever lives there.
const village = (hour) => ({
  about: `A real village at ${hour}: reads the villagers, then buys bread from a farmer`,
  land: true, world: { time: hour, rules: { domobspawning: true } }, most: 1, long: true, seconds: 270,
  wear: { head: 'iron_helmet', chest: 'iron_chestplate', legs: 'iron_leggings', feet: 'iron_boots' },
  kit: { iron_sword: 1, emerald: 32, cooked_beef: 16 },
  ready: async (c) => {
    const from = c.world.server.log.length
    c.world.server.tell(`execute positioned ${c.at().join(' ')} run locate structure village`)
    await new Promise(resolve => setTimeout(resolve, 5000))
    const m = /block (-?\d+), \(y\?\), (-?\d+)/.exec(c.world.server.log.slice(from)) || /(-?\d+), [^,]*, (-?\d+)/.exec(c.world.server.log.slice(from))
    if (!m) throw new Error(`no village: ${c.world.server.log.slice(from)}`)
    const [x, z] = [Number(m[1]), Number(m[2])]
    let g
    for (let i = 0; i < 40 && !g; i++) { await c.run(`effect ${c.bot.name} resistance 5 255 true`, `tp ${c.bot.name} ${x} 120 ${z}`); await new Promise(resolve => setTimeout(resolve, 1000)); g = await c.see('ground', x, z) }
    c.origin = [x, g.y + 1, z]
    await c.run(`effect ${c.bot.name} resistance 10 255 true`, `tp ${c.bot.name} ${c.at().join(' ')}`)
    await new Promise(resolve => setTimeout(resolve, 15000))
  },
  order: async (c) => {
    c.living = (await c.see('near', ...c.at(), 64, 'minecraft:villager_v2')).length ?? 0
    c.from = c.bot.log.length
    await c.bot.order('villagers')
  },
  check: async (c) => {
    const m = /I know what \d+ villagers?.*|none of the villagers.*|I see no villagers.*/.exec(c.bot.log.slice(c.from))
    if (m && !c.buying) { c.buying = true; await c.bot.order('buy', 'bread', '6') }
    const bread = await c.count('bread')
    return { ok: bread === 6, note: `${c.living} live there. ${m?.[0] || 'no report'} ${bread} bread, ${await c.count('emerald')} of 32 emeralds left` }
  }
})

module.exports = {
  villageday: village('noon'),
  villagenight: village('midnight'),
  crowdbuy: {
    about: 'Five bots buy bread from one farmer at once: each has 6 bread and has paid one emerald',
    team: 5, seconds: 150, long: true, kit: { emerald: 10 }, prepare: (c) => pen(c, [['farmer', 'composter']]),
    order: everyone('buy', 'bread', '6'), check: (c) => shares(c, 'bread', 6, ['emerald', 9])
  },
  crowdenchant: {
    about: 'Five bots enchant a pickaxe each at one table: five enchanted pickaxes, three levels and three lapis gone each',
    team: 5, seconds: 150, long: true, kit: { diamond_pickaxe: 1, lapis_lazuli: 10 },
    prepare: async (c) => { await c.fill([-2, 0, -7], [2, 1, -7], 'bookshelf'); await c.fill([-2, 0, -6], [-2, 0, -4], 'bookshelf'); await c.fill([2, 0, -6], [2, 0, -4], 'bookshelf'); await c.put(0, 0, -5, 'enchanting_table') },
    ready: (c) => c.run(c.bots.map(b => `xp 30L ${b.name}`)),
    order: everyone('enchant', 'diamond', 'pickaxe'),
    check: async (c) => {
      const all = await Promise.all(c.bots.map(b => c.player(b)))
      const good = all.filter(p => p.level === 27 && p.bag.some(t => t.id === 'diamond_pickaxe' && t.enchanted))
      const lapis = await Promise.all(c.bots.map(b => c.count('lapis_lazuli', b)))
      return { ok: good.length === all.length && lapis.every(n => n === 7), note: `${good.length} of ${all.length}, levels ${all.map(p => p.level)}, lapis ${lapis}` }
    }
  },
  crowdbrew: {
    about: 'Three bots brew three healing potions each at one stand: nine potions, three each',
    team: 3, seconds: 240, long: true, kit: { glass_bottle: 3, nether_wart: 1, glistering_melon_slice: 1, blaze_powder: 1 },
    prepare: async (c) => { await c.put(4, 0, 0, 'brewing_stand'); await c.fill([-6, -2, 3], [-3, -2, 6], 'stone'); await c.fill([-6, -1, 3], [-3, -1, 6], 'water') },
    order: everyone('brew', 'healing', '3'),
    check: async (c) => { const n = await Promise.all(c.bots.map(async b => (await c.player(b)).bag.filter(t => t.id === 'potion' && /heal/i.test(t.kind || '')).length)); return { ok: n.every(n => n === 3), note: `${n} potions, ${sum(n)} of 9` } }
  },
  librarian: {
    about: 'One new librarian that most likely doesn\'t sell mending: the bot ends up with the book',
    seconds: 420, kit: { emerald: 128, book: 5, iron_axe: 1 }, prepare: async (c) => {
      // One that took up the work by itself: the ones a command makes keep their work for good.
      await pen(c, [])
      await c.put(-5, 0, 10, 'lectern')
      for (const x of [2, 5]) await c.put(x, 0, 10, 'bed')
      await c.summon('villager', -3, 0, 8)
    },
    ready: () => new Promise(resolve => setTimeout(resolve, 25000)), // (it has to find its work)
    order: ['buy', 'mending'],
    check: async (c) => { const p = await c.player(); const t = p.bag.find(t => t.id === 'enchanted_book'); return { ok: /mending/i.test(JSON.stringify(t?.enchanted || '')), note: `${JSON.stringify(t?.enchanted)}, ${await c.count('emerald')} emeralds left` } }
  }
}
