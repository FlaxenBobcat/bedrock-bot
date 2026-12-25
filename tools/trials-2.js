// More trials for staying alive: harder places than those in trials.js. Run with --file tools/trials-2.js.

const no = (what) => { throw new Error(what) }
const alive = async (c) => { const t = await c.tally(); if (t.deaths?.length) no(`it died: ${t.deaths[0].by || t.deaths[0].cause}`) }
const pause = (ms) => new Promise(resolve => setTimeout(resolve, ms))

const falls = (height, extra = {}) => ({
  about: `Falls ${height} blocks with a water bucket: lands alive, and has its bucket of water again`,
  land: true, kit: { water_bucket: 1 }, seconds: 40,
  order: (c) => c.run(`tp ${c.bot.name} ${c.at(0, height, 0).join(' ')}`),
  check: async (c) => { const p = await c.player(); return p.onGround && p.at.y < c.origin[1] + 12 && await c.count('water_bucket') === 1 }, after: alive, ...extra
})

// How close it goes to what it should stay away from: `near` tells for a place, and each look that finds it there counts.
const strolls = (about, prepare, near) => ({
  about: `${about} The score is the share of the time it was right beside the danger`,
  pad: { half: 24 }, seconds: 60, higher: false, long: true, prepare,
  order: (c) => c.order('goto', ...c.at(20, 0, 0)),
  check: async (c) => {
    const p = await c.player()
    const [x, y, z] = [p.at.x - c.origin[0], p.at.y - c.origin[1], p.at.z - c.origin[2]]
    c.looks = (c.looks || 0) + 1
    if (near(x, y, z)) c.close = (c.close || 0) + 1
    c.way = `${c.way || ''} ${x.toFixed(1)},${z.toFixed(1)}`
    return { ok: await c.far(20, 0) < 2, note: `${c.close || 0} of ${c.looks} looks:${c.way}`, score: Math.round(100 * (c.close || 0) / c.looks) + 1 }
  },
  after: alive
})

const dies = (about, how, options = {}) => ({
  about: `${about}: everything it carried is in its bag again`,
  land: true, world: { rules: { keepinventory: false } }, kit: { diamond: 5, iron_ingot: 32, cooked_beef: 16, oak_log: 20, bread: 4, arrow: 30 }, seconds: 180,
  ready: (c) => c.run(`spawnpoint ${c.bot.name} ${c.at(0, 0, 0).join(' ')}`),
  order: async (c) => { await how(c); await pause(1500); await c.run(`kill ${c.bot.name}`) },
  check: async (c) => {
    const want = { diamond: 5, iron_ingot: 32, oak_log: 20, arrow: 30 }
    const got = {}
    for (const k in want) got[k] = await c.count(k)
    return { ok: (await c.tally()).deaths?.length === 1 && Object.keys(want).every(k => got[k] >= want[k]), note: JSON.stringify(got) }
  },
  ...options
})

module.exports = {
  fall30: falls(30),
  fall120: falls(120),
  fire: {
    about: 'In the middle of a fire 7 wide: gets out, stops burning and lives',
    pad: { half: 8, floor: 'netherrack' }, prepare: (c) => c.fill([4, 0, -3], [10, 0, 3], 'fire'), seconds: 40,
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(7, 0, 0).join(' ')}`),
    check: async (c) => { const p = await c.player(); const [x, , z] = c.at(7, 0, 0); return p.onGround && Math.max(Math.abs(p.at.x - x), Math.abs(p.at.z - z)) > 3.6 }, after: alive
  },
  snow: {
    about: 'Sunk in powder snow 3 deep and 5 wide, and called away from there: gets out alive',
    prepare: (c) => c.fill([4, -3, -2], [8, -1, 2], 'powder_snow'), seconds: 60,
    order: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(6, -3, 0).join(' ')}`); await pause(3000); await c.order('goto', ...c.at(14, 0, 0)) },
    check: async (c) => { const p = await c.player(); const [x, , z] = c.at(6, 0, 0); return p.onGround && Math.max(Math.abs(p.at.x - x), Math.abs(p.at.z - z)) > 2.6 }, after: alive
  },
  deeplava: {
    about: 'At the bottom of a pit of lava 2 deep and 3 wide: gets out alive',
    prepare: (c) => c.fill([5, -2, -1], [7, -1, 1], 'lava'), kit: { cobblestone: 32 }, seconds: 30,
    order: (c) => c.run(`effect ${c.bot.name} fire_resistance 2 0 true`, `tp ${c.bot.name} ${c.at(6, -2, 0).join(' ')}`),
    check: async (c) => { const p = await c.player(); const [x, , z] = c.at(6, 0, 0); return p.onGround && Math.max(Math.abs(p.at.x - x), Math.abs(p.at.z - z)) > 1.6 }, after: alive
  },
  lavaside: strolls('Goes past a pool of lava with room to keep away.', (c) => c.fill([4, -1, -6], [16, -1, 0], 'lava'),
    (x, y, z) => x > 2.7 && x < 18.3 && z > -8 && z < 2),
  cliffside: strolls('Goes past a pit 20 deep with room to keep away.', async (c) => { await c.fill([4, -20, -6], [16, -1, 0], 'air') },
    (x, y, z) => x > 2.7 && x < 18.3 && z > -8 && z < 2),
  wholenight: {
    about: 'From dusk to dawn in the open with nothing: alive, and back on the ground in the morning. The score is the damage it took',
    land: true, world: { time: 12200, rules: { domobspawning: true, dodaylightcycle: true } }, seconds: 660, settings: { survival: true }, higher: false, long: true,
    check: async (c) => { await alive(c); c.end ||= Date.now() + 620000; const p = await c.player(); return { ok: Date.now() > c.end, note: `at height ${Math.round(p.at.y - c.origin[1])}`, score: Math.round((await c.tally()).damage) + 1 } }
  },
  larder: {
    about: 'Nothing to do for 5 minutes among 18 animals: 16 cooked meals, and two of each kind alive',
    land: true, kit: { stone_sword: 1, stone_axe: 1, stone_pickaxe: 1, coal: 16, furnace: 1 }, settings: { survival: true, autoFood: true }, seconds: 300, long: true,
    ready: async (c) => { let i = 0; for (const [animal, n] of [['cow', 6], ['pig', 4], ['sheep', 4], ['chicken', 4]]) for (let k = 0; k < n; k++, i++) await c.summon(animal, 6 + i % 6 * 2, 3, Math.floor(i / 6) * 4 - 4) },
    check: async (c) => { const [meals, t] = [await c.count(/^cooked_/), await c.tally()]; return { ok: meals >= 16, note: `${meals} of 16, killed ${JSON.stringify(t.killed)}` } },
    after: async (c) => { const k = (await c.tally()).killed || {}; for (const [animal, n] of [['cow', 4], ['pig', 2], ['sheep', 2], ['chicken', 2]]) if ((k[animal] || 0) > n) no(`it took ${k[animal]} of the ${n + 2} ${animal}s`) }
  },
  dieincave: dies('Dies in a cave below the ground', async (c) => {
    const x = c.at(24)[0]; const z = c.at(0, 0, 10)[2]
    const ground = (await c.see('ground', x, z))?.y ?? c.origin[1]
    const y = ground - 12
    await c.run(`fill ${x - 3} ${y} ${z - 3} ${x + 3} ${y + 3} ${z + 3} air`, `tp ${c.bot.name} ${x} ${y} ${z}`)
  }),
  dieatnight: dies('Dies 40 blocks away in the middle of the night', async (c) => {
    const y = (await c.see('ground', c.at(35)[0], c.at(0, 0, 20)[2]))?.y ?? c.origin[1]
    await c.run(`tp ${c.bot.name} ${c.at(35)[0]} ${y + 1} ${c.at(0, 0, 20)[2]}`)
  }, { world: { time: 'midnight', rules: { keepinventory: false, domobspawning: true } } }),
  dieatlava: dies('Dies on the bank of a pool of lava', async (c) => {
    const x = c.at(24)[0]; const z = c.at(0, 0, 10)[2]
    const y = (await c.see('ground', x, z))?.y ?? c.origin[1]
    await c.run(`fill ${x - 6} ${y - 1} ${z - 6} ${x + 6} ${y - 1} ${z + 6} stone`, `fill ${x - 6} ${y} ${z - 6} ${x + 6} ${y + 5} ${z + 6} air`, `fill ${x + 5} ${y - 1} ${z - 3} ${x + 6} ${y - 1} ${z + 3} lava`, `tp ${c.bot.name} ${x} ${y} ${z}`)
  })
}
