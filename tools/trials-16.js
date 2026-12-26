// Trials of many bots on one dig, for tools/trial.js: --file tools/trials-16.js. They're about how the bots share the
// ground and where their chests stand, so they end after a while, with the dig half done.
const zlib = require('node:zlib')

// A plan with nothing in it but a floor, and a post in the corners that makes it as high as it is deep: a pit.
function pitPlan ([wide, high, deep]) {
  const word = (n) => { const b = Buffer.alloc(2); b.writeUInt16BE(n); return b }
  const int = (n) => { const b = Buffer.alloc(4); b.writeInt32BE(n); return b }
  const tag = (type, name, ...rest) => Buffer.concat([Buffer.from([type]), word(name.length), Buffer.from(name), ...rest])
  const cells = Buffer.alloc(wide * high * deep, 0)
  cells.fill(1, 0, wide * deep)
  for (let y = 0; y < high; y++) for (const at of [0, wide - 1, wide * (deep - 1), wide * deep - 1]) cells[y * wide * deep + at] = 1
  return zlib.gzipSync(Buffer.concat([
    tag(10, 'Schematic'), tag(3, 'Version', int(2)), tag(3, 'DataVersion', int(3465)),
    tag(2, 'Width', word(wide)), tag(2, 'Length', word(deep)), tag(2, 'Height', word(high)),
    tag(10, 'Palette'), tag(3, 'minecraft:air', int(0)), tag(3, 'minecraft:cobblestone', int(1)), Buffer.from([0]),
    tag(7, 'BlockData', int(cells.length), cells), Buffer.from([0])
  ]))
}

const KIT = { diamond_pickaxe: 1, diamond_shovel: 1, diamond_axe: 1, cooked_beef: 32, cobblestone: 64 }
// Things a bot doesn't throw away, so that its bag is soon full.
const ODD = ['bone', 'string', 'gunpowder', 'leather', 'feather', 'redstone', 'lapis_lazuli', 'gold_ingot', 'emerald', 'quartz', 'ink_sac', 'slime_ball', 'blaze_rod', 'paper', 'book', 'sugar']
const AT = 6 // where the pit begins

// `seconds`: how long they dig. Every few of those the server says where each of them is.
function pit (about, team, size, seconds, kit, more = {}) {
  const [w, h, d] = size
  return {
    about, team, together: true, long: true, most: 1, seconds: seconds + 60, plans: { 'pit.schem': pitPlan(size) }, kit,
    settings: { maxBots: 100 }, pad: { half: 40, floor: 'grass_block' },
    order: async (c) => { for (const b of c.bots) await b.order('build', 'pit.schem', 'at', ...c.at(AT, -h, AT).map(String), 'clear-all') },
    check: async (c) => {
      c.began ||= Date.now()
      c.near2 ||= []
      const all = (await Promise.all(c.bots.map(b => c.player(b)))).filter(Boolean).map(p => p.at)
      const [x, y, z] = c.at(AT, 0, AT)
      const inside = all.filter(p => p.x > x - 1 && p.x < x + w + 1 && p.z > z - 1 && p.z < z + d + 1 && p.y < y + 2)
      // How many others are within two blocks of each of those at the dig, and how many share a block.
      const others = (p, far) => inside.filter(q => q !== p && Math.hypot(p.x - q.x, p.z - q.z) < far && Math.abs(p.y - q.y) < 3).length
      if (inside.length) c.near2.push([inside.length, inside.reduce((n, p) => n + others(p, 2), 0) / inside.length, inside.filter(p => others(p, 0.8)).length / inside.length, Math.max(...inside.map(p => others(p, 3)))])
      if (Date.now() - c.began < seconds * 1000) return { ok: false }
      const mean = (i) => c.near2.reduce((n, s) => n + s[i], 0) / c.near2.length
      let left = 0
      for (let y = -h + 1; y < 0; y++) left += Object.values(await c.blocks([AT, y, AT], [AT + w - 1, y, AT + d - 1])).reduce((n, v) => n + v, 0)
      const dug = w * (h - 1) * d - left
      const chests = []
      for (let y = -2; y < 6; y++) chests.push(...await c.chests([AT - 30, y, AT - 30], [AT + w + 30, y, AT + d + 30]))
      const spots = await Promise.all(chests.map(async b => ({ ...b, facing: Object.values((await c.see('block', ...b.at)).states).join() })))
      const rel = spots.map(b => `${b.at.map((v, i) => v - c.origin[i]).join(' ')} ${b.facing}${b.size > 27 ? ' JOINED' : ''}: ${[...new Set(b.items.map(i => i.id))].join('+') || '-'}`)
      return { ok: true, score: dug, note: `${dug} dug. At the dig ${mean(0).toFixed(1)}, others within 2 blocks ${mean(1).toFixed(2)}, sharing a spot ${(100 * mean(2)).toFixed(0)}%, most within 3 blocks ${mean(3).toFixed(1)}. ${chests.length} chests, ${spots.filter(b => b.size > 27).length} joined, by height ${JSON.stringify(rel.reduce((n, r) => { const y = r.split(' ')[1]; n[y] = (n[y] || 0) + 1; return n }, {}))}\n    ${rel.join('\n    ')}` }
    },
    ...more
  }
}

module.exports = {
  pit24: pit('24 bots in one program dig a pit 30 by 12 by 30 for a minute. The score is the blocks they took out', 24, [30, 13, 30], 60, { ...KIT }),
  pit24wide: pit('24 bots dig a pit 90 by 7 by 60, wider than one piece of ground, for a minute', 24, [90, 7, 60], 60, { ...KIT }, { pad: undefined }),
  pitchests: pit('Sixteen bots with full bags and chests dig for a minute: the chests stand in walls three high, all looking at the pit', 16, [20, 10, 20], 60,
    { ...KIT, cobblestone: 1216, chest: 8, ...Object.fromEntries(ODD.slice(0, 8).map(i => [i, 64])) }),
  pitstack: pit('Sixteen bots with bags full of cobblestone: the wall for it gets its third row', 16, [20, 10, 20], 60, { ...KIT, cobblestone: 1792, chest: 16 })
}
