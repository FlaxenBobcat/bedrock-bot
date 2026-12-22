// How bot.js joins, rejoins and leaves, with a pretend client (fixtures/fake-library.js) instead of a server.
const { describe, test } = require('node:test')
const assert = require('node:assert/strict')
const { fork } = require('node:child_process')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { rejoinWait } = require('../server-check')

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))

async function bot (t, settings = {}, env = {}) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'reconnect-'))
  const config = { host: 'server.test', port: 12345, username: 'TestBot', offline: true, reconnectSeconds: 0.3, panelPort: false, signInFolder: path.join(home, 'sign-in'), ...settings }
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify(config))
  const child = fork(path.join(__dirname, '..', 'bot.js'), [], {
    execArgv: ['--require', path.join(__dirname, 'fixtures', 'fake-library.js')],
    env: { ...process.env, ...env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home },
    silent: true
  })
  const b = { home, config, child, clients: [], sent: [], log: '' }
  child.on('message', (m) => { if (m.client) b.clients.push({ ...m.client, at: Date.now() }); else b.sent.push(m.sent) })
  for (const out of [child.stdout, child.stderr]) out.on('data', (d) => { b.log += d })
  b.tell = (event, packet) => child.send({ event, packet })
  b.until = async (what) => {
    for (const end = Date.now() + 15000; Date.now() < end; await sleep(20)) if (what()) return
    assert.fail(`waited in vain for ${what}\n${b.log}`)
  }
  t.after(async () => {
    if (child.exitCode === null) { child.kill(); await new Promise(resolve => child.once('exit', resolve)) }
    fs.rmSync(home, { recursive: true, force: true })
  })
  await b.until(() => b.clients.length === 1)
  return b
}

// Each has a process of its own and mostly waits, so they go side by side.
describe('joining and leaving', { concurrency: true }, () => {
  test('the bot connects with the settings in its config file', async (t) => {
    const b = await bot(t)
    const { at, ...options } = b.clients[0]
    const { host, port, username, offline, signInFolder } = b.config
    assert.deepEqual(options, { host, port, username, offline, profilesFolder: signInFolder })
  })

  test('the bot joins again after the time in its settings, every time it is disconnected', async (t) => {
    const b = await bot(t)
    for (let n = 1; n <= 3; n++) {
      const closed = Date.now()
      b.tell('close')
      await b.until(() => b.clients.length === n + 1)
      assert.ok(b.clients[n].at - closed >= 280, `waited ${b.clients[n].at - closed} ms`)
    }
    await sleep(700)
    assert.equal(b.clients.length, 4, 'one new connection for each one lost')
  })

  test('a bot that gets no answer gives up and tries again, at every step until it is in the game', async (t) => {
    const b = await bot(t, { joinSeconds: 0.5 })
    await b.until(() => b.clients.length === 2) // the server never said anything
    assert.match(b.log, /Error: Joining timed out/)
    b.tell('start_game', { player_position: { x: 0, y: 70, z: 0 }, level_id: 'test' })
    await b.until(() => b.clients.length === 3) // it let us in, and then nothing
    assert.equal(b.log.split('Joining timed out').length - 1, 2)
    b.tell('spawn')
    await b.until(() => /Spawned/.test(b.log))
    b.tell('start_game', { player_position: { x: 0, y: 70, z: 0 }, level_id: 'test' }) // it can come late
    await sleep(900)
    assert.equal(b.clients.length, 3, 'a bot in the game has no time limit')
  })

  test('a bot waits longer after each failed try, and starts afresh once it was in the game', async (t) => {
    const b = await bot(t)
    const waits = []
    for (const spawns of [false, false, false, true]) {
      if (spawns) { b.tell('spawn'); await b.until(() => /Spawned/.test(b.log)) }
      const closed = Date.now()
      const n = b.clients.length
      b.tell('close')
      await b.until(() => b.clients.length === n + 1)
      waits.push(b.clients[n].at - closed)
    }
    assert.ok(waits[1] >= 580 && waits[2] >= 1180, `waited ${waits} ms`)
    assert.ok(waits[3] < 1100, `waited ${waits} ms`)
  })

  test('a bot whose connection cannot be set up tries again', async (t) => {
    const b = await bot(t, {}, { BROKEN_CLIENTS: '2' })
    assert.equal(b.log.split('Error: no client in a test').length - 1, 2)
    assert.equal(b.child.exitCode, null)
  })

  test('an error alone does not make a second connection', async (t) => {
    const b = await bot(t)
    b.tell('error', { message: 'unreadable packet' })
    await b.until(() => /Error: unreadable packet/.test(b.log))
    await sleep(700)
    assert.equal(b.clients.length, 1)
  })

  test('with reconnectSeconds at 0 the bot stays away', async (t) => {
    const b = await bot(t, { reconnectSeconds: 0 })
    b.tell('close')
    await b.until(() => /Disconnected\./.test(b.log))
    await sleep(700)
    assert.equal(b.clients.length, 1)
    assert.doesNotMatch(b.log, /Reconnecting/)
  })

  test('a bot that is told to stop says goodbye, ends, and does not join again', async (t) => {
    const b = await bot(t)
    const ended = new Promise(resolve => b.child.once('exit', resolve))
    fs.writeFileSync(path.join(b.home, 'STOP'), '')
    assert.equal(await ended, 0)
    assert.ok(b.sent.includes('disconnect'))
    assert.equal(b.clients.length, 1)
  })
})

test('the wait doubles up to two minutes, and differs a little between bots', () => {
  assert.deepEqual([0, 1, 2, 3, 4, 5000].map(n => rejoinWait(10, n, 0)), [10, 20, 40, 80, 120, 120])
  assert.equal(rejoinWait(300, 3, 0), 300, 'never shorter than the setting')
  assert.equal(rejoinWait(10, 0, 1), 12)
})
