// The fighting code, run offline in the simulated fights of sparring.js.

const test = require('node:test')
const assert = require('node:assert/strict')
const { Arena, Fighter, duel, KITS, KINDS, item } = require('../sparring')

function fighter (arena, kit = KITS.sword) {
  const f = new Fighter(arena, arena.fighters.length, `F${arena.fighters.length}`, { kit })
  arena.fighters.push(f)
  arena.place(f, 0.5 + 3 * (arena.fighters.length - 1), 0.5)
  return f
}

test('a fight of every kind runs to its end', () => {
  for (const kind of Object.keys(KINDS)) {
    const { winner } = duel({}, { tactics: null }, kind)
    assert.ok([0, 1, -1].includes(winner), `${kind} ended with ${winner}`)
  }
})

test('an idle bot with no map leaves a dropped item where it is', () => {
  const arena = new Arena()
  const f = fighter(arena)
  f.survival.bot.busy = () => false
  f.survival.bot.pathfinder = () => null
  f.client.emit('add_item_entity', { runtime_entity_id: 900n, entity_id_self: 900n, item: item('golden_apple'), position: { x: 2.5, y: 64, z: 0.5 }, velocity: { x: 0, y: 0, z: 0 } })
  assert.equal(f.survival.collect(arena.now), null)
})
