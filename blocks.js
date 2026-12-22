// What each kind of block means to someone walking: can we stand on it, pass
// through it, climb it, open it, dig it or put something in its place? Worked
// out once for each block state and remembered.

// Solid, but too tall to step or jump onto.
const TOO_TALL = /fence|wall$|_wall_|border_block/
// Blocks to keep out of entirely.
const DANGER = /lava|fire|magma|cactus|sweet_berry|powder_snow|campfire|wither_rose/
const WATER = /^(flowing_)?water$|bubble_column|kelp|seagrass/
const FALLING = /sand$|^gravel$|concrete_powder|^suspicious_/
const CLIMB = /^(ladder|vine|cave_vines\w*|twisting_vines|weeping_vines)$/
const WEB = /^(web|cobweb)$/
// Only natural blocks are ever dug through, so nobody's house gets a tunnel in it.
const NATURAL = new RegExp('^(' + [
  'stone', 'cobblestone', 'mossy_cobblestone', 'deepslate', 'cobbled_deepslate', 'tuff', 'granite', 'diorite', 'andesite', 'calcite',
  'dripstone_block', 'pointed_dripstone', 'smooth_basalt', 'basalt', 'blackstone', 'netherrack', 'dirt', 'coarse_dirt', 'rooted_dirt', 'grass_block',
  'podzol', 'mycelium', 'mud', 'clay', 'gravel', 'sand', 'red_sand', 'sandstone', 'red_sandstone', 'snow', 'snow_layer', 'moss_block',
  'moss_carpet', 'hardened_clay', '(\\w+_)?terracotta', '(deepslate_)?\\w+_ore', '\\w+_log', '\\w+_leaves', 'azalea_leaves_flowered', 'mangrove_roots',
  'amethyst_block', 'raw_\\w+_block', 'end_stone', 'soul_sand', 'soul_soil', 'cobweb', 'web', 'bee_nest', 'vine', 'cave_vines\\w*'
].join('|') + ')$')
// Signs that somebody built something here. When only walking (not on a job),
// nothing touching one of these is dug.
const BUILT = /planks|door|glass|brick|chest|barrel|torch|lantern|fence|gate|stairs|slab|table|furnace|smoker|bed$|wool|concrete$|carpet$|ladder|sign|rail|lever|button|polished|smooth_stone|smooth_quartz|chiseled|cut_|stripped|bookshelf|anvil|hopper|farmland|wheat|carrots|potatoes|beetroot|iron_block|gold_block|diamond_block|cobblestone_wall/
const NOT_BUILT = /^(moss_carpet|pale_moss_carpet)$/
// Natural too, but more often part of a building than in the way.
const MAYBE_BUILT = /^(mossy_)?cobblestone$|_log$/
// What we'll use to bridge and pillar: common, cheap, and it stays where it's put.
const FILLER = /^(dirt|cobblestone|cobbled_deepslate|stone|deepslate|netherrack|andesite|diorite|granite|tuff|blackstone|basalt|sandstone|red_sandstone|coarse_dirt|rooted_dirt|end_stone|hardened_clay|\w+_terracotta|mossy_cobblestone|calcite)$/
// Plants and the like, which give way when a block is placed in them.
const REPLACEABLE = /^(air|cave_air|void_air|short_grass|tall_grass|tallgrass|fern|large_fern|short_dry_grass|tall_dry_grass|deadbush|leaf_litter|vine|snow_layer|double_plant|water|flowing_water|seagrass)$/

const memo = new WeakMap()
const states = (b) => b.states || b._properties || {}
// Doors name the way they face a quarter turn from everything else (measured on
// the server: an open door 'east' with its hinge at 0 stands at the west edge).
const DOOR_WAY = { south: 'east', west: 'south', north: 'west', east: 'north' }
const on = (v) => v === 1 || v === true || v === '1' || v === 'true'

// Everything the planner wants to know about a block, as plain fields.
function kindOf (b) {
  let k = memo.get(b)
  if (k) return k
  const name = b.name
  const water = WATER.test(name)
  const danger = DANGER.test(name)
  const climb = CLIMB.test(name)
  const s = states(b)
  const half = /_door$/.test(name) ? 'door' : /fence_gate$/.test(name) ? 'gate' : null
  const way = s['minecraft:cardinal_direction']
  const facing = half === 'door' ? DOOR_WAY[way] : way
  const boxes = half || climb || water ? [] : b.shapes?.length ? b.shapes : b.boundingBox === 'block' ? [[0, 0, 0, 1, 1, 1]] : []
  let top = 0
  let under = boxes.length ? Infinity : 0
  let wide = false // whether the top is broad enough to stand on
  for (const x of boxes) {
    if (x[4] > top) top = x[4]
    if (x[1] < under) under = x[1]
    if (x[0] <= 0.1 && x[2] <= 0.1 && x[3] >= 0.9 && x[5] >= 0.9) wide = true
  }
  const stairs = /stairs$/.test(name) && boxes.length > 1
  const tall = top > 1 || TOO_TALL.test(name)
  const web = WEB.test(name)
  k = {
    name,
    water,
    danger,
    lava: /lava/.test(name),
    climb,
    // Nothing in the way of a body.
    open: !water && !danger && !web && !half && boxes.length === 0,
    // A floor for the cell above it.
    solid: !danger && !tall && !half && !climb && (wide || stairs) && top > 0.8,
    top,
    // How far up its cell it starts: half a block for an upper slab.
    under,
    // A thin floor inside its own cell, such as a carpet or a bottom slab.
    low: !danger && !tall && !half && wide && !stairs && top > 0 && top <= 0.5625 ? top : 0,
    leaves: /leaves/.test(name),
    stairs,
    full: wide && top === 1,
    door: half,
    upper: on(s.upper_block_bit),
    isOpen: on(s.open_bit),
    // The way it faces: you walk through it along this axis.
    axis: /east|west/.test(facing ?? '') ? 'x' : 'z',
    facing,
    opens: !!half && !/^iron/.test(name),
    natural: NATURAL.test(name),
    falling: FALLING.test(name),
    built: BUILT.test(name) && !NOT_BUILT.test(name),
    maybeBuilt: MAYBE_BUILT.test(name),
    replaceable: REPLACEABLE.test(name),
    web,
    slow: /^(soul_sand|honey_block|mud)$/.test(name)
  }
  memo.set(b, k)
  return k
}

// The solid boxes of a block at a place. Doors need their other half: the lower
// one knows which way it faces and whether it's open, the upper one the hinge.
const PLATE = 0.1825
const SIDES = {
  south: [0, 0, 0, 1, 1, PLATE], north: [0, 0, 1 - PLATE, 1, 1, 1],
  east: [0, 0, 0, PLATE, 1, 1], west: [1 - PLATE, 0, 0, 1, 1, 1]
}
const TURN = { south: 'west', west: 'north', north: 'east', east: 'south' }
const BACK = { south: 'north', north: 'south', east: 'west', west: 'east' }

function boxesAt (get, b, x, y, z) {
  const k = kindOf(b)
  if (k.door === 'door') {
    const lower = k.upper ? get(x, y - 1, z) : b
    const upper = k.upper ? b : get(x, y + 1, z)
    const l = lower && kindOf(lower)
    if (!l?.door || !l.facing) return [[0, 0, 0, 1, 1, 1]]
    if (!l.isOpen) return [SIDES[l.facing]]
    const side = TURN[l.facing]
    return [SIDES[on(upper && states(upper).door_hinge_bit) ? BACK[side] : side]]
  }
  if (k.door === 'gate') {
    if (k.isOpen) return []
    return b.shapes?.length ? b.shapes : [k.axis === 'z' ? [0, 0, 0.375, 1, 1.5, 0.625] : [0.375, 0, 0, 0.625, 1.5, 1]]
  }
  if (k.water) return []
  if (b.shapes?.length) return b.shapes
  return b.boundingBox === 'block' ? [[0, 0, 0, 1, 1, 1]] : []
}

module.exports = { kindOf, boxesAt, NATURAL, FILLER, FALLING, DANGER }
