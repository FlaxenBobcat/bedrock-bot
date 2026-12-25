// More trials of farming, trees and animals. Run them with --file tools/trials-8.js; see docs/trials.md.

const LOGS = /_(log|stem)$/
const IDLE = 1000
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const no = (what) => { throw new Error(what) }
const sum = (counts, test) => Object.entries(counts || {}).reduce((n, [k, v]) => test.test(k) ? n + v : n, 0)

// A field on grass, nine wide, with water in the middle.
const soil = async (c, x = 0, z = 0) => {
  await c.fill([x - 5, -1, z - 5], [x + 5, -1, z + 5], 'grass_block')
  await c.fill([x - 4, -1, z - 4], [x + 4, -1, z + 4], 'farmland ["moisturized_amount"=7]')
  await c.put(x, -1, z, 'water')
}

const MARKED = [[3, -2], [11, 5]] // the corners of the land that's marked out: x and z
const BORDER = 5
const around = (c) => c.see('blocks', c.at(MARKED[0][0] - BORDER, -3, MARKED[0][1] - BORDER), c.at(MARKED[1][0] + BORDER, 8, MARKED[1][1] + BORDER))
// What isn't the same any more outside of the marks. The list goes by height, then x, then z.
const changedOutside = (c, before, after, inside = () => true) => {
  const [wide, long] = [0, 1].map(i => MARKED[1][i] - MARKED[0][i] + 1 + 2 * BORDER)
  const changes = []
  before.forEach((was, i) => {
    if (was === after[i]) return
    if (was === 'dirt' && after[i] === 'grass_block') return // grass spreads
    if (was === 'grass_block' && after[i] === 'dirt' && !/^(air|short_grass|\w*_sapling|.*leaves)$/.test(before[i + wide * long] || 'air')) return // as grass does under a tree or a rock
    const [y, x, z] = [Math.floor(i / (wide * long)) - 3, Math.floor(i % (wide * long) / long) + MARKED[0][0] - BORDER, i % long + MARKED[0][1] - BORDER]
    const marked = x >= MARKED[0][0] && x <= MARKED[1][0] && z >= MARKED[0][1] && z <= MARKED[1][1]
    if (!marked || !inside(x, y, z)) changes.push(`${was} is ${after[i]} at ${x} ${y} ${z}`)
  })
  return changes
}
const marks = (c, ...heights) => [c.at(MARKED[0][0])[0], c.at(0, 0, MARKED[0][1])[2], c.at(MARKED[1][0])[0], c.at(0, 0, MARKED[1][1])[2], ...heights.map(h => c.at(0, h)[1])]
const untouched = async (c, inside) => { const changes = changedOutside(c, c.before, await around(c), inside); if (changes.length) no(`${changes.length} changed outside: ${changes[0]}`) }
const tree = async (c, x, z, kind = 'oak') => { await c.fill([x - 1, 3, z - 1], [x + 1, 5, z + 1], `${kind}_leaves`); await c.fill([x, 0, z], [x, 4, z], `${kind}_log`) }

// Has all its pets sit and get up, over and over. Whether one sits, the world tells: it doesn't come along.
const obeys = (kind, food, times, place = async () => {}) => ({
  about: `A tame ${kind} told to stay ${times} times: each time it's still there when the bot has gone 9 blocks away. The score is how often it obeyed`,
  kit: { ...food, dirt: 8 }, long: true, seconds: 600, higher: true, pad: { half: 14, floor: 'grass_block' },
  ready: (c) => c.summon(kind, 2, 0, 2, 'minecraft:entity_spawned'),
  order: async (c) => {
    c.stayed = c.told = 0
    c.misses = []
    const pet = async () => (await c.near(kind, 60))[0]
    const done = async () => { await sleep(IDLE); for (let i = 0; i < 60 && (await c.bot.state()).job; i++) await sleep(300) }
    await c.bot.order('tame', kind)
    for (let i = 0; i < 90 && !(await pet())?.tame; i++) await sleep(IDLE)
    if (!(await pet())?.tame) no('it was never tamed')
    c.going = (async () => {
      for (; c.told < times; c.told++) {
        await place(c)
        await c.ask('pets stay')
        await done()
        const before = await pet()
        await c.run(`tp ${c.bot.name} ${c.at(before && before.at.x > c.at(0)[0] ? -9 : 9, 0, 0).join(' ')}`)
        await sleep(4 * IDLE)
        const after = await pet()
        if (before && after && Math.hypot(before.at.x - after.at.x, before.at.z - after.at.z) < 1.5) c.stayed++
        else c.misses.push(`${c.told + 1}: ${c.bot.log.slice(-1)}`)
        await c.run(`tp ${c.bot.name} ${c.at(0, 0, 0).join(' ')}`)
        await sleep(IDLE)
        await c.ask('pets follow')
        await done()
      }
    })().catch(e => { c.failed = e.message })
  },
  check: async (c) => { if (c.failed) no(c.failed); return { ok: c.told >= times && c.stayed >= times, score: c.stayed, note: `${c.stayed} of ${c.told}. ${c.misses.slice(0, 3).join(' | ')}` } }
})

const rough = { // a hillside of steps with trees on it and a hut with a flat roof
  half: 13,
  async lay (c) {
    await c.fill([-13, -1, -13], [13, -1, 13], 'grass_block')
    await c.fill([4, 0, -13], [13, 0, 13], 'grass_block')
    await c.fill([7, 1, -13], [13, 1, 13], 'grass_block')
    await c.fill([10, 2, -13], [13, 2, 13], 'grass_block')
    for (const [x, z] of [[-9, -9], [-5, 9], [-10, 3], [1, -10]]) await tree(c, x, z)
    await c.fill([-6, 0, -4], [-2, 3, 0], 'oak_planks')
    await c.fill([-5, 0, -3], [-3, 2, -1], 'air')
    await c.fill([-4, 0, 0], [-4, 1, 0], 'air')
  }
}

module.exports = {
  wholefield: {
    about: '80 ripe wheat: every one of the 80 stands again, and the soil is whole',
    order: ['harvest'], seconds: 120,
    prepare: async (c) => { await soil(c); await c.fill([-4, 0, -4], [4, 0, 4], 'wheat ["growth"=7]') },
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([-4, -1, -4], [4, 0, 4]); return { ok: cut >= 80 && f.wheat === 80 && f.farmland === 80, note: `cut ${cut}, ${f.wheat || 0} planted, ${f.farmland} of 80 soil` } }
  },
  mixed: {
    about: 'Rows of carrots, potatoes and beetroot, every other one half grown: the ripe are cut and planted again, the others are left, and the soil is whole',
    order: ['harvest'], seconds: 150,
    prepare: async (c) => {
      await soil(c)
      const kinds = ['carrots', 'potatoes', 'beetroot']
      for (let x = -4; x <= 4; x++) for (const [from, to] of [[-4, -1], [1, 4]]) await c.fill([x, 0, from], [x, 0, to], `${kinds[(x + 4) % 3]} ["growth"=${x % 2 ? 7 : 3}]`)
    },
    check: async (c) => {
      const broke = (await c.tally()).broke; const cut = sum(broke, /carrots|potatoes|beetroot/); const f = await c.blocks([-4, -1, -4], [4, 0, 4])
      const left = await c.see('blocks', c.at(-4, 0, -4), c.at(4, 0, 4))
      const wrong = [0, 1, 2, 3, 4, 5, 6, 7, 8].filter(x => left.slice(x * 9, x * 9 + 9).some(b => b !== 'air' && b !== ['carrots', 'potatoes', 'beetroot'][x % 3])).length
      const planted = sum(f, /carrots|potatoes|beetroot/)
      return { ok: cut === 32 && planted >= 71 && f.farmland === 80 && !wrong, note: `cut ${cut} of 32, ${planted} of 72 stand, ${f.farmland} of 80 soil, ${wrong} rows with another kind` }
    }
  },
  bigfield: {
    about: 'Two fields with a path between them, 160 wheat, half of the bag full: at least 150 planted again. The score is the seconds',
    order: ['harvest'], seconds: 240, kit: { cobblestone: 640, dirt: 320 }, pad: { half: 16, floor: 'grass_block' },
    prepare: async (c) => { for (const x of [-6, 5]) { await soil(c, x); await c.fill([x - 4, 0, -4], [x + 4, 0, 4], 'wheat ["growth"=7]') } },
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([-10, -1, -4], [9, 0, 4]); return { ok: cut >= 160 && (f.wheat || 0) >= 150 && f.farmland === 160, note: `cut ${cut}, ${f.wheat || 0} of 160 planted, ${f.farmland} of 160 soil` } }
  },
  areaharvest: {
    about: 'Wheat all over, and a part of it marked out: that part is cut and planted again, and outside of it nothing has changed',
    pad: { half: 20, floor: 'farmland ["moisturized_amount"=7]' }, seconds: 150,
    prepare: (c) => c.fill([-3, 0, -8], [17, 0, 11], 'wheat ["growth"=7]'),
    ready: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(-6, 0, 0).join(' ')}`); await sleep(IDLE); c.before = await around(c) },
    order: (c) => c.order('area', 'harvest', ...marks(c)),
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([3, -1, -2], [11, 0, 5]); return { ok: cut >= 72 && (f.wheat || 0) >= 68, note: `cut ${cut} of 72, ${f.wheat || 0} planted` } },
    after: untouched
  },
  areachop: {
    about: 'Six trees, two of them marked out: those are gone and planted again, and outside nothing has changed',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_axe: 1, oak_sapling: 4 }, seconds: 180,
    prepare: async (c) => { for (const [x, z] of [[5, 0], [9, 3], [0, -5], [14, 1], [6, 9], [14, 8]]) await tree(c, x, z) },
    ready: async (c) => { c.before = await around(c) },
    order: (c) => c.order('area', 'chop', ...marks(c)),
    check: async (c) => { const f = await c.blocks([3, 0, -2], [11, 8, 5]); return { ok: !sum(f, LOGS) && sum(f, /sapling/) === 2, note: `${sum(f, LOGS)} logs left, ${sum(f, /sapling/)} saplings` } },
    after: untouched
  },
  areaclear: {
    about: 'A hill of dirt and stone, a part of it marked out from two heights: that part is air, and outside of it nothing has changed',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_pickaxe: 1, iron_shovel: 1 }, seconds: 240,
    prepare: async (c) => { await c.fill([2, 0, -4], [13, 1, 7], 'stone'); await c.fill([2, 2, -4], [13, 2, 7], 'dirt') },
    ready: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(-2, 0, 0).join(' ')}`); await sleep(IDLE); c.before = await around(c) },
    order: (c) => c.order('area', 'clear', ...marks(c, 0, 2)),
    check: async (c) => { const f = await c.blocks([3, 0, -2], [11, 2, 5]); const n = sum(f, /./) ; return { ok: n === 0, note: `${n} of 216 left` } },
    after: (c) => untouched(c, (x, y) => y >= 0 && y <= 2)
  },
  hillclear: {
    about: 'A hill with steps up to it, a part of it marked out: that part is air, and outside of it nothing has changed',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_pickaxe: 1, iron_shovel: 1 }, seconds: 240,
    prepare: async (c) => { for (const [x, y] of [[0, 0], [1, 1], [2, 2]]) await c.fill([x, y, -4], [13, y, 7], y < 2 ? 'stone' : 'dirt') },
    ready: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(-3, 0, 0).join(' ')}`); await sleep(IDLE); c.before = await around(c) },
    order: (c) => c.order('area', 'clear', ...marks(c, 0, 2)),
    check: async (c) => { const f = await c.blocks([3, 0, -2], [11, 2, 5]); const n = sum(f, /./); return { ok: n === 0, note: `${n} of 216 left` } },
    after: (c) => untouched(c, (x, y) => y >= 0 && y <= 2)
  },
  hillround: {
    about: 'A hill with steps up to it only on its far side, a part of it marked out: that part is air, and outside of it nothing has changed',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_pickaxe: 1, iron_shovel: 1 }, seconds: 240,
    prepare: async (c) => { await c.fill([2, 0, -4], [13, 1, 7], 'stone'); await c.fill([2, 2, -4], [13, 2, 7], 'dirt'); await c.fill([4, 0, -5], [8, 1, -5], 'stone'); await c.fill([4, 0, -6], [8, 0, -6], 'stone') },
    ready: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(-3, 0, 0).join(' ')}`); await sleep(IDLE); c.before = await around(c) },
    order: (c) => c.order('area', 'clear', ...marks(c, 0, 2)),
    check: async (c) => { const f = await c.blocks([3, 0, -2], [11, 2, 5]); const n = sum(f, /./); return { ok: n === 0, note: `${n} of 216 left` } },
    after: (c) => untouched(c, (x, y) => y >= 0 && y <= 2)
  },
  mule: {
    about: 'A mule that is tame by the server\'s word, with a tame donkey beside it left alone',
    order: ['tame', 'mule'], seconds: 180, pad: { half: 14, floor: 'grass_block' }, ready: (c) => c.summon('mule', 6, 0, 3, 'minecraft:ageable_grow_up'),
    check: async (c) => { const m = await c.near('mule', 40); return { ok: !!m[0]?.tame, note: JSON.stringify(m.map(m => [m.tame, m.baby])) } }
  },
  parrot20: obeys('parrot', { wheat_seeds: 32 }, 20),
  wolf20: obeys('wolf', { bone: 32 }, 20),
  herd: {
    about: 'Six cows in a pen and a hungry bot with nothing but wheat: it breeds them, and never fewer than two grown ones are left',
    kit: { wheat: 16, iron_sword: 1 }, seconds: 200, pad: { half: 14, floor: 'grass_block' }, settings: { autoFood: true },
    prepare: async (c) => { for (const [a, b] of [[[4, 0, -4], [12, 0, -4]], [[4, 0, 4], [12, 0, 4]], [[4, 0, -4], [4, 0, 4]], [[12, 0, -4], [12, 0, 4]]]) await c.fill(a, b, 'oak_fence'); await c.put(4, 0, 0, 'fence_gate ["minecraft:cardinal_direction"="east"]') },
    ready: async (c) => { for (const x of [6, 7, 8, 9, 10, 11]) await c.summon('cow', x, 0, x % 3 - 1, 'minecraft:ageable_grow_up'); await c.run(`tp ${c.bot.name} ${c.at(6, 0, 2).join(' ')}`); await sleep(3 * IDLE); await c.ask('pen', /pen.*/i) },
    order: ['breed', 'cow', '3'],
    check: async (c) => { const all = await c.near('cow', 40); const [grown, young] = [all.filter(a => !a.baby).length, all.filter(a => a.baby).length]; if (grown < 2) no(`only ${grown} grown ones left`); const gate = await c.see('block', ...c.at(4, 0, 0)); return { ok: young >= 3 && !gate.states.open_bit, note: `${grown} grown, ${young} young, gate ${gate.states.open_bit ? 'open' : 'shut'}` } }
  },
  rough: {
    about: 'Steps of a hillside with trees and a hut with a flat roof, at night: no dark spot, on the roof neither. The score is the torches used',
    kit: { torch: 64 }, higher: false, seconds: 240, world: { time: 'midnight' }, order: (c) => c.order('light', '12', 'at', ...c.at()), pad: { half: 14, floor: 'grass_block' },
    prepare: rough.lay,
    check: async (c) => { const d = await c.see('dark', c.at(-12, 0, -12), c.at(12, 7, 12)); return { ok: d.spots === 0, note: `${d.spots} dark spots ${JSON.stringify((d.at || d.some || []).slice(0, 4).map(p => p.map((n, i) => n - c.origin[i])))}`, score: 64 - await c.count('torch') } }
  }
}
