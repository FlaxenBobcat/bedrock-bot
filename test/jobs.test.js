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

// ---- Food ----
const NAMES = ['', 'cooked_beef', 'beef', 'carrot', 'cobblestone', 'cooked_chicken']
function eater ({ bag = {}, hunger = 20, cows = 0, d = 10, free = true } = {}) {
  const w = worker()
  w.tickNow = 0n
  w.logs = []
  Object.assign(w.bot, { tick: () => w.tickNow, log: (m) => w.logs.push(m), free: () => free, feet: () => ({ x: 0, y: 64, z: 0 }), position: () => ({ x: 0, y: 65.62, z: 0 }) })
  w.bot.survival.hunger = hunger
  w.bot.survival.entities = new Map()
  w.inv.nameOf = (i) => NAMES[i?.network_id] || ''
  w.inv.armour = []
  w.inv.best = () => null
  w.kept = () => false
  w.herd = (n, at = d) => { for (let i = 0; i < n; i++) w.bot.survival.entities.set(`cow${i}`, { type: 'cow', unique: `cow${i}`, pos: { x: at + i, y: 64, z: 0 } }) }
  w.herd(cows)
  w.set = (name, count) => {
    w.inv.items = w.inv.items.filter(i => w.inv.nameOf(i) !== name)
    if (count) w.inv.items.push({ network_id: NAMES.indexOf(name), count })
  }
  for (const [name, count] of Object.entries(bag)) w.set(name, count)
  // Each piece takes a raw one from the bag, or one of the animals that may be taken.
  w.asked = []
  w.obtain = function * (token, count) {
    assert.equal(token, 'cooked_meat')
    const n = count - w.count(token)
    w.asked.push(n)
    yield {}
    for (let i = 0; i < n; i++) {
      if (w.count('raw_meat')) w.set('beef', w.count('beef') - 1)
      else w.bot.survival.entities.delete(w.prey(['cow'])[0].key)
      w.set('cooked_beef', w.count('cooked_beef') + 1)
    }
  }
  return w
}
const finish = (job) => { for (let i = 0; i < 1000; i++) { const r = job.next(); if (r.done) return r.value } throw new Error('it never ended') }
const cows = (w) => w.bot.survival.entities.size

test('raw meat is not counted as something to eat', () => {
  assert.equal(eater({ bag: { beef: 10 } }).foodPoints(), 0)
  assert.equal(eater({ bag: { cooked_beef: 2, carrot: 1 } }).foodPoints(), 19)
})

test('an idle bot stocks up for a long time and leaves animals to breed', () => {
  const w = eater({ bag: { cooked_beef: 3 }, cows: 40 })
  w.step()
  assert.equal(w.label, 'stocking up on food')
  finish(w.job)
  assert.ok(w.foodPoints() >= 160)
  const few = eater({ cows: 5 })
  few.step()
  finish(few.job)
  assert.equal(cows(few), 2)
  assert.equal(few.larder, null)
  assert.equal(few.sparing, false)
})

test('an idle bot cooks the raw meat it carries', () => {
  const w = eater({ bag: { beef: 6 } })
  w.step()
  finish(w.job)
  assert.equal(w.count('cooked_beef'), 6)
})

test('an idle bot with enough food, or needed elsewhere, stays put', () => {
  for (const o of [{ bag: { cooked_beef: 8 }, cows: 9 }, { free: false, cows: 9 }, { cows: 2 }]) {
    const w = eater(o)
    w.step()
    assert.equal(w.active, false)
  }
})

test('a job tops up before the food is gone, but not on a full stomach', () => {
  const low = eater({ bag: { cooked_beef: 2 }, hunger: 14, cows: 20 })
  low.began = Date.now()
  assert.equal(finish(low.feed()), true)
  assert.ok(low.foodPoints() >= 80)
  assert.equal(finish(low.feed()), false)
  const full = eater({ cows: 20 })
  full.began = Date.now()
  assert.equal(finish(full.feed()), false)
  full.began -= 121000 // a long job is another matter
  assert.equal(finish(full.feed()), true)
})

test('meat that was ordered is not cooked for ourselves', () => {
  const w = eater({ bag: { beef: 6 }, hunger: 5 })
  w.began = Date.now()
  w.inv.ordered = (n) => n === 'beef'
  assert.equal(finish(w.feed()), false)
  assert.equal(w.count('beef'), 6)
})

test('only a starving bot goes looking for far-off game', () => {
  const asks = (hunger) => {
    const w = eater({ hunger })
    w.began = Date.now()
    let how = null
    w.obtain = function * () { how = w.larder; yield {}; w.set('cooked_beef', 20) }
    finish(w.feed())
    return how
  }
  assert.equal(asks(10), null)
  assert.deepEqual(asks(6), { far: true, all: true })
  const w = eater()
  w.larder = { far: false, all: false }
  assert.throws(() => finish(w.search([{ kind: 'hunt', token: 'raw_meat', mobs: ['cow'] }])), (e) => e.blocks[0] === 'hunt raw_meat')
})

test('when a hunt fails, what it did bring is still cooked', () => {
  const { Failure } = require('../planner')
  const w = eater({ cows: 6 })
  const cook = w.obtain
  let first = true
  w.obtain = function * (token, count) {
    if (!first) return yield * cook(token, count)
    first = false
    w.set('beef', 3)
    throw new Failure('it got away')
  }
  finish(w.stockUp(80))
  assert.equal(w.count('cooked_beef'), 3)
  assert.equal(w.count('beef'), 0)
})

test('emptying the bag keeps enough to eat, not one pile of it', () => {
  const w = eater()
  w.inv.items = [['cooked_beef', 1], ['cobblestone', 64], ['cooked_chicken', 12], ['carrot', 20]].map(([n, count]) => ({ network_id: NAMES.indexOf(n), count }))
  assert.deepEqual([...w.keepSlots()].sort(), [2, 3])
})
