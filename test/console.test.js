const test = require('node:test')
const assert = require('node:assert/strict')
const { outcome } = require('../swarm-jobs')

const walk = { kind: 'walk', name: 'goto' }
const onTheWay = { task: 'Walking to 9.5, 9.5', order: 'Walking to 9.5, 9.5' }
const lines = (...texts) => ['Panel: goto 9.5 9.5', 'On my way to 9.5, 9.5.', ...texts].map((text, id) => ({ id, text }))
const result = (...texts) => outcome(walk, {}, onTheWay, lines(...texts))?.result ?? null

test('a player who makes the bot say it has arrived does not end its walk for the console', () => {
  assert.equal(result(), null)
  for (const order of ['!say', '#say', '#Rex say', '#Say']) assert.equal(result(`Command from Alex: ${order} Arrived at last`, '[says] Arrived at last'), null, order)
  assert.equal(result('Command from Alex: !say hello', '[says] hello', 'Arrived at 9.5, 9.5.'), 'done')
  assert.equal(result('Arrived at 9.5, 9.5.'), 'done')
})

test('a question to a bot by its name does not end its walk, an order does', () => {
  assert.equal(result('Command from Alex: #Rex status', '[says] Health 20/20, hunger 20/20.'), null)
  assert.equal(result('Command from Alex: #Rex come', '[says] Coming.'), 'stopped')
  assert.equal(result('Command from Alex: !come'), 'stopped')
})
