// Who the bots take orders from in game chat: the list, the bot, and the console's setting for it.
const test = require('node:test')
const assert = require('node:assert/strict')
const { fork, spawn } = require('node:child_process')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { badPlayer, changeListeners, listenedTo, listeners } = require('../orders')

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
async function until (what, about = () => '') {
  for (const end = Date.now() + 15000; Date.now() < end; await sleep(50)) if (await what()) return
  assert.fail(`waited in vain for ${what}\n${about()}`)
}
const folder = (t) => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'listen-'))
  t.after(() => fs.rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }))
  return home
}
const stop = (child) => new Promise(resolve => { if (child.exitCode !== null) return resolve(); child.once('exit', resolve); child.kill() })

test('only real names in a list count', () => {
  for (const config of [null, {}, { listenTo: 'Alex' }, { listenTo: { 0: 'Alex' } }, { listenTo: true }]) assert.deepEqual(listenedTo(config), [])
  assert.deepEqual(listenedTo({ listenTo: ['Alex', '', ' ', 5, null, 'x'.repeat(33), 'a\nb', ' Steve Two '] }), ['Alex', 'Steve Two'])
  for (const name of [undefined, 5, '', '  ', 'x'.repeat(33), 'a\nb', '§cAlex']) assert.ok(badPlayer(name), String(name))
  assert.equal(badPlayer('Steve Two'), null)
})

test('adding or removing a player twice is the same as once', () => {
  const one = changeListeners([], 'Alex', true)
  assert.deepEqual(one, ['Alex'])
  assert.deepEqual(changeListeners(one, 'ALEX', true), ['Alex'])
  assert.deepEqual(changeListeners(one, 'alex', false), [])
  assert.deepEqual(changeListeners([], 'alex', false), [])
})

test('without a list that can be read, nobody counts', (t) => {
  const file = path.join(folder(t), 'config.json')
  assert.equal(listeners(file)('Alex'), false)
  fs.writeFileSync(file, '{"listenTo": ["Al')
  assert.equal(listeners(file)('Alex'), false)
  fs.writeFileSync(file, '{"listenTo": ["Alex"]}')
  assert.equal(listeners(file)('alex'), true)
  assert.equal(listeners(file)('Alexa'), false)
})

test('the bot takes orders in chat from nobody, until its config names a player', async (t) => {
  const home = folder(t)
  const file = path.join(home, 'config.json')
  const config = { host: 'server.test', port: 12345, username: 'TestBot', offline: true, reconnectSeconds: 0, panelPort: false, signInFolder: path.join(home, 'sign-in') }
  fs.writeFileSync(file, JSON.stringify(config))
  const child = fork(path.join(__dirname, '..', 'bot.js'), [], {
    execArgv: ['--require', path.join(__dirname, 'fixtures', 'fake-library.js')],
    env: { ...process.env, BOT_CONFIG: file, BOT_COMMANDS: home },
    silent: true
  })
  t.after(() => stop(child))
  let log = ''
  const sent = []
  let ready = false
  for (const out of [child.stdout, child.stderr]) out.on('data', (d) => { log += d })
  child.on('message', (m) => { if (m.client) ready = true; else sent.push(m.sent) })
  const chat = (name, message, type = 'chat') => child.send({ event: 'text', packet: { type, source_name: name, message } })
  await until(() => ready, () => log)

  chat('Alex', '!pos')
  chat('Alex', '!TestBot pos', 'whisper')
  await until(() => log.split('Ignored an order from Alex').length === 3, () => log)
  assert.doesNotMatch(log, /Command from/)
  assert.ok(!sent.includes('text'), 'it did not answer')

  // The file for orders from outside the game works without the list.
  fs.writeFileSync(path.join(home, 'CMD'), 'pos')
  await until(() => /Command from console/.test(log), () => log)

  fs.writeFileSync(file, JSON.stringify({ ...config, listenTo: ['alex'] }))
  await sleep(2100)
  chat('Steve', '!pos')
  chat('§rAlex', '!pos')
  await until(() => sent.includes('text'), () => log)
  assert.match(log, /Command from Alex: !pos/)
  assert.doesNotMatch(log, /Command from Steve/)
})

test('the console shows and changes the list, and keeps the other settings', async (t) => {
  const home = folder(t)
  const file = path.join(home, 'config.json')
  const base = { host: 'server.test', port: 12345, offline: true, keepAway: [{ x: 0, z: 0, r: 5 }] }
  fs.writeFileSync(file, JSON.stringify(base))
  const port = await new Promise(resolve => { const s = http.createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)) }) })
  const child = spawn(process.execPath, [path.join(__dirname, '..', 'console.js')], {
    // Port 9 is no bot's, so the test finds none that are really running.
    env: { ...process.env, CONSOLE_PORT: String(port), CONSOLE_BOT_PORTS: '9', CONSOLE_CONFIG: file, CONSOLE_DATA: path.join(home, 'bots'), CONSOLE_APP: '' }
  })
  t.after(() => stop(child))
  let log = ''
  for (const out of [child.stdout, child.stderr]) out.on('data', (d) => { log += d })
  await until(() => /Swarm console/.test(log), () => log)
  const url = `http://localhost:${port}/api/`
  const listen = async (body, headers = { 'x-panel': '1' }) => (await fetch(url + 'listen', { method: 'POST', headers, body: JSON.stringify(body) })).status
  const shown = async () => (await (await fetch(url + 'state')).json()).listeners

  assert.deepEqual(await shown(), [])
  assert.equal(await listen({ name: ' Alex ', on: true }), 200)
  assert.equal(await listen({ name: 'alex', on: true }), 200)
  assert.equal(await listen({ name: 'Steve Two', on: true }), 200)
  assert.deepEqual(await shown(), ['Alex', 'Steve Two'])
  assert.equal(await listen({ name: 'ALEX', on: false }), 200)
  assert.deepEqual(JSON.parse(fs.readFileSync(file, 'utf8')), { ...base, listenTo: ['Steve Two'] })

  for (const body of [{}, { name: 'Alex' }, { name: '', on: true }, { name: 5, on: true }, { name: 'Alex', on: 'yes' }]) assert.equal(await listen(body), 400, JSON.stringify(body))
  assert.equal(await listen({ name: 'Alex', on: true }, {}), 403)
  assert.deepEqual(await shown(), ['Steve Two'])

  // A damaged file is left as it is.
  fs.writeFileSync(file, '{"host": ')
  assert.equal(await listen({ name: 'Alex', on: true }), 409)
  assert.equal(fs.readFileSync(file, 'utf8'), '{"host": ')
})
