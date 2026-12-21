// The fighting code, run offline in the simulated fights of sparring.js.

const test = require('node:test')
const assert = require('node:assert/strict')
const { duel, KINDS } = require('../sparring')

test('a fight of every kind runs to its end', () => {
  for (const kind of Object.keys(KINDS)) {
    const { winner } = duel({}, { tactics: null }, kind)
    assert.ok([0, 1, -1].includes(winner), `${kind} ended with ${winner}`)
  }
})
