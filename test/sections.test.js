const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const minecraftData = require('minecraft-data')
const { World } = require('../world')

const { minecraftVersion } = minecraftData.versions.bedrock[0]

// A section as the server sends it: the kinds of block in it (network ids), and which of them is at each place.
function section (y, ids, kindAt) {
  const varint = (id) => {
    let n = BigInt.asUintN(32, BigInt((id << 1) ^ (id >> 31)))
    const bytes = []
    do { bytes.push(Number(n & 127n) | (n > 127n ? 128 : 0)); n >>= 7n } while (n)
    return Buffer.from(bytes)
  }
  const blocks = Buffer.alloc(2048)
  for (let i = 0; i < 4096; i++) blocks[i >> 1] |= kindAt(i) << (i & 1) * 4
  return Buffer.concat([Buffer.from([9, 1, y & 255, 4 << 1 | 1]), blocks, varint(ids.length), ...ids.map(varint)])
}

test('bots that are sent the same section share it until one of them changes a block', async () => {
  const worlds = []
  for (let i = 0; i < 3; i++) {
    const client = Object.assign(new EventEmitter(), { queue () {} })
    worlds.push(new World(client, minecraftVersion))
    client.emit('start_game', { dimension: 'overworld', block_network_ids_are_hashes: true })
  }
  const [a, b, c] = worlds
  const { registry } = a
  const id = (name) => a.runtimeIdOf({ stateId: registry.blocksByName[name].defaultState }) | 0
  const payload = section(4, ['air', 'stone', 'dirt'].map(id), (i) => i % 3)
  for (const w of worlds) {
    await w.onLevelChunk({ x: 0, z: 0, sub_chunk_count: 0, highest_subchunk_count: 24, payload: Buffer.alloc(0) })
    await w.onSubChunk({ origin: { x: 0, y: 4, z: 0 }, entries: [{ result: 'success', dx: 0, dy: 0, dz: 0, payload }] })
    assert.equal(w.stats.errors, 0)
  }
  const held = (w) => w.columns.get('0,0').getSectionAtIndex(4)
  assert.equal(held(a), held(b))
  assert.deepEqual([64, 65, 66].map(y => a.getBlock(0, y, 0).name), ['air', 'stone', 'dirt'])

  a.placed(0, 64, 0)
  b.setAir(0, 65, 0)
  b.setRuntimeId({ x: 0, y: 66, z: 0 }, id('stone'))
  const seen = (w) => [64, 65, 66, 67].map(y => w.getBlock(0, y, 0).name)
  assert.deepEqual(seen(a), ['cobblestone', 'stone', 'dirt', 'air'])
  assert.deepEqual(seen(b), ['air', 'air', 'stone', 'air'])
  assert.deepEqual(seen(c), ['air', 'stone', 'dirt', 'air'])
})
