// Keeps a map of the blocks around the bot, built from the chunk data the
// server sends. Used by the pathfinder to know where it can walk.
//
// Newer servers send each chunk column in two parts: level_chunk announces the
// column, then the client asks for its 16-block-tall sections with
// subchunk_request and decodes the subchunk replies.

const REQUEST_ALL = 4294967295 // sub_chunk_count: client must request every section
const REQUEST_UP_TO = 4294967294 // sub_chunk_count: request up to highest_subchunk_count

const { createHash } = require('crypto')
const { kindOf } = require('./blocks')

// Bots in one process (group.js) use one copy of what is the same for all of them: the game's block tables, and every section of the
// map that none of them has changed. A bot that changes a section gets a copy of its own first.
const games = new Map() // version -> { registry, ChunkColumn, sections }
function gameOf (version) {
  if (games.has(version)) return games.get(version)
  // prismarine-chunk lists Bedrock formats up to 1.21; the section format
  // has not changed since 1.18, so newer versions use that decoder.
  const data = require('prismarine-registry')('bedrock_' + version)
  const registry = Object.create(data)
  registry.version = Object.assign({}, data.version, { majorVersion: '1.21' })
  const game = { registry, ChunkColumn: require('prismarine-chunk')(registry), sections: new Map(), hashes: null }
  games.set(version, game)
  return game
}

const common = new WeakSet() // sections that may be on several maps
// Forget a section once no map has it any more.
const unused = new FinalizationRegistry(({ sections, key }) => { if (!sections.get(key)?.deref()) sections.delete(key) })

class World {
  constructor (client, version, log) {
    this.client = client
    this.log = log || (() => {})
    this.kinds = new Map() // block state -> what it means to a walker
    this.columns = new Map() // "cx,cz" -> ChunkColumn
    this.dimension = 0
    this.near = []

    const game = this.game = gameOf(version)
    this.registry = game.registry
    this.ChunkColumn = game.ChunkColumn
    this.ready = false
    // Counters for troubleshooting (shown by !map).
    this.stats = { chunks: 0, modes: {}, requested: 0, replies: 0, results: {}, decoded: 0, errors: 0, lastError: '' }

    client.on('start_game', (p) => {
      this.dimension = p.dimension === 'nether' ? 1 : p.dimension === 'end' ? 2 : 0
      // Loads the runtime-id -> block table (hashed ids on newer servers).
      const hashes = !!p.block_network_ids_are_hashes
      if (game.hashes !== hashes) {
        game.registry.handleStartGame({ itemstates: [], block_network_ids_are_hashes: hashes })
        game.sections.clear()
        game.hashes = hashes
      }
      this.ready = true
    })
    client.on('change_dimension', (p) => { this.dimension = p.dimension; this.columns.clear(); this.last = null; this.near = [] })
    const fail = (what) => (e) => {
      this.stats.errors++
      if (this.stats.errors <= 3) this.log(`${what} decode error:`, e.message)
      this.stats.lastError = e.message
    }
    client.on('level_chunk', (p) => this.onLevelChunk(p).catch(fail('Chunk')))
    client.on('subchunk', (p) => this.onSubChunk(p).catch(fail('Subchunk')))
    client.on('update_block', (p) => {
      if (process.env.BOT_TRACE) console.log(`BLOCK ${p.position.x},${p.position.y},${p.position.z} ${this.nameOfRuntime(p.block_runtime_id)} ${p.block_runtime_id}`)
      if (p.layer === 0) this.setRuntimeId(p.position, p.block_runtime_id)
    })
    client.on('update_subchunk_blocks', (p) => {
      for (const b of p.blocks) {
        if (process.env.BOT_TRACE) console.log(`BLOCK ${b.position.x},${b.position.y},${b.position.z} ${this.nameOfRuntime(b.runtime_id)} ${b.runtime_id} (several)`)
        this.setRuntimeId(b.position, b.runtime_id)
      }
    })
  }

  key (cx, cz) { return cx + ',' + cz }

  async onLevelChunk (p) {
    if (!this.ready) return
    const column = new this.ChunkColumn({ x: p.x, z: p.z })
    this.columns.set(this.key(p.x, p.z), column)
    this.last = null; this.near = []
    const count = p.sub_chunk_count
    this.stats.chunks++
    this.stats.modes[count] = (this.stats.modes[count] || 0) + 1
    if (this.stats.chunks <= 3) {
      this.log(`Chunk ${p.x},${p.z}: sub_chunk_count=${count} highest=${p.highest_subchunk_count} cache=${p.cache_enabled} blobs=${p.blobs?.length} payload=${p.payload?.length} bytes, first bytes ${p.payload?.slice(0, 16).toString('hex')}`)
    }
    // Newer servers (1.26+) send a count of 0 plus the highest section index
    // instead of the -2 marker: that also means "request up to highest".
    const upTo = count === REQUEST_UP_TO || count === -2 ||
      (count === 0 && p.highest_subchunk_count != null)
    if (upTo || count === REQUEST_ALL || count === -1) {
      // Ask for the sections. Overworld sections run from y index -4 (y = -64), those of the Nether and the End from 0.
      const total = upTo ? (p.highest_subchunk_count ?? 24) : 24
      const requests = []
      for (let i = 0; i < total; i++) requests.push({ x: 0, y: (this.dimension ? 0 : column.minCY) + i, z: 0 })
      if (requests.length) {
        this.stats.requested += requests.length
        this.client.queue('subchunk_request', {
          dimension: this.dimension,
          origin: { x: p.x, y: 0, z: p.z },
          requests
        })
      }
    } else if (!p.cache_enabled) {
      await column.networkDecodeNoCache(p.payload, count)
    }
  }

  async onSubChunk (p) {
    for (const e of p.entries) {
      this.stats.replies++
      this.stats.results[e.result] = (this.stats.results[e.result] || 0) + 1
      if (e.result !== 'success' || !e.payload) continue
      const cx = p.origin.x + e.dx
      const cz = p.origin.z + e.dz
      const column = this.columns.get(this.key(cx, cz))
      if (!column) continue
      await this.loadSection(column, p.origin.y + e.dy, e.payload)
      this.stats.decoded++
    }
  }

  async loadSection (column, y, payload) {
    const { sections } = this.game
    const key = y + ':' + createHash('sha1').update(payload).digest('base64')
    let section = sections.get(key)?.deref()
    if (!section) {
      const alone = new this.ChunkColumn({ x: column.x, z: column.z })
      await alone.networkDecodeSubChunkNoCache(y, payload)
      section = alone.getSectionAtIndex(y)
      common.add(section)
      sections.set(key, new WeakRef(section))
      unused.register(section, { sections, key })
    }
    column.setSection(y, section)
  }

  setState (column, pos, stateId) {
    const y = pos.y >> 4
    const s = column.getSectionAtIndex(y)
    if (common.has(s)) {
      if (s.getBlockStateId(0, pos.x & 15, pos.y & 15, pos.z & 15) === stateId) return
      column.setSection(y, new column.Section(s.registry, s.Block, { y: s.y, subChunkVersion: s.subChunkVersion, blocks: s.blocks, palette: s.palette.map(layer => layer.map(entry => ({ ...entry }))) }))
    }
    column.setBlockStateId({ x: pos.x & 15, y: pos.y, z: pos.z & 15 }, stateId)
  }

  statsText () {
    const s = this.stats
    return `chunks ${s.chunks} (modes ${JSON.stringify(s.modes)}), sections requested ${s.requested}, replies ${s.replies} ${JSON.stringify(s.results)}, decoded ${s.decoded}, errors ${s.errors}${s.lastError ? ' (' + s.lastError + ')' : ''}`
  }

  setRuntimeId (pos, runtimeId) {
    const column = this.columns.get(this.key(pos.x >> 4, pos.z >> 4))
    if (!column) return
    const entry = this.registry.blocksByRuntimeId?.[runtimeId]
    if (!entry) return
    try {
      this.setState(column, pos, entry.stateId)
    } catch {}
  }

  // The block at a world position, or null if that chunk isn't loaded.
  getBlock (x, y, z) {
    const column = this.columns.get(this.key(x >> 4, z >> 4))
    if (!column) return null
    if (y < column.minY || y >= column.maxY) return null
    try {
      return column.getBlock({ x: x & 15, y, z: z & 15 })
    } catch {
      return null
    }
  }

  // The nearest blocks whose name matches, closest first. Each section lists
  // the kinds of block in it, so most of the map is skipped without looking.
  find (pattern, from, limit) {
    const found = []
    const known = new Map() // block state -> whether its name matches
    const wanted = ({ stateId }) => {
      if (!known.has(stateId)) known.set(stateId, pattern.test(this.nameOf(stateId)))
      return known.get(stateId)
    }
    const far = (p) => Math.hypot(p.x + 0.5 - from.x, (p.y + 0.5 - from.y) * 1.2, p.z + 0.5 - from.z)
    const chunks = []
    for (const [k, column] of this.columns) {
      const [cx, cz] = k.split(',').map(Number)
      const dx = Math.max(cx * 16 - from.x, from.x - cx * 16 - 16, 0)
      const dz = Math.max(cz * 16 - from.z, from.z - cz * 16 - 16, 0)
      chunks.push({ cx, cz, column, d: Math.hypot(dx, dz) })
    }
    chunks.sort((a, b) => a.d - b.d)
    for (const { cx, cz, column, d } of chunks) {
      if (found.length >= limit) {
        found.sort((a, b) => a.d - b.d)
        found.length = limit
        if (found[limit - 1].d < d) break
      }
      for (let i = 0; i < column.sections.length; i++) {
        const s = column.sections[i]
        const palette = s?.palette?.[0]
        if (!palette?.some(wanted)) continue
        const ids = new Set()
        palette.forEach((e, n) => { if (wanted(e)) ids.add(n) })
        const y0 = column.minY + i * 16
        for (let x = 0; x < 16; x++) {
          for (let z = 0; z < 16; z++) {
            for (let y = 0; y < 16; y++) {
              if (!ids.has(s.blocks[0].get(x, y, z))) continue
              const p = { x: cx * 16 + x, y: y0 + y, z: cz * 16 + z }
              p.d = far(p)
              found.push(p)
            }
          }
        }
      }
    }
    return found.sort((a, b) => a.d - b.d).slice(0, limit)
  }

  // Name and hardness of a block without building a full block object, which is
  // many times faster. Null where nothing is loaded. The same for every state
  // of a block: use kind() to tell an open door from a shut one.
  info (x, y, z) {
    const id = this.stateAt(x, y, z)
    return id === null ? null : this.registry.blocksByStateId[id] || null
  }

  stateAt (x, y, z) {
    const cx = x >> 4
    const cz = z >> 4
    if (cx !== this.lastX || cz !== this.lastZ || !this.last) {
      // Looking names up is slow, so keep the columns around us at hand.
      const i = (cx & 15) | (cz & 15) << 4
      let n = this.near[i]
      if (!n || n.cx !== cx || n.cz !== cz) n = this.near[i] = { cx, cz, column: this.columns.get(this.key(cx, cz)) }
      this.last = n.column
      if (!n.column) this.near[i] = null
      this.lastX = cx
      this.lastZ = cz
    }
    const column = this.last
    if (!column || y < column.minY || y >= column.maxY) return null
    const s = column.sections[column.co + (y >> 4)]
    if (!s?.blocks[0]) return this.registry.blocksByName.air.defaultState
    return s.palette[0][s.blocks[0].get(x & 15, y & 15, z & 15)].stateId
  }

  // What the block at a place means to a walker (see blocks.js), or null where
  // nothing is loaded.
  kind (x, y, z) {
    const id = this.stateAt(x, y, z)
    if (id === null) return null
    return this.kinds.get(id) || this.learn(id, x, y, z)
  }

  learn (id, x, y, z) {
    const b = this.getBlock(x, y, z) || this.registry.blocksByStateId[id]
    if (!b) return null
    const k = kindOf(b)
    this.kinds.set(id, k)
    return k
  }

  // Expect a block we've just put down, before the server says so.
  placed (x, y, z) {
    const column = this.columns.get(this.key(x >> 4, z >> 4))
    if (column) this.setState(column, { x, y, z }, this.registry.blocksByName.cobblestone.defaultState)
  }

  nameOfRuntime (id) { return this.registry.blocksByRuntimeId?.[id]?.name || String(id) }

  nameOf (stateId) { return this.registry.blocksByStateId[stateId]?.name || '' }

  setAir (x, y, z) {
    const column = this.columns.get(this.key(x >> 4, z >> 4))
    if (column) this.setState(column, { x, y, z }, this.registry.blocksByName.air.defaultState)
  }

  // The id the server uses for a block.
  runtimeIdOf (block) {
    if (!this.runtimeIds) {
      this.runtimeIds = new Map()
      for (const [id, b] of Object.entries(this.registry.blocksByRuntimeId || {})) this.runtimeIds.set(b.stateId, Number(id))
    }
    return (this.runtimeIds.get(block?.stateId) ?? 0) >>> 0
  }

  loadedChunks () { return this.columns.size }
}

module.exports = { World }
