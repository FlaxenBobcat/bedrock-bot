// The fighting code, run offline in the simulated fights of sparring.js.

const test = require('node:test')
const assert = require('node:assert/strict')
const { Arena, Fighter, duel, KITS, KINDS, item } = require('../sparring')

// The same fights every run.
function seed (t, n = 1) {
  t.mock.method(Math, 'random', () => { n = (n * 1664525 + 1013904223) >>> 0; return n / 4294967296 })
}

function fighter (arena, { team = arena.fighters.length, x = 0.5, z = 0.5, kit = KITS.sword, tactics } = {}) {
  const f = new Fighter(arena, team, `F${arena.fighters.length}`, { kit, tactics })
  arena.fighters.push(f)
  arena.place(f, x, z)
  return f
}

// Everyone against everyone who is not on their team, to the death.
function fight (arena, limit) {
  for (const f of arena.fighters) {
    const foes = arena.fighters.filter(o => o.team !== f.team).map(o => o.name)
    f.survival.duel = { name: foes[0], names: foes, until: 100000n, toDeath: true }
  }
  return arena.run(limit)
}

test('a fight of every kind runs to its end', (t) => {
  seed(t)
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

test('a fight in the walled arena runs to its end with lava and fire switched on', (t) => {
  seed(t)
  const arena = new Arena()
  const tactics = { hazard: 1, finishAt: 20 }
  fighter(arena, { team: 0, x: 120.5, z: 380.5, tactics })
  fighter(arena, { team: 0, x: 122.5, z: 380.5, tactics })
  fighter(arena, { team: 1, x: 121.5, z: 386.5 })
  assert.ok([0, 1, -1].includes(fight(arena, 1200)))
})

test('fights behind a shield run to their end with the owe setting switched on', (t) => {
  seed(t)
  for (let i = 0; i < 12; i++) duel({ tactics: { owe: 8 } }, {}, 'apples')
})
