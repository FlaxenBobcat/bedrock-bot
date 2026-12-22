// What the console and the bot's own page accept as an order.
const test = require('node:test')
const assert = require('node:assert/strict')
const http = require('node:http')
const { plan, commandFor, readReply, BadJob } = require('../swarm-jobs')
const { badName } = require('../names')
const { startPanel } = require('../panel')

const items = new Map([['bread', 'Bread'], ['oak_log', 'Oak Log']])

test('a good job becomes steps with only text in them', () => {
  assert.deepEqual(plan({ type: 'goto', x: '10', z: -5 }, items).steps, [{ kind: 'walk', name: 'goto', args: ['10', '-5'] }])
  assert.deepEqual(plan({ type: 'give', item: 'bread', count: 3, player: ' Steve ' }, items).steps, [{ kind: 'work', name: 'give', args: ['bread', '3', 'Steve'] }])
  assert.equal(plan({ type: 'protect', player: 'Steve' }, items).endless, true)
})

test('a job that makes no sense is refused in words', () => {
  const bad = [
    undefined, {}, { type: '__proto__' },
    { type: 'farm', item: 'nonsense', count: 1 }, { type: 'farm', item: 'bread', count: 0 }, { type: 'farm', item: 'bread', count: 641 }, { type: 'farm', item: 'bread', count: 1.5 }, { type: 'farm', item: 'bread', count: null },
    { type: 'goto', x: 1 }, { type: 'goto', x: 3e7 + 1, z: 0 }, { type: 'goto', x: 0, y: 321, z: 0 }, { type: 'goto', x: NaN, z: 0 },
    { type: 'follow' }, { type: 'follow', player: 'a\nb' }, { type: 'follow', player: 'x'.repeat(33) }, { type: 'follow', player: { name: 'Steve' } },
    { type: 'gear', tier: 'wood' }, { type: 'spar', player: 'Steve' }
  ]
  for (const job of bad) assert.throws(() => plan(job, items), BadJob, JSON.stringify(job))
})

test('a bot is only sent orders that it knows', () => {
  const step = { kind: 'work', name: 'collect', args: ['oak_log', '4'] }
  assert.deepEqual(commandFor(step, { commands: ['get'] }), { name: 'get', args: ['oak_log', '4'] })
  assert.deepEqual(commandFor(step, { commands: ['mine'] }), { name: 'mine', args: ['wood', '4'] })
  assert.ok(commandFor(step, { commands: [] }).cant)
})

test('an answer that says "not now" is tried again, one that says "never" is not', () => {
  assert.equal(readReply("I can't find Steve.").wait, 15000)
  assert.equal(readReply('The bot is not in the game right now.').wait, 5000)
  assert.ok(readReply('Usage: !goto <x> <z>').fail)
  assert.deepEqual(readReply('Coming, Steve!'), {})
})

test('a bot name that could not be a folder is refused', () => {
  for (const name of ['Rex', 'Helper_2']) assert.equal(badName(name), null, name)
  for (const name of ['', 'ab', '2Rex', 'a b c', '../up', 'x'.repeat(17), 'con', 'COM1']) assert.ok(badName(name), name)
})

test("the bot's page only takes well-formed orders, from its own page", async (t) => {
  const given = []
  const freePort = await new Promise(resolve => { const s = http.createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)) }) })
  const server = startPanel({
    port: freePort,
    state: () => ({}),
    command: (name, args) => { if (name === 'fail') throw new Error('Unknown command'); given.push([name, args]); return 'ok' },
    log () {}
  })
  t.after(() => { server.close(); server.closeAllConnections() })
  if (!server.listening) await new Promise(resolve => server.once('listening', resolve))
  const post = (body, headers = {}) => new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port: freePort, method: 'POST', path: '/command', headers: { host: `localhost:${freePort}`, 'x-panel': '1', ...headers } }, (res) => { res.resume(); res.on('end', () => resolve(res.statusCode)) })
    req.on('error', reject)
    req.end(body)
  })
  assert.equal(await post('{"name":"goto","args":[1,2]}'), 200)
  assert.deepEqual(given, [['goto', ['1', '2']]])
  assert.equal(await post('{"name":"goto"}', { host: 'elsewhere.test' }), 403)
  assert.equal(await post('{"name":"goto"}', { 'x-panel': '0' }), 403)
  for (const body of ['', 'nonsense', '{}', '{"name":1}', '{"name":"goto","args":"1 2"}', '{"name":"fail"}']) assert.equal(await post(body), 400, body)
  assert.equal(await post(JSON.stringify({ name: 'say', args: ['x'.repeat(2000)] })), 413)
  assert.equal(given.length, 1)
})
