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
