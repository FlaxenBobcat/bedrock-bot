// Trials of bots giving each other what they can spare. Run them with --file tools/trials-14.js; see docs/trials.md.

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const KINDS = { head: 'helmet', chest: 'chestplate', legs: 'leggings', feet: 'boots' }
const IRON = Object.fromEntries(Object.entries(KINDS).map(([slot, kind]) => [slot, `iron_${kind}`]))
const worn = async (c, bot) => { const p = await c.player(bot); return Object.keys(KINDS).filter(s => p.worn[s]?.id === IRON[s]).length }

module.exports = {
  sparearmour: {
    about: 'Of three bots one has a spare iron set and sword: the one without armour wears it, the one in iron gets nothing, and the giver keeps its own',
    team: 3, together: true, settings: { autoChores: true }, seconds: 120,
    ready: async (c) => {
      const [giver, bare, dressed] = c.bots
      for (const b of [giver, dressed]) await c.run(...Object.entries(IRON).map(([s, i]) => `replaceitem entity ${b.name} slot.armor.${s} 0 ${i}`))
      await c.run(`tp ${bare.name} ${c.at(8, 0, 6).join(' ')}`, `tp ${dressed.name} ${c.at(4, 0, 2).join(' ')}`)
      await sleep(1500)
      await c.run(...Object.values(IRON).map(i => `give ${giver.name} ${i} 1`), `give ${giver.name} iron_sword 1`, `give ${giver.name} diamond_sword 1`, `give ${dressed.name} iron_sword 1`)
    },
    check: async (c) => {
      const n = await Promise.all(c.bots.map(b => worn(c, b)))
      const swords = await Promise.all(c.bots.map(b => c.count('iron_sword', b)))
      return { ok: n.join() === '4,4,4' && swords.join() === '0,1,1', note: `worn ${n.join()}, iron swords ${swords.join()}` }
    }
  },
  sparefood: {
    about: 'One of two bots has 40 bread: the other gets some, and the first keeps enough',
    team: 2, together: true, settings: { autoChores: true }, seconds: 60,
    ready: async (c) => { await c.run(`tp ${c.bots[1].name} ${c.at(6, 0, 6).join(' ')}`); await sleep(1500); await c.run(`give ${c.bot.name} bread 40`) },
    check: async (c) => { const [a, b] = await Promise.all(c.bots.map(b => c.count('bread', b))); return { ok: b > 0 && a >= 9 && a + b === 40, note: `${a} and ${b}` } }
  }
}
