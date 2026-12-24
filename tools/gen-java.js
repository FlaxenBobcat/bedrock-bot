// Works out which of our block states each block of the Java edition is, for building from schematic files, and packs that
// into assets/data/java.json.gz. It reads assets/data/game.json.gz, so make that first:
// node tools/gen-data.js && node tools/gen-java.js
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')

const DATA = path.join(__dirname, '..', 'assets', 'data')
const FROM = path.join(path.dirname(require.resolve('minecraft-data')), 'minecraft-data', 'data')
const NEWEST = fs.readdirSync(path.join(FROM, 'bedrock')).filter(v => fs.existsSync(path.join(FROM, 'bedrock', v, 'blocksJ2B.json')))
  .sort((a, b) => a.localeCompare(b, 'en', { numeric: true })).at(-1)
const toOurs = require(path.join(FROM, 'bedrock', NEWEST, 'blocksJ2B.json'))
const numbered = require(path.join(FROM, 'pc', 'common', 'legacy.json')).blocks
const game = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(DATA, 'game.json.gz'))))

// What blocks were called in older files.
const RENAMED = { grass: 'short_grass', sign: 'oak_sign', wall_sign: 'oak_wall_sign', grass_path: 'dirt_path', chain: 'iron_chain' }

function parse (text) {
  const [, name, list] = text.match(/^(?:minecraft:)?([^[]+)\[?([^\]]*)\]?$/)
  return { name, props: Object.fromEntries((list ? list.split(',') : []).map(p => p.split('='))) }
}
const plain = (v) => v === 'true' ? '1' : v === 'false' ? '0' : String(v)

const ours = new Map()
game.states.forEach(([block, , , props], state) => {
  const name = game.blocks[block].name
  if (!ours.has(name)) ours.set(name, [])
  ours.get(name).push({ state, props: game.properties[props] })
})
// Newer versions have more properties, such as how a fence connects. The server sees to those.
const stateOf = ({ name, props }) => ours.get(name)?.find(s => Object.entries(props).every(([k, v]) => String(s.props[k]) === plain(v)))?.state

const blocks = {}
const lost = new Set()
for (const [java, bedrock] of Object.entries(toOurs)) {
  const { name, props } = parse(java)
  const state = stateOf(parse(bedrock))
  if (state === undefined) { lost.add(bedrock); continue }
  if (props.waterlogged === 'true') continue
  delete props.waterlogged
  const block = blocks[name] ??= { props: {}, found: [] }
  for (const [k, v] of Object.entries(props)) if (!(block.props[k] ??= []).includes(v)) block.props[k].push(v)
  block.found.push([props, state])
}
for (const [name, block] of Object.entries(blocks)) {
  const keys = Object.keys(block.props).sort()
  const states = []
  for (const [props, state] of block.found) states[keys.reduce((i, k) => i * block.props[k].length + block.props[k].indexOf(props[k]), 0)] = state
  if (states.length !== keys.reduce((n, k) => n * block.props[k].length, 1) || states.includes(undefined)) throw new Error(`${name} has gaps`)
  blocks[name] = [keys.map(k => [k, block.props[k]]), new Set(states).size === 1 ? [states[0]] : states]
}
for (const [old, name] of Object.entries(RENAMED)) if (!blocks[old] && blocks[name]) blocks[old] = blocks[name]

function lookUp (text) {
  const { name, props } = parse(text)
  const block = blocks[name]
  if (!block) return undefined
  const i = block[0].reduce((i, [k, values]) => i * values.length + Math.max(0, values.indexOf(props[k])), 0)
  return block[1][block[1].length === 1 ? 0 : i]
}
const old = []
const strange = new Set()
for (const [id, text] of Object.entries(numbered)) {
  const [block, more] = id.split(':').map(Number)
  const state = lookUp(text)
  if (state === undefined) strange.add(text); else old.push([block * 16 + more, state])
}

const file = path.join(DATA, 'java.json.gz')
fs.writeFileSync(file, zlib.gzipSync(JSON.stringify({ blocks, old }), { level: 9 }))
console.log(`${Object.keys(blocks).length} blocks from ${NEWEST}, ${old.length} old numbers: ${fs.statSync(file).size} bytes`)
console.log(`Not known: ${[...lost, ...strange].slice(0, 20).join(', ') || 'none'}`)
