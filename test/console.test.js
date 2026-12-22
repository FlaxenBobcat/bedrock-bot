const test = require('node:test')
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const zlib = require('node:zlib')
const { GAME } = require('../server-check')
const skins = require('../skin')
const { outcome } = require('../swarm-jobs')

const walk = { kind: 'walk', name: 'goto' }
const onTheWay = { task: 'Walking to 9.5, 9.5', order: 'Walking to 9.5, 9.5' }
const lines = (...texts) => ['Panel: goto 9.5 9.5', 'On my way to 9.5, 9.5.', ...texts].map((text, id) => ({ id, text }))
const result = (...texts) => outcome(walk, {}, onTheWay, lines(...texts))?.result ?? null

test('a player who makes the bot say it has arrived does not end its walk for the console', () => {
  assert.equal(result(), null)
  for (const order of ['!say', '#say', '#Rex say', '#Say']) assert.equal(result(`Command from Alex: ${order} Arrived at last`, '[says] Arrived at last'), null, order)
  assert.equal(result('Command from Alex: !say hello', '[says] hello', 'Arrived at 9.5, 9.5.'), 'done')
  assert.equal(result('Arrived at 9.5, 9.5.'), 'done')
})

test('a question to a bot by its name does not end its walk, an order does', () => {
  assert.equal(result('Command from Alex: #Rex status', '[says] Health 20/20, hunger 20/20.'), null)
  assert.equal(result('Command from Alex: #Rex come', '[says] Coming.'), 'stopped')
  assert.equal(result('Command from Alex: !come'), 'stopped')
})

test('the console shows what a bot carries, wears and looks like', async (t) => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'console-'))
  const item = (id, count = 1) => ({ id, name: id, count, max: 0, damage: 0 })
  const worn = [item('iron_helmet'), null, null, item('iron_boots')]
  const state = { name: 'TestBot', online: true, position: { x: 1, y: 2, z: 3 }, held: 2, armour: worn, offhand: item('shield'), items: [item('bread', 5), ...new Array(35).fill(null)], log: [] }
  const bot = http.createServer((req, res) => res.end(JSON.stringify(state)))
  await new Promise(resolve => bot.listen(0, '127.0.0.1', resolve))
  const free = http.createServer()
  const port = await new Promise(resolve => free.listen(0, '127.0.0.1', () => { const { port } = free.address(); free.close(() => resolve(port)) }))
  const child = spawn(process.execPath, [path.join(__dirname, '..', 'console.js')], {
    env: { ...process.env, CONSOLE_PORT: String(port), CONSOLE_BOT_PORTS: String(bot.address().port), CONSOLE_CONFIG: path.join(home, 'config.json'), CONSOLE_DATA: path.join(home, 'bots'), CONSOLE_APP: '' },
    stdio: 'ignore'
  })
  t.after(async () => {
    if (child.exitCode === null) await new Promise(resolve => { child.once('exit', resolve); child.kill() })
    bot.closeAllConnections()
    bot.close()
    fs.rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
  })
  const get = async (what) => (await fetch(`http://localhost:${port}/api/${what}?name=TestBot`)).json()
  let shown
  for (const end = Date.now() + 15000; Date.now() < end && !shown?.armour; await new Promise(resolve => setTimeout(resolve, 50))) shown = await get('bot').catch(() => null)
  assert.deepEqual(shown.armour, worn)
  assert.deepEqual(shown.offhand, state.offhand)
  assert.deepEqual(shown.items, state.items)
  assert.equal(shown.held_slot, 2)

  const plain = await get('skin')
  assert.equal(plain.own, false)
  assert.equal(Buffer.from(plain.rgba, 'base64').length, 64 * 64 * 4)
})

test('the default skin fills every side of the body', () => {
  const { arms, rgba } = skins.defaultSkin(require('minecraft-data')(`bedrock_${GAME}`).defaultSkin)
  assert.equal(arms, 'wide')
  const solid = (x, y, w, h) => { for (let j = y; j < y + h; j++) for (let i = x; i < x + w; i++) assert.equal(rgba[(j * 64 + i) * 4 + 3], 255, `${i}, ${j}`) }
  solid(8, 0, 16, 8); solid(0, 8, 32, 8) // head
  for (const [x, y, w] of [[16, 16, 8], [40, 16, 4], [32, 48, 4], [0, 16, 4], [16, 48, 4]]) { solid(x + 4, y, w * 2, 4); solid(x, y + 4, 8 + w * 2, 12) }
})

function png (color, width = 64, height = 32) {
  const chunk = (type, data) => {
    const b = Buffer.alloc(12 + data.length)
    b.writeUInt32BE(data.length); b.write(type, 4); data.copy(b, 8)
    b.writeUInt32BE(zlib.crc32(b.subarray(4, 8 + data.length)), 8 + data.length)
    return b
  }
  const head = Buffer.from([0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0])
  const line = Buffer.from([0, ...new Array(width).fill(color).flat()])
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', head), chunk('IDAT', zlib.deflateSync(Buffer.concat(new Array(height).fill(line)))), chunk('IEND', Buffer.alloc(0))])
}

// Mojang's samples, as far as a test needs them.
function site (files) {
  const asked = []
  const get = async (name) => { asked.push(name); if (!files) throw new Error('no internet'); return files[name] ? Buffer.from(files[name]) : null }
  return { asked, get }
}
const version = (v) => JSON.stringify({ latest: { version: v } })
const armor = 'resource_pack/textures/models/armor/'
const pictures = (t) => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'pictures-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  return home
}

test('pictures are downloaded once, and again after a new version of the game', async (t) => {
  const home = pictures(t)
  const said = []
  const start = (get) => skins.armourArt(skins.samples(home, (text) => said.push(text), get))

  const offline = site(null)
  const without = start(offline.get)
  assert.deepEqual(await without(), {})
  assert.deepEqual(await without(), {})
  assert.deepEqual(offline.asked, ['version.json'], 'it does not try again at once')
  assert.equal(said.length, 1)

  const one = site({ 'version.json': version('1.0'), [armor + 'iron_1.png']: png([1, 1, 1, 255]), [armor + 'gold_1.png']: '<html>' })
  const first = start(one.get)
  const found = await first()
  assert.deepEqual(Object.keys(found), ['iron'])
  assert.equal(found.iron[0][0], 1)
  assert.equal(found.iron[1], null)
  const count = one.asked.length
  await first()
  assert.equal(one.asked.length, count)

  // The next start only asks for the version, and for what it couldn't get.
  const same = site({ 'version.json': version('1.0') })
  assert.equal((await start(same.get)()).iron[0][0], 1)
  assert.ok(!same.asked.includes(armor + 'iron_1.png'))
  assert.equal((await start(offline.get)()).iron[0][0], 1)

  // A new version: the old picture until the new one is there.
  await new Promise(resolve => setTimeout(resolve, 20))
  const two = start(site({ 'version.json': version('1.1'), [armor + 'iron_1.png']: png([2, 2, 2, 255]) }).get)
  assert.equal((await two()).iron[0][0], 1)
  for (const end = Date.now() + 5000; Date.now() < end && (await two()).iron[0][0] !== 2;) await new Promise(resolve => setTimeout(resolve, 10))
  assert.equal((await start(offline.get)()).iron[0][0], 2)
})

test('a list from elsewhere can not make it write outside its folder', async (t) => {
  const home = pictures(t)
  const { get, asked } = site({ 'version.json': version('1.0') })
  const read = skins.samples(path.join(home, 'in'), () => {}, get)
  for (const name of ['../out.png', 'a/../../out.png', '/out.png', 'C:/out.png', 'a\\..\\out.png', 'out.exe', '.png']) assert.equal(await read(name, x => x), null, name)
  assert.deepEqual(asked, [])
})

test('leather is brown where it takes dye, in plain and packed pictures', async (t) => {
  const head = (type, w, h) => { const b = Buffer.alloc(18); b[2] = type; b[12] = w; b[14] = h; b[16] = 32; b[17] = 8; return b }
  const plain = Buffer.concat([head(2, 64, 32), Buffer.alloc(64 * 32 * 4)])
  plain.set([255, 255, 255, 255, 1, 2, 3, 1], 18 + 31 * 64 * 4) // the top row comes last: dyed, as it is, then nothing
  const packed = Buffer.concat([head(10, 2, 2), Buffer.from([129, 9, 8, 7, 255, 1, 1, 2, 3, 255, 4, 5, 6, 255])]) // two the same, then two
  const lists = {
    'version.json': version('1.0'),
    'resource_pack/blocks.json': JSON.stringify({ fern: { textures: 'fern' } }),
    'resource_pack/textures/item_texture.json': '{"texture_data":{}}',
    'resource_pack/textures/terrain_texture.json': JSON.stringify({ texture_data: { fern: { textures: ['textures/blocks/fern'] } } })
  }
  const read = skins.samples(pictures(t), () => {}, site({ ...lists, [armor + 'leather_1.tga']: plain, 'resource_pack/textures/blocks/fern.tga': packed }).get)
  const { leather } = await skins.armourArt(read)()
  assert.deepEqual([...leather[0].subarray(0, 12)], [160, 101, 64, 255, 3, 2, 1, 255, 0, 0, 0, 0])
  const { flat } = await skins.itemArt(read, () => [])('fern')
  assert.equal(flat.size, 2)
  assert.deepEqual([...Buffer.from(flat.rgba, 'base64')], [3, 2, 1, 255, 6, 5, 4, 255, 7, 8, 9, 255, 7, 8, 9, 255])
})

test('items are flat and blocks have sides, by the names in the lists', async (t) => {
  const tex = 'resource_pack/textures/'
  const files = {
    'version.json': version('1.0'),
    'resource_pack/blocks.json': JSON.stringify({ stone: { textures: 'stone' }, oak_log: { textures: { up: 'top', down: 'top', side: 'side' } }, torch: { textures: 'torch' }, chest: { textures: 'nowhere' }, oak_fence: { textures: 'stone' } }),
    [tex + 'item_texture.json']: '// Read this first.\n' + JSON.stringify({ texture_data: { beef_cooked: { textures: 'textures/items/beef_cooked' }, bucket: { textures: ['textures/items/bucket_empty', 'textures/items/no'] } } }),
    [tex + 'terrain_texture.json']: JSON.stringify({ texture_data: { stone: { textures: 'textures/blocks/stone' }, top: { textures: [{ path: 'textures/blocks/top' }] }, side: { textures: ['textures/blocks/side'] }, torch: { textures: 'textures/blocks/torch' } } })
  }
  const colors = { 'items/beef_cooked': 1, 'items/bucket_empty': 2, 'items/gold_sword': 3, 'blocks/stone': 4, 'blocks/top': 5, 'blocks/side': 6, 'blocks/torch': 7, 'items/dye_powder_silver': 8 }
  for (const name in colors) files[`${tex}${name}.png`] = png([colors[name], 0, 0, 255], 16, 32)
  const shapes = { torch: [], stone: [[0, 0, 0, 1, 1, 1]] }
  const art = skins.itemArt(skins.samples(pictures(t), () => {}, site(files).get), id => shapes[id])
  const color = (p) => { assert.equal(p.size, 16); const b = Buffer.from(p.rgba, 'base64'); assert.equal(b.length, 16 * 16 * 4); return b[0] }
  assert.equal(color((await art('cooked_beef')).flat), 1)
  assert.equal(color((await art('bucket')).flat), 2)
  assert.equal(color((await art('golden_sword')).flat), 3)
  assert.equal(color((await art('light_gray_dye')).flat), 8)
  assert.equal(color((await art('torch')).flat), 7)
  const log = await art('oak_log')
  assert.deepEqual([log.sides.top, log.sides.front, log.sides.left].map(color), [5, 6, 6])
  assert.deepEqual(log.shape, [[0, 0, 0, 1, 1, 1]])
  assert.equal((await art('oak_fence')).shape.length, 4)
  for (const id of ['chest', 'shield', 'nothing_like_it', 'toString', '__proto__']) assert.equal(await art(id), null, id)
})
