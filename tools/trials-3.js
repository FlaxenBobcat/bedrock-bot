// More trials of fighting mobs and guarding. Run them with --file tools/trials-3.js; see docs/trials.md.

const IRON = { head: 'iron_helmet', chest: 'iron_chestplate', legs: 'iron_leggings', feet: 'iron_boots' }
const DIAMOND = { head: 'diamond_helmet', chest: 'diamond_chestplate', legs: 'diamond_leggings', feet: 'diamond_boots' }
const SWORD = { iron_sword: 1, cooked_beef: 8 }
const DARK = { rules: { doinsomnia: false } } // a server of its own, where night falls once everyone has its gear

// Bots without armour hide at night, so it has to be day until all of them are dressed. After that it's night, or the dead burn.
let nightfall = 0
const night = async (c) => {
  nightfall = Date.now() + 8000
  while (Date.now() < nightfall) await sleep(200)
  await c.run('time set midnight')
  await sleep(1500)
}
const EVENTS = { zombie: 'minecraft:as_adult' }

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const no = (what) => { throw new Error(what) }
const total = (counts) => Object.values(counts).reduce((a, b) => a + b, 0)
const alive = async (c) => { for (const b of c.bots) { const t = await c.tally(b); if (t.deaths?.length) no(`one died: ${t.deaths[0].by || t.deaths[0].cause}`) } }
const wear = (c, bot, armour) => c.run(...Object.entries(armour).map(([slot, item]) => `replaceitem entity ${bot.name} slot.armor.${slot} 0 ${item}`))
const shield = (c) => c.run(`replaceitem entity ${c.bot.name} slot.weapon.offhand 0 shield`)
const killedBy = async (c, bots = c.bots) => { const all = {}; for (const b of bots) for (const [k, n] of Object.entries((await c.tally(b)).killed)) all[k] = (all[k] || 0) + n; return all }

// So many mobs in front of a bot in iron. Creepers that blow up count as dealt with if it lives: the score shows the damage.
const against = (mobs, { withShield = false, far = 12 } = {}) => {
  const list = Object.entries(mobs).flatMap(([kind, n]) => Array(n).fill(kind))
  return {
    about: `${Object.entries(mobs).map(([k, n]) => `${n} ${k}`).join(', ')} against iron armour, a sword${withShield ? ' and a shield' : ''}: none left, and it lives. The score is the damage it took`,
    kit: SWORD, wear: IRON, seconds: 75, higher: false, world: DARK, long: true,
    ready: async (c) => { if (withShield) await shield(c); await night(c) },
    order: async (c) => { for (const [i, kind] of list.entries()) await c.summon(kind, i * 3 - Math.floor(list.length * 1.5), 0, far, EVENTS[kind]) },
    check: async (c) => {
      const [t, killed] = [await c.tally(), await killedBy(c)]
      if (t.deaths?.length) no(`it died: ${t.deaths[0].by || t.deaths[0].cause}, after killing ${JSON.stringify(killed)}`)
      c.since ||= Date.now()
      let left = 0
      for (const kind of Object.keys(mobs)) left += (await c.near(kind, 40)).length
      return { ok: Date.now() - c.since > 3000 && left === 0, note: `killed ${JSON.stringify(killed)}, ${left} left, hurt by ${JSON.stringify(t.hurtBy)}`, score: Math.round(t.damage) + 1 }
    },
    after: alive
  }
}

const hut = async (c) => {
  await c.fill([-4, 0, -4], [4, 3, 4], 'oak_planks')
  await c.fill([-3, 0, -3], [3, 2, 3], 'air')
  await c.fill([0, 0, 4], [0, 1, 4], 'air')
  await c.chest(-2, 0, -3, { iron_ingot: 20, bread: 10 })
  await c.chest(2, 0, -3, { cobblestone: 64 })
  c.home = c.at(-2, 0, -3)
}
const kind = (name) => name === 'grass_block' ? 'dirt' : name // grass grows and dies by itself
const box = (c) => c.see('blocks', c.at(-6, -2, -6), c.at(6, 5, 6))

const guardHome = (mobs, bots = 2) => ({
  about: `${bots} bots guard a hut with two chests from ${mobs.join(', ')}, one from each side: none left within 24 blocks, none inside, the hut whole, both bots back within 30 s`,
  team: bots, kit: SWORD, wear: IRON, seconds: 120, long: true, higher: false, world: DARK, prepare: hut,
  ready: async (c) => {
    for (const b of c.bots) { await c.ask(`home ${c.home.join(' ')}`, /I'll use.*|I can't.*|no chest.*/i, b); await b.order('guard', 'home') }
    await night(c)
    c.before = await box(c)
  },
  order: async (c) => { const sides = [[22, 0], [-22, 0], [0, 22], [0, -22]]; for (const [i, kind] of mobs.entries()) await c.summon(kind, sides[i % 4][0], 0, sides[i % 4][1], EVENTS[kind]) },
  check: async (c) => {
    let left = 0
    for (const kind of new Set(mobs)) {
      for (const m of await c.near(kind, 60)) {
        const at = m.at || m
        if (Math.hypot(at.x - c.origin[0], at.z - c.origin[2]) > 24) continue // it has wandered off: that's not theirs to deal with
        left++
        if (Math.abs(at.x - c.origin[0] - 0.5) < 3.5 && Math.abs(at.z - c.origin[2] - 0.5) < 3.5 && at.y < c.origin[1] + 3) no(`a ${kind} got inside`)
      }
    }
    if (left) c.clear = 0; else c.clear ||= Date.now()
    // Time for one that has only just left to come back.
    const far = Math.max(...await Promise.all(c.bots.map(b => c.far(0, 0, b))))
    if (c.clear && far > 24 && Date.now() - c.clear > 30000) no('not back after 30 s')
    const score = 1 + Math.round((await Promise.all(c.bots.map(b => c.tally(b)))).reduce((n, t) => n + (t.damage || 0), 0))
    return { ok: !!c.clear && Date.now() - c.clear > 5000 && far <= 24, note: `${left} left, killed ${JSON.stringify(await killedBy(c))}, furthest bot ${far.toFixed(0)} off`, score }
  },
  after: async (c) => {
    await alive(c)
    const now = await box(c)
    const changed = c.before.flatMap((was, i) => kind(was) === kind(now[i]) ? [] : [`${was} is ${now[i]}`])
    if (changed.length) no(`${changed.length} blocks changed: ${changed[0]}`)
  }
})

module.exports = {
  zombies: against({ zombie: 4 }),
  skeletons: against({ skeleton: 3 }),
  skeletonsshield: against({ skeleton: 3 }, { withShield: true }),
  creepers: against({ creeper: 2 }),
  creepersshield: against({ creeper: 2 }, { withShield: true }),
  mixed: against({ zombie: 2, skeleton: 1, creeper: 1, spider: 1 }),
  guardhome: guardHome(['zombie', 'zombie', 'skeleton', 'spider']),
  guardcreeper: guardHome(['creeper', 'zombie', 'creeper', 'zombie']),
  protect: {
    about: 'Two bots in diamond protect three with nothing from five husks: all dead, everyone alive. The score is the damage to the weak',
    team: 5, seconds: 75, long: true, higher: false,
    ready: async (c) => { for (const b of c.bots.slice(0, 2)) { await wear(c, b, DIAMOND); await c.give({ diamond_sword: 1, cooked_beef: 8 }, b) } },
    order: async (c) => { for (let i = 0; i < 5; i++) await c.summon('husk', i * 4 - 8, 0, 12, 'minecraft:as_adult') },
    check: async (c) => {
      const weak = c.bots.slice(2)
      const left = (await c.near('husk', 50)).length
      c.since ||= Date.now()
      const damage = (await Promise.all(weak.map(b => c.tally(b)))).reduce((n, t) => n + (t.damage || 0), 0)
      return { ok: left === 0 && Date.now() - c.since > 3000, note: `${left} left, the strong killed ${total(await killedBy(c, c.bots.slice(0, 2)))}`, score: Math.round(damage) + 1 }
    },
    after: alive
  },
  walledin: {
    about: 'A badly hurt bot hides behind walls with a husk on the far side of them. One in diamond comes and kills it, and the walls are taken down. The score is how many seconds the husk lived',
    team: 2, seconds: 70, long: true, higher: false,
    ready: async (c) => {
      const [strong, weak] = c.bots
      await wear(c, strong, DIAMOND)
      await c.give({ diamond_sword: 1 }, strong)
      await c.give({ dirt: 24, cooked_beef: 16 }, weak)
      await c.run(`tp ${strong.name} ${c.at(-60).join(' ')}`, `tp ${weak.name} ${c.at().join(' ')}`)
      await sleep(2000)
    },
    order: async (c) => {
      const [strong, weak] = c.bots
      const from = weak.log.length
      await c.run(`damage ${weak.name} 14`)
      await c.summon('husk', 7, 0, 0, 'minecraft:as_adult')
      for (let i = 0; i < 40 && !/walling up/.test(weak.log.slice(from)); i++) await sleep(250)
      await sleep(4000)
      c.began = Date.now()
      await c.run(`tp ${strong.name} ${c.at(-12).join(' ')}`)
    },
    check: async (c) => {
      if (!(await c.near('husk', 40)).length) c.dead ||= Date.now()
      const killed = (await c.tally(c.bots[0])).killed.husk || 0
      const dirt = (await c.blocks([-4, 0, -4], [4, 4, 4])).dirt || 0
      return { ok: !!c.dead && killed === 1 && !dirt, note: `killed by the strong one: ${killed}, dirt still standing: ${dirt}`, score: Math.round(((c.dead || Date.now()) - c.began) / 1000) }
    },
    after: alive
  }
}
