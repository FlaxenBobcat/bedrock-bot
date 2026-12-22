// Plays packets as they come over the network (fixtures/join-<version>.json) through the library's reader, with our changes to it in
// lean.js, into the map and the inventory. Fails when an update of the library or the game data reads the same bytes in another way.
const test = require('node:test')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { EventEmitter } = require('node:events')
require('../lean')
const { createDeserializer, createSerializer } = require('bedrock-protocol/src/transforms/serializer')
const { Framer } = require('bedrock-protocol/src/transforms/framer')
const { GAME } = require('../server-check')
const { World } = require('../world')
const { Inventory } = require('../inventory')

const packets = require(`./fixtures/join-${GAME}.json`).map(p => ({ name: p.name, bytes: Buffer.from(p.hex, 'hex') }))
const reader = createDeserializer(GAME)
const writer = createSerializer(GAME)
const read = (bytes) => reader.parsePacketBuffer(bytes).data

function game () {
  const requests = []
  const client = Object.assign(new EventEmitter(), { options: { version: GAME }, entityId: 1n, queue: (name, packet) => requests.push({ name, packet }) })
  const world = new World(client, GAME)
  const inventory = new Inventory(client, () => {})
  client.emit('start_game', { dimension: 'overworld', block_network_ids_are_hashes: true })
  return { client, world, inventory, requests }
}

async function play ({ client }, list) {
  for (const { bytes } of list) {
    const { name, params } = read(bytes)
    client.emit(name, params)
    await new Promise(resolve => setImmediate(resolve)) // the map reads its pieces a moment later
  }
}

test('every packet reads back as itself and writes the same bytes again', () => {
  for (const { name, bytes } of packets) {
    const data = read(bytes)
    assert.equal(data.name, name)
    assert.deepEqual(writer.createPacketBuffer(data), bytes, name)
  }
})

test('the packets of joining give the map and the inventory', async () => {
  const g = game()
  await play(g, packets)
  assert.equal(g.world.stats.errors, 0, g.world.stats.lastError)
  const { packet } = g.requests.find(r => r.name === 'subchunk_request')
  assert.equal(packet.requests.length, 24)
  assert.deepEqual([64, 71, 72, 73].map(y => g.world.getBlock(3, y, 5)?.name), ['stone', 'stone', 'dirt', 'air'])
  assert.equal(g.world.getBlock(16, 64, 0), null, 'no such chunk yet')
  assert.equal(g.inventory.has('iron_sword'), 0)
  assert.equal(g.inventory.items[g.inventory.has('bread')].count, 11)
})

test('a damaged piece of map is counted, and leaves the rest as it was', async () => {
  const g = game()
  await play(g, packets)
  const piece = structuredClone(read(packets.find(p => p.name === 'subchunk').bytes).params)
  piece.entries[0].payload = Buffer.from([9, 1, 4, 3, 0, 0])
  g.client.emit('subchunk', piece)
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(g.world.stats.errors, 1)
  assert.equal(g.world.getBlock(3, 64, 5).name, 'stone')
})

test('a packet that is cut short is an error, and the next one is read as usual', () => {
  const { name, bytes } = packets.find(p => p.name === 'update_block')
  assert.throws(() => read(bytes.subarray(0, 2)))
  assert.equal(read(bytes).name, name)
})

test('batches of any size come through packing and unpacking whole', () => {
  const client = { batchHeader: 0xfe, compressionAlgorithm: 'deflate', compressionLevel: 7, compressionThreshold: 1, compressionReady: true, features: { compressorInHeader: true } }
  for (const size of [1, 500, 600, 4000, 5000, 600000]) {
    const sent = [createHash('shake256', { outputLength: size }).update('x').digest(), Buffer.alloc(size), packets[0].bytes] // one that hardly packs, one that does
    const framer = new Framer(client)
    framer.addEncodedPackets(sent)
    assert.deepEqual(Framer.decode(client, framer.encode()), sent, `${size} bytes`)
  }
})
