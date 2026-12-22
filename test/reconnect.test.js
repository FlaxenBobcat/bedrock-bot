// How bot.js joins, rejoins and leaves, with a pretend client (fixtures/fake-library.js) instead of a server.
const { describe, test } = require('node:test')
const assert = require('node:assert/strict')
const { fork } = require('node:child_process')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))

async function bot (t, settings = {}) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'reconnect-'))
  const config = { host: 'server.test', port: 12345, username: 'TestBot', offline: true, reconnectSeconds: 0.3, panelPort: false, signInFolder: path.join(home, 'sign-in'), ...settings }
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify(config))
  const child = fork(path.join(__dirname, '..', 'bot.js'), [], {
    execArgv: ['--require', path.join(__dirname, 'fixtures', 'fake-library.js')],
    env: { ...process.env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home },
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
