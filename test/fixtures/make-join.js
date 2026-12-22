// Makes join-<version>.json, the packets that test/replay.test.js plays back: node test/fixtures/make-join.js
//
// They are written by the protocol library from the values below. Nothing here was recorded from a server, so there are no names,
// addresses or sign-in data in it. Make it again only when the game version changes, and look at the difference before keeping it.
const fs = require('node:fs')
const path = require('node:path')
const { createSerializer } = require('bedrock-protocol/src/transforms/serializer')
const { GAME } = require('../../server-check')
const { World } = require('../../world')

const world = new World({ on () {} }, GAME)
world.registry.handleStartGame({ itemstates: [], block_network_ids_are_hashes: true })
const block = (name) => world.runtimeIdOf({ stateId: world.registry.blocksByName[name].defaultState })

// A section of the map with two kinds of block in it: one bit for each place.
function section (y, names, kindAt) {
  const varint = (id) => {
    let n = BigInt.asUintN(32, BigInt((id << 1) ^ (id >> 31)))
    const bytes = []
    do { bytes.push(Number(n & 127n) | (n > 127n ? 128 : 0)); n >>= 7n } while (n)
    return Buffer.from(bytes)
  }
  const blocks = Buffer.alloc(512)
  for (let i = 0; i < 4096; i++) blocks[i >> 3] |= kindAt(i) << (i & 7)
  return Buffer.concat([Buffer.from([9, 1, y & 255, 1 << 1 | 1]), blocks, varint(names.length), ...names.map(n => varint(block(n) | 0))])
}

const none = { network_id: 0, count: 0, metadata: 0, has_stack_id: false, block_runtime_id: 0, extra: { has_nbt: false, can_place_on: [], can_destroy: [] } }
const item = (id, count, stack) => ({ ...none, network_id: id, count, has_stack_id: true, stack_id: stack })
const input = new Array(36).fill(none)
input[0] = item(101, 1, 7)
input[9] = item(102, 12, 8)

const packets = [
  ['item_registry', { itemstates: [[101, 'minecraft:iron_sword'], [102, 'minecraft:bread']].map(([runtime_id, name]) => ({ name, runtime_id, component_based: false, version: 'none', nbt: { type: 'compound', name: '', value: {} } })) }],
  ['inventory_content', { window_id: 'inventory', input, container: { container_id: 'inventory' }, storage_item: none }],
  ['level_chunk', { x: 0, z: 0, dimension: 0, sub_chunk_count: 0, highest_subchunk_count: 24, cache_enabled: false, blobs: [], payload: Buffer.alloc(0), client_biome_update: false }],
  ['subchunk', { cache_enabled: false, dimension: 0, origin: { x: 0, y: 4, z: 0 }, entries: [{ dx: 0, dy: 0, dz: 0, result: 'success', payload: section(4, ['air', 'stone'], i => (i & 15) < 8 ? 1 : 0), heightmap_type: 'no_data', render_heightmap_type: 'no_data' }] }],
  ['update_block', { position: { x: 3, y: 72, z: 5 }, block_runtime_id: block('dirt'), flags: { network: true }, layer: 0 }],
  ['inventory_slot', { window_id: 'inventory', slot: 9, item: item(102, 11, 8) }]
]

const serializer = createSerializer(GAME)
const lines = packets.map(([name, params]) => '  ' + JSON.stringify({ name, hex: serializer.createPacketBuffer({ name, params }).toString('hex') }))
fs.writeFileSync(path.join(__dirname, `join-${GAME}.json`), `[\n${lines.join(',\n')}\n]\n`)
