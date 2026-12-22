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

// One of the game's archives, as made by its own tools.
function archive (files) {
  const head = Buffer.alloc(16 + files.length * 256)
  Buffer.from('7d2725b1a0527026', 'hex').copy(head)
  head.writeUInt32LE(files.length, 8)
  head.writeUInt32LE(1, 12)
  let place = 0
  files.forEach(([name, file], i) => {
    const at = 16 + i * 256
    head[at] = name.length
    head.write(name, at + 1)
    head.writeUInt32LE(place, at + 248)
    head.writeUInt32LE(file.length, at + 252)
    place += file.length
  })
  return Buffer.concat([head, ...files.map(f => f[1])])
}
function png (color) {
  const chunk = (type, data) => {
    const b = Buffer.alloc(12 + data.length)
    b.writeUInt32BE(data.length); b.write(type, 4); data.copy(b, 8)
    b.writeUInt32BE(zlib.crc32(b.subarray(4, 8 + data.length)), 8 + data.length)
    return b
  }
  const head = Buffer.from([0, 0, 0, 64, 0, 0, 0, 32, 8, 6, 0, 0, 0])
  const line = Buffer.from([0, ...new Array(64).fill(color).flat()])
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', head), chunk('IDAT', zlib.deflateSync(Buffer.concat(new Array(32).fill(line)))), chunk('IEND', Buffer.alloc(0))])
}

test('armour is read from the installed game, the newest pack last, and damage is passed over', async (t) => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'armour-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  const pack = (name, data) => {
    const d = path.join(home, name, '__brarchive', 'textures', 'models')
    fs.mkdirSync(d, { recursive: true })
    fs.writeFileSync(path.join(d, 'armor.brarchive'), data)
  }
  const tga = Buffer.alloc(18 + 64 * 32 * 4)
  tga[2] = 2; tga[12] = 64; tga[14] = 32; tga[16] = 32; tga[17] = 8
  tga.set([255, 255, 255, 255, 1, 2, 3, 1], 18 + 31 * 64 * 4) // the top row comes last: dyed, as it is, then nothing
  pack('vanilla', archive([['iron_1.png', png([1, 1, 1, 255])], ['leather_1.tga', tga], ['elytra.png', png([9, 9, 9, 255])], ['gold_1.png', Buffer.from('no picture')]]))
  pack('vanilla_1.21.110', archive([['iron_1.png', png([3, 3, 3, 255])]]))
  pack('vanilla_1.21.90', archive([['iron_1.png', png([2, 2, 2, 255])], ['iron_2.png', png([4, 4, 4, 0])]]))
  pack('vanilla_1.26.0', Buffer.from('not an archive at all'))
  pack('experimental_y', archive([['iron_1.png', png([7, 7, 7, 255])]]))
  const found = await skins.readArmour(home)
  assert.deepEqual(Object.keys(found).sort(), ['iron', 'leather'])
  assert.deepEqual([...found.iron[0].subarray(0, 4)], [3, 3, 3, 255])
  assert.equal(found.iron[1][3], 0)
  assert.deepEqual([...found.leather[0].subarray(0, 12)], [160, 101, 64, 255, 3, 2, 1, 255, 0, 0, 0, 0])
  await assert.rejects(skins.readArmour(path.join(home, 'nowhere')))
})
