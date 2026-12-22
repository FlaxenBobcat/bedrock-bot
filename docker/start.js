// Runs the swarm console in a container.
//
// - Writes the server's address from the environment to a settings file.
// - The console and the bots' pages only listen on 127.0.0.1 and only answer to
//   "localhost". This passes on requests from outside, if they're for a name in
//   PANEL_HOSTS, so other websites still can't get in under a name of their own.
// - When the container stops, the bots say goodbye to the server first.
//   Otherwise it can keep them online and refuse to let them back in.

const fs = require('fs')
const http = require('http')
const net = require('net')
const os = require('os')
const path = require('path')
const { spawn } = require('child_process')

const ROOT = process.env.BOT_ROOT || '/srv/bot'
const DATA = path.join(ROOT, 'bots')
const CONFIG = path.join(DATA, 'config.json')
const CONSOLE = Number(process.env.CONSOLE_PORT) || 8440
const PORTS = (process.env.CONSOLE_BOT_PORTS || '8420-8439,8520-8549').split(',').flatMap(range => { // as in console.js
  const [first, last = first] = range.split('-').map(Number)
  return Array.from({ length: last - first + 1 }, (_, i) => first + i)
})

const log = (...a) => console.log('[docker]', ...a)
const fail = (why) => { console.error('[docker]', why); process.exit(1) }

const { MC_HOST, MC_PORT = '19132', MC_VERSION = '1.26.70' } = process.env
if (!MC_HOST) fail('Set MC_HOST to the Minecraft server\'s address.')
if (!(Number(MC_PORT) > 0 && Number(MC_PORT) < 65536)) fail('MC_PORT has to be a port number.')
if (!fs.existsSync(path.join(ROOT, 'console.js'))) fail(`The bot's code isn't in ${ROOT}. Check the folder in docker-compose.yml.`)
try {
  fs.mkdirSync(DATA, { recursive: true })
  fs.accessSync(DATA, fs.constants.W_OK)
} catch { fail(`Can't write to ${DATA}. Give the folder to the container's user: chown -R 99:100`) }

// Who the bots listen to is chosen in the console, so keep that.
let listenTo
try { ({ listenTo } = JSON.parse(fs.readFileSync(CONFIG, 'utf8'))) } catch (e) { if (e.code !== 'ENOENT') log(`Could not read ${CONFIG}: ${e.message}`) }
fs.writeFileSync(CONFIG, JSON.stringify({
  host: MC_HOST, port: Number(MC_PORT), version: MC_VERSION, offline: true, reconnectSeconds: 10, autoRespawn: true, commandPrefix: '!', listenTo
}, null, 2))

// Process numbers from the last container mean nothing in this one.
const saved = path.join(DATA, 'console.json')
try {
  const d = JSON.parse(fs.readFileSync(saved, 'utf8'))
  for (const b of d.bots || []) b.pid = null
  fs.writeFileSync(saved, JSON.stringify(d, null, 1))
} catch (e) { if (e.code !== 'ENOENT') log(`Could not read ${saved}: ${e.message}`) }

// ---- Requests from outside ----
const names = new Set(['localhost', '127.0.0.1', ...(process.env.PANEL_HOSTS || '').split(',').map(s => s.trim().toLowerCase()).filter(Boolean)])
const outside = Object.values(os.networkInterfaces()).flat().filter(a => a.family === 'IPv4' && !a.internal).map(a => a.address)

function passOn (address, port) {
  const server = http.createServer((req, res) => {
    const name = (req.headers.host || '').replace(/:\d+$/, '').toLowerCase()
    if (!names.has(name)) {
      res.writeHead(403, { 'content-type': 'text/plain; charset=utf-8' })
      return res.end('Wrong address. Add the name you typed to PANEL_HOSTS in .env, then run "docker compose up -d".\n')
    }
    const there = http.request({ host: '127.0.0.1', port, method: req.method, path: req.url, headers: { ...req.headers, host: `localhost:${port}` } }, (r) => {
      res.writeHead(r.statusCode, r.headers)
      r.pipe(res)
    })
    there.on('error', () => {
      if (res.headersSent) return res.destroy()
      res.writeHead(502, { 'content-type': 'text/plain; charset=utf-8' })
      res.end('Nothing is running here right now.\n')
    })
    res.on('close', () => there.destroy())
    req.pipe(there)
  })
  server.on('error', (e) => log(`Can't open port ${port} on ${address}: ${e.message}`))
  server.listen(port, address)
}
for (const address of outside) for (const port of [CONSOLE, ...PORTS]) passOn(address, port)

// ---- The console ----
const child = spawn(process.execPath, ['console.js'], { cwd: ROOT, stdio: 'inherit', env: { ...process.env, CONSOLE_CONFIG: CONFIG } })
child.once('error', (e) => fail(e.message))
child.once('exit', (code) => {
  if (closing) return
  log(`The console stopped (code ${code}).`)
  close(code || 1)
})

// ---- Stopping ----
const listens = (port) => new Promise((resolve) => {
  const s = net.connect({ host: '127.0.0.1', port }, () => { s.destroy(); resolve(port) })
  s.once('error', () => resolve(0))
})

let closing = false
async function close (code) {
  if (closing) return
  closing = true
  const end = Date.now() + 20000
  while (Date.now() < end && (await Promise.all(PORTS.map(listens))).some(Boolean)) {
    for (const d of fs.readdirSync(DATA, { withFileTypes: true })) {
      if (d.isDirectory() && fs.existsSync(path.join(DATA, d.name, 'config.json'))) try { fs.writeFileSync(path.join(DATA, d.name, 'STOP'), '') } catch {}
    }
    await new Promise(resolve => setTimeout(resolve, 1000))
  }
  child.kill()
  log('Closed.')
  process.exit(code)
}
process.on('SIGTERM', () => close(0))
process.on('SIGINT', () => close(0))
