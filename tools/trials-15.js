// Trials of bots that share out the work of one home, and of bots that work on goals of their own. Run them with
// --file tools/trials-15.js; see docs/trials.md.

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

module.exports = {
  ironone: iron(1),
  ironfive: iron(5),
  goaliron: {
    about: 'A bot on ordinary land with a home chest, nothing in its bag and no orders gets full iron by itself',
    land: true, long: true, most: 1, seconds: 1800, settings: { autoFood: true, autoChores: true }, world: { time: 0 },
    order: async (c) => { await c.order('goals', 'on') },
    check: async (c) => { const w = (await c.player()).worn; const n = Object.entries(KINDS).filter(([s, k]) => w[s]?.id === `iron_${k}`).length; return { ok: n === 4, note: `${n} of 4 worn` } }
  }
}
