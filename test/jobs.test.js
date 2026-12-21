const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const minecraftData = require('minecraft-data')
const { Worker } = require('../worker')

const data = minecraftData('bedrock_' + minecraftData.versions.bedrock[0].minecraftVersion)

function worker () {
  return new Worker({ client: new EventEmitter(), survival: { inventory: { items: [], closeScreen () {} }, health: 20 }, data, world: {}, log () {}, say () {}, tick: () => 0n })
}

function holding (state) {
  return function * () {
    state.held = true
    try { for (;;) yield {} } finally { state.held = false }
  }
}

test('a job that is stopped puts back what it changed', () => {
  const w = worker()
  const state = {}
  w.start('a job', holding(state))
  w.step()
  assert.equal(state.held, true)
  w.stop()
  assert.equal(state.held, false)
})

test('a job that another one replaces puts back what it changed', () => {
  const w = worker()
  const state = {}
  w.start('a job', holding(state))
  w.step()
  w.start('another job', function * () { yield {} })
  assert.equal(state.held, false)
})

test('a job that starts again after a death puts back what it changed first', () => {
  const w = worker()
  const state = {}
  w.start('a job', holding(state))
  w.step()
  w.died({ x: 0, y: 64, z: 0 })
  assert.equal(state.held, false)
  assert.equal(w.active, true)
})

test('a job that fails says so, also one that starts without a word', () => {
  for (const quiet of [false, true]) {
    const w = worker()
    const said = []
    w.bot.say = (message) => said.push(message)
    w.bot.position = () => ({ x: 0, y: 65.62, z: 0 })
    w.findChest = () => null
    w.start('putting things away', () => w.deposit(), quiet)
    w.step()
    assert.deepEqual(said, ["I had to give up on putting things away: I can't see a chest near you"])
  }
})

test('a farming job that is over no longer counts as one', () => {
  const w = worker()
  w.count = () => 0
  w.freeSlots = () => 36
  w.obtain = function * () { yield {} }
  w.start('farming dirt', () => w.farm('dirt', null, 5))
  w.step()
  assert.ok(w.farmed)
  w.stop()
  assert.ok(!w.farmed)
})
