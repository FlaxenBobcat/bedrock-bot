// For test/reconnect.test.js: loaded before bot.js, in the same process. Puts a pretend client in place of the library's, so that no
// connection is made, and lets the test play the server: it is told of every client made and packet sent, and says what each hears.
const { EventEmitter } = require('node:events')
const bedrock = require('bedrock-protocol')

let client
let broken = Number(process.env.BROKEN_CLIENTS) || 0 // how many times making a client fails first
bedrock.ping = async () => { throw new Error('no server in a test') }
bedrock.createClient = (options) => {
  if (broken-- > 0) throw new Error('no client in a test')
  const send = (name) => process.send({ sent: name })
  client = Object.assign(new EventEmitter(), {
    options,
    username: options.username,
    entityId: 1n,
    queue: send,
    write: send,
    close () { this.emit('close'); this.removeAllListeners() }
  })
  const { host, port, username, offline, profilesFolder } = options
  process.send({ client: { host, port, username, offline, profilesFolder } })
  return client
}
process.on('message', ({ event, packet }) => event === 'close' ? client.close() : client.emit(event, packet))
