// More trials for building, for tools/trial.js: --file tools/trials-1.js. The `together` ones put all bots of a place in
// one program, as the console does, since only then do they share the work.
const zlib = require('node:zlib')

// A plan file from a function that names the block in each cell. In one like it the server's answer can be compared cell by cell.
function planFile ([wide, high, deep], blockAt) {
  const word = (n) => { const b = Buffer.alloc(2); b.writeUInt16BE(n); return b }
  const int = (n) => { const b = Buffer.alloc(4); b.writeInt32BE(n); return b }
  const tag = (type, name, ...rest) => Buffer.concat([Buffer.from([type]), word(name.length), Buffer.from(name), ...rest])
  const names = []
  const cells = []
  for (let y = 0; y < high; y++) for (let z = 0; z < deep; z++) for (let x = 0; x < wide; x++) { const n = blockAt(x, y, z); if (!names.includes(n)) names.push(n); cells.push(names.indexOf(n)) }
  return zlib.gzipSync(Buffer.concat([
    tag(10, 'Schematic'), tag(3, 'Version', int(2)), tag(3, 'DataVersion', int(3465)),
    tag(2, 'Width', word(wide)), tag(2, 'Length', word(deep)), tag(2, 'Height', word(high)),
    tag(10, 'Palette'), ...names.map((n, i) => tag(3, `minecraft:${n}`, int(i))), Buffer.from([0]),
    tag(7, 'BlockData', int(cells.length), Buffer.from(cells)), Buffer.from([0])
  ]))
}

// Storeys of rooms 5 wide: walls outside of cobblestone, inside and floors of planks, a doorway from each room to the
// next, one door outside, and a hole in each floor to climb through.
const STOREY = 4
const rooms = (size, isBelow = false) => (x, y, z) => {
  const [w, h, d] = size
  const top = y === h - 1
  const level = y % STOREY
  if (isBelow && top) return x === 3 && z === 3 ? 'air' : 'cobblestone'
  if (x === 0 || z === 0 || x === w - 1 || z === d - 1) return !isBelow && z === 0 && x === 3 && (y === 1 || y === 2) ? 'air' : 'cobblestone'
  if (top) return 'cobblestone'
  if (level === 0) return y > 0 && x === 3 && z === 3 ? 'air' : 'oak_planks'
  const doorway = (n) => n % 6 === 3 && level < 3
  if (x % 6 === 0 && x < w - 2) return doorway(z) ? 'air' : 'oak_planks'
  if (z % 6 === 0 && z < d - 2) return doorway(x) ? 'air' : 'oak_planks'
  return 'air'
}

const DONE = /Done: (\d+) of (\d+) blocks.*|I'm getting no further.*|I had to give up.*|I can't build.*/g
const reports = (c) => c.bots.map(b => (b.log.match(DONE) || []).at(-1))

// Every block of the plan against what the server has, and what's left lying about beside it.
async function compare (c, size, blockAt, low) {
  const [w, h, d] = size
  const a = [4, low, 4]
  const found = []
  for (let y = 0; y < h; y++) found.push(c.see('blocks', c.at(a[0], a[1] + y, a[2]), c.at(a[0] + w - 1, a[1] + y, a[2] + d - 1)))
  const layers = await Promise.all(found)
  const wrong = {}
  let left = 0
  layers.forEach((layer, y) => {
    let i = 0
    for (const [x, z] of c.orderOf(w, d)) {
      const [want, is] = [blockAt(x, y, z), layer[i++]]
      // Under the ground, rock where a wall goes stays on purpose.
      if (want !== is && !(low < 0 && want !== 'air' && /^(stone|dirt|grass_block)$/.test(is))) { left++; const key = `${is} for ${want}`; (wrong[key] ||= []).push([x, y, z].join(' ')) }
    }
  })
  return { left, note: Object.entries(wrong).map(([k, v]) => `${v.length} ${k} (${v.slice(0, 2).join('; ')})`).join(', ') }
}

function crew (about, team, size, low, more = {}) {
  const blockAt = rooms(size, low < 0)
  return {
    about, team, together: true, long: true, plans: { 'rooms.schem': planFile(size, blockAt) },
    settings: { maxBots: 100 }, pad: { half: 30, floor: 'grass_block' },
    order: async (c) => { for (const b of c.bots) await b.order('build', 'rooms.schem', 'at', ...c.at(4, low, 4).map(String)) },
    check: async (c) => {
      const states = await Promise.all(c.bots.map(b => b.state()))
      const working = states.filter(s => s.job).length
      c.first ||= working < c.bots.length ? Date.now() : 0
      if (working && Date.now() - (c.began ||= Date.now()) < (more.seconds - 15) * 1000) return { ok: false, note: `${working} still at work` }
      const { left, note } = await compare(c, size, blockAt, low)
      const said = reports(c)
      const bad = said.filter(s => !/^Done/.test(s || '')).length
      const [w, h, d] = size
      const loose = (await c.near('item', 60)).length
      const around = await c.blocks([-2, 0, -2], [w + 10, 6, 3])
      return { ok: !left && !bad && !working && !around.dirt, note: `${left} cells wrong${note ? ': ' + note : ''}. ${working} still at work, ${bad} of ${said.length} reported failure${bad ? ' (' + said.find(s => !/^Done/.test(s || '')) + ')' : ''}, ${loose} things on the ground, dirt beside it ${around.dirt || 0}`, score: Math.round((Date.now() - c.began) / 1000) }
    },
    ...more, higher: false
  }
}

const TOOLS = { diamond_pickaxe: 1, diamond_shovel: 1, diamond_axe: 1, cooked_beef: 16 }

const shape = (words, count, material, given, extra = {}) => ({
  about: `Builds ${words.join(' ')}: ${count ? `${count} blocks` : 'all of its blocks'} of ${material}, no scaffolding left, the rest in its bag`,
  kit: { [material]: given, ...extra }, seconds: 180, order: (c) => c.order('build', ...words, 'at', ...c.at(4, 0, 4)),
  check: async (c) => {
    if ((await c.bot.state()).job) return { ok: false, note: 'still at work' }
    const f = await c.blocks([-12, 0, -12], [26, 16, 26])
    const left = await c.count(material)
    const said = reports(c)[0] || ''
    const other = Object.keys(f).filter(k => k !== material && !extra[k])
    return { ok: /^Done: (\d+) of \1 /.test(said) && f[material] + left === given && !other.length, note: `${JSON.stringify(f)}, ${left} left in its bag. ${said}` }
  }
})

module.exports = {
  crew6: crew('Six bots in one program build two storeys of rooms, 20 by 9 by 20: every block right, everyone reports it done', 6, [20, 9, 20], 0,
    { seconds: 420, kit: { cobblestone: 384, oak_planks: 384, dirt: 64, ...TOOLS } }),
  cellar6: crew('Six bots dig out and build rooms under the ground, 20 by 9 by 20', 6, [20, 9, 20], -9,
    { seconds: 480, kit: { cobblestone: 384, oak_planks: 384, dirt: 64, ...TOOLS } }),
  cellar4: crew('Four bots dig out and build one storey of rooms under the ground, 14 by 5 by 14', 4, [14, 5, 14], -5,
    { seconds: 300, kit: { cobblestone: 192, oak_planks: 192, dirt: 32, ...TOOLS } }),
  crowd48: crew('48 bots in one program on rooms under the ground only 20 wide', 48, [20, 13, 20], -13,
    { seconds: 780, most: 1, kit: { cobblestone: 128, oak_planks: 128, dirt: 32, ...TOOLS } }),
  hall24: crew('24 bots dig out and build rooms 50 by 5 by 50 under the ground, wider than one piece of ground', 24, [50, 5, 50], -5,
    { seconds: 540, most: 1, pad: { half: 58, floor: 'grass_block' }, kit: { cobblestone: 320, oak_planks: 320, dirt: 32, ...TOOLS } }),
  starter: {
    about: 'A starter base from an empty bag on real land: bed, crafting table, furnace, smoker, chest and door, in closed walls',
    land: true, seconds: 840, order: ['build', 'base'],
    check: async (c) => {
      if ((await c.bot.state()).job) return { ok: false, note: 'still at work' }
      const at = /(?:Building|Going on with) base at (-?\d+), (-?\d+), (-?\d+)/.exec(c.bot.log)
      if (!at) return { ok: false, note: 'it never said where' }
      const [x, y, z] = at.slice(1).map(Number)
      const f = (await c.see('count', [x, y, z], [x + 6, y + 4, z + 6])).counts
      const missing = ['bed', 'crafting_table', 'furnace', 'smoker', 'chest', 'wooden_door'].filter(n => !Object.keys(f).some(k => k === n || k.endsWith('_' + n.replace('wooden_', '')) || k === 'lit_' + n))
      return { ok: !missing.length && !f.dirt, note: `missing: ${missing.join(', ') || 'nothing'}. ${JSON.stringify(f)}. ${reports(c)[0]}` }
    }
  },
  floor: shape(['floor', '6', '6', 'cobblestone'], 36, 'cobblestone', 64),
  tower: shape(['tower', '5', '8', 'cobblestone'], 134, 'cobblestone', 320, { ladder: 8, dirt: 24 }),
  bridge: { ...shape(['bridge', '10', 'cobblestone'], 0, 'cobblestone', 64) },
  stairs: { ...shape(['stairs', '6', 'cobblestone'], 5, 'cobblestone', 128, { stone_stairs: 6, dirt: 24 }) },
  // The way to look for wood is long, so whatever can stand already has to stand by then.
  noladder: {
    ...shape(['tower', '5', '8', 'cobblestone'], 134, 'cobblestone', 320, { dirt: 24 }), about: 'A tower without ladders in its bag or a tree about: the walls stand within two minutes all the same',
    long: true, check: async (c) => { const f = await c.blocks([-12, 0, -12], [26, 16, 26]); return { ok: f.cobblestone >= 134, note: JSON.stringify(f) } }
  },
  walls: shape(['wall', '12', '5', 'cobblestone'], 60, 'cobblestone', 128)
}
