// Runs several bots in one process, so that they share Node, the game data and the parts of the map that look the same to all of them.
// That takes about a tenth of the memory of a process for each bot.
//
// The console starts it: node group.js <folder> <bot script>. A file put in <folder>/<our process id> adds a bot; it holds
// { home, env }. The bot finds its config.json in its home, and writes bot.log there. The file RUNS in its home holds our process
// id while the bot runs, then "ended" or "crashed". The process ends with its last bot.

const { AsyncLocalStorage } = require('async_hooks')
const { EventEmitter } = require('events')
const { createRequire } = require('module')
const fs = require('fs')
const path = require('path')
const vm = require('vm')

const FOLDER = path.join(path.resolve(process.argv[2]), String(process.pid))
const SCRIPT = path.resolve(process.argv[3])
const CODE = path.dirname(SCRIPT)
// Everything else in the bot's folder is loaded for each bot, because it may remember things about that bot.
const SHARED = new Set(['lean.js', 'world.js', 'blocks.js'].map(f => path.join(CODE, f)))
// Our own code, also in a folder, but not the packages.
const ours = (file) => { const f = path.relative(CODE, file); return f.endsWith('.js') && !path.isAbsolute(f) && !/^\.\.[\\/]|(^|[\\/])node_modules[\\/]/.test(f) }
const GIVEN = ['exports', 'require', 'module', '__filename', '__dirname', 'process', 'console', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval']

const bots = new Set()
const current = new AsyncLocalStorage() // the bot whose code is running

const compiled = new Map()
function compile (file) {
  if (!compiled.has(file)) compiled.set(file, vm.compileFunction(fs.readFileSync(file, 'utf8'), GIVEN, { filename: file }))
  return compiled.get(file)
}

function load (bot, file) {
  if (bot.modules.has(file)) return bot.modules.get(file).exports
  const module = { exports: {} }
  bot.modules.set(file, module)
  const outside = createRequire(file)
  const require = (name) => {
    const f = outside.resolve(name)
    if (f === bot.config) return JSON.parse(fs.readFileSync(f, 'utf8')) // it may have changed since the bot last ran here
    return ours(f) && !SHARED.has(f) ? load(bot, f) : outside(name)
  }
  const { setTimeout, clearTimeout, setInterval, clearInterval } = bot.clock
  compile(file).call(module.exports, module.exports, require, module, file, path.dirname(file), bot.process, bot.console, setTimeout, clearTimeout, setInterval, clearInterval)
  return module.exports
}

// Timers that stop with the bot.
function clockOf (bot) {
  const timers = new Set()
  const stop = (t) => { timers.delete(t); clearTimeout(t) }
  return {
    timers,
    setTimeout (what, ms, ...args) {
      if (bot.over) return
      const t = setTimeout(() => { timers.delete(t); what(...args) }, ms)
      timers.add(t)
      return t
    },
    setInterval (what, ms, ...args) {
      if (bot.over) return
      const t = setInterval(what, ms, ...args)
      timers.add(t)
      return t
    },
    clearTimeout: stop,
    clearInterval: stop
  }
}

function start ({ home, env }) {
  const log = fs.createWriteStream(path.join(home, 'bot.log'))
  log.on('error', () => {}) // a full disk shouldn't end the other bots
  const bot = { home, config: path.join(home, 'config.json'), log, console: new console.Console(log), modules: new Map(), over: false }
  bot.clock = clockOf(bot)
  // Our process, except that its settings, its events and its end are the bot's own.
  bot.process = Object.create(process, { env: { value: { ...process.env, ...env, BOT_CONFIG: bot.config, BOT_COMMANDS: home } }, exit: { value: (code) => end(bot, code) } })
  EventEmitter.call(bot.process)
  bots.add(bot)
  current.run(bot, () => {
    try { load(bot, SCRIPT) } catch (e) { crash(bot, e) }
  })
}

function end (bot, code = 0) {
  if (bot.over) return
  bot.over = true
  for (const t of bot.clock.timers) clearTimeout(t)
  try { bot.process.emit('exit', code) } catch (e) { bot.console.error(e) }
  bot.log.end()
  bots.delete(bot)
  try { fs.writeFileSync(path.join(bot.home, 'RUNS'), code ? 'crashed' : 'ended') } catch {}
}

function crash (bot, e) {
  bot.console.error(e)
  end(bot, 1)
}

process.on('uncaughtException', (e) => {
  const bot = current.getStore()
  if (!bot) { console.error(e); process.exit(1) }
  if (!bot.over) crash(bot, e)
})
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => { for (const bot of bots) bot.process.emit('SIGINT') })

// What the libraries print belongs in the log of the bot they work for.
for (const way of ['log', 'info', 'warn', 'error', 'debug']) {
  const plain = console[way]
  console[way] = (...args) => { const bot = current.getStore(); return bot && !bot.over ? bot.console[way](...args) : plain.apply(console, args) }
}

let used = false
setInterval(() => {
  let names
  try { names = fs.readdirSync(FOLDER) } catch (e) { // the console makes it once it knows our process id
    if (process.uptime() > 30) throw e
    return
  }
  for (const name of names.filter(f => f.endsWith('.json'))) {
    const file = path.join(FOLDER, name)
    const wanted = JSON.parse(fs.readFileSync(file, 'utf8'))
    fs.unlinkSync(file)
    used = true
    start(wanted)
  }
  if (!used || bots.size) return
  // Fails when the console has just put another bot in.
  try { fs.rmdirSync(FOLDER) } catch { return }
  process.exit(0)
}, 250)
