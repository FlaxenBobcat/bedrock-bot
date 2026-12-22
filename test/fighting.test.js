const test = require('node:test')
const assert = require('node:assert/strict')
const { Arena, Fighter, duel, KITS, KINDS, many, item } = require('../dev')
const { TACTICS } = require('../survival')

function seed (t, n = 1) {
  t.mock.method(Math, 'random', () => { n = (n * 1664525 + 1013904223) >>> 0; return n / 4294967296 })
}

function fighter (arena, { team = arena.fighters.length, x = 0.5, z = 0.5, kit = KITS.sword, tactics } = {}) {
  const f = new Fighter(arena, team, `F${arena.fighters.length}`, { kit, tactics })
  arena.fighters.push(f)
  arena.place(f, x, z)
  return f
}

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

test('a foe who already has weakness is not given it again while another one is being fought', () => {
  const thrown = (weak) => {
    const arena = new Arena()
    const me = fighter(arena, { team: 0, kit: { bag: ['iron_sword', ['splash_potion', 1, 34]] }, tactics: { harmAt: 40 } })
    const fought = fighter(arena, { team: 1, x: 0.5, z: 4.7 })
    const hurt = fighter(arena, { team: 1, x: 4.7, z: 0.5 })
    me.emit('add_player', { runtime_id: hurt.id, held_item: item('iron_sword'), metadata: [] })
    me.emit('update_attributes', { runtime_entity_id: hurt.id, attributes: [{ name: 'minecraft:health', current: 8 }] })
    if (weak) me.emit('mob_effect', { runtime_entity_id: hurt.id, event_id: 'add', effect_id: 18, amplifier: 0, duration: 600 })
    me.survival.duel = { name: fought.name, names: [fought.name, hurt.name], until: 100000n, toDeath: true }
    const { e, d } = me.survival.foes().find(f => f.e.name === fought.name)
    return me.survival.potions(e, d, arena.now) !== null
  }
  assert.equal(thrown(false), true, 'it throws weakness at the one with least health left')
  assert.equal(thrown(true), false)
})

test('every fighting setting that is off by default can be switched on', (t) => {
  seed(t)
  const potions = { bag: ['iron_sword', ['golden_apple', 4], 'iron_axe', ['ender_pearl', 4], ...many('splash_potion', 2, 24), ...many('splash_potion', 2, 34), ...many('potion', 2, 22), 'bow', ['arrow', 32]], offhand: 'shield' }
  const broken = []
  for (const name of Object.keys(TACTICS).filter(k => k !== 'when' && !TACTICS[k])) {
    const tactics = { [name]: typeof TACTICS[name] === 'string' ? 'side' : 8 }
    try {
      const arena = new Arena()
      fighter(arena, { team: 0, x: 120.5, z: 380.5, kit: potions, tactics })
      fighter(arena, { team: 0, x: 122.5, z: 380.5, kit: KITS.apples, tactics })
      fighter(arena, { team: 1, x: 121.5, z: 386.5, kit: KITS.full })
      fight(arena, 300)
      for (let i = 0; i < 3; i++) duel({ tactics }, {}, 'apples')
    } catch (e) { broken.push(`${name}: ${e.message}`) }
  }
  assert.deepEqual(broken, [])
})

test('when a duel is over a bot fights with its usual settings again', (t) => {
  seed(t)
  const arena = new Arena()
  const pair = [fighter(arena, { team: 0 }), fighter(arena, { team: 1, z: 20.5 })]
  const usual = pair.map(f => f.survival.tactics)
  for (const [i, f] of pair.entries()) f.survival.duel = { name: pair[1 - i].name, names: [pair[1 - i].name], until: 40n }
  arena.run(30)
  for (const [i, f] of pair.entries()) assert.notEqual(f.survival.tactics, usual[i], `${f.name} did not take up the settings for a duel`)
  arena.run(80)
  for (const [i, f] of pair.entries()) {
    assert.equal(f.survival.duel, null, `${f.name} is still in its duel`)
    assert.equal(f.survival.tactics, usual[i], `${f.name} still has the settings of its duel`)
  }
})

// Two bots a few blocks apart. How sets up the duel; the answer is the fighter with the kit and what it clicked on or used, in order.
function special (bag, { toDeath = true, others = 0, apart = 4, ticks = 12, prepare = () => {} } = {}) {
  const arena = new Arena()
  const me = fighter(arena, { team: 0, kit: { bag, offhand: 'shield' } })
  const foes = Array.from({ length: 1 + others }, (_, i) => fighter(arena, { team: 1, x: 0.5 + i * 3, z: 0.5 + apart }))
  // (not in the simulator: putting blocks down, and being thrown up by a wind charge)
  arena.world.runtimeIdOf = () => 1
  Object.assign(me.survival.bot, { speedUp: () => 0, fallTo: () => ({ ...me.pos, ticks: 1 }) })
  prepare(arena, me, foes[0])
  me.survival.duel = { name: foes[0].name, names: foes.map(f => f.name), until: 100000n, toDeath }
  const done = []
  for (let i = 0; i < ticks; i++) {
    arena.now = BigInt(++arena.t)
    const { e, d } = me.survival.foes()[0]
    me.out.length = 0
    me.survival.fight({ e, d }, arena.now)
    for (const [name, p] of me.out) if (name === 'inventory_transaction') done.push({ type: p.transaction.transaction_type, action: p.transaction.transaction_data.action_type, with: me.inv.nameOf(p.transaction.transaction_data.held_item), at: p.transaction.transaction_data.block_position })
  }
  return { me, done }
}
const uses = ({ done }, what) => done.filter(a => a.with === what)

test('one against one to the death the special styles are on, and in every other fight they are not', () => {
  const layer = TACTICS.when.oneDeath
  assert.ok(layer.gear && layer.pearl)
  for (const [how, on] of [[{}, true], [{ toDeath: false }, false], [{ others: 1 }, false]]) {
    for (const bag of [['iron_sword'], ['iron_sword', ['splash_potion', 1, 22]]]) {
      const { tactics } = special(bag, { ...how, ticks: 1 }).me.survival
      for (const [name, value] of Object.entries(layer)) assert.equal(tactics[name], on ? value : TACTICS[name], `${name}, ${JSON.stringify(how)}`)
    }
  }
})

test('with crystals and obsidian it puts down obsidian by their feet, then a crystal on it', () => {
  const bag = ['iron_sword', ['obsidian', 8], ['end_crystal', 8]]
  assert.ok(uses(special(bag), 'obsidian').some(a => a.action === 'click_block' && a.at), 'no obsidian went down')
  const built = special(bag, {
    prepare: (arena) => {
      const was = arena.world.getBlock
      arena.world.getBlock = (x, y, z) => { const b = was(x, y, z); return b.boundingBox === 'block' ? { ...b, name: 'obsidian' } : b }
    }
  })
  assert.ok(uses(built, 'end_crystal').some(a => a.action === 'click_block' && a.at), 'no crystal went down')
  assert.deepEqual(uses(special(bag, { toDeath: false }), 'obsidian'), [], 'obsidian in a friendly duel')
  assert.deepEqual(uses(special(bag, { others: 1 }), 'obsidian'), [], 'obsidian against two')
})

test('a crystal that stands by them is set off', () => {
  const { me } = special(['iron_sword', ['end_crystal', 8]], {
    prepare: (arena, me, foe) => me.emit('add_entity', { runtime_id: 900n, unique_id: 900n, entity_type: 'minecraft:ender_crystal', position: { x: foe.pos.x + 0.5, y: 64, z: foe.pos.z - 0.5 }, velocity: { x: 0, y: 0, z: 0 }, metadata: [], attributes: [] })
  })
  assert.ok(me.survival.stats.used?.blast, 'it left the crystal standing')
})

test('with TNT carts, rails and a bow with Flame it lays a rail by their feet', () => {
  const bag = ['iron_sword', ['rail', 8], ['tnt_minecart', 1], 'bow', ['arrow', 16]]
  const enchant = (id) => (arena, me) => { me.inv.items[3].extra = { nbt: { nbt: { value: { ench: { type: 'list', value: { type: 'compound', value: [{ id: { type: 'short', value: id }, lvl: { type: 'short', value: 1 } }] } } } } } } }
  const flame = enchant(21)
  assert.ok(uses(special(bag, { prepare: flame }), 'rail').some(a => a.action === 'click_block'), 'no rail went down')
  assert.deepEqual(uses(special(bag, { prepare: flame, others: 1 }), 'rail'), [])
  assert.deepEqual(uses(special(bag), 'rail'), [], 'a plain arrow does nothing to a cart')
  assert.deepEqual(uses(special(bag, { prepare: enchant(19) }), 'rail'), [], 'nor one with only Power')
})

test('when the server refuses its rails it goes back to the sword', () => {
  const { me } = special(['iron_sword', ['rail', 8], ['tnt_minecart', 1], 'bow', ['arrow', 16]], {
    ticks: 200,
    prepare: (arena, me) => { me.inv.items[3].extra = { nbt: { nbt: { value: { ench: { type: 'list', value: { type: 'compound', value: [{ id: { type: 'short', value: 21 }, lvl: { type: 'short', value: 1 } }] } } } } } } }
  })
  const { used } = me.survival.stats
  assert.ok(used['cart pause'], 'it never gave up')
  assert.ok(used.rail < 60, `it clicked ${used.rail} times`)
  assert.equal(me.survival.cartFight(...Object.values(me.survival.foes()[0]).slice(0, 2), 201n), null)
})

test('with a mace and wind charges it takes off', () => {
  const bag = ['iron_sword', ['wind_charge', 8], '', '', '', '', '', '', 'mace']
  assert.ok(special(bag, { apart: 6 }).me.survival.stats.used?.launch, 'it stayed on the ground')
  assert.ok(!special(bag, { apart: 6, toDeath: false }).me.survival.stats.used?.launch)
})
