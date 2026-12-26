// Trials of homes that several bots share. Run them with --file tools/trials-13.js; see docs/trials.md.

const fs = require('fs')
const path = require('path')

const order = async (c) => { await Promise.all(c.bots.map(b => b.order('settle'))) }

// The homes as the bots have written them down.
function homes (c) {
  try { return Object.values(JSON.parse(fs.readFileSync(path.join(c.bot.home, 'bots', 'households.json'), 'utf8')))[0].homes } catch { return [] }
}

// What the server says stands there.
async function look (c, home) {
  const at = async (corner) => {
    if (!corner) return {}
    const [x, y, z] = corner
    return (await c.see('count', [x, y, z], [x + 9, y + 4, z + 9])).counts
  }
  const [house, bunks, stores] = [await at(home.house), await at(home.bunks), await at(home.stores)]
  const n = { who: home.members.length, bed: (house.bed || 0) / 2, bunks: (bunks.bed || 0) / 2, furnaces: (house.furnace || 0) + (house.smoker || 0), chests: stores.chest || 0 }
  return { ok: home.laid_out && n.bed === 1 && n.bunks === n.who - 1 && n.furnaces === 2 && n.chests >= 8, note: JSON.stringify(n) }
}

// So many homes with so many bots each, and all of it there.
const settled = (sizes) => async (c) => {
  const all = homes(c)
  const seen = await Promise.all(all.map(h => look(c, h)))
  const who = all.map(h => h.members.length).sort((a, b) => b - a).join()
  return { ok: who === sizes.join() && seen.every(s => s.ok), note: `${who || 'none'}: ${seen.map(s => s.note).join(' ')}` }
}

const kit = { oak_log: 48, cobblestone: 128, white_wool: 6, coal: 8, stone_axe: 1, stone_pickaxe: 1, cooked_beef: 16 }

module.exports = {
  hometrio: {
    about: 'Three bots with the materials share one home: a house, a bed each, a furnace, a smoker and eight chests',
    team: 3, together: true, long: true, most: 1, seconds: 300, kit, order, check: settled([3])
  },
  homefifteen: {
    about: 'Fifteen bots with the materials make two homes, of eight and seven',
    team: 15, together: true, long: true, most: 1, seconds: 420, kit, order, check: settled([8, 7])
  },
  homebare: {
    about: 'Three bots on ordinary land with nothing on them share one home before the second night is over',
    land: true, team: 3, together: true, long: true, most: 1, seconds: 2000, settings: { autoFood: true }, world: { time: 0, rules: { domobspawning: true, dodaylightcycle: true } }, order, check: settled([3])
  }
}
