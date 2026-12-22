// The rule in http-signalling.js that keeps Microsoft sign-ins off the network.
const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const { useHttpSignalling } = require('../http-signalling')

function join (options) {
  const client = Object.assign(new EventEmitter(), { options: { transport: 'nethernet', port: 19132, ...options }, chains: 0, createClientChain () { this.chains++ } })
  useHttpSignalling(client)
  client.connection = { nethernet: {} }
  client.emit('session')
  return client
}

test('a Microsoft sign-in is never sent to another computer', () => {
  for (const host of ['192.0.2.1', 'server.test', 'localhost.server.test']) assert.throws(() => join({ host, offline: false }), /only supported for a server on this PC/, host)
})

test('a server on this PC can be joined with a sign-in, and any server without one', () => {
  for (const host of ['127.0.0.1', 'localhost', '::1']) assert.ok(join({ host, offline: false }).connection.nethernet.signalHandler, host)
  const client = join({ host: '192.0.2.1', offline: true })
  assert.ok(client.connection.nethernet.signalHandler)
  assert.equal(client.chains, 1, 'signed by the bot itself')
})
