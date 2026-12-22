// Looks whether a Minecraft server can be joined, without joining it, and puts
// the reasons a server gives for refusing us into plain words.

const dgram = require('dgram')
const crypto = require('crypto')

const GAME = '1.26.70' // the version we bring the game data for
const LOOPBACK = new Set(['127.0.0.1', 'localhost', '::1'])
const MAGIC = Buffer.from('00ffff00fefefefefdfdfdfd12345678', 'hex')

const WORDS = {
  version: (v) => `The server runs a different version of Minecraft${v ? ` (${v})` : ''}. This program speaks ${GAME}.`,
  signin: () => "A Microsoft account can't be used here: this server's connection isn't protected, so your sign-in could be read on the way. It only works with a server on this PC. Choose “Offline” if the server allows it."
}

// Older servers answer this, and say how full they are.
function ping (host, port, ms) {
  return new Promise((resolve, reject) => {
    const s = dgram.createSocket(host.includes(':') ? 'udp6' : 'udp4')
    const done = (e, r) => { clearInterval(again); clearTimeout(timer); try { s.close() } catch {} e ? reject(e) : resolve(r) }
    const ask = () => s.send(Buffer.concat([Buffer.from([1]), Buffer.alloc(8), MAGIC, crypto.randomBytes(8)]), port, host, (e) => e && done(e))
    const again = setInterval(ask, 700)
    const timer = setTimeout(() => done(new Error('No answer')), ms)
    s.on('error', done)
    s.on('message', (m) => {
      if (m[0] !== 0x1c || m.length < 35) return
      const f = m.toString('utf8', 35).split(';')
      if (!/^MC/.test(f[0])) return
      done(null, { name: (f[1] || '').replace(/§./g, '').slice(0, 60), version: f[3] || '', used: Number(f[4]), max: Number(f[5]) })
    })
    ask()
  })
}

// Servers from 1.26.70 on take the first handshake over HTTP (http-signalling.js).
async function http (host, port, ms) {
  const r = await fetch(`http://${host.includes(':') ? `[${host}]` : host}:${port}/v1/join/1`, { redirect: 'manual', signal: AbortSignal.timeout(ms) })
  await r.body?.cancel()
  if (/html/.test(r.headers.get('content-type') || '')) throw Object.assign(new Error('A website'), { website: true })
}

// { ok, code, text, version }: "version" is what bot.js needs to be told, if anything.
async function check ({ host, port, offline }, ms = 4000) {
  const [web, old] = await Promise.allSettled([http(host, port, ms), ping(host, port, ms)])
  const no = (code, text) => ({ ok: false, code, text })
  if (web.status === 'fulfilled') {
    if (!offline && !LOOPBACK.has(host)) return no('signin', WORDS.signin())
    return { ok: true, code: 'ok', version: GAME, text: "Found the server. It doesn't say which version it runs or whether it has an allow list; the first bot will tell." }
  }
  if (old.status === 'fulfilled') {
    const s = old.value
    if (s.version && s.version.split('.').slice(0, 3).join('.') !== GAME) return no('version', WORDS.version(s.version))
    const known = Number.isFinite(s.used) && s.max > 0
    if (known && s.used >= s.max) return no('full', `The server is full: ${s.used} of ${s.max} players.`)
    return { ok: true, code: 'ok', max: known ? s.max : undefined, text: `Found “${s.name || 'the server'}”${known ? `, with ${s.used} of ${s.max} players` : ''}.` }
  }
  const why = [web.reason, old.reason]
  if (web.reason.website) return no('website', 'Something answers there, but it is a website, not a Minecraft Bedrock server. Check the port.')
  if (why.some(e => /ENOTFOUND|EAI_AGAIN/.test(e?.code || e?.cause?.code))) return no('unreachable', `There's no computer called “${host}”. Check the address.`)
  return no('unreachable', `Nothing answers at ${host}, port ${port}. Is the server on, and are the address and port right? A firewall can also be in the way.`)
}

// What a bot's log says, put plainly. null when we don't know it.
function explain (text, name) {
  if (/server_?full|server is full|max(imum)? players/i.test(text)) return "Can't join: the server is full. It keeps trying."
  if (/not_?allowed|not invited|allow-?_?list|white-?_?list/i.test(text)) return `Can't join: the server only lets in players on its allow list. Ask its owner to add ${name}.`
  if (/outdated|unsupported (server )?(protocol|version)|incompatible/i.test(text)) return `Can't join. ${WORDS.version()}`
  if (/not_?authenticated|authenticate to microsoft|requires? (xbox|microsoft)/i.test(text)) return "Can't join: the server wants players to sign in with a Microsoft account. You can choose that in Settings."
  if (/online mode over http/i.test(text)) return `Can't join. ${WORDS.signin()}`
  if (/server_?id_?conflict|logged_?in_?other/i.test(text)) return `Can't join: the server says ${name} is already playing. It keeps trying.`
  if (/fetch failed|timed? ?out|timeout|ECONN|EHOST|ENET|ENOTFOUND|EAI_AGAIN|aborted/i.test(text)) return "Can't reach the server. Is it on? It keeps trying."
  return null
}

// Seconds to wait before trying to join again, after this many failed tries in a row. Twice as long each time, up to two minutes
// (or the setting, if that's longer), and up to a fifth more so that bots don't all come back at once.
function rejoinWait (seconds, failures, random = Math.random()) {
  return Math.min(seconds * 2 ** Math.min(failures, 20), Math.max(seconds, 120)) * (1 + random / 5)
}

module.exports = { check, explain, rejoinWait, GAME, LOOPBACK }
