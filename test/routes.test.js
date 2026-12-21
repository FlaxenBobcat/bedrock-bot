// Planning routes (router.js) and walking them (mover.js), in small worlds made up for the test.

const test = require('node:test')
const assert = require('node:assert/strict')
const { kindOf } = require('../blocks')
const { Mover } = require('../mover')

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
