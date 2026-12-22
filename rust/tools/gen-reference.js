// Asks the JavaScript version for its answers and writes them to tests/reference.json.gz, for the Rust tests to compare with:
// what each block means to a walker, how a body moves, and which routes are planned.
// Run it from the repository's folder: node rust/tools/gen-reference.js
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')
const { createRequire } = require('module')
const root = path.join(__dirname, '..', '..')
const registry = require('prismarine-registry')('bedrock_1.26.70')
const Block = require('prismarine-block')(registry)
const { kindOf, boxesAt } = require(path.join(root, 'blocks.js'))
const Body = bodyWith(path.join(root, 'physics.js'), 'v.y * 0.8 - 0.02', 'v.y * 0.8 - 0.005') // it sinks too fast in water: a real server goes by this
const { Router } = require(path.join(root, 'router.js'))
const { goalTest, guess, isWater } = require(path.join(root, 'pathfinder.js'))

// The Body of the JavaScript version with one thing in its text put right.
function bodyWith (file, wrong, right) {
  const text = fs.readFileSync(file, 'utf8')
  if (text.split(wrong).length !== 2) throw new Error(`${file} no longer says "${wrong}"`)
  const module = { exports: {} }
  new Function('module', 'exports', 'require', text.replace(wrong, right))(module, module.exports, createRequire(file))
  return module.exports.Body
}

let seed = 1
const random = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648 }
const pick = (list) => list[Math.floor(random() * list.length)]
const round = (n) => Math.round(n * 1e6) / 1e6

const made = new Map()
const blockOf = (id) => { if (!made.has(id)) made.set(id, Block.fromStateId(id, 0)); return made.get(id) }

// ---- What each block means ----
const flag = (k) => [k.water, k.danger, k.lava, k.climb, k.open, k.solid, k.leaves, k.full, k.door === 'door', k.door === 'gate', k.upper, k.isOpen, k.axis === 'x', k.opens, k.natural, k.falling, k.built, k.maybeBuilt, k.replaceable, k.web].map(v => v ? 1 : 0).join('')
const kinds = registry.blockStates.map((_, id) => {
  const b = blockOf(id)
  const k = kindOf(b)
  const boxes = boxesAt((x, y) => y === 0 ? b : null, b, 0, 0, 0)
  return `${flag(k)} ${k.low} ${k.under === Infinity ? 0 : k.under} ${JSON.stringify(boxes)}`
})
const kindTable = [...new Set(kinds)]
const kindIndex = new Map(kindTable.map((k, i) => [k, i]))

// ---- Made-up terrain ----
const W = 48
const H = 32
const BASE = 60
const states = (name, wanted = {}) => registry.blockStates.map((s, id) => ({ s, id })).filter(({ s }) => s.name === name && Object.entries(wanted).every(([k, v]) => s.states[k]?.value === v)).map(({ id }) => id)
const one = (name, wanted) => { const [id] = states(name, wanted); if (id === undefined) throw new Error(name); return id }
const air = one('air')
const ground = ['stone', 'dirt', 'grass_block', 'sand', 'gravel', 'cobblestone', 'oak_planks', 'soul_sand', 'ice', 'oak_log'].map(n => one(n))
const onTop = [one('white_carpet'), ...states('oak_slab'), ...states('oak_stairs'), one('oak_fence'), one('web'), one('oak_leaves'), one('cactus'), one('cobblestone_wall'), one('short_grass'), one('chest'), one('water'), one('lava'), one('torch')]
for (const l of [onTop]) if (l.includes(undefined)) throw new Error('a block is missing')
const doors = states('wooden_door', { upper_block_bit: 0 })
const gates = states('fence_gate')
const ladders = states('ladder')

function terrain () {
  const cells = new Uint16Array(W * W * H).fill(air)
  const at = (x, y, z) => ((y - BASE) * W + z) * W + x
  const set = (x, y, z, id) => { if (x >= 0 && z >= 0 && x < W && z < W && y >= BASE && y < BASE + H) cells[at(x, y, z)] = id }
  const get = (x, y, z) => x >= 0 && z >= 0 && x < W && z < W && y >= BASE && y < BASE + H ? cells[at(x, y, z)] : null
  const waves = Array.from({ length: 4 }, () => [random() * 0.5, random() * 0.5, random() * 7, random() * 2.5])
  const height = (x, z) => BASE + 6 + Math.round(waves.reduce((t, [a, b, c, d]) => t + Math.sin(x * a + z * b + c) * d, 0))
  for (let x = 0; x < W; x++) {
    for (let z = 0; z < W; z++) {
      const top = height(x, z)
      const kind = pick(ground)
      for (let y = BASE; y <= top; y++) set(x, y, z, random() < 0.9 ? ground[(x >> 3) + (z >> 3) & 1 ? 0 : 2] : kind)
      for (let y = top + 1; y <= BASE + 4; y++) set(x, y, z, one('water'))
      if (random() < 0.06) set(x, top + 1, z, pick(onTop))
      if (random() < 0.02) for (let y = BASE; y <= top; y++) set(x, y, z, air) // a shaft
    }
  }
  // Walls with doors and gates in them, ladders, and roofs.
  for (let i = 0; i < 6; i++) {
    const x = 4 + Math.floor(random() * (W - 8))
    const z = 4 + Math.floor(random() * (W - 8))
    const long = 5 + Math.floor(random() * 12)
    const along = random() < 0.5
    for (let n = 0; n < long; n++) {
      const [a, b] = along ? [x + n, z] : [x, z + n]
      const top = height(a, b)
      for (let y = top + 1; y < top + 4; y++) set(a, y, b, one('oak_planks'))
      if (n % 5 === 2) {
        if (random() < 0.5) {
          const d = pick(doors)
          set(a, top + 1, b, d)
          set(a, top + 2, b, one('wooden_door', { ...Object.fromEntries(Object.entries(registry.blockStates[d].states).map(([k, v]) => [k, v.value])), upper_block_bit: 1 }))
        } else { set(a, top + 1, b, pick(gates)); set(a, top + 2, b, air); set(a, top + 3, b, air) }
      }
      if (n % 7 === 4) for (let y = top + 1; y < top + 5; y++) { const [c, d] = along ? [a, b + 1] : [a + 1, b]; set(c, y, d, pick(ladders)) }
    }
  }
  return { cells, get, height }
}

const pack = (cells) => zlib.deflateRawSync(Buffer.from(cells.buffer), { level: 9 }).toString('base64')
const digTicks = (b) => b.hardness == null || b.hardness < 0 ? Infinity : Math.ceil(b.hardness * 30 / 4) || 1

const worlds = []
const traces = []
const routes = []
for (let w = 0; w < 8; w++) {
  const { cells, get, height } = terrain()
  worlds.push(pack(cells))
  const block = (x, y, z) => { const id = get(x, y, z); return id === null ? null : blockOf(id) }
  const world = { getBlock: block, info: block, kind: (x, y, z) => { const b = block(x, y, z); return b && kindOf(b) } }

  // How a body moves.
  for (let n = 0; n < 40; n++) {
    const x = 3 + Math.floor(random() * (W - 6))
    const z = 3 + Math.floor(random() * (W - 6))
    const body = new Body(block, isWater)
    let p = { x: x + round(random()), y: height(x, z) + 1 + 1.62 + Math.floor(random() * 3), z: z + round(random()) }
    const start = [p.x, p.y, p.z]
    const steps = []
    let way = null
    let how = {}
    for (let i = 0; i < 80; i++) {
      if (i % 10 === 0) {
        const a = random() * 7
        way = random() < 0.15 ? null : { x: round(Math.sin(a)), y: 0, z: round(Math.cos(a)) }
        how = { jump: random() < 0.4, sprint: random() < 0.5, floating: random() < 0.5, slow: random() < 0.2 ? 0.3 : 1 }
      }
      p = body.step(p, way, how)
      steps.push([way?.x ?? null, way?.z ?? null, how.jump ? 1 : 0, how.sprint ? 1 : 0, how.floating ? 1 : 0, how.slow, round(p.x), round(p.y), round(p.z), round(body.vel.y), body.onGround ? 1 : 0])
    }
    traces.push({ world: w, start, steps })
  }

  // Which routes are planned.
  for (let n = 0; n < 40; n++) {
    const place = () => { const x = 1 + Math.floor(random() * (W - 2)); const z = 1 + Math.floor(random() * (W - 2)); return { x, y: height(x, z) + 1, z } }
    const start = place()
    const goal = place()
    if (random() < 0.3) goal.y -= 4
    if (random() < 0.2) goal.y = null
    const range = random() < 0.5 ? 0 : 1
    const options = pick([{}, { dig: true, blocks: 20 }, { dig: true, careful: true, digPenalty: 12, placePenalty: 12, blocks: 10 }, { dig: true, blocks: 3, maxDrop: 5 }, { blocks: 40 }, { dig: true, section: 80 }])
    const router = new Router(world, digTicks)
    const search = router.find(start, goalTest(goal, range), guess(goal), { ...options, maxMs: 1e9, slice: 1e9 })
    const { value } = search.next()
    const into = router.stepInto(start.x, start.y, start.z, start.x + Math.floor(random() * 3) - 1, start.z + 1)
    routes.push({
      world: w,
      start: [start.x, start.y, start.z],
      goal: [goal.x, goal.y, goal.z],
      range,
      options,
      partial: !!value?.partial,
      left: value?.partial ? round(value.left) : 0,
      steps: value && value.map(s => [s.kind, s.x, s.y, s.z, round(s.cost), s.dig.length, s.place ? [...s.place.on, ...s.place.at, s.place.side] : 0]),
      into: into && [into.kind, into.x, into.y, into.z],
      intoColumn: into ? [into.x, into.z] : null
    })
  }
}

const file = path.join(__dirname, '..', 'tests', 'reference.json.gz')
fs.mkdirSync(path.dirname(file), { recursive: true })
fs.writeFileSync(file, zlib.gzipSync(JSON.stringify({ width: W, height: H, base: BASE, kindTable, kinds: kinds.map(k => kindIndex.get(k)), worlds, traces, routes }), { level: 9 }))
console.log(`${kindTable.length} kinds of blocks, ${traces.length} walks, ${routes.length} routes (${routes.filter(r => !r.steps).length} without a way, ${routes.filter(r => r.partial).length} part of the way): ${fs.statSync(file).size} bytes`)
const count = {}
for (const r of routes) for (const s of r.steps || []) count[s[0]] = (count[s[0]] || 0) + 1
console.log(count)
