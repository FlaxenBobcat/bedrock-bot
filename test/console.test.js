const test = require('node:test')
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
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
