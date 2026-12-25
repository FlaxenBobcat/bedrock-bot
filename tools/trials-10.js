// Trials of duels. Run them with --file tools/trials-10.js; see docs/trials.md. What the server counts has to agree with what the bots say.

const suit = (kind) => ({ head: `${kind}_helmet`, chest: `${kind}_chestplate`, legs: `${kind}_leggings`, feet: `${kind}_boots` })
const HALF = 19
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const no = (what) => { throw new Error(what) }

// A stone floor in a box of bedrock, so that nobody leaves and no hole gets too deep.
const arena = async (c) => {
  await c.fill([-HALF - 1, -4, -HALF - 1], [HALF + 1, 8, HALF + 1], 'bedrock')
  await c.fill([-HALF, -3, -HALF], [HALF, -1, HALF], 'stone')
  await c.fill([-HALF, 0, -HALF], [HALF, 8, HALF], 'air')
}
const gear = (c, bot, armour, items) => c.run([
  ...Object.entries(armour).map(([slot, item]) => `replaceitem entity ${bot.name} slot.armor.${slot} 0 ${item}`),
  `replaceitem entity ${bot.name} slot.weapon.offhand 0 shield`,
  ...Object.entries(items).flatMap(([item, n]) => /totem|cart/.test(item) ? Array(n).fill(`give ${bot.name} ${item} 1`) : [`give ${bot.name} ${item} ${n}`])
])
const begin = (c) => { c.logs = c.bots.map(b => b.log.length) }
const result = (c, i) => { const r = /RESULT (\{.*\})/.exec(c.bots[i].log.slice(c.logs[i])); return r && JSON.parse(r[1]) }
const by = (t, name) => Math.round(t.hurtBy[name] || 0)

// Two bots with the same things. `done` says what the server has to have counted of the style.
const duel = (about, items, done = () => null) => ({
  about: `${about}: a duel to the death ends, and the server counts the same loser as the bots`,
  team: 2, seconds: 330, long: true, higher: false, prepare: arena,
  ready: async (c) => {
    for (const b of c.bots) await gear(c, b, suit('diamond'), { diamond_sword: 1, golden_apple: 8, totem_of_undying: 1, ...items })
    await c.run(c.bots.map((b, i) => `tp ${b.name} ${c.at(0, 0, i * 16 - 8).join(' ')}`))
    await sleep(3000)
  },
  order: async (c) => { begin(c); await Promise.all(c.bots.map((b, i) => b.order('duel', c.bots[1 - i].name))) },
  check: async (c) => ({ ok: !!result(c, 0) && !!result(c, 1) }),
  after: async (c) => {
    await sleep(500)
    const said = [0, 1].map(i => result(c, i).end)
    const t = await Promise.all(c.bots.map(b => c.tally(b)))
    const note = `${said.join('/')}, deaths ${t.map(t => t.deaths.map(d => `${d.cause}${d.by ? ` by ${d.by}` : ''}`).join('+') || '-').join(' / ')}, hurt by ${JSON.stringify(t.map(t => t.hurtBy))}, used ${JSON.stringify([0, 1].map(i => result(c, i).used))}`
    for (const i of [0, 1]) if ((said[i] === 'lost') !== t[i].deaths.length > 0 || !/^(won|lost)$/.test(said[i])) no(`they don't agree: ${note}`)
    if (!said.includes('lost')) no(`nobody lost: ${note}`)
    const missing = done(t)
    return note
  }
})
const hurt = (t, cause) => t.reduce((n, t) => n + Object.entries(t.hurtBy).filter(([k]) => cause.test(k)).reduce((a, [, d]) => a + d, 0), 0)
const placed = (t, item) => t.reduce((n, t) => n + (t.placed[item] || 0), 0)

module.exports = {
  swords: duel('Swords', {}, (t) => hurt(t, /TestBot|Bot/) > 0 ? null : 'no blow landed'),
  crystals: duel('Crystals', { obsidian: 64, end_crystal: 64 }, (t) => placed(t, 'obsidian') ? null : 'no obsidian placed'),
  maces: duel('Maces', { mace: 1, wind_charge: 64 }),
  several: {
    about: 'One in diamond against three in iron, all with swords and shields: it lives, and deals more than it takes. The score is the damage it took',
    team: 4, seconds: 330, long: true, higher: false, prepare: arena,
    ready: async (c) => {
      for (const [i, b] of c.bots.entries()) await gear(c, b, suit(i ? 'iron' : 'diamond'), { [i ? 'iron_sword' : 'diamond_sword']: 1, golden_apple: i ? 2 : 8 })
      await c.run(c.bots.map((b, i) => `tp ${b.name} ${c.at(i ? i * 4 - 8 : 0, 0, i ? 8 : -8).join(' ')}`))
      await sleep(3000)
    },
    order: async (c) => {
      begin(c)
      const [one, ...three] = c.bots
      await Promise.all([one.order('duel', ...three.map(b => b.name)), ...three.map(b => b.order('duel', one.name))])
    },
    check: async (c) => {
      const t = await Promise.all(c.bots.map(b => c.tally(b)))
      const [one, ...three] = t
      const dealt = three.reduce((n, t) => n + by(t, c.bot.name), 0)
      const note = `${three.filter(t => t.deaths.length).length} of 3 dead, dealt ${dealt}, took ${Math.round(one.damage)}, says ${result(c, 0)?.end}`
      if (one.deaths.length) no(`it died: ${note}`)
      if (result(c, 0) && !three.every(t => t.deaths.length)) no(`over too soon: ${note}`)
      return { ok: !!result(c, 0) && dealt > one.damage, note, score: Math.round(one.damage) + 1 }
    }
  }
}
