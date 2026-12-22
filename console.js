// The swarm console: node console.js, then open http://localhost:8440
//
// Finds every bot running on this PC (ports 8420 to 8439 and 8520 to 8549), shows them on one
// page, starts and stops them, and gives them jobs. Each bot keeps serving its
// own page as before; the console talks to them the same way that page does.
// Bots keep running when the console is closed, and their queues are saved.
//
// With CONSOLE_APP=1 it's the portable program (app/BotConsole.cs starts it): it
// has a Settings page, only looks after its own bots, picks a free port, and
// stops by itself once its window is closed and no bots are left.

const http = require('http')
const fs = require('fs')
const net = require('net')
const path = require('path')
const { spawn } = require('child_process')
const jobs = require('./orders')
const { badName, badPlayer, changeListeners, listenedTo, MOST_LISTENED } = jobs
const skins = require('./skin')

const { check, explain, GAME } = require('./server-check') // GAME: item names come from this version

const APP = process.env.CONSOLE_APP === '1'
let PORT = Number(process.env.CONSOLE_PORT) || (APP ? 8450 : 8440)
const LAST_PORT = APP && !process.env.CONSOLE_PORT ? 8454 : PORT
const PORTS = (process.env.CONSOLE_BOT_PORTS || (APP ? '8455-8469,8550-8582' : '8420-8439,8520-8549')).split(',').flatMap(range => {
  const [first, last = first] = range.split('-').map(Number)
  return Array.from({ length: last - first + 1 }, (_, i) => first + i)
})
const DATA = process.env.CONSOLE_DATA || path.join(__dirname, 'bots')
const BASE_CONFIG = process.env.CONSOLE_CONFIG || path.join(__dirname, 'config.json')
const BOT_SCRIPT = process.env.CONSOLE_BOT_SCRIPT || path.join(__dirname, 'bot.js')
const MAX_BOTS = 48
const GROUP = Number(process.env.CONSOLE_GROUP) || 12 // bots to a process (group.js)
const MAX_QUEUE = 30
const START_GAP = 4000 // between bots joining, so the server can keep up
const NAMES = ['HelperBot', 'GuardOne', 'GuardTwo', 'GuardThree', 'GuardFour', 'GuardFive', 'GuardSix', 'GuardSeven', 'GuardEight', 'TestBotNine', 'TestBotTen', 'TestBotEleven', ...Array.from({ length: MAX_BOTS - 12 }, (_, i) => `TestBot${i + 13}`)]

const LOG_FILE = APP && path.join(DATA, '..', 'console.log')
const log = (...a) => {
  console.log(`[${new Date().toLocaleTimeString()}]`, ...a)
  if (APP) try { fs.appendFileSync(LOG_FILE, `[${new Date().toLocaleString()}] ${a.join(' ')}\n`) } catch {}
}
if (APP) {
  fs.mkdirSync(DATA, { recursive: true })
  try { fs.writeFileSync(LOG_FILE, '') } catch {}
  process.on('uncaughtException', (e) => { log(e.stack); process.exit(1) })
}
const oops = (code, message, more) => Object.assign(new Error(message), { code, more })

// ---- Items ----
// The game data also lists technical blocks; keep one entry per name shown.
const items = new Map()
{
  const byName = new Map()
  for (const i of require('minecraft-data')(`bedrock_${GAME}`).itemsArray) {
    if (/^(item\.|element_|deprecated_|lit_|unlit_|unpowered_|powered_(re|com)|light_block_|underwater_|hard_)|_double_slab$|(standing|wall)_sign$|(^|_)air$|_with_berries$|piston_arm/.test(i.name)) continue
    const old = byName.get(i.displayName)
    if (!old || i.name.length < old.length) byName.set(i.displayName, i.name)
  }
  for (const [label, id] of [...byName].sort((a, b) => a[0].localeCompare(b[0]))) items.set(id, label)
}

// ---- Bots ----
const namesFile = path.join(DATA, 'names.json')
const GROUPS = path.join(DATA, '.groups')
// name -> { name, port, state, seen, home, pid, current, queue, held, history, ... }
const bots = new Map()
let maxPlayers = 10
let nextId = 1
const saved = path.join(DATA, 'console.json')

function botNamed (name) {
  let b = bots.get(name)
  if (!b) {
    b = { name, port: null, state: null, seen: 0, home: null, pid: null, launched: 0, current: null, queue: [], held: false, history: [], chain: Promise.resolve(), onlineSince: 0, moved: { at: Date.now(), key: '' }, trouble: null }
    bots.set(name, b)
    shareNames()
  }
  return b
}

const reachable = (b) => Date.now() - b.seen < 6000
const inGame = (b) => reachable(b) && !!b.state?.online
// How the bot's last run ended, or the process it's in. Null for a bot with a process of its own, started by an older version.
const runs = (b) => { try { return fs.readFileSync(path.join(b.home, 'RUNS'), 'utf8') } catch { return null } }
// Signal 0 only asks whether the process is there. It may go on for other bots after this one has left.
const processRuns = (b) => { if (!b.pid || ![null, String(b.pid)].includes(runs(b))) return false; try { process.kill(b.pid, 0); return true } catch (e) { return e.code === 'EPERM' } }

function load () {
  let d
  try { d = JSON.parse(fs.readFileSync(saved, 'utf8')) } catch (e) {
    if (e.code !== 'ENOENT') log(`Could not read ${saved}: ${e.message}`)
    return
  }
  maxPlayers = d.maxPlayers || maxPlayers
  nextId = d.nextId || 1
  for (const s of d.bots || []) Object.assign(botNamed(s.name), s)
  // After a restart of the PC, another program may have a bot's old number.
  setTimeout(() => { for (const b of bots.values()) if (!reachable(b) && Date.now() - b.launched > 60000) b.pid = null }, 15000)
}

// The bots read this, to know each other as friends (orders.js).
function shareNames () {
  jobs.named.clear()
  for (const name of bots.keys()) jobs.named.add(name)
  try {
    fs.mkdirSync(DATA, { recursive: true })
    fs.writeFileSync(namesFile + '.new', JSON.stringify([...bots.keys()]))
    fs.renameSync(namesFile + '.new', namesFile)
  } catch (e) { log(`Could not save the bots' names: ${e.message}`) }
}

let saveTimer = null
function save () { saveTimer ??= setTimeout(saveNow, 300) }
function saveNow () {
  clearTimeout(saveTimer)
  saveTimer = null
  const keep = [...bots.values()].map(({ name, home, pid, groupSince, launched, current, queue, held, history }) => ({ name, home, pid, groupSince, launched, current, queue, held, history }))
  try {
    fs.mkdirSync(DATA, { recursive: true })
    fs.writeFileSync(saved + '.new', JSON.stringify({ maxPlayers, nextId, bots: keep }, null, 1))
    fs.renameSync(saved + '.new', saved)
  } catch (e) { log(`Could not save the queues: ${e.message}`) }
}

// ---- Talking to a bot's own panel ----
function ask (port, method, url, body) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, method, path: url, timeout: 2500, headers: { host: `localhost:${port}`, ...(body ? { 'content-type': 'application/json', 'x-panel': '1' } : {}) } }, (res) => {
      let text = ''
      res.setEncoding('utf8')
      res.on('data', (d) => { text += d; if (text.length > 2e6) req.destroy(new Error('Answer too long')) })
      res.on('end', () => {
        try {
          const j = JSON.parse(text)
          if (res.statusCode === 200) resolve(j)
          else reject(Object.assign(new Error(j.error || `Error ${res.statusCode}`), { refused: true }))
        } catch { reject(new Error('Not a bot')) }
      })
    })
    req.on('timeout', () => req.destroy(new Error('No answer')))
    req.on('error', reject)
    req.end(body && JSON.stringify(body))
  })
}

const command = async (b, name, args = []) => (await ask(b.port, 'POST', '/command', { name, args })).reply || ''

const num = (v) => Number.isFinite(v) ? v : 0
const str = (v, max = 300) => typeof v === 'string' ? v.slice(0, max) : ''
const spot = (p) => p && [p.x, p.y, p.z].every(Number.isFinite) ? { x: p.x, y: p.y, z: p.z } : null
const list = (v, max) => Array.isArray(v) ? v.slice(0, max) : []

// Keep only what we know, in the shape we expect.
function tidy (s) {
  const item = (i) => i && typeof i === 'object' ? { name: str(i.name, 80), id: str(i.id, 80), count: num(i.count), max: num(i.max), damage: num(i.damage) } : null
  return {
    name: str(s.name, 32),
    online: !!s.online,
    task: str(s.task),
    order: str(s.order),
    following: str(s.following, 32) || null,
    commands: Array.isArray(s.commands) ? s.commands.filter(c => typeof c === 'string').slice(0, 60) : undefined,
    folder: str(s.folder, 500) || null,
    job: s.job === undefined ? undefined : str(s.job) || null,
    walking: s.walking === undefined ? undefined : !!s.walking,
    guarding: str(s.guarding, 32) || null,
    duel: s.duel === undefined ? undefined : str(s.duel, 32) || null,
    skilled: typeof s.skilled === 'boolean' ? s.skilled : null,
    roster: Array.isArray(s.roster) ? s.roster.slice(0, 200).map(n => str(n, 32)).filter(Boolean) : null,
    position: spot(s.position),
    health: num(s.health),
    absorption: num(s.absorption),
    hunger: num(s.hunger),
    held: num(s.held),
    armour: [0, 1, 2, 3].map(i => item(s.armour?.[i])),
    offhand: item(s.offhand),
    items: list(s.items, 36).map(item),
    players: list(s.players, 200).map(p => ({ name: str(p?.name, 32), distance: num(p?.distance), at: spot(p), seen: p?.seen !== false })).filter(p => p.name),
    log: list(s.log, 200).map(l => ({ id: num(l?.id), time: str(l?.time, 20), text: str(l?.text, 500) }))
  }
}

function take (port, raw) {
  const s = tidy(raw)
  if (!s.name) return null
  if (APP && (!s.folder || path.dirname(s.folder).toLowerCase() !== DATA.toLowerCase())) return null // another copy's
  const b = botNamed(s.name)
  if (b.port !== port && b.port && reachable(b) && !(s.online && !b.state.online)) return null // a second copy
  const now = Date.now()
  if (s.online && !(b.state?.online && reachable(b))) b.onlineSince = now
  b.port = port
  b.seen = now
  b.state = s
  if (s.folder) b.home = s.folder
  // Standing in one place while it says it's walking.
  const key = JSON.stringify(s.position)
  const going = jobs.walking(s) || /^Following /.test(s.task)
  if (key !== b.moved.key || !going) b.moved = { key, at: now }
  // Trouble it reported since last time.
  const fresh = s.log.filter(l => l.id > (b.lastLine ?? 0))
  if (s.log.length && s.log.at(-1).id < (b.lastLine ?? 0)) fresh.splice(0, Infinity, ...s.log)
  if (b.lastLine !== undefined) {
    for (const l of fresh) if (/^(\[says\] )?(I'm stuck at|I can't find a way to you)/.test(l.text)) b.stuckAt = now
  }
  if (s.log.length) b.lastLine = s.log.at(-1).id
  return b
}

const nobody = new Map() // port -> when we found nothing there

async function poll (port) {
  const theirs = () => [...bots.values()].find(b => b.port === port && (b.pid || reachable(b)))
  // Seldom where no bot should be. Each try to connect can end Node 24.15 on Windows: its libuv 1.51 asks for the Windows version with a size it never set.
  if (taken.has(port) || theirs() || !(Date.now() - nobody.get(port) < 10000)) {
    try {
      const b = take(port, await ask(port, 'GET', '/state'))
      if (b) await locked(b, () => advance(b))
    } catch (e) {
      if (process.env.CONSOLE_DEBUG && e.code !== 'ECONNREFUSED') log(`port ${port}: ${e.stack}`)
      const b = theirs()
      if (b && e.code === 'ECONNREFUSED') b.seen = 0 // the program has gone, not just slow
      nobody.set(port, Date.now())
    }
  }
  setTimeout(() => poll(port), 1000)
}

// One thing at a time per bot, so a click can't land in the middle of a step.
function locked (b, what) {
  const run = b.chain.then(what)
  b.chain = run.catch(() => {})
  return run
}

// ---- Jobs and queues ----
function finish (b, result, message) {
  const j = b.current
  b.current = null
  if (j) b.history.unshift({ label: j.label, result, message: message || '', at: Date.now() })
  b.history.length = Math.min(b.history.length, 8)
  save()
}

const latest = (s) => s.log.at(-1)?.id || 0

// Give the bot the step it's on.
async function send (b) {
  const j = b.current
  const step = j.steps[j.step]
  // Back to where the job began.
  if (step.args === null) step.args = [j.from.x, j.from.y, j.from.z].map(String)
  let todo = step
  if (step.name === 'collect') {
    // After a restart, only fetch what is still missing.
    const have = jobs.carrying(b.state, step.args[0], items)
    j.had ??= have
    const missing = Number(step.args[1]) - Math.max(0, have - j.had)
    if (missing <= 0) return next(b)
    todo = { ...step, args: [step.args[0], String(missing)] }
  }
  const c = jobs.commandFor(todo, b.state)
  if (c.cant) return finish(b, 'failed', c.cant)
  const before = latest(b.state)
  let reply
  try { reply = await command(b, c.name, c.args) } catch (e) {
    if (e.refused) return finish(b, 'failed', e.message)
    j.run = null; j.retryAt = Date.now() + 5000; j.note = 'The bot is not answering. Trying again.'
    return
  }
  const r = jobs.readReply(reply)
  if (r.fail) return finish(b, 'failed', r.fail)
  if (r.wait) {
    j.run = null; j.retryAt = Date.now() + r.wait; j.note = `${r.why} Trying again.`
    return save()
  }
  j.note = ''
  j.run = { since: before, label: null, reply, sentAt: Date.now(), idle: 0 }
  // What the bot calls it, so we can tell when it's over.
  try { take(b.port, await ask(b.port, 'GET', '/state')); j.run.label = jobs.jobLabel(b.state) } catch {}
  save()
}

async function next (b) {
  const j = b.current
  j.run = null
  if (++j.step < j.steps.length) return send(b)
  finish(b, 'done', j.last)
}

// Called after every look at the bot: has its job ended, and what's next?
async function advance (b) {
  const s = b.state
  const j = b.current
  if (!s.online) {
    if (j) { j.run = null; j.note = 'Waiting for the bot to get into the game.' }
    return
  }
  if (Date.now() - b.onlineSince < (b.onlineSince - b.launched < 60000 || j ? 5000 : 0)) return // let it load the map first
  if (j) {
    if (!j.run) { if (Date.now() >= (j.retryAt || 0)) { if (j.begun) await send(b); else await begin(b) } return }
    if (latest(s) < j.run.since) { j.run = null; return } // the bot program was restarted
    const lines = s.log.filter(l => l.id > j.run.since)
    const end = jobs.outcome(j.steps[j.step], j.run, s, lines)
    if (!end) return
    if (end.result === 'again') {
      j.tries = (j.tries || 0) + 1
      if (j.tries > 5) return finish(b, 'failed', `${end.message} Gave up after five tries.`)
      j.run = null; j.retryAt = Date.now() + 4000; j.note = `${end.message} Trying again.`
      return
    }
    if (end.result !== 'done') {
      // Somebody took over: don't spring the next job on them.
      if (end.result === 'stopped' && b.queue.length) b.held = true
      return finish(b, end.result, end.message)
    }
    j.last = end.message
    return next(b)
  }
  if (!b.queue.length || b.held || jobs.busyWith(s)) return
  b.current = b.queue.shift()
  await begin(b)
}

async function begin (b) {
  const j = b.current
  j.begun = true
  j.startedAt = Date.now()
  j.from = b.state.position
  await send(b)
}

// Drop what it's doing, whoever ordered it.
async function halt (b) {
  if (!inGame(b)) return
  if (b.current || jobs.busyWith(b.state)) {
    await command(b, 'stop')
    take(b.port, await ask(b.port, 'GET', '/state'))
  }
}

async function giveJob (b, job, when) {
  if (when === 'queue') {
    if (b.queue.length >= MAX_QUEUE) throw oops(400, `${b.name} already has ${MAX_QUEUE} jobs waiting.`)
    b.queue.push(job)
    save()
    if (inGame(b)) await advance(b)
    return
  }
  await halt(b)
  if (b.current) finish(b, 'stopped', 'Replaced by another job.')
  b.held = false
  b.current = job
  if (inGame(b)) await begin(b)
  else job.note = 'Waiting for the bot to get into the game.'
  save()
}

// ---- Starting and stopping bots ----
const freePort = (port) => new Promise((resolve) => {
  const s = net.createServer().once('error', () => resolve(false)).once('listening', () => s.close(() => resolve(true)))
  s.listen(port, '127.0.0.1')
})

const starting = (b) => !reachable(b) && (b.pending || (processRuns(b) && Date.now() - b.launched < 60000))
const running = () => [...bots.values()].filter(b => reachable(b) || starting(b))

// Everyone in the game. A bot's list can still hold people who have left since
// it joined, but someone who is here is on every bot's list.
function online () {
  const here = [...bots.values()].filter(inGame)
  const lists = here.filter(b => b.state.roster).map(b => new Set(b.state.roster))
  const names = new Set(here.map(b => b.name))
  if (lists.length) {
    for (const n of lists[0]) if (lists.every(l => l.has(n)) && (!bots.has(n) || inGame(bots.get(n)))) names.add(n)
  } else for (const b of here) for (const p of b.state.players) names.add(p.name)
  return { known: here.length > 0, names: [...names] }
}

let launches = Promise.resolve()
const taken = new Set() // ports of bots on their way up

function start (name, anyway) {
  const b = bots.get(name)
  if (b && (reachable(b) || starting(b) || processRuns(b))) throw oops(409, `${name} is already running.`)
  if (quitting) throw oops(409, 'The console is closing.')
  if (running().length >= MAX_BOTS) throw oops(409, `That's ${MAX_BOTS} bots already. Stop one first.`)
  let base
  try { base = JSON.parse(fs.readFileSync(BASE_CONFIG, 'utf8')) } catch (e) {
    throw oops(409, e.code === 'ENOENT' ? APP ? 'Open Settings first and say which server to join.' : "There's no config.json in the bot's folder, so it doesn't know which server to join. README.md shows what goes in it." : `config.json can't be read: ${e.message}`)
  }
  const who = online()
  const soon = [...bots.values()].filter(x => !inGame(x) && (starting(x) || reachable(x))).length
  if (!anyway && who.known && who.names.length + soon >= maxPlayers) {
    throw oops(409, `The server looks full: ${who.names.length + soon} of ${maxPlayers} places are taken. Stop a bot first, or try anyway.`, { full: true })
  }
  const bot = botNamed(name)
  bot.pending = true
  bot.failed = null
  launches = launches.then(async () => {
    try {
      await launch(bot, base)
    } catch (e) {
      bot.failed = e.message
      log(`${name} did not start: ${e.message}`)
    }
    bot.pending = false
    await new Promise(resolve => setTimeout(resolve, START_GAP))
  })
}

async function launch (b, base) {
  if (quitting) return
  if (APP) {
    // Look first: it says at once what's wrong, and how this server likes to be called.
    const found = await check(base)
    if (!found.ok && found.code !== 'full') throw new Error(found.text)
    base = { ...base, version: found.version, signInFolder: path.join(DATA, '..', 'sign-in') }
    if (quitting) return
  }
  let port = null
  for (const p of PORTS) {
    if (p === 8420 && b.name !== 'HelperBot') continue // its usual place
    if (!taken.has(p) && await freePort(p)) { port = p; break }
  }
  if (!port) throw new Error('No free port for its page.')
  const home = path.join(DATA, b.name)
  fs.mkdirSync(home, { recursive: true })
  for (const f of ['STOP', 'CMD']) fs.rmSync(path.join(home, f), { force: true })
  // Only HelperBot answers to "!" in chat, or they'd all obey at once.
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ ...base, username: b.name, namesFile, listenTo: undefined, listenFile: path.resolve(BASE_CONFIG), skinFile: skinFile(b), commandPrefix: b.name === 'HelperBot' ? base.commandPrefix || '!' : '#', panelPort: port }, null, 2))
  Object.assign(b, { home, pid: null })
  const group = openGroups().find(g => join(b, g)) || await newGroup()
  if (b.pid !== group.pid && !join(b, group)) throw new Error('Its process did not start.')
  taken.add(port)
  setTimeout(() => taken.delete(port), 20000)
  Object.assign(b, { launched: Date.now(), leaving: 0 })
  log(`Started ${b.name}, page at http://localhost:${port}`)
  save()
}

// When the bots' code last changed, also in folders. Not the packages, nor what the bots keep.
function codeChanged (dir) {
  let at = 0
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const f = path.join(dir, e.name)
    if (e.isDirectory()) { if (!/^(\.|(node_modules|bots|guards|arena|dist|test)$)/.test(e.name) && f !== DATA) at = Math.max(at, codeChanged(f)) } else if (e.name.endsWith('.js')) at = Math.max(at, fs.statSync(f).mtimeMs)
  }
  return at
}

// Processes with room for another bot that run the code as it is now.
function openGroups () {
  const changed = codeChanged(path.dirname(BOT_SCRIPT))
  const groups = new Map()
  for (const b of bots.values()) {
    if (!(b.groupSince > changed) || !processRuns(b)) continue
    const g = groups.get(b.pid) || { pid: b.pid, since: b.groupSince, size: 0 }
    g.size++
    groups.set(b.pid, g)
  }
  return [...groups.values()].filter(g => g.size < GROUP)
}

// False if the process has just ended.
function join (b, { pid, since }) {
  const file = path.join(GROUPS, String(pid), b.name)
  try {
    fs.writeFileSync(path.join(b.home, 'RUNS'), String(pid))
    fs.writeFileSync(file, JSON.stringify({ home: b.home, env: APP ? { BOT_BENCH: path.join(b.home, 'bench-results.jsonl') } : {} }))
    fs.renameSync(file, file + '.json')
  } catch (e) {
    if (e.code === 'ENOENT') return false
    throw e
  }
  Object.assign(b, { pid, groupSince: since })
  return true
}

async function newGroup () {
  const since = Date.now()
  fs.mkdirSync(GROUPS, { recursive: true })
  const out = fs.openSync(path.join(GROUPS, 'groups.log'), 'a')
  // On its own, so the bots stay in the game when the console closes. The option keeps Node from setting memory aside that it hardly uses.
  const child = spawn(process.execPath, ['--max-semi-space-size=2', path.join(__dirname, 'group.js'), GROUPS, BOT_SCRIPT], { cwd: __dirname, detached: true, windowsHide: true, stdio: ['ignore', out, out] })
  fs.closeSync(out)
  await new Promise((resolve, reject) => child.once('spawn', resolve).once('error', reject))
  const folder = path.join(GROUPS, String(child.pid))
  child.once('exit', (code) => {
    for (const b of bots.values()) if (b.pid === child.pid) stopped(b, code)
    try { fs.rmSync(folder, { recursive: true, force: true }) } catch {}
  })
  child.unref()
  fs.rmSync(folder, { recursive: true, force: true }) // left by an old process with the same number
  fs.mkdirSync(folder)
  return { pid: child.pid, since }
}

function stopped (b, code) {
  const how = runs(b)
  b.pid = null
  if (how === 'crashed' || (code && how !== 'ended')) b.failed = `It stopped by itself. See ${path.join(b.home, 'bot.log')}`
  save()
}
setInterval(() => { for (const b of bots.values()) if (b.pid && ['ended', 'crashed'].includes(runs(b))) stopped(b) }, 1000)

// ---- Skins ----
function skinFile (b) {
  if (badName(b.name)) throw oops(400, `${b.name} can't have a skin of its own.`) // a name from elsewhere, and this makes a path
  return path.join(DATA, b.name, 'skin.json')
}

const samples = skins.samples(path.join(DATA, '.pictures'), log)
const armourArt = skins.armourArt(samples)
const game = require('minecraft-data')(`bedrock_${GAME}`)
const itemArt = skins.itemArt(samples, (id) => { // the boxes that a block is made of
  const { blocks, shapes } = game.blockCollisionShapes
  return Object.hasOwn(blocks, id) ? shapes[[blocks[id]].flat()[0]] : undefined
})

// The id changes with every new skin. "waiting": the bot joined before this one was chosen.
function skinInfo (b) {
  try {
    const at = fs.statSync(skinFile(b)).mtimeMs
    return { id: at, waiting: reachable(b) && at > Math.max(b.launched, b.onlineSince) }
  } catch { return { id: 0, waiting: false } }
}

// What the page draws the bot with; "own" is false for the default skin.
function skinOf (name) {
  const b = bots.get(name)
  if (!b) throw oops(404, 'No such bot.')
  const skin = skins.read(skinFile(b))
  const { arms, rgba } = skin || skins.defaultSkin(game.defaultSkin) || { arms: 'wide' }
  return { own: !!skin, arms, rgba: rgba?.toString('base64') }
}

// A clean goodbye: bot.js looks for this file every second. Killing it instead
// would leave a ghost on the server that keeps its place.
async function leave (b) {
  if (!reachable(b) && !processRuns(b)) throw oops(409, `${b.name} isn't running.`)
  if (!b.home || !path.isAbsolute(b.home) || !fs.existsSync(b.home)) {
    throw oops(409, `${b.name} was started by an older version, which doesn't say where its folder is. Create an empty file named STOP in that folder to make it leave.`)
  }
  fs.writeFileSync(path.join(b.home, 'STOP'), '')
  b.leaving = Date.now()
  if (b.current) finish(b, 'stopped', 'The bot left the server.')
  b.held = b.queue.length > 0
  save()
}

// ---- What the page sees ----
function problem (b) {
  if (b.state?.online || !reachable(b)) return null
  const recent = b.state.log.slice(-12).filter(l => !l.text.startsWith('<'))
  const kicked = recent.findLast(l => /^(Kicked|Error):/.test(l.text))
  return kicked ? explain(kicked.text, b.name) || `Can't join. ${kicked.text}` : null
}

// The page and code for signing in, when Microsoft wants that.
function signIn (b) {
  if (b.state?.online || !reachable(b)) return null
  const m = b.state.log.map(l => /^Microsoft sign-in: open (\S+) and enter the code ([\w-]+)$/.exec(l.text)).findLast(Boolean)
  return m && /^https:\/\/(www\.microsoft\.com|microsoft\.com|login\.live\.com|login\.microsoftonline\.com)\//.test(m[1]) ? { url: m[1], code: m[2] } : null
}

function brief (b) {
  const s = b.state
  const up = reachable(b)
  const here = inGame(b)
  let status = 'off'
  if (b.leaving && Date.now() - b.leaving < 15000 && up) status = 'leaving'
  else if (here) status = 'online'
  else if (up) status = 'joining'
  else if (starting(b)) status = 'starting'
  const warn = here ? jobs.warnings(s) : []
  const now = Date.now()
  if (here && (now - (b.stuckAt || 0) < 60000 || now - b.moved.at > 20000)) warn.unshift({ level: 'bad', text: 'Stuck' })
  const job = (j) => ({ id: j.id, label: j.label, endless: !!j.endless, step: j.step, steps: j.steps.length, note: j.note || '', waiting: !j.run })
  return {
    name: b.name,
    status,
    problem: up ? problem(b) : status === 'off' ? b.failed || null : null,
    signIn: signIn(b),
    port: up ? b.port : null,
    task: here ? s.task : '',
    order: here ? s.order : '',
    health: here ? s.health : null,
    hunger: here ? s.hunger : null,
    position: here ? s.position : null,
    skilled: s?.skilled ?? null,
    old: up && !s.commands,
    commands: up ? jobs.commandsOf(s) : null,
    warnings: warn,
    current: b.current && job(b.current),
    queue: b.queue.map(job),
    held: b.held,
    // Busy with something we didn't order, so the queue waits.
    otherwise: here && !b.current ? jobs.busyWith(s) : null,
    history: b.history
  }
}

function overview () {
  const who = online()
  const people = new Map()
  for (const b of bots.values()) {
    if (!inGame(b)) continue
    for (const p of b.state.players) {
      const old = people.get(p.name)
      if (!who.names.includes(p.name) || (bots.has(p.name) && inGame(bots.get(p.name)))) continue
      if (!old || (p.at && (!old.at || (p.seen && !old.seen)))) people.set(p.name, { name: p.name, at: p.at, seen: p.seen, bot: jobs.isBot(p.name) })
    }
  }
  for (const n of who.names) if (!people.has(n) && !bots.has(n)) people.set(n, { name: n, at: null, seen: false, bot: jobs.isBot(n) })
  const order = (b) => { const i = NAMES.indexOf(b.name); return i < 0 ? 99 : i }
  return {
    bots: [...bots.values()].sort((a, b) => order(a) - order(b) || a.name.localeCompare(b.name)).map(brief),
    people: [...people.values()].sort((a, b) => a.bot - b.bot || a.name.localeCompare(b.name)),
    places: { used: who.known ? who.names.length : null, max: maxPlayers },
    free: NAMES.filter(n => { const b = bots.get(n); return !b && !who.names.includes(n) }).slice(0, 12),
    maxBots: MAX_BOTS,
    listeners: listenedTo(settings()),
    app: APP ? { ready: !!settings() } : undefined
  }
}

function details (name) {
  const b = bots.get(name)
  if (!b) throw oops(404, 'No such bot.')
  const s = b.state
  let lines = s?.log || []
  // Not running: the end of its log file says what happened.
  if (!reachable(b)) {
    try {
      lines = fs.readFileSync(path.join(DATA, b.name, 'bot.log'), 'utf8').trim().split(/\r?\n/).slice(-60).map((l, i) => ({ id: i + 1, time: '', text: l.slice(0, 500) }))
    } catch {}
  }
  return { ...brief(b), skin: skinInfo(b), absorption: s?.absorption || 0, held_slot: s?.held || 0, armour: s?.armour || [null, null, null, null], offhand: s?.offhand || null, items: s?.items || [], log: lines }
}

// ---- Orders from the page ----
const chosen = (body) => {
  const names = Array.isArray(body.bots) ? [...new Set(body.bots)] : []
  if (!names.length) throw oops(400, 'Choose a bot first.')
  return names.map(n => bots.get(n) || (() => { throw oops(404, 'One of those bots is gone.') })())
}

// Do it to each, and say who it failed for.
async function each (those, what) {
  const results = await Promise.all(those.map(b => locked(b, () => what(b)).then(() => null, e => e.code >= 400 ? e.message : `${b.name}: ${e.message}`)))
  const errors = results.filter(Boolean)
  return { done: those.length - errors.length, error: errors.join(' ') || undefined }
}

const orders = {
  async job (body) {
    const those = chosen(body)
    const asked = body.job || {}
    if (!['now', 'queue'].includes(body.when)) throw oops(400, 'Now or in the queue?')
    const make = (b, i) => {
      let j = asked
      if (asked.type === 'spar') {
        if (those.length !== 2) throw oops(400, 'Choose exactly two bots for a practice fight.')
        j = { ...asked, player: those[1 - i].name }
      }
      if (j.player === b.name) throw oops(400, `${b.name} can't do that with itself.`)
      if (asked.type === 'farm' && asked.split && !asked.endless) {
        const total = Math.floor(Number(asked.count))
        if (total < those.length) throw oops(400, `${total} can't be shared between ${those.length} bots.`)
        j = { ...asked, count: Math.floor(total / those.length) + (i < total % those.length ? 1 : 0) }
      }
      const planned = jobs.plan(j, items)
      const cant = reachable(b) && jobs.cantDo(planned, b.state)
      if (cant) throw oops(400, `${b.name}: ${cant}`)
      return { id: nextId++, step: 0, ...planned }
    }
    const made = those.map(make) // all of them, before anyone is told
    return each(those, (b) => giveJob(b, made[those.indexOf(b)], body.when))
  },
  // Stop the job, not the bot. Whatever is queued waits for a go-ahead.
  stop: (body) => each(chosen(body), async (b) => {
    if (b.current || inGame(b)) await halt(b)
    if (b.current) finish(b, 'stopped', 'You stopped it.')
    b.held = b.queue.length > 0
    save()
  }),
  // On to the next job in the queue.
  skip: (body) => each(chosen(body), async (b) => {
    if (b.queue.length) await halt(b)
    else throw oops(400, `${b.name} has nothing queued.`)
    if (b.current) finish(b, 'stopped', 'Skipped.')
    b.held = false
    save()
    if (inGame(b)) await advance(b)
  }),
  clear: (body) => each(chosen(body), (b) => { b.queue = []; b.held = false; save() }),
  unqueue: (body) => each(chosen(body), (b) => {
    const i = b.queue.findIndex(j => j.id === body.id)
    if (i < 0) throw oops(409, 'That job has already started or gone.')
    b.queue.splice(i, 1)
    if (!b.queue.length) b.held = false
    save()
  }),
  skill: (body) => each(chosen(body), (b) => {
    if (!inGame(b)) throw oops(409, `${b.name} isn't in the game.`)
    return command(b, 'skill', [body.on ? 'on' : 'off'])
  }),
  start (body) {
    const name = String(body.name ?? '').trim()
    const bad = badName(name)
    if (bad) throw oops(400, bad)
    const same = [...bots.keys()].find(n => n.toLowerCase() === name.toLowerCase())
    if (same && same !== name) throw oops(400, `There's already a bot called ${same}.`)
    // A bot with a person's name would throw them out, and count them as a bot.
    if (!same && online().names.some(n => n.toLowerCase() === name.toLowerCase())) throw oops(400, `${name} is already in the game. Choose another name.`)
    start(name, body.anyway === true)
    return { done: 1 }
  },
  leave: (body) => each(chosen(body), leave),
  // A new picture, other arms, or back to the default. Seen at the next join.
  skin (body) {
    const b = bots.get(body.bot)
    if (!b) throw oops(404, 'No such bot.')
    const file = skinFile(b)
    if (body.arms !== undefined && !skins.ARMS.includes(body.arms)) throw oops(400, 'Wide or slim arms?')
    if (body.reset === true) {
      fs.rmSync(file, { force: true })
      return { done: 1 }
    }
    let skin
    if (body.png !== undefined) skin = skins.fromPng(Buffer.from(typeof body.png === 'string' ? body.png : '', 'base64'), body.arms)
    else {
      skin = skins.read(file)
      if (!skin) throw oops(409, `${b.name} has the default skin. Choose a picture first.`)
      skin.arms = body.arms || skin.arms
    }
    fs.mkdirSync(path.dirname(file), { recursive: true })
    skins.save(file, skin)
    return { done: 1, arms: skin.arms }
  },
  // Off the list; its folder stays.
  remove: (body) => each(chosen(body), (b) => {
    if (reachable(b) || starting(b) || processRuns(b)) throw oops(409, `${b.name} is still running.`)
    bots.delete(b.name)
    shareNames()
    save()
  }),
  places (body) {
    const n = Number(body.max)
    if (!Number.isInteger(n) || n < 1 || n > 200) throw oops(400, 'Players allowed has to be from 1 to 200.')
    maxPlayers = n
    save()
    return { done: 1 }
  },
  // Who the bots listen to in game chat. They read it from the same file.
  listen (body) {
    const bad = badPlayer(body.name)
    if (bad) throw oops(400, bad)
    if (typeof body.on !== 'boolean') throw oops(400, 'Listen to them or not?')
    let old
    try { old = JSON.parse(fs.readFileSync(BASE_CONFIG, 'utf8')) } catch (e) {
      throw oops(409, e.code === 'ENOENT' ? APP ? 'Open Settings first and say which server to join.' : "There's no config.json in the bot's folder yet. README.md shows what goes in it." : `config.json can't be read: ${e.message}`)
    }
    const listenTo = changeListeners(listenedTo(old), body.name.trim(), body.on)
    if (listenTo.length > MOST_LISTENED) throw oops(400, `The bots can listen to ${MOST_LISTENED} players at most.`)
    saveSettings({ ...old, listenTo })
    return { done: 1 }
  }
}

// ---- The portable program: settings and quitting ----
function settings () {
  try { return JSON.parse(fs.readFileSync(BASE_CONFIG, 'utf8')) } catch { return null }
}

function saveSettings (all) {
  fs.writeFileSync(BASE_CONFIG + '.new', JSON.stringify(all, null, 2))
  fs.renameSync(BASE_CONFIG + '.new', BASE_CONFIG)
}

function readServer (body) {
  const host = String(body.host ?? '').trim()
  const port = Number(body.port)
  if (!/^([a-z0-9]([a-z0-9.-]*[a-z0-9])?|[0-9a-f:.]*:[0-9a-f:.]+)$/i.test(host) || host.length > 253) throw oops(400, 'Type the server address, such as 192.168.1.20 or play.example.com.')
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw oops(400, 'The port has to be a number from 1 to 65535. Minecraft normally uses 19132.')
  return { host, port, offline: body.offline !== false }
}

let quitting = false
let windows = 0 // pages open now
let lastWindow = Date.now() + 60000 // time for the first to open

if (APP) {
  Object.assign(orders, {
    test: (body) => check(readServer(body)),
    settings (body) {
      const server = readServer(body)
      orders.places(body)
      const old = settings()
      saveSettings({ reconnectSeconds: 10, autoRespawn: true, commandPrefix: '!', ...old, ...server })
      const moved = old && ['host', 'port', 'offline'].some(k => old[k] !== server[k])
      return { done: 1, restart: !!moved && running().length > 0 }
    },
    // The bots are programs of their own, so say what should become of them.
    async quit (body) {
      if (!['leave', 'stay'].includes(body.bots)) throw oops(400, 'Should the bots leave or stay?')
      quitting = true
      if (body.bots === 'leave') {
        const end = Date.now() + 15000
        const here = () => [...bots.values()].filter(b => reachable(b) || processRuns(b) || b.pending)
        const asked = new Set()
        while (here().length && Date.now() < end) {
          for (const b of here()) {
            if (b.pending && !b.pid) continue
            // Again each second: a bot that's just starting clears the first one away.
            if (!asked.has(b.name)) { asked.add(b.name); try { await leave(b) } catch {} } else if (b.home && fs.existsSync(b.home)) try { fs.writeFileSync(path.join(b.home, 'STOP'), '') } catch {}
          }
          await new Promise(resolve => setTimeout(resolve, 1000))
        }
        const left = here()
        if (left.length) {
          quitting = false
          throw oops(409, `${left.map(b => b.name).join(', ')} did not leave, so the console stays open. Try again in a moment.`)
        }
      }
      log('Closing.')
      setTimeout(bye, 300)
      return { done: 1 }
    }
  })
  // Nobody looking and no bots to look after: don't linger.
  setInterval(() => {
    if (windows) lastWindow = Date.now()
    else if (running().length) lastWindow = Math.max(lastWindow, Date.now())
    else if (Date.now() - lastWindow > 8000) { log('The window was closed and no bots are running.'); bye() }
  }, 1000)
}

const RUNNING = path.join(DATA, '..', 'running.json')
function bye () {
  saveNow()
  fs.rmSync(RUNNING, { force: true })
  process.exit(0)
}

// Stays open as long as the page does, which tells us when the window closes.
function watch (req, res) {
  windows++
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' })
  res.write(': hello\n\n')
  const beat = setInterval(() => res.write(': still here\n\n'), 20000)
  res.once('close', () => { windows--; clearInterval(beat) })
}

// ---- The server ----
const FILES = {
  '/': ['console.html', 'text/html'],
  '/console.css': ['console.css', 'text/css'],
  '/console-page.js': ['console-page.js', 'text/javascript']
}
const hosts = new Set()
const itemList = JSON.stringify([...items].map(([id, name]) => [id, name, jobs.mineWord(id) ? 1 : 0]))

const server = http.createServer(async (req, res) => {
  const reply = (code, body, type = 'application/json') => {
    res.writeHead(code, {
      'content-type': `${type}; charset=utf-8`,
      'cache-control': 'no-store',
      'x-content-type-options': 'nosniff',
      'x-frame-options': 'DENY',
      'referrer-policy': 'no-referrer',
      'content-security-policy': "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    })
    res.end(typeof body === 'string' ? body : JSON.stringify(body))
  }
  try {
    // As in orders.js: other websites can reach this PC's ports, but can't fake
    // this host name or send this header.
    if (!hosts.has(req.headers.host)) return reply(403, { error: 'Wrong address' })
    const url = new URL(req.url, 'http://localhost')
    if (req.method === 'GET') {
      if (Object.hasOwn(FILES, url.pathname)) return reply(200, fs.readFileSync(path.join(__dirname, FILES[url.pathname][0]), 'utf8'), FILES[url.pathname][1])
      if (APP && url.pathname === '/api/window') return watch(req, res)
      if (APP && url.pathname === '/api/app') return reply(200, { folder: DATA, pid: process.pid, bots: running().length, windows })
      if (APP && url.pathname === '/api/settings') {
        const { host = '', port = 19132, offline = true } = settings() || {}
        return reply(200, { host, port, offline, max: maxPlayers, ready: !!settings(), version: GAME })
      }
      if (url.pathname === '/api/state') return reply(200, overview())
      if (url.pathname === '/api/items') return reply(200, itemList)
      if (url.pathname === '/api/skin') return reply(200, skinOf(url.searchParams.get('name')))
      if (url.pathname === '/api/pictures') {
        const ids = (url.searchParams.get('ids') || '').split(',').slice(0, 60).filter(id => Object.hasOwn(game.itemsByName, id))
        const found = await Promise.all(ids.map(async id => [id, await itemArt(id)]))
        return reply(200, Object.fromEntries(found))
      }
      if (url.pathname === '/api/armour') {
        const art = Object.entries(await armourArt())
        return reply(200, Object.fromEntries(art.map(([what, pictures]) => [what, pictures.map(p => p && p.toString('base64'))])))
      }
      if (url.pathname === '/api/bot') return reply(200, details(url.searchParams.get('name')))
    }
    const order = /^\/api\/(\w+)$/.exec(url.pathname)?.[1]
    if (req.method === 'POST' && order && Object.hasOwn(orders, order)) {
      if (req.headers['x-panel'] !== '1') return reply(403, { error: 'Not from the console' })
      const most = order === 'skin' ? skins.MAX_FILE * 4 / 3 + 1000 : 5000
      let body = ''
      let extra = 0
      for await (const chunk of req) {
        if (body.length <= most) body += chunk
        // Read on a little, or the sender never gets to see the answer.
        else if ((extra += chunk.length) > 5e6) break
      }
      if (body.length > most) return reply(413, { error: order === 'skin' ? 'That file is too big for a skin.' : 'Too long' })
      let asked
      try { asked = JSON.parse(body) } catch { throw oops(400, 'Not understood') }
      if (!asked || typeof asked !== 'object') throw oops(400, 'Not understood')
      return reply(200, await orders[order](asked))
    }
    reply(404, { error: 'Not found' })
  } catch (e) {
    const code = e instanceof jobs.BadJob || e instanceof skins.BadSkin ? 400 : Number.isInteger(e.code) ? e.code : 500
    if (code === 500) log(e.stack)
    reply(code, { error: e.message, ...e.more })
  }
})
server.on('error', (e) => {
  if (PORT < LAST_PORT) return server.listen(++PORT, '127.0.0.1')
  if (APP) { log(`No free port for the page: ${e.message}`); process.exit(2) }
  console.error(e.code === 'EADDRINUSE' ? `Port ${PORT} is in use. The console is probably already running: open http://localhost:${PORT}` : e.code === 'EACCES' ? `Windows keeps port ${PORT} for itself. Pick another by setting CONSOLE_PORT first.` : e.message)
  process.exit(1)
})
server.listen(PORT, '127.0.0.1')
server.once('listening', () => {
  for (const h of ['localhost', '127.0.0.1']) hosts.add(`${h}:${PORT}`)
  load()
  if (APP) fs.writeFileSync(RUNNING, JSON.stringify({ port: PORT, pid: process.pid }))
  for (const p of PORTS) poll(p)
  log(`Swarm console: http://localhost:${PORT}`)
  log('Press Ctrl+C to close it. The bots stay in the game.')
})
