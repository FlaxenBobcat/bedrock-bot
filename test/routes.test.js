// Planning routes (router.js) and walking them (mover.js), in small worlds made up for the test.

const test = require('node:test')
const assert = require('node:assert/strict')
const { kindOf } = require('../blocks')
const { Mover } = require('../mover')
const { Pathfinder } = require('../pathfinder')
const { Body } = require('../physics')

const STONE = { name: 'stone', boundingBox: 'block' }
const AIR = { name: 'air', boundingBox: 'empty' }

// A world from a function that says what block is where. The ground is at y = -1, so feet are at y = 0.
function worldOf (getBlock) {
  return { getBlock, info: getBlock, kind: (x, y, z) => kindOf(getBlock(x, y, z)) }
}

// A mover for a bot that stands still at `feet`. `walked` gets every step it is told to take.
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

// From a slab up onto a slab on the next block. The body stands half a block higher at both ends,
// so its head needs the cell three above its feet cell, where it starts and where it lands.
const SLAB = { name: 'smooth_stone_slab', boundingBox: 'block', shapes: [[0, 0, 0, 1, 0.5, 1]] }
const UPPER_SLAB = { name: 'smooth_stone_slab', boundingBox: 'block', shapes: [[0, 0.5, 0, 1, 1, 1]] }
function slabStep (roof, ceiling) {
  const blocks = { '0,0,0': SLAB, '1,0,0': STONE, '1,1,0': SLAB }
  for (const x of ceiling) blocks[`${x},3,0`] = roof
  const world = worldOf((x, y, z) => blocks[`${x},${y},${z}`] ?? (y < 0 ? STONE : AIR))
  const route = new Pathfinder(world).find({ x: 0, y: 0, z: 0 }, { x: 1, y: 1, z: 0 }, 0)
  return { world, steps: route?.partial ? null : route?.map(s => [s.kind, s.x, s.y, s.z]) ?? null }
}

// Whether the body really gets there, walking and jumping straight at it.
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
