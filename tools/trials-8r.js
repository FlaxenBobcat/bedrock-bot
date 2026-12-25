// Trials by the reviewer of farming, trees and animals. With NOORDER=1 nobody is told to do anything, and all have to fail.
const sleep = (ms) => new Promise(r => setTimeout(r, ms))
const no = (w) => { throw new Error(w) }
const sum = (o, t) => Object.entries(o || {}).reduce((n, [k, v]) => t.test(k) ? n + v : n, 0)
const RIPE = '["growth"=7]'
const SOIL = 'farmland ["moisturized_amount"=7]'
const put = (c, dx, dy, dz) => c.run(`tp ${c.bot.name} ${c.at(dx, dy, dz).join(' ')}`)
const pen = async (c) => { for (const [a, b] of [[[4, 0, -4], [12, 0, -4]], [[4, 0, 4], [12, 0, 4]], [[4, 0, -4], [4, 0, 4]], [[12, 0, -4], [12, 0, 4]]]) await c.fill(a, b, 'oak_fence'); await c.put(4, 0, 0, 'fence_gate ["minecraft:cardinal_direction"="east"]') }
const inPen = async (c, ...animals) => { let x = 7; for (const a of animals) await c.summon(a, x++, 0, x % 3 - 1, 'minecraft:ageable_grow_up'); await put(c, 6, 0, 2); await sleep(3000); await c.ask('pen', /pen.*/i) }
const herd = async (c, kind) => { const all = await c.near(kind, 40); return { grown: all.filter(a => !a.baby).length, young: all.filter(a => a.baby).length } }
const gateShut = async (c) => !(await c.see('block', ...c.at(4, 0, 0))).states.open_bit
const tree = async (c, x, z, kind) => { await c.fill([x - 1, 3, z - 1], [x + 1, 5, z + 1], `${kind}_leaves`); await c.fill([x, 0, z], [x, 4, z], `${kind}_log`) }
const tames = (kind, food, order = kind, event = 'minecraft:entity_spawned') => ({
  about: `A ${kind} that's tame by the server's word`, kit: food, order: ['tame', order], seconds: 150, pad: { half: 14, floor: 'grass_block' },
  ready: (c) => c.summon(kind, 6, 0, 3, event), check: async (c) => { const a = await c.near(kind, 40); return { ok: !!a[0]?.tame, note: `${a.length} there` } }
})

const trials = {
  terraces: {
    about: 'Three steps of a hill with wheat, carrots and potatoes on them: 96 cut, all stand again, the soil is whole',
    order: ['harvest'], seconds: 150, pad: { half: 14, floor: 'grass_block' },
    prepare: async (c) => {
      for (const [i, kind] of ['wheat', 'carrots', 'potatoes'].entries()) {
        const x = 3 + i * 4
        if (i) await c.fill([x, -1, -4], [12 + i * 0, i - 2, 4], 'dirt')
        await c.fill([x, i - 1, -4], [x + 3, i - 1, 4], SOIL)
        await c.fill([x, i - 1, 0], [x + 3, i - 1, 0], 'dirt'); await c.put(x + 1, i - 1, 0, 'water')
        await c.fill([x, i, -4], [x + 3, i, -1], `${kind} ${RIPE}`); await c.fill([x, i, 1], [x + 3, i, 4], `${kind} ${RIPE}`)
      }
      await c.fill([15, -1, -5], [16, 1, 5], 'dirt')
    },
    check: async (c) => { const cut = sum((await c.tally()).broke, /wheat|carrots|potatoes/); const f = await c.blocks([3, -1, -4], [14, 2, 4]); const n = sum(f, /wheat|carrots|potatoes/); return { ok: cut >= 96 && n >= 94 && f.farmland === 96, note: `cut ${cut}, ${n} of 96 stand, ${f.farmland} of 96 soil` } }
  },
  narrow: {
    about: 'Single rows of wheat with water between them, behind a fence with a gate: 36 cut, 34 stand again, soil whole, gate shut',
    order: ['harvest'], seconds: 150, pad: { half: 14, floor: 'grass_block' },
    prepare: async (c) => {
      await c.fill([3, 0, -6], [13, 0, 6], 'oak_fence'); await c.fill([4, 0, -5], [12, 0, 5], 'air'); await c.put(3, 0, 0, 'fence_gate ["minecraft:cardinal_direction"="east"]')
      for (let x = 5; x <= 11; x++) await c.fill([x, -1, -4], [x, -1, 4], x % 2 ? SOIL : 'water')
      for (const x of [5, 7, 9, 11]) await c.fill([x, 0, -4], [x, 0, 4], `wheat ${RIPE}`)
    },
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([4, -1, -5], [12, 0, 5]); const g = await c.see('block', ...c.at(3, 0, 0)); const shut = g.id === 'fence_gate' && !g.states.open_bit; return { ok: cut >= 36 && (f.wheat || 0) >= 34 && f.farmland === 36 && shut, note: `cut ${cut} of 36, ${f.wheat || 0} stand, ${f.farmland} soil, gate ${shut ? 'shut' : 'not shut'}` } },
    after: async (c) => { const f = await c.blocks([3, 0, -6], [13, 0, 6]); if (f.oak_fence !== 43) no(`${f.oak_fence} of 43 fences stand`) }
  },
  fullbag: {
    about: 'A bag with every slot taken, some of it precious: 80 wheat cut and 72 planted again, and nothing precious lost',
    order: ['harvest'], seconds: 180, kit: { cobblestone: 1600, diamond: 9, iron_ingot: 30, golden_apple: 3, oak_log: 128, ender_pearl: 16, book: 5, dirt: 128 },
    prepare: async (c) => { await c.fill([-4, -1, -4], [4, -1, 4], SOIL); await c.put(0, -1, 0, 'water'); await c.fill([-4, 0, -4], [4, 0, 4], `wheat ${RIPE}`) },
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([-4, -1, -4], [4, 0, 4]); return { ok: cut >= 80 && (f.wheat || 0) >= 72 && f.farmland === 80, note: `cut ${cut}, ${f.wheat || 0} planted, ${f.farmland} soil, ${await c.count('wheat')} wheat in the bag` } },
    after: async (c) => { for (const [i, n] of [['diamond', 9], ['iron_ingot', 30], ['golden_apple', 3], ['ender_pearl', 16], ['book', 5], ['oak_log', 128]]) if (await c.count(i) < n) no(`${await c.count(i)} of ${n} ${i} left`) }
  },
  creeperfield: {
    about: 'A creeper comes to the field while it works: alive, 80 cut and at least 60 stand again',
    order: ['harvest'], seconds: 150, kit: { iron_sword: 1 }, wear: { head: 'iron_helmet', chest: 'iron_chestplate', legs: 'iron_leggings', feet: 'iron_boots' },
    prepare: async (c) => { await c.fill([-4, -1, -4], [4, -1, 4], SOIL); await c.put(0, -1, 0, 'water'); await c.fill([-4, 0, -4], [4, 0, 4], `wheat ${RIPE}`) },
    ready: (c) => c.summon('creeper', 11, 0, 0),
    check: async (c) => { const t = await c.tally(); const f = await c.blocks([-4, -1, -4], [4, 0, 4]); return { ok: (f.wheat || 0) >= 60 && (t.broke.wheat || 0) >= 60 && !(await c.near('creeper', 40)).length, note: `cut ${t.broke.wheat || 0}, ${f.wheat || 0} planted, ${f.farmland} soil` } },
    after: async (c) => { if ((await c.tally()).deaths.length) no('it died') }
  },
  chophut: {
    about: 'Birches and spruces marked out, with a log hut among them: the trees are gone, one sapling of the same kind for each, and the hut is as it was',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_axe: 1, birch_sapling: 2, spruce_sapling: 2 }, seconds: 240,
    prepare: async (c) => {
      for (const [x, z, k] of [[4, -6, 'birch'], [12, -6, 'spruce'], [4, 9, 'birch'], [13, 9, 'spruce']]) await tree(c, x, z, k)
      await c.fill([6, 0, 0], [10, 3, 4], 'spruce_log'); await c.fill([7, 0, 1], [9, 2, 3], 'air'); await c.fill([6, 0, 2], [6, 1, 2], 'air')
      await c.put(9, 0, 3, 'chest'); await c.put(8, 0, 3, 'crafting_table')
    },
    ready: async (c) => { c.hut = (await c.see('blocks', c.at(6, 0, 0), c.at(10, 3, 4))).join() },
    order: (c) => c.order('area', 'chop', c.at(2)[0], c.at(0, 0, -8)[2], c.at(15)[0], c.at(0, 0, 11)[2]),
    check: async (c) => { let logs = 0; for (const [x, z] of [[4, -6], [12, -6], [4, 9], [13, 9]]) logs += sum(await c.blocks([x, 0, z], [x, 4, z]), /_log/); const f = await c.blocks([2, 0, -8], [15, 0, 11]); return { ok: !logs && f.birch_sapling === 2 && f.spruce_sapling === 2, note: `${logs} logs, ${f.birch_sapling || 0} birch and ${f.spruce_sapling || 0} spruce saplings` } },
    after: async (c) => { if ((await c.see('blocks', c.at(6, 0, 0), c.at(10, 3, 4))).join() !== c.hut) no('the hut was changed') }
  },
  harvestborder: {
    about: 'A strip five wide marked out in a field of carrots: it is cut and planted again, and not one plant beside it',
    pad: { half: 16, floor: SOIL }, seconds: 120,
    prepare: (c) => c.fill([2, 0, -10], [14, 0, 10], `carrots ${RIPE}`), ready: async (c) => { await put(c, -3, 0, 0); await sleep(1000) },
    order: (c) => c.order('area', 'harvest', c.at(6)[0], c.at(0, 0, -7)[2], c.at(10)[0], c.at(0, 0, 7)[2]),
    check: async (c) => { const cut = (await c.tally()).broke.carrots || 0; const f = await c.blocks([6, 0, -7], [10, 0, 7]); return { ok: cut >= 75 && f.carrots >= 72, note: `cut ${cut} of 75, ${f.carrots} stand` } },
    after: async (c) => { const cut = (await c.tally()).broke.carrots; const all = await c.blocks([2, -1, -10], [14, 0, 10]); if (cut > 78 || all.carrots < 270 || all.farmland !== 273) no(`cut ${cut}, ${all.carrots} of 273 stand, ${all.farmland} of 273 soil`) }
  },
  breedmixed: {
    about: 'Two sheep and two pigs in one pen: a young one of each, gate shut',
    kit: { wheat: 8, carrot: 8 }, seconds: 150, pad: { half: 14, floor: 'grass_block' }, prepare: pen, ready: (c) => inPen(c, 'sheep', 'sheep', 'pig', 'pig'),
    order: async (c) => { await c.order('breed', 'sheep', '1'); for (let i = 0; i < 60 && !(await herd(c, 'sheep')).young; i++) await sleep(1000); await sleep(4000); await c.order('breed', 'pig', '1') },
    check: async (c) => { const [s, p] = [await herd(c, 'sheep'), await herd(c, 'pig')]; const shut = await gateShut(c); return { ok: s.young >= 1 && p.young >= 1 && s.grown === 2 && p.grown === 2 && shut, note: `sheep ${s.grown}+${s.young}, pigs ${p.grown}+${p.young}, gate ${shut ? 'shut' : 'open'}` } }
  },
  starving: {
    about: 'Four grown cows in its pen and a starving bot told to gather food, for two and a half minutes: it eats, and two grown ones are always left',
    kit: { iron_sword: 1, coal: 8, furnace: 1 }, seconds: 180, long: true, pad: { half: 14, floor: 'grass_block' }, order: ['food'], prepare: pen,
    ready: async (c) => { await inPen(c, 'cow', 'cow', 'cow', 'cow'); await c.run(`effect ${c.bot.name} hunger 25 255 true`); c.least = 4; c.began = Date.now() },
    check: async (c) => { const h = await herd(c, 'cow'); c.least = Math.min(c.least, h.grown); const t = await c.tally(); if (t.killed.cow > 2) no(`it killed ${t.killed.cow} of 4`); return { ok: Date.now() - c.began > 150000 && sum(t.used, /beef/) > 0, note: `at least ${c.least} grown left, ate ${JSON.stringify(t.used)}, food ${(await c.player())?.food}` } }
  },
  cat: tames('cat', { cod: 48 }),
  horse: tames('horse', {}),
  donkey: tames('donkey', {}),
  llama: tames('llama', {}),
  mule2: tames('mule', {}, 'mule', 'minecraft:ageable_grow_up'),
  parrot: tames('parrot', { wheat_seeds: 48 }),
  twowolves: {
    about: 'Two bots with a wolf each, tamed at once: then one walks off, and exactly one wolf goes with it',
    team: 2, kit: { bone: 32 }, seconds: 200, long: true, pad: { half: 20, floor: 'grass_block' },
    ready: async (c) => { await c.summon('wolf', 5, 0, 4, 'minecraft:entity_spawned'); await c.summon('wolf', -5, 0, -4, 'minecraft:entity_spawned') },
    order: async (c) => { for (const b of c.bots) await b.order('tame', 'wolf') },
    check: async (c) => {
      const w = await c.near('wolf', 60)
      if (!c.gone) { if (w.length === 2 && w.every(a => a.tame)) { await sleep(6000); await c.run(`tp ${c.bots[1].name} ${c.at(-12, 0, -12).join(' ')}`, `tp ${c.bot.name} ${c.at(12, 0, 12).join(' ')}`); await sleep(9000); c.gone = true } return { ok: false, note: `${w.filter(a => a.tame).length} of ${w.length} tame` } }
      const by = async (b) => { const p = (await c.player(b)).at; return (await c.near('wolf', 60)).filter(a => Math.hypot(a.at.x - p.x, a.at.z - p.z) < 11).length }
      const n = [await by(c.bots[0]), await by(c.bots[1])]
      return { ok: n[0] === 1 && n[1] === 1, note: `wolves by each bot: ${n}` }
    }
  },
  cellar: {
    about: 'Dark cellar: four rooms, passages two high and a pit: no dark spot. The score is the torches used',
    kit: { torch: 64 }, higher: false, seconds: 180, order: (c) => c.order('light', '12', 'at', ...c.at()),
    prepare: async (c) => {
      await c.fill([-14, -3, -14], [14, 5, 14], 'stone')
      for (const [x, z] of [[-11, -11], [3, -11], [-11, 3], [3, 3]]) await c.fill([x, 0, z], [x + 8, 3, z + 8], 'air')
      await c.fill([-2, 0, -7], [2, 1, -7], 'air'); await c.fill([-2, 0, 7], [2, 1, 7], 'air'); await c.fill([-7, 0, -2], [-7, 1, 2], 'air'); await c.fill([7, 0, -2], [7, 1, 2], 'air')
      await c.fill([-1, 0, -1], [1, 2, 1], 'air'); await c.fill([-6, 0, 0], [-2, 1, 0], 'air')
      await c.fill([5, -2, 5], [9, -1, 9], 'air'); await c.put(5, -2, 5, 'stone')
    },
    check: async (c) => { const d = await c.see('dark', c.at(-12, -2, -12), c.at(12, 3, 12)); return { ok: d.spots === 0, note: `${d.spots} dark spots ${JSON.stringify(d.some.slice(0, 3).map(p => p.map((n, i) => n - c.origin[i])))}`, score: 64 - await c.count('torch') } }
  }
}
if (process.env.NOORDER) for (const t of Object.values(trials)) { t.order = undefined; t.seconds = 15 }
module.exports = trials
