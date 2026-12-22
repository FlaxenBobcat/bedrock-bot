const test = require('node:test')
const assert = require('node:assert/strict')
const { kindOf } = require('../blocks')
const { Mover } = require('../mover')
const { Pathfinder } = require('../pathfinder')
const { Body } = require('../physics')

const STONE = { name: 'stone', boundingBox: 'block' }
const AIR = { name: 'air', boundingBox: 'empty' }

function worldOf (getBlock) {
  return { getBlock, info: getBlock, kind: (x, y, z) => kindOf(getBlock(x, y, z)) }
}

function moverAt (world, feet, walked = []) {
  let tick = 100n
  const mover = new Mover({
    world,
    log () {},
    position: () => ({ x: feet.x + 0.5, y: feet.y + 1.62, z: feet.z + 0.5 }),
    vel: () => ({ x: 0, y: 0, z: 0 }),
    onGround: () => true,
    inWater: () => false,
    tick: () => tick,
    blocks: () => 0,
    digTicks: () => 10,
    fresh: () => true,
    face: () => ({ yaw: 0, pitch: 0 }),
    walkTo: (step, from) => { walked.push({ to: [step.x, step.y, step.z], from: [from.x, from.y, from.z] }); return { move: { x: 1, y: 0, z: 0 } } }
  })
  const plan = (x) => {
    tick++
    mover.go((a) => a === x, (a) => Math.abs(x - a) * 3.6, { dig: false })
    while (mover.search) mover.think(50)
  }
  return { mover, plan, next: () => { tick++; return mover.step() } }
}

test('a jump at the start of a route is still made from where the bot stands once a new route is joined on', () => {
  const trench = worldOf((x, y, z) => y < 0 && x !== 1 ? STONE : AIR)
  const walked = []
  const { plan, next } = moverAt(trench, { x: 0, y: 0, z: 0 }, walked)
  plan(8)
  plan(12)
  next()
  assert.deepEqual(walked, [{ to: [2, 0, 0], from: [0, 0, 0] }])
})

const SLAB = { name: 'smooth_stone_slab', boundingBox: 'block', shapes: [[0, 0, 0, 1, 0.5, 1]] }
const UPPER_SLAB = { name: 'smooth_stone_slab', boundingBox: 'block', shapes: [[0, 0.5, 0, 1, 1, 1]] }
function slabStep (roof, ceiling) {
  const blocks = { '0,0,0': SLAB, '1,0,0': STONE, '1,1,0': SLAB }
  for (const x of ceiling) blocks[`${x},3,0`] = roof
  const world = worldOf((x, y, z) => blocks[`${x},${y},${z}`] ?? (y < 0 ? STONE : AIR))
  const route = new Pathfinder(world).find({ x: 0, y: 0, z: 0 }, { x: 1, y: 1, z: 0 }, 0)
  return { world, steps: route?.partial ? null : route?.map(s => [s.kind, s.x, s.y, s.z]) ?? null }
}

function climbs (world) {
  const body = new Body(world.getBlock, () => false)
  let pos = { x: 0.5, y: 0.5 + 1.62, z: 0.5 }
  for (let tick = 0; tick < 40; tick++) {
    pos = body.step(pos, { x: 1, y: 0, z: 0 }, { jump: body.onGround })
    if (body.onGround && pos.x >= 1 && Math.abs(pos.y - 1.62 - 1.5) < 0.01) return true
  }
  return false
}

test('a step up from slab to slab is planned only where the body can make it', () => {
  for (const [roof, room] of [[STONE, false], [UPPER_SLAB, true]]) {
    for (const ceiling of [[], [0], [1], [0, 1]]) {
      const { world, steps } = slabStep(roof, ceiling)
      const fits = room || !ceiling.length
      const where = `with ${roof.name} three above x = ${ceiling.join(' and ') || 'neither'}`
      assert.equal(climbs(world), fits, `the body, ${where}`)
      assert.deepEqual(steps, fits ? [['up', 1, 1, 0]] : null, `the plan, ${where}`)
    }
  }
})

const { Router } = require('../router')
const { goalTest, guess } = require('../pathfinder')

const PLANKS = { name: 'oak_planks', boundingBox: 'block' }
const LOG = { name: 'oak_log', boundingBox: 'block' }
const LEAVES = { name: 'oak_leaves', boundingBox: 'block' }
const GATE = { name: 'fence_gate', boundingBox: 'block', states: { 'minecraft:cardinal_direction': 'east', open_bit: false } }
const door = (upper) => ({ name: 'wooden_door', boundingBox: 'block', states: { 'minecraft:cardinal_direction': 'east', open_bit: false, upper_block_bit: upper } })
const FENCE = { name: 'oak_fence', boundingBox: 'block' }
const WATER = { name: 'water', boundingBox: 'empty' }
const LADDER = { name: 'ladder', boundingBox: 'block', shapes: [[0, 0, 0.8125, 1, 1, 1]] }

// The two legs of plan() and stepIn() in bot.js, which can't be loaded without joining a server.
function tripTo (goal, extra) {
  const getBlock = (x, y, z) => extra(x, y, z) ?? (y < 0 ? STONE : AIR)
  const near = (x, y, z) => Math.abs(x) < 24 && Math.abs(z) < 24 && y > -12 && y < 24
  const router = new Router({ getBlock, info: getBlock, kind: (x, y, z) => near(x, y, z) ? kindOf(getBlock(x, y, z)) : null }, () => 30)
  const routeFrom = (start, range, options) => {
    const search = router.find(start, goalTest(goal, range), guess(goal), { ...options, maxMs: 1e9, slice: 1e9 })
    for (let r = search.next(); ; r = search.next()) if (r.done) return r.value
  }
  const route = routeFrom({ x: 0, y: 0, z: 0 }, 1, { dig: true, careful: true, digPenalty: 12, placePenalty: 12, blocks: 8 })
  if (!route || route.partial) return { end: null }
  const changed = route.reduce((n, s) => n + s.dig.length + (s.place ? 1 : 0), 0)
  let end = route.at(-1)
  end = router.stepInto(end.x, end.y, end.z, goal.x, goal.z) ?? end
  return { end: [end.x, end.y, end.z], changed }
}

const at = (x, z) => (a, b, c) => a === x && c === z
const beside = (goal, end) => !!end && Math.max(Math.abs(end[0] - goal.x), Math.abs(end[2] - goal.z)) === 1

test('a place given without a height is walked into when a plain step gets the bot there', () => {
  const straight = { x: 6, y: null, z: 0 }
  const corner = { x: 5, y: null, z: 5 }
  const cases = [
    ['on open ground', straight, () => null, [6, 0, 0]],
    ['on open ground, come at from a corner', corner, () => null, [5, 0, 5]],
    ['onto a block one high', straight, (x, y, z) => at(6, 0)(x, y, z) && y === 0 ? STONE : null, [6, 1, 0]],
    ['down into a dip one deep', straight, (x, y, z) => at(6, 0)(x, y, z) && y === -1 ? AIR : null, [6, -1, 0]],
    ['to the foot of a ladder', straight, (x, y, z) => x === 7 && z === 0 && y >= 0 ? STONE : at(6, 0)(x, y, z) && y >= 0 && y < 5 ? LADDER : null, [6, 0, 0]],
    ['into a pond', straight, (x, y, z) => Math.abs(x - 6) <= 2 && Math.abs(z) <= 2 && (y === -1 || y === -2) ? WATER : null, [6, -1, 0]]
  ]
  for (const [name, goal, extra, end] of cases) assert.deepEqual(tripTo(goal, extra), { end, changed: 0 }, name)
})

test('a place given without a height is reached next to it, with nothing dug or built, when something stands on it', () => {
  const goal = { x: 6, y: null, z: 0 }
  const cases = {
    'a tree': (x, y, z) => at(6, 0)(x, y, z) ? (y >= 0 && y < 5 ? LOG : y >= 5 && y < 7 ? LEAVES : null) : (Math.abs(x - 6) <= 2 && Math.abs(z) <= 2 && y >= 3 && y <= 5 ? LEAVES : null),
    'the wall of a house': (x, y, z) => x === 6 && Math.abs(z) <= 3 && y >= 0 && y < 4 ? PLANKS : null,
    'a rock three high': (x, y, z) => at(6, 0)(x, y, z) && y >= 0 && y < 3 ? STONE : null,
    'a slab under a low doorway': (x, y, z) => at(6, 0)(x, y, z) && y === 0 ? SLAB : x === 5 && Math.abs(z) <= 1 && y >= 0 && y < 4 && !(z === 0 && y < 2) ? PLANKS : x === 6 && Math.abs(z) === 1 && y >= 0 && y < 4 ? PLANKS : x === 7 && Math.abs(z) <= 1 && y >= 0 && y < 4 ? PLANKS : null,
    'a shut door': (x, y, z) => x === 6 && Math.abs(z) <= 3 && y >= 0 && y < 4 ? (z === 0 && y < 2 ? door(y === 1) : PLANKS) : null,
    'a shut gate': (x, y, z) => x === 6 && Math.abs(z) <= 9 && y === 0 ? (z === 0 ? GATE : FENCE) : null,
    'leaves one high': (x, y, z) => at(6, 0)(x, y, z) && y === 0 ? LEAVES : null,
    'a fence post': (x, y, z) => at(6, 0)(x, y, z) && y === 0 ? FENCE : null,
    'a shaft three deep': (x, y, z) => at(6, 0)(x, y, z) && y < 0 && y >= -3 ? AIR : null,
    'a shaft with a ladder down it': (x, y, z) => at(6, 0)(x, y, z) && y < 0 && y >= -9 ? LADDER : null,
    'a shaft whose ladder is broken off': (x, y, z) => at(6, 0)(x, y, z) && y < 0 && y >= -9 ? (y >= -3 ? LADDER : AIR) : null,
    'water far below a cliff': (x, y, z) => x >= 6 && y < 0 ? (y >= -8 ? AIR : y >= -10 ? WATER : null) : null
  }
  for (const [name, extra] of Object.entries(cases)) {
    const { end, changed } = tripTo(goal, extra)
    assert.ok(beside(goal, end), `${name}: ended at ${end}`)
    assert.equal(changed, 0, `${name}: blocks dug out or put down`)
  }
})

test('a place that is only reached across the corner of a slab is left alone', () => {
  const slabAndHole = (x, y, z) => at(5, 0)(x, y, z) && y === 0 ? SLAB : at(5, -1)(x, y, z) && y === 2 ? STONE : at(4, -1)(x, y, z) && y < 0 ? AIR : null
  assert.deepEqual(tripTo({ x: 5, y: null, z: -1 }, slabAndHole), { end: [4, 0, 0], changed: 0 })
})

test('a tree whose leaves hang down to head height is reached on the ground, not climbed', () => {
  const goal = { x: 6, y: null, z: 0 }
  const spruce = (x, y, z) => {
    const out = Math.max(Math.abs(x - 6), Math.abs(z))
    if (!out) return y >= 0 && y < 7 ? LOG : null
    return out <= (y === 1 || y === 3 ? 2 : y >= 2 && y <= 6 ? 1 : 0) ? LEAVES : null
  }
  const { end } = tripTo(goal, spruce)
  assert.ok(beside(goal, end), `ended at ${end}`)
  assert.equal(end[1], 0)
})
