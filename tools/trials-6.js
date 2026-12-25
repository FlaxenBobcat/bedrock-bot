// More trials for getting around, for tools/trial.js: --file tools/trials-6.js.
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const no = (what) => { throw new Error(what) }
const alive = async (c) => { const t = await c.tally(); if (t.deaths?.length) no(`it died: ${t.deaths[0].by || t.deaths[0].cause}`) }
const apart = async (c) => { const [a, b] = [await c.player(), await c.player(c.bots[1])]; return Math.hypot(a.at.x - b.at.x, a.at.z - b.at.z) }

module.exports = {
  rough: {
    about: 'Follows a bot over real land, there and back: never more than 10 blocks behind once under way. The score is the most',
    land: true, team: 2, seconds: 150, long: true, higher: false,
    order: async (c) => {
      c.most = 0; c.leg = 0; c.legs = [[50, 0], [50, 50], [0, 50], [0, 0]]
      await c.order('follow', c.bots[1].name)
      await sleep(2000)
    },
    check: async (c) => {
      const lead = c.bots[1]
      if (!c.under || (c.leg <= c.legs.length && await c.far(...c.legs[c.leg - 1], lead) < 3)) {
        c.under = true
        if (c.leg === c.legs.length) { if (c.most > 10) no(`${c.most.toFixed(0)} behind at most: ${c.where}`); return { ok: c.most <= 10, score: Math.round(c.most), note: `at most ${c.most.toFixed(0)} behind` } }
        const [x, z] = c.legs[c.leg++]
        await lead.order('goto', String(c.at(x)[0]), String(c.at(0, 0, z)[2]))
      }
      const d = await apart(c)
      if (d > c.most) { c.most = d; c.where = `leg ${c.leg}, ${new Date().toISOString().slice(11, 19)}` }
      return { ok: false, note: `leg ${c.leg}, at most ${c.most.toFixed(0)} behind` }
    },
    after: alive
  },
  lost: {
    about: 'The player it follows is suddenly 60 blocks away: beside them again within a minute',
    land: true, team: 2, seconds: 60, long: true,
    order: async (c) => {
      await c.order('follow', c.bots[1].name)
      await sleep(3000)
      const [x, z] = [c.at(60)[0], c.at()[2]]
      const g = await c.see('ground', x, z)
      await c.run(`tp ${c.bots[1].name} ${x} ${(g?.y ?? c.at()[1]) + 1} ${z}`)
      await sleep(1500)
    },
    check: async (c) => { const d = await apart(c); return { ok: d < 6 && await c.far(60, 0) < 12, note: `${d.toFixed(0)} blocks apart` } }, after: alive
  },
  lead: {
    about: 'Leads a player 40 blocks to a place it knows, waiting while they stand still for 10 seconds halfway',
    pad: { half: 30 }, team: 2, seconds: 120,
    ready: async (c) => {
      const spot = c.at(40)
      await c.run(`tp ${c.bot.name} ${spot.join(' ')}`); await sleep(1500)
      await c.ask('place add old mill')
      await c.run(`tp ${c.bot.name} ${c.at().join(' ')}`); await sleep(1500)
    },
    order: async (c) => {
      const p = c.bots[1]
      await c.order('lead', 'old', 'mill', p.name)
      await sleep(1000)
      await p.order('goto', ...c.at(15).map(String))
      await sleep(14000)
      c.gap = await apart(c)
      await p.order('goto', ...c.at(38).map(String))
    },
    check: async (c) => ({ ok: await c.far(40, 0) < 4 && await c.far(40, 0, c.bots[1]) < 5, note: `${c.gap.toFixed(0)} blocks ahead while they stood still` }),
    after: async (c) => { if (c.gap > 16) no(`it didn't wait: ${c.gap.toFixed(0)} ahead`) }
  },
  remember: {
    about: 'Knows a named place after its program was closed and started again, and goes to the same block', pad: { half: 24 }, seconds: 60,
    ready: async (c) => {
      const b = c.bot
      await c.run(`tp ${b.name} ${c.at(14, 0, 5).join(' ')}`); await sleep(1500)
      await c.ask('place add old mill')
      const spawns = b.spawns()
      b.leave()
      for (let i = 0; b.exit === undefined && i < 60; i++) await sleep(250)
      if (b.exit === undefined) no("the program didn't close")
      b.again()
      for (let i = 0; b.spawns() <= spawns && i < 120; i++) await sleep(250)
      await c.run(`tp ${b.name} ${c.at().join(' ')}`); await sleep(1500)
    },
    order: (c) => c.ask('place go old mill'),
    check: async (c) => { const d = await c.far(14, 5); return { ok: d < 2, note: `${d.toFixed(1)} blocks from it` } }, after: alive
  },
  river: {
    about: 'Across water 12 wide and 3 deep, unhurt', pad: { half: 20 }, seconds: 60,
    prepare: (c) => c.fill([4, -3, -20], [15, -1, 20], 'water'),
    order: (c) => c.order('goto', ...c.at(19)), check: async (c) => await c.far(19, 0) < 2, after: alive
  },
  cliff: {
    about: 'Up a sheer wall of stone 7 high to the top, with blocks and a pickaxe', pad: { half: 20 }, kit: { cobblestone: 32, stone_pickaxe: 1 }, seconds: 60,
    prepare: (c) => c.fill([6, 0, -15], [16, 6, 15], 'stone'),
    order: (c) => c.order('goto', ...c.at(11, 7)),
    check: async (c) => { const p = await c.player(); return await c.far(11, 0) < 2 && Math.abs(p.at.y - c.at(0, 7)[1]) < 1 }, after: alive
  }
}
