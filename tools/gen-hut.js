// Saves the same little hut in every kind of file that src/game/blueprint.rs reads, for its test:
// node tools/gen-hut.js
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')
const nbt = require('prismarine-nbt')

const FROM = path.join(path.dirname(require.resolve('minecraft-data')), 'minecraft-data', 'data')
const toOurs = require(path.join(FROM, 'bedrock', '1.26.30', 'blocksJ2B.json'))
const numbered = require(path.join(FROM, 'pc', 'common', 'legacy.json')).blocks
const OUT = path.join(__dirname, '..', 'tests', 'fixtures')

const [X, Y, Z] = [4, 3, 5]
const cells = new Map()
const put = (x, y, z, text) => cells.set(`${x},${y},${z}`, text)
for (let x = 0; x < X; x++) for (let z = 0; z < Z; z++) put(x, 0, z, 'minecraft:cobblestone')
put(0, 0, 0, 'minecraft:grass_block[snowy=false]')
put(0, 1, 0, 'minecraft:oak_log[axis=x]')
put(1, 1, 0, 'minecraft:oak_stairs[facing=north,half=top,shape=straight,waterlogged=false]')
put(2, 1, 0, 'minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]')
put(3, 1, 0, 'minecraft:furnace[facing=south,lit=false]')
put(1, 1, 2, 'minecraft:oak_door[facing=west,half=lower,hinge=left,open=false,powered=false]')
put(1, 2, 2, 'minecraft:oak_door[facing=west,half=upper,hinge=left,open=false,powered=false]')
// The torch hangs on the furnace and the ladder on the log, so that they can stand.
put(3, 1, 1, 'minecraft:wall_torch[facing=south]')
put(0, 1, 1, 'minecraft:ladder[facing=south,waterlogged=false]')
const at = (x, y, z) => cells.get(`${x},${y},${z}`) || 'minecraft:air'
const inLayers = []
for (let y = 0; y < Y; y++) for (let z = 0; z < Z; z++) for (let x = 0; x < X; x++) inLayers.push(at(x, y, z))
const names = [...new Set(inLayers)]
const props = (text) => Object.fromEntries((text.match(/\[(.*)\]/)?.[1] || '').split(',').filter(Boolean).map(p => p.split('=')))
const bare = (text) => text.replace(/\[.*/, '')
const { comp, int, short, byteArray, string, list, longArray, byte } = nbt
const big = (tree, name = '') => zlib.gzipSync(nbt.writeUncompressed({ ...tree, name }, 'big'), { level: 9 })
const save = (name, bytes) => { fs.writeFileSync(path.join(OUT, name), bytes); console.log(name, bytes.length) }

const palette = comp(Object.fromEntries(names.map((n, i) => [n, int(i)])))
const sides = { Width: short(X), Height: short(Y), Length: short(Z) }
const indices = inLayers.map(n => names.indexOf(n))
save('hut-2.schem', big(comp({ Version: int(2), DataVersion: int(3465), ...sides, Palette: palette, BlockData: byteArray(indices) }), 'Schematic'))
save('hut-3.schem', big(comp({ Schematic: comp({ Version: int(3), DataVersion: int(3465), ...sides, Blocks: comp({ Palette: palette, Data: byteArray(indices) }) }) })))

// (The upper half of a door didn't say which way it faces.)
const like = (a, b) => Object.entries(props(a)).filter(([k, v]) => props(b)[k] === v).length
const number = (text) => Object.entries(numbered).filter(([, v]) => bare(v) === bare(text)).sort((a, b) => like(b[1], text) - like(a[1], text))[0][0].split(':').map(Number)
save('hut.schematic', big(comp({ ...sides, Materials: string('Alpha'), Blocks: byteArray(inLayers.map(n => number(n)[0] << 24 >> 24)), Data: byteArray(inLayers.map(n => number(n)[1])) }), 'Schematic'))

const bits = Math.max(2, Math.ceil(Math.log2(names.length)))
let all = 0n
indices.forEach((n, i) => { all |= BigInt(n) << BigInt(i * bits) })
const longs = []
for (let i = 0; i < Math.ceil(indices.length * bits / 64); i++) { const v = all >> BigInt(i * 64) & 0xffffffffffffffffn; longs.push([Number(BigInt.asIntN(32, v >> 32n)), Number(BigInt.asIntN(32, v))]) }
const triple = (x, y, z) => comp({ x: int(x), y: int(y), z: int(z) })
// The box is measured backwards from its far corner, as happens when somebody marks it that way round.
save('hut.litematic', big(comp({ Version: int(6), Regions: comp({ hut: comp({ Position: triple(X - 1, 0, 0), Size: triple(-X, Y, Z), BlockStatePalette: list(comp(names.map(n => ({ Name: string(bare(n)), Properties: comp(Object.fromEntries(Object.entries(props(n)).map(([k, v]) => [k, string(v)]))) })))), BlockStates: longArray(longs) }) }) })))

const key = (n) => toOurs[n] ? n : Object.keys(toOurs).find(k => k === `${n}[]` || k.startsWith(`${bare(n)}[`) && Object.entries(props(n)).every(([a, b]) => props(k)[a] === b))
const ours = names.map(n => toOurs[key(n)])
const tag = (v) => v === 'true' ? byte(1) : v === 'false' ? byte(0) : /^\d+$/.test(v) ? int(+v) : string(v)
const inColumns = []
for (let x = 0; x < X; x++) for (let y = 0; y < Y; y++) for (let z = 0; z < Z; z++) inColumns.push(names.indexOf(at(x, y, z)))
const blockPalette = list(comp(ours.map(n => ({ name: string(bare(n)), states: comp(Object.fromEntries(Object.entries(props(n)).map(([k, v]) => [k, tag(v)]))), version: int(18163713) }))))
save('hut.mcstructure', nbt.writeUncompressed({ ...comp({ format_version: int(1), size: list(int([X, Y, Z])), structure: comp({ block_indices: list({ type: 'list', value: [int(inColumns), int(inColumns.map(() => -1))] }), entities: list(comp([])), palette: comp({ default: comp({ block_palette: blockPalette }) }) }), structure_world_origin: list(int([0, 0, 0])) }), name: '' }, 'little'))
