// Packs what the bot needs to know about the game into assets/data/game.json.gz, which the program carries inside itself.
// Only needed for a new version of the game. Needs Node.js: npm install --prefix tools && node tools/gen-data.js
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')

const VERSION = 'bedrock_1.26.70'
const registry = require('prismarine-registry')(VERSION)
const Block = require('prismarine-block')(registry)

const table = () => {
  const index = new Map()
  const list = []
  return { list, of (value) { const key = JSON.stringify(value); if (!index.has(key)) { index.set(key, list.length); list.push(value) } return index.get(key) } }
}
const shapes = table()
const properties = table()
const materials = table()
const tool = (id) => registry.items[id]?.name

const blocks = registry.blocksArray.map(b => ({
  name: b.name,
  hardness: b.hardness ?? null,
  stack: b.stackSize,
  material: materials.of(b.material ?? ''),
  tools: b.harvestTools ? [...new Set(Object.keys(b.harvestTools).map(tool).filter(Boolean))] : null,
  drops: (b.drops || []).map(i => tool(i.drop ?? i)).filter(Boolean),
  solid: b.boundingBox === 'block',
  state: b.defaultState
}))
const blockIndex = new Map(registry.blocksArray.map((b, i) => [b.name, i]))

const plain = (states) => Object.fromEntries(Object.entries(states).sort(([a], [b]) => a < b ? -1 : 1).map(([k, v]) => [k, v?.value ?? v]))
const states = registry.blockStates.map(({ name, states }, id) => {
  const b = Block.fromStateId(id, 0)
  if (b.name !== name) throw new Error(`State ${id} is ${name}, but the block is ${b.name}`)
  return [blockIndex.get(name), Number(Block.getHash(name, states)), shapes.of(b.shapes || []), properties.of(plain(states))]
})

const speeds = materials.list.map(m => Object.fromEntries(Object.entries(registry.materials[m] || {}).map(([id, speed]) => [tool(id), speed]).filter(([t]) => t && t !== 'undefined')))
const items = registry.itemsArray.map(i => [i.name, i.displayName, i.stackSize ?? 64, i.maxDurability ?? 0])
// Why a server turns someone away, by number.
const reasons = registry.protocol.types.DisconnectFailReason[1].mappings
const { AnimatedImageData, ...skin } = require('minecraft-data')(VERSION).defaultSkin

const data = { version: registry.version.minecraftVersion, protocol: registry.version.version, blocks, states, shapes: shapes.list, properties: properties.list, materials: materials.list, speeds, items, reasons, skin: { AnimatedImageData, ...skin } }
const file = path.join(__dirname, '..', 'assets', 'data', 'game.json.gz')
fs.writeFileSync(file, zlib.gzipSync(JSON.stringify(data), { level: 9 }))
console.log(`${blocks.length} blocks, ${states.length} states, ${shapes.list.length} shapes, ${properties.list.length} property sets, ${items.length} items: ${fs.statSync(file).size} bytes`)
