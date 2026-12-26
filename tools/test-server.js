// What tools/live-test.js and tools/bench.js have in common: a copy of the server with a new world, and bots in it.

const { spawn } = require('node:child_process')
const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')

const MARK = 'made-by-live-test.txt' // only a folder with this file in it is ever cleaned
const EXE = process.platform === 'win32' ? 'bedrock_server.exe' : 'bedrock_server'
const PROGRAM = path.join(__dirname, '..', 'target', 'release', process.platform === 'win32' ? 'bedrock-bot.exe' : 'bedrock-bot')
const HOME = path.join(os.homedir(), 'bedrock-bot-live')
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const began = Date.now()
const say = (text) => console.log(`[${((Date.now() - began) / 1000).toFixed(0).padStart(3)}s] ${text}`)
const children = new Set()

async function until (what, seconds, look) {
  for (const end = Date.now() + seconds * 1000; ;) {
    const hit = await look()
    if (hit) return hit
    if (Date.now() > end) throw new Error(`${what}: not within ${seconds} s`)
    await sleep(200)
  }
}

// ---- Ports and the copy of the server ----

const listen = (port, host) => new Promise((resolve, reject) => {
  const s = net.createServer()
  s.once('error', reject)
  s.listen({ port, host, exclusive: true }, () => resolve(s))
})

// Ten ports for each run, so that several branches can be tried at once. The last one is held as a lock.
async function claimPorts () {
  for (let base = 19150; base < 19200; base += 10) {
    try {
      const lock = await listen(base + 9, '127.0.0.1')
      try {
        for (let p = base; p < base + 9; p++) await new Promise((resolve, reject) => listen(p).then(s => s.close(resolve), reject))
        return { base, lock }
      } catch { lock.close() }
    } catch {}
  }
  throw new Error('No free ports between 19150 and 19199. Are five runs going already?')
}

// Any that nobody uses.
async function freePorts (n) {
  const held = await Promise.all(Array.from({ length: n }, () => listen(0)))
  const ports = held.map(s => s.address().port)
  await Promise.all(held.map(s => new Promise(resolve => s.close(resolve))))
  return ports
}

async function copyServer (opt, base, more) {
  const source = path.resolve(opt.server)
  const target = path.join(path.resolve(opt.home), `server-${base}`)
  if (target.startsWith(source + path.sep) || source.startsWith(target + path.sep) || source === target) throw new Error('The copy may not be in the server folder itself')
  const mark = path.join(target, MARK)
  if (fs.existsSync(target) && !fs.existsSync(mark)) throw new Error(`${target} isn't a copy made by this script, so I'm leaving it alone`)
  const { size, mtimeMs } = fs.statSync(path.join(source, EXE))
  const stamp = `${source}\n${size}\n${mtimeMs}\n`
  if (!fs.existsSync(mark) || fs.readFileSync(mark, 'utf8') !== stamp) {
    say('Copying the server (only the first time)')
    fs.rmSync(target, { recursive: true, force: true })
    fs.mkdirSync(target, { recursive: true })
    fs.writeFileSync(mark, 'unfinished')
    // Not its worlds, nor who may do what there.
    const skip = new Set(['worlds', 'allowlist.json', 'permissions.json', 'packet-statistics.txt'])
    await Promise.all(fs.readdirSync(source).filter(f => !skip.has(f)).map(f => fs.promises.cp(path.join(source, f), path.join(target, f), { recursive: true })))
    fs.writeFileSync(mark, stamp)
  }
  fs.rmSync(path.join(target, 'worlds'), { recursive: true, force: true })
  fs.writeFileSync(path.join(target, 'allowlist.json'), '[]')
  fs.writeFileSync(path.join(target, 'permissions.json'), '[]')
  const settings = {
    'server-name': 'Bot test',
    'level-name': 'live-test',
    'level-seed': opt.seed,
    'server-port': base,
    'server-portv6': base + 1,
    'enable-lan-visibility': false, // stay out of the game's server list, and off port 19132
    'online-mode': false,
    'allow-list': false,
    'allow-cheats': true, // for the orders this script gives in the server's console
    'force-gamemode': false,
    gamemode: 'survival',
    difficulty: 'easy',
    'max-players': 100,
    'player-idle-timeout': 0,
    ...more
  }
  let text = fs.readFileSync(path.join(source, 'server.properties'), 'utf8')
  for (const [key, value] of Object.entries(settings)) {
    const line = new RegExp(`^${key}=.*$`, 'm')
    text = line.test(text) ? text.replace(line, `${key}=${value}`) : `${text}\n${key}=${value}\n`
  }
  fs.writeFileSync(path.join(target, 'server.properties'), text)
  return target
}

// ---- The programs ----

function start (file, args, options, logFile) {
  const p = { log: '', exit: undefined }
  p.child = spawn(file, args, { ...options, windowsHide: true })
  children.add(p.child)
  const out = fs.createWriteStream(logFile, { flags: 'a' })
  for (const s of [p.child.stdout, p.child.stderr]) s.on('data', (d) => { p.log += d; out.write(d) })
  p.child.once('error', (e) => { p.log += e.message; p.exit = -1 })
  p.child.once('exit', (code, signal) => { p.exit = code ?? signal; children.delete(p.child); out.end() })
  return p
}

async function startServer (folder, logFile, accepting = () => {}) {
  const s = start(path.join(folder, EXE), [], { cwd: folder }, logFile)
  let early = false
  s.child.stdout.on('data', () => { if (!early && s.log.includes('Accepting clients')) { early = true; accepting() } })
  s.tell = (line) => s.child.stdin.write(line + '\n')
  s.child.stdin.on('error', () => {})
  // Give an order and wait for the answer.
  s.ask = (line, answer, seconds = 5) => {
    const from = s.log.length
    s.tell(line)
    return until(`answer to "${line}"`, seconds, () => answer.exec(s.log.slice(from)))
  }
  // Where the server has a player. (It takes the eyes, we want the feet.)
  s.where = async (name) => {
    const [, x, y, z, dimension] = await until(`the server's place for ${name}`, 6, async () => {
      const from = s.log.length
      s.tell(`querytarget ${name}`)
      await sleep(300)
      const text = s.log.slice(from)
      for (const m of text.matchAll(/\{[^{}]*"dimension"[^{}]*"position"\s*:\s*\{[^{}]*\}[^{}]*\}/g)) {
        try { const t = JSON.parse(m[0]); return [0, t.position.x, t.position.y - 1.62, t.position.z, t.dimension] } catch {}
      }
    })
    return { x, y, z, dimension }
  }
  await until('the server starting', 60, () => {
    if (s.exit !== undefined) throw new Error(`the server stopped (${s.exit}):\n${s.log.slice(-1500)}`)
    return /Server started/.test(s.log)
  })
  return s
}

async function stopServer (s) {
  s.tell('stop')
  await until('the server stopping', 30, () => s.exit !== undefined)
}

function startBot (program, name, folder, port, panelPort, settings) {
  const home = path.join(folder, name)
  fs.mkdirSync(home)
  const config = { host: '127.0.0.1', port, username: name, offline: true, autoRespawn: true, autoFood: false, autoChores: false, autoGear: false, commandPrefix: '!', panelPort, signInFolder: path.join(home, 'sign-in'), ...settings }
  const configure = (more) => fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ ...config, ...more }))
  configure()
  const run = () => start(path.resolve(program), ['bot'], {
    cwd: home,
    env: { ...process.env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home }
  }, path.join(home, 'bot.log'))
  const b = run()
  // The program again after it has ended, with the same settings and files.
  b.again = () => {
    const [p, before] = [run(), b.log]
    Object.defineProperty(b, 'log', { get: () => before + p.log })
    Object.defineProperty(b, 'exit', { get: () => p.exit })
    b.child = p.child
  }
  const url = `http://127.0.0.1:${panelPort}`
  b.name = name
  b.configure = configure
  b.state = async () => (await fetch(`${url}/state`, { signal: AbortSignal.timeout(3000) })).json()
  b.order = async (order, ...args) => {
    const r = await fetch(`${url}/command`, { method: 'POST', headers: { 'x-panel': '1' }, body: JSON.stringify({ name: order, args }), signal: AbortSignal.timeout(3000) })
    const { reply, error } = await r.json()
    if (error) throw new Error(`${order}: ${error}`)
    return reply
  }
  // Orders that the bot's page doesn't take, by the CMD file. The answer comes in the log.
  b.ask = async (order, answer) => {
    const from = b.log.length
    const file = path.join(home, 'CMD')
    fs.writeFileSync(file + '.new', order)
    fs.renameSync(file + '.new', file)
    return (await until(`answer to "${order}"`, 6, () => answer.exec(b.log.slice(from))))[0]
  }
  b.spawns = () => b.log.split('Spawned. ').length - 1
  b.has = async (item) => (await b.state()).items.filter(i => i && item.test(i.id)).reduce((n, i) => n + i.count, 0)
  b.leave = () => fs.writeFileSync(path.join(home, 'STOP'), '')
  return b
}

// Several bots in one program, as the console runs them: they share the list of buildings and the work on one.
async function startCrowd (program, names, folder, port, panelPort, settings, plans = {}) {
  const home = path.join(folder, `crowd-${names[0]}`)
  fs.mkdirSync(path.join(home, 'plans'), { recursive: true })
  for (const [name, bytes] of Object.entries(plans)) fs.writeFileSync(path.join(home, 'plans', name), bytes)
  const config = { host: '127.0.0.1', port, offline: true, autoRespawn: true, ...settings }
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify(config))
  const p = start(path.resolve(program), [], { cwd: home, env: { ...process.env, CONSOLE_PORT: String(panelPort), BOTCONSOLE_NO_WINDOW: '1' } }, path.join(home, 'console.log'))
  const base = `http://127.0.0.1:${panelPort}`
  const post = async (where, body) => (await fetch(base + where, { method: 'POST', headers: { 'x-panel': '1', 'content-type': 'application/json' }, body: JSON.stringify(body), signal: AbortSignal.timeout(20000) })).json()
  await until('the console', 20, async () => (await fetch(`${base}/api/state`).catch(() => null))?.ok)
  const bots = names.map(name => {
    const file = path.join(home, 'bots', name, 'bot.log')
    const b = { name, home, console: p }
    Object.defineProperty(b, 'log', { get: () => { try { return fs.readFileSync(file, 'utf8') } catch { return '' } } })
    Object.defineProperty(b, 'exit', { get: () => p.exit })
    b.state = async () => (await fetch(`${base}/bot/${name}/state`, { signal: AbortSignal.timeout(10000) })).json()
    b.order = async (order, ...args) => {
      const { reply, error } = await post(`/bot/${name}/command`, { name: order, args })
      if (error) throw new Error(`${order}: ${error}`)
      return reply
    }
    b.ask = async (order, answer) => {
      const from = b.log.length
      const cmd = path.join(home, 'bots', name, 'CMD')
      fs.writeFileSync(cmd + '.new', order)
      fs.renameSync(cmd + '.new', cmd)
      return (await until(`answer to "${order}"`, 10, () => answer.exec(b.log.slice(from))))[0]
    }
    b.spawns = () => b.log.split('Spawned. ').length - 1
    b.leave = () => p.child.kill()
    b.join = async () => { const r = await post('/api/start', { name, anyway: true }); if (r.error) throw new Error(r.error) }
    return b
  })
  return bots
}

// Whatever happens, nothing we started stays behind.
process.on('exit', () => { for (const c of children) c.kill() })
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(130))

module.exports = { EXE, PROGRAM, HOME, sleep, say, until, claimPorts, freePorts, copyServer, startServer, stopServer, startBot, startCrowd }
