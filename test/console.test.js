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

test('armour is downloaded once, kept, and only replaced by pictures that are right', async (t) => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'armour-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true }))
  const file = path.join(home, 'armour.json')
  const tga = Buffer.alloc(18 + 64 * 32 * 4)
  tga[2] = 2; tga[12] = 64; tga[14] = 32; tga[16] = 32; tga[17] = 8
  tga.set([255, 255, 255, 255, 1, 2, 3, 1], 18 + 31 * 64 * 4) // the top row comes last: dyed, as it is, then nothing
  let asked = 0
  const site = (color, broken) => async (name) => { asked++; if (name === broken) return Buffer.from('<html>'); return name.endsWith('.tga') ? tga : png(color) }
  const offline = async () => { asked++; throw new Error('no internet') }
  const said = []
  const log = (text) => said.push(text)

  const without = skins.armourArt(file, log, offline)
  assert.deepEqual(await without(), {})
  assert.deepEqual(await without(), {})
  assert.equal(asked, 15, 'it does not try again at once')
  assert.match(said[0], /no internet/)

  asked = 0
  const first = await skins.armourArt(file, log, site([1, 1, 1, 255], 'gold_1.png'))()
  assert.deepEqual(Object.keys(first).sort(), ['chainmail', 'copper', 'diamond', 'golden', 'iron', 'leather', 'netherite', 'turtle'])
  assert.equal(first.golden[0], null)
  assert.equal(first.turtle[1], null)
  assert.deepEqual([...first.leather[0].subarray(0, 12)], [160, 101, 64, 255, 3, 2, 1, 255, 0, 0, 0, 0])

  // One was missing, so the next start asks again, without making anybody wait.
  const second = skins.armourArt(file, log, site([2, 2, 2, 255]))
  assert.equal((await second()).iron[0][0], 1)
  for (const end = Date.now() + 5000; Date.now() < end && (await second()).iron[0][0] !== 2;) await new Promise(resolve => setTimeout(resolve, 10))
  assert.equal((await second()).golden[0][0], 2)

  // All there and new: nothing to ask for. A day later there is, and offline keeps what we have.
  asked = 0
  assert.equal((await skins.armourArt(file, log, offline)()).iron[0][0], 2)
  assert.equal(asked, 0)
  fs.writeFileSync(file, JSON.stringify({ ...JSON.parse(fs.readFileSync(file)), at: Date.now() - 25 * 3600 * 1000 }))
  assert.equal((await skins.armourArt(file, log, offline)()).iron[0][0], 2)
  assert.equal(asked, 15)
})
