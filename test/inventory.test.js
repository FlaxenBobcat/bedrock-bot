// What the inventory makes of the server's messages, with a pretend client.
const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const { Inventory } = require('../inventory')

const SWORD = 1
const BREAD = 2
const stack = (network_id, count, stack_id) => ({ network_id, count, stack_id, has_stack_id: true })

function inventory () {
  const sent = []
  const client = Object.assign(new EventEmitter(), { options: {}, entityId: 1n, queue: (name, packet) => sent.push({ name, packet }) })
  const inv = new Inventory(client, () => {})
  client.emit('item_registry', { itemstates: [{ runtime_id: SWORD, name: 'minecraft:iron_sword' }, { runtime_id: BREAD, name: 'minecraft:bread' }] })
  const input = []
  input[9] = stack(SWORD, 1, 5)
  input[10] = stack(BREAD, 3, 6)
  client.emit('inventory_content', { window_id: 'inventory', input })
  const names = () => sent.map(s => s.name)
  // Asks for the sword in the hand, with the screen open, and gives the number of the request.
  const ask = () => {
    client.emit('container_open', { window_id: 2, window_type: 'inventory' })
    assert.ok(inv.readyWeapon())
    return sent.findLast(s => s.name === 'item_stack_request').packet.requests[0].request_id
  }
  return { client, inv, names, ask }
}

test('the inventory follows what the server says is in it', () => {
  const { client, inv } = inventory()
  assert.ok(inv.ready)
  assert.equal(inv.items.length, 36)
  assert.equal(inv.has('iron_sword'), 9)
  client.emit('inventory_slot', { window_id: 'inventory', slot: 10, item: null })
  assert.equal(inv.has('bread'), -1)
  client.emit('inventory_slot', { window_id: 'inventory', slot: 99, item: stack(BREAD, 1, 7) })
  assert.equal(inv.items.length, 36, 'a slot that does not exist is left out')
})

test('a move counts once the server agrees, and only the answer to it does', () => {
  const { client, inv, ask } = inventory()
  const id = ask()
  assert.equal(inv.has('iron_sword'), 9)
  client.emit('item_stack_response', { responses: [{ request_id: id - 2, status: 'ok' }] })
  assert.equal(inv.has('iron_sword'), 9, 'an answer to something else')
  client.emit('item_stack_response', { responses: [{ request_id: id, status: 'ok', containers: [{ slot_type: { container_id: 'hotbar' }, slots: [{ slot: 0, count: 1, item_stack_id: 40 }] }] }] })
  assert.equal(inv.has('iron_sword'), 0)
  assert.equal(inv.items[0].stack_id, 40)
  assert.equal(inv.request, null)
})

test('a move that the server refuses changes nothing and is not tried again at once', () => {
  const { client, inv, names, ask } = inventory()
  client.emit('item_stack_response', { responses: [{ request_id: ask(), status: 'error' }] })
  assert.equal(inv.has('iron_sword'), 9)
  assert.ok(names().includes('inventory_transaction'), 'asks for the whole inventory again')
  assert.equal(inv.readyWeapon(), false)
})

test('a move that gets no answer is given up after 3 seconds', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 1e6 })
  const { inv, ask } = inventory()
  ask()
  t.mock.timers.tick(2999)
  assert.ok(inv.request)
  t.mock.timers.tick(1)
  assert.equal(inv.request, null)
  assert.equal(inv.has('iron_sword'), 9)
})
