// More trials for gathering, crafting and gear: node tools/trial.js shears,cake --file tools/trials-5.js. See docs/trials.md.

const has = (item, n = 1) => async (c) => { const got = await c.count(item); return { ok: got >= n, note: `${got} of ${n}` } }
const alive = async (c) => { const t = await c.tally(); if (t.deaths?.length) throw new Error(`it died: ${t.deaths[0].by || t.deaths[0].cause}`) }
const PIECES = ['helmet', 'chestplate', 'leggings', 'boots']
const HANDS = ['sword', 'pickaxe', 'axe', 'shovel']

// Four pieces worn and four tools in the bag, all of one material. The score is how many of the eight there are.
const outfit = (material) => async (c) => {
  const p = await c.player()
  if (!p) return { ok: false, note: 'not in the game' }
  const worn = Object.values(p.worn).filter(t => PIECES.some(k => t.id === `${material}_${k}`)).length
  const tools = HANDS.filter(k => p.bag.some(t => t.id === `${material}_${k}`)).length
  const n = (id) => p.bag.filter(t => t.id === id).reduce((n, t) => n + t.n, 0)
  return { ok: worn === 4 && tools === 4, score: worn + tools + 1, note: `${worn} worn, ${tools} tools, ${n(`raw_${material}`) + n(material) + n(`${material}_ingot`)} ${material} more, at height ${Math.round(p.at.y)}` }
}

// Diamond ore shut in a block of stone, and one in the open further off. Going by what's in sight, only that one is taken.
const hidden = {
  kit: { iron_pickaxe: 1 }, seconds: 60, order: ['get', 'diamond', '1'],
  prepare: async (c) => {
    await c.fill([4, 0, -4], [10, 5, 4], 'stone')
    for (const [y, z] of [[2, -2], [2, 0], [2, 2]]) await c.put(6, y, z, 'diamond_ore')
    await c.put(-12, 0, 0, 'diamond_ore')
  },
  check: has('diamond'),
  after: async (c) => { const b = await c.blocks([4, 0, -4], [10, 5, 4]); if (b.diamond_ore !== 3) throw new Error(`it dug out ${3 - (b.diamond_ore || 0)} it could not see`) }
}

module.exports = {
  onlyseen: { about: 'Takes the diamond ore in the open, not the nearer ones shut in stone', ...hidden },
  allore: { about: 'The same with onlyOreInSight off, to show that the trial can tell: this one should be spoiled', settings: { onlyOreInSight: false }, ...hidden },
  shears: { about: 'Shears from nothing', land: true, order: ['get', 'shears'], seconds: 600, check: has('shears') },
  bucket: { about: 'A bucket from nothing', land: true, order: ['get', 'bucket'], seconds: 600, check: has('bucket') },
  bow: { about: 'A bow from sticks and string', land: true, kit: { string: 3 }, order: ['get', 'bow'], seconds: 180, check: has('bow') },
  clock: { about: 'A clock with an iron pickaxe and food', land: true, kit: { iron_pickaxe: 2, cooked_beef: 16, coal: 16 }, order: ['get', 'clock'], seconds: 900, check: has('clock') },
  cake: {
    about: 'A cake from a cow, wheat, cane and an egg, with the three buckets back in its bag',
    kit: { bucket: 3, egg: 1, wheat: 3, sugar_cane: 2, oak_log: 4 }, order: ['get', 'cake'], seconds: 120,
    ready: async (c) => { for (let i = 0; i < 3; i++) await c.summon('cow', 6 + i, 0, 3) },
    check: async (c) => { const [cakes, buckets] = [await c.count('cake'), await c.count('bucket')]; return { ok: cakes === 1 && buckets === 3, note: `${cakes} cake, ${buckets} of 3 buckets` } }
  },
  iron16: { about: '16 raw iron with stone pickaxes. Three quarters of iron gear is this', land: true, kit: { stone_pickaxe: 3, stone_sword: 1, stone_axe: 1, cooked_beef: 16 }, order: ['mine', 'iron', '16'], seconds: 900, check: has('raw_iron', 16) },
  diamond3: { about: 'Three diamonds with an iron pickaxe', land: true, kit: { iron_pickaxe: 2, iron_sword: 1, cooked_beef: 16, coal: 16 }, order: ['mine', 'diamond', '3'], seconds: 900, check: has('diamond', 3) },
  fulliron: {
    about: 'Iron tools and armour from 60 ingots and wood: four pieces worn, and sword, pickaxe, axe and shovel in the bag',
    kit: { iron_ingot: 60, oak_log: 16, crafting_table: 1 }, order: ['gear', 'iron'], seconds: 150, check: outfit('iron')
  },
  ironland: { about: 'The same from an empty bag on real land. The score is how many of the eight', land: true, order: ['gear', 'iron'], seconds: 1200, higher: true, check: outfit('iron'), after: alive },
  ironteam: { about: 'Three bots told to gear up at the same place: the first has all eight', land: true, team: 3, seconds: 1200, higher: true, order: async (c) => { for (const b of c.bots) await b.order('gear', 'iron') }, long: true, check: async (c) => {
    const all = await Promise.all(c.bots.map(async b => (await outfit('iron')({ player: () => c.player(b) })).score - 1))
    return { ok: all.every(n => n === 8), score: all.reduce((n, m) => n + m, 1), note: all.join(', ') + ' of 8' }
  } },
  diamondland: { about: 'Diamond tools and armour, with an iron pickaxe and food to start with', land: true, kit: { iron_pickaxe: 1, cooked_beef: 32 }, order: ['gear', 'diamond'], seconds: 1500, higher: true, check: outfit('diamond'), after: alive },
  obsidian10: {
    about: 'Ten obsidian from a pool of lava, the pool gone, the bot unhurt',
    kit: { diamond_pickaxe: 1, water_bucket: 1, cobblestone: 32 }, seconds: 300, order: ['get', 'obsidian', '10'],
    prepare: async (c) => { await c.fill([5, -3, -3], [12, -1, 3], 'stone'); await c.fill([6, -1, -2], [11, -1, 2], 'lava') }, check: has('obsidian', 10),
    after: async (c) => { await alive(c); const t = await c.tally(); if (t.damage) throw new Error(`it lost ${t.damage} health`) }
  },
  tunnel: {
    about: 'Five minutes of mining for diamonds: no dark spot within 6 blocks of where it has been. The score is the dark spots',
    land: true, kit: { iron_pickaxe: 3, cooked_beef: 16, coal: 32, stick: 32, crafting_table: 1 }, order: ['mine', 'diamond', '64'], seconds: 420, higher: false,
    check: async (c) => {
      const p = await c.player()
      const f = [p.at.x, p.at.y, p.at.z].map(Math.floor)
      c.way ||= new Map()
      c.began ||= Date.now()
      if (f[1] < c.origin[1] - 6) c.way.set(f.join(' '), f)
      if (Date.now() - c.began < 300000) return { ok: false, note: `${c.way.size} cells` }
      const dark = new Set()
      let told = true
      for (const [x, y, z] of [...c.way.values()]) { // only the tunnel itself: caves beside it aren't its own
        const d = await c.see('dark', [x, y, z], [x, y, z])
        told = d.canTell
        d.some.forEach(s => dark.add(s.join(' ')))
      }
      return { ok: told, score: dark.size + 1, note: `${dark.size} dark of ${c.way.size} cells it walked${told ? '' : ', but the server cannot tell'}, ${await c.count('torch')} torches left` }
    }
  },
  lowland: {
    about: 'Sent for lava on flat land at height 1, with a pool 45 blocks off: two obsidian',
    kit: { diamond_pickaxe: 1, water_bucket: 1, cobblestone: 32 }, seconds: 200, order: ['get', 'obsidian', '2'], most: 2,
    ready: async (c) => { for (const [x, z] of [[45, 0], [-45, 0], [0, 45], [0, -45]]) { await c.fill([x - 4, -3, z - 4], [x + 4, -1, z + 4], 'stone'); await c.fill([x - 3, -1, z - 3], [x + 3, -1, z + 3], 'lava') } }, check: has('obsidian', 2), after: alive
  },
  mendtwo: {
    about: 'Two worn iron pickaxes and nothing else: one with less wear than either',
    kit: { iron_pickaxe: 1 }, order: ['repair', 'iron', 'pickaxe'], seconds: 60,
    ready: async (c) => { await c.run(`clear ${c.bot.name}`, `give ${c.bot.name} iron_pickaxe 1 200`, `give ${c.bot.name} iron_pickaxe 1 180`) },
    check: async (c) => { const t = (await c.player()).bag.filter(t => t.id === 'iron_pickaxe'); return { ok: t.length === 1 && (t[0].worn || 0) < 180, note: t.map(t => t.worn || 0).join(', ') + ' worn' } }
  }
}
