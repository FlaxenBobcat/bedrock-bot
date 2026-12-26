// Trials of bots that share out the work of one home, and of bots that work on goals of their own. Run them with
// --file tools/trials-15.js; see docs/trials.md.

const fs = require('fs')
const path = require('path')

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const KINDS = { head: 'helmet', chest: 'chestplate', legs: 'leggings', feet: 'boots' }

const stored = async (c, id) => (await c.chests([-1, 0, -7], [1, 0, -5])).flatMap(b => b.items).filter(t => t.id === id).reduce((n, t) => n + t.n, 0)
const live = async (c) => {
  await Promise.all(c.bots.map(b => b.order('home', ...c.at(0, 0, -6))))
  for (let i = 0; i < 60 && (await Promise.all(c.bots.map(b => b.state()))).some(s => s.job); i++) await sleep(500)
}

// Iron in veins of four on bare rock, 50 to 80 blocks from home.
const ore = async (c) => {
  await c.chest(0, 0, -6)
  await c.fill([-10, -1, 48], [11, 0, 82], 'stone')
  for (let z = 50; z < 82; z += 4) for (const x of [-8, -4, 0, 4, 8]) await c.fill([x, 1, z], [x + 1, 2, z], 'iron_ore')
}
const iron = (team) => ({
  about: `${team} bot${team > 1 ? 's' : ''} with a home chest and pickaxes: 128 iron in the chest. The score is the seconds it took`,
  team, together: team > 1, long: true, most: 1, seconds: 600,
  kit: { stone_pickaxe: 3, coal: 24, furnace: 1, cooked_beef: 16, oak_log: 8 },
  prepare: ore, ready: live,
  order: async (c) => { c.from = Date.now(); await Promise.all(c.bots.map(b => b.order('fill', 'iron_ingot', '128'))) },
  check: async (c) => { const n = await stored(c, 'iron_ingot'); return { ok: n >= 128, note: `${n} in the chest`, score: Math.round((Date.now() - c.from) / 1000) } }
})

const homecook = {
  about: 'Three bots on their own with a home chest: the one in charge of food fills it with cooked meat, and the other two hardly hunt',
  team: 3, together: true, seconds: 240, kit: { oak_log: 16, stone_axe: 1, stone_pickaxe: 1, stone_sword: 1, coal: 16, furnace: 1 }, settings: { autoFood: true },
  prepare: async (c) => { await c.chest(0, 0, -6); for (let i = 0; i < 16; i++) await c.summon('cow', 20 + i % 4, 0, 10 + (i >> 2)) },
  ready: async (c) => {
    await live(c)
    for (const b of c.bots.slice(1)) await c.see('forget', b.name)
    await c.bots[0].order('settle', 'with', c.bots[0].name)
    await sleep(2000)
    await Promise.all(c.bots.slice(1).map(b => b.order('settle', 'with', c.bots[0].name)))
    await sleep(3000)
    await Promise.all(c.bots.map(b => b.order('stop')))
    // This home is finished as it is.
    const file = path.join(c.bot.home, 'bots', 'households.json')
    const all = JSON.parse(fs.readFileSync(file, 'utf8'))
    for (const h of Object.values(all)[0].homes) Object.assign(h, { laid_out: true, house: null, bunks: null, stores: null })
    fs.writeFileSync(file, JSON.stringify(all))
    await sleep(3000)
  },
  order: async (c) => { await c.bots[1].order('cook', 'on'); await Promise.all(c.bots.map(b => b.order('goals', 'on'))) },
  check: async (c) => {
    const n = await stored(c, 'cooked_beef')
    const kills = await Promise.all(c.bots.map(async b => { const t = await c.tally(b); return (t.killed || {}).cow || 0 }))
    return { ok: n > 0 && kills[1] > kills[0] + kills[2], note: `${n} steaks in the chest, cows killed ${kills.join()}` }
  }
}

const fromNothing = (team) => ({
  about: `${team > 1 ? `${team} bots` : 'A bot'} on ordinary land with nothing and no orders: full iron and a home with a bed for each. The score is the seconds until then`,
  land: true, long: true, most: 1, seconds: 3600, team, together: true, settings: { autoFood: true, autoChores: true }, world: { time: 0, rules: { domobspawning: true, dodaylightcycle: true } },
  order: async (c) => { c.from = Date.now(); c.when = {}; await Promise.all(c.bots.map(b => b.order('goals', 'on'))) },
  check: async (c) => {
    const reached = (what) => { c.when[what] ||= Math.round((Date.now() - c.from) / 1000) }
    for (const b of c.bots) {
      const w = (await c.player(b)).worn
      if (Object.entries(KINDS).every(([s, k]) => /^(iron|diamond)_/.test(w[s]?.id || '') && w[s].id.endsWith(k))) reached(`iron ${b.name}`)
      if (b.log.includes('Reached a goal of mine: a home with a bed')) reached(`home ${b.name}`)
    }
    const n = Object.keys(c.when).length
    return { ok: n === 2 * team, note: JSON.stringify(c.when), score: Math.max(0, ...Object.values(c.when)) }
  }
})

module.exports = {
  ironone: iron(1),
  ironfive: iron(5),
  homecook,
  // The first in charge has other things to do after a few seconds, and the one who has lived there longest takes over.
  nextcook: {
    ...homecook,
    about: 'The same, but the one in charge of food stops, and another takes over',
    order: async (c) => { await homecook.order(c); await sleep(5000); await c.bots[1].order('stop'); await c.bots[1].order('goals', 'off') },
    check: async (c) => {
      const n = await stored(c, 'cooked_beef')
      return { ok: n > 0, note: `${n} steaks in the chest` }
    }
  },
  startfresh: {
    about: 'Starving next to its bed, with nothing to eat anywhere: it puts its things away, dies, and has them all again afterwards',
    seconds: 240, kit: { iron_sword: 1, iron_pickaxe: 1, cobblestone: 32 }, wear: { chest: 'iron_chestplate' }, settings: {},
    prepare: async (c) => { await c.chest(0, 0, -6); await c.put(5, 0, -6, 'bed'); await c.put(-5, 0, -6, 'air') },
    ready: async (c) => {
      await live(c)
      await c.run('time set 13000'); await sleep(1000); await c.order('sleep'); await sleep(9000)
      await c.run('time set 1000', 'difficulty normal', `effect ${c.bot.name} hunger 60 255 true`)
      for (let i = 0; i < 60 && (await c.player()).food > 0; i++) await sleep(500)
      await c.run(`effect ${c.bot.name} clear`)
    },
    order: ['goals', 'on'],
    check: async (c) => {
      const p = await c.player()
      const has = await Promise.all(['iron_sword', 'iron_pickaxe', 'cobblestone'].map(i => c.count(i)))
      const t = await c.tally()
      const ok = p.food >= 15 && has[0] === 1 && has[1] === 1 && has[2] >= 32 && p.worn.chest?.id === 'iron_chestplate' && t.deaths.length > 0
      return { ok, note: `food ${p.food}, sword, pickaxe, cobblestone ${has.join()}, wears ${p.worn.chest?.id}, deaths ${t.deaths.length}` }
    }
  },
  pickworn: {
    about: 'On the way home out of solid rock its pickaxe breaks, and it makes another from what it has with it',
    seconds: 240, kit: { golden_pickaxe: 1, cobblestone: 8, oak_log: 2, diamond: 3 }, settings: {},
    prepare: (c) => c.chest(0, 0, -6),
    ready: async (c) => {
      await live(c)
      await sleep(5000)
      await c.run(`tp ${c.bot.name} ${c.at(0, 18, 34).join(' ')}`)
      await sleep(2000)
      for (let y = 0; y < 16; y += 4) for (const x of [-20, 0]) await c.fill([x, y, 14], [x + 20, y + 3, 54], 'stone')
      await c.fill([0, 0, 34], [0, 1, 34], 'air')
      await c.run(`tp ${c.bot.name} ${c.at(0, 0, 34).join(' ')}`)
      await sleep(2000)
    },
    order: ['store'],
    check: async (c) => { const n = await stored(c, 'diamond'); return { ok: n === 3, note: `${n} diamonds in the chest` } }
  },
  incomposter: {
    about: 'It drops into a composter, and climbs out again',
    seconds: 30, kit: {}, settings: {},
    prepare: (c) => c.put(0, 0, 0, 'composter'),
    ready: async (c) => { await c.run(`tp ${c.bot.name} ${c.at(0, 2, 0).join(' ')}`); await sleep(2000) },
    order: async (c) => { await c.order('goto', ...c.at(8, 0, 0)) },
    check: async (c) => { const p = await c.bot.state(); const far = Math.abs(p.position.x - c.at(8, 0, 0)[0]); return { ok: far < 2, note: `${far} blocks to go` } }
  },
  // One bot, and three together: how long from nothing to a home with a bed and full iron for each of them.
  goaliron: fromNothing(1),
  goalthree: fromNothing(3)
}
