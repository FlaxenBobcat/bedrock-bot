const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const minecraftData = require('minecraft-data')
const { World } = require('../world')

const { minecraftVersion } = minecraftData.versions.bedrock[0]
const names = minecraftData('bedrock_' + minecraftVersion).protocol.types.packet_start_game[1].find(f => f.name === 'dimension').type[1].mappings

// The dimension and the lowest height, in sections, of the map that the bot asks for.
function asked (client) {
  let request
  client.queue = (name, packet) => { if (name === 'subchunk_request') request = packet }
  client.emit('level_chunk', { x: 0, z: 0, sub_chunk_count: -1, payload: Buffer.alloc(0), blobs: undefined, cache_enabled: false })
  return [request.dimension, request.origin.y + request.requests[0].y]
}

test('the bot asks for the map of the dimension it joins in or is sent to', () => {
  const lowest = [-4, 0, 0]
  for (const [id, name] of Object.entries(names)) {
    const client = new EventEmitter()
    const world = new World(client, minecraftVersion, () => {})
    client.emit('start_game', { dimension: name, block_network_ids_are_hashes: true })
    assert.deepEqual(asked(client), [Number(id), lowest[id]], `joining in ${name}`)
    for (const to of [1, 2, 0]) {
      client.emit('change_dimension', { dimension: to })
      assert.deepEqual(asked(client), [to, lowest[to]], `sent from ${name} to ${names[to]}`)
    }
    assert.ok(world.ready)
  }
})
