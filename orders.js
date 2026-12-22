// Orders to a bot: who may give them, the page that takes them, and the jobs that the console makes of them.

const http = require('http')
const fs = require('fs')
const path = require('path')

// ---- Names ----
// Which players are our own bots. They count as friends, and may be sparred with
// without asking. The console lets people name bots, and keeps the names it
// knows in a file that every bot reads.
const BUILT_IN = /^(HelperBot|Guard(One|Two|Three|Four|Five|Six|Seven|Eight)|TestBot\w*)$/
const NAMES_FILE = path.join(__dirname, 'bots', 'names.json')

// What's wrong with a name for a new bot, or null. (It's also a folder's name.)
function badName (name) {
  if (!/^[A-Za-z]\w{2,15}$/.test(name)) return 'A name needs 3 to 16 letters, numbers or underscores, starting with a letter. No spaces.'
  if (/^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name)) return "Windows doesn't allow that name. Choose another."
  return null
}

// A list to ask: test(name). Looks at the file again at most every 2 seconds.
function botNames (file = NAMES_FILE) {
  let names = new Set()
  let looked = 0
  let changed = 0
  return {
    test (name) {
      if (BUILT_IN.test(name)) return true
      if (Date.now() - looked > 2000) {
        looked = Date.now()
        try {
          const at = fs.statSync(file).mtimeMs
          if (at !== changed) { names = new Set(JSON.parse(fs.readFileSync(file, 'utf8'))); changed = at }
        } catch (e) { if (e.code === 'ENOENT') names = new Set() } // (half written: keep what we had)
      }
      return names.has(name)
    }
  }
}

// ---- Who may give orders in game chat ----
const MOST_LISTENED = 50
const sameName = (a, b) => a.toLowerCase() === b.toLowerCase()

// What's wrong with a player's name, or null.
function badPlayer (name) {
  if (typeof name === 'string' && name.trim() && name.length <= 32 && !/[\p{C}§]/u.test(name)) return null
  return "Type the player's name as it shows in the game, up to 32 characters."
}

// The names in "listenTo" of a config. Anything else in there counts for nobody.
function listenedTo (config) {
  return Array.isArray(config?.listenTo) ? config.listenTo.filter(n => !badPlayer(n)).map(n => n.trim()) : []
}

// The list with one player added or taken off. Doing it twice changes nothing more.
function changeListeners (list, name, on) {
  const others = list.filter(n => !sameName(n, name))
  if (!on) return others
  return others.length < list.length ? list : [...list, name]
}

// To ask whether a player is in "listenTo" of a config file. Looks at the file
// again at most every 2 seconds, so a change also counts for bots already playing.
function listeners (file) {
  let names = []
  let looked = 0
  let changed = 0
  return (name) => {
    if (Date.now() - looked > 2000) {
      looked = Date.now()
      try {
        const at = fs.statSync(file).mtimeMs
        if (at !== changed) { names = listenedTo(JSON.parse(fs.readFileSync(file, 'utf8'))); changed = at }
      } catch { names = []; changed = 0 } // no list to be read: listen to nobody
    }
    return names.some(n => sameName(n, name))
  }
}

// ---- The bot's own page ----
// The control panel: a small web page served by the bot, for this PC only.
// GET /state returns what the bot is doing; POST /command tells it what to do.
const PAGE = path.join(__dirname, 'panel.html')

function startPanel ({ port, state, command, log }) {
  const hosts = new Set([`localhost:${port}`, `127.0.0.1:${port}`])

  const server = http.createServer(async (req, res) => {
    const send = (code, body, type = 'application/json') => {
      res.writeHead(code, {
        'content-type': `${type}; charset=utf-8`,
        'cache-control': 'no-store',
        'x-content-type-options': 'nosniff',
        'x-frame-options': 'DENY'
      })
      res.end(typeof body === 'string' ? body : JSON.stringify(body))
    }
    // Other websites open in the same browser can reach this PC's ports. The
    // host check stops them reading the panel under another name, and the
    // custom header can't be sent from another site, so they can't give orders.
    if (!hosts.has(req.headers.host)) return send(403, { error: 'Wrong address' })
    const url = req.url.split('?')[0]
    if (req.method === 'GET' && url === '/') return send(200, fs.readFileSync(PAGE, 'utf8'), 'text/html')
    if (req.method === 'GET' && url === '/state') return send(200, state())
    if (req.method === 'POST' && url === '/command') {
      if (req.headers['x-panel'] !== '1') return send(403, { error: 'Not from the panel' })
      let body = ''
      for await (const chunk of req) {
        body += chunk
        if (body.length > 2000) return send(413, { error: 'Too long' })
      }
      try {
        const { name, args = [] } = JSON.parse(body)
        if (typeof name !== 'string' || !Array.isArray(args)) throw new Error('Bad command')
        return send(200, { reply: command(name, args.map(String)) })
      } catch (e) {
        return send(400, { error: e.message })
      }
    }
    send(404, { error: 'Not found' })
  })
  server.on('error', (e) => log(`Control panel not available: ${e.code === 'EADDRINUSE' ? `port ${port} is already in use` : e.message}`))
  server.listen(port, '127.0.0.1', () => log(`Control panel: http://localhost:${port}`))
  return server
}

// ---- Jobs ----
// Jobs the console can give a bot, in plain terms, and how to tell from a bot's
// state and log when one has finished.
//
// A job is a list of steps, and each step is one bot command. Steps are:
//   work  a gathering or crafting job, over when the bot stops naming it
//   walk  over on arrival
//   stay  guarding, following or farming without end: until told otherwise
//   duel  over when one of them is down

// The names bots go by. Bots treat these as their own side (see bot.js), and
// nobody else may be fought.
const BOT_NAMES = /^(HelperBot|Guard(One|Two|Three|Four|Five|Six|Seven|Eight)|TestBot\w{0,9})$/
// Bots that people have named themselves; console.js keeps this up to date.
const named = new Set()
const isBot = (name) => BOT_NAMES.test(name) || named.has(name)

// What "mine" understands, by the item you end up with.
const MINE_WORDS = {
  cobblestone: 'cobble', coal: 'coal', raw_iron: 'iron', raw_copper: 'copper', raw_gold: 'gold', redstone: 'redstone',
  lapis_lazuli: 'lapis', diamond: 'diamond', emerald: 'emerald', sand: 'sand', dirt: 'dirt'
}
const isLog = (id) => /^(?!stripped).*_(log|stem)$/.test(id)
const mineWord = (id) => isLog(id) ? 'wood' : Object.hasOwn(MINE_WORDS, id) ? MINE_WORDS[id] : null

// Bots from before "commands" was added to /state can do these.
const OLD_COMMANDS = ['duel', 'skill', 'deposit', 'give', 'surface', 'guard', 'follow', 'come', 'goto', 'stop', 'mine', 'gear']
const commandsOf = (state) => Array.isArray(state?.commands) ? state.commands : OLD_COMMANDS

class BadJob extends Error {}

function playerName (value) {
  const name = typeof value === 'string' ? value.trim() : ''
  if (!name || name.length > 32 || /[\u0000-\u001f\u007f]/.test(name)) throw new BadJob('Choose a player.')
  return name
}

function whole (value, what, min, max) {
  const n = typeof value === 'number' ? value : typeof value === 'string' && value.trim() ? Number(value) : NaN
  if (!Number.isInteger(n) || n < min || n > max) throw new BadJob(`${what} has to be a whole number from ${min} to ${max}.`)
  return n
}

// Turn what the page sent into steps. Throws BadJob, in words for the user.
// items: Map of item id -> display name.
function plan (job, items) {
  const step = (kind, name, ...args) => ({ kind, name, args: args.map(String) })
  const itemOf = () => {
    if (typeof job.item !== 'string' || !items.has(job.item)) throw new BadJob('Choose an item from the list.')
    return job.item
  }
  switch (job?.type) {
    case 'farm': {
      const item = itemOf()
      const label = items.get(item)
      if (job.endless) return { label: `Farm ${label} until stopped`, endless: true, steps: [step('work', 'farm', item)] }
      const count = whole(job.count, 'The amount', 1, 640)
      const steps = [{ kind: 'work', name: 'collect', args: [item, String(count)] }]
      if (job.then === 'give') {
        const to = playerName(job.player)
        return { label: `Farm ${count} ${label}, then give it to ${to}`, steps: [...steps, step('work', 'give', item, count, to)] }
      }
      if (job.then === 'chest') {
        const near = job.player ? playerName(job.player) : null
        if (near) steps.push(step('work', 'deposit', near))
        else steps.push({ kind: 'walk', name: 'goto', args: null }, step('work', 'deposit')) // null: back to where it began
        return { label: `Farm ${count} ${label}, then empty the bag into ${near ? `a chest near ${near}` : 'the chest by the starting point'}`, steps }
      }
      return { label: `Farm ${count} ${label}`, steps }
    }
    case 'protect': { const p = playerName(job.player); return { label: `Protect ${p}`, endless: true, steps: [step('stay', 'guard', p)] } }
    case 'follow': { const p = playerName(job.player); return { label: `Follow ${p}`, endless: true, steps: [step('stay', 'follow', p)] } }
    case 'come': { const p = playerName(job.player); return { label: `Go to ${p}`, steps: [step('walk', 'come', p)] } }
    case 'goto': {
      const x = whole(job.x, 'X', -3e7, 3e7)
      const z = whole(job.z, 'Z', -3e7, 3e7)
      const y = job.y === '' || job.y == null ? null : whole(job.y, 'The height', -64, 320)
      const at = y === null ? [x, z] : [x, y, z]
      return { label: `Go to ${at.join(', ')}`, steps: [step('walk', 'goto', ...at)] }
    }
    case 'gear': {
      if (!['iron', 'diamond'].includes(job.tier)) throw new BadJob('Choose iron or diamond.')
      return { label: `Make ${job.tier} gear`, steps: [step('work', 'gear', job.tier)] }
    }
    case 'give': {
      const to = playerName(job.player)
      if (job.item === 'gear') return { label: `Give spare gear to ${to}`, steps: [step('work', 'give', 'gear', 64, to)] }
      const item = itemOf()
      const count = whole(job.count, 'The amount', 1, 2304)
      return { label: `Give ${count} ${items.get(item)} to ${to}`, steps: [step('work', 'give', item, count, to)] }
    }
    case 'chest': {
      const near = job.player ? playerName(job.player) : null
      return { label: `Empty the bag into a chest ${near ? `near ${near}` : 'nearby'}`, steps: [near ? step('work', 'deposit', near) : step('work', 'deposit')] }
    }
    case 'surface': return { label: 'Dig up to the surface', steps: [step('work', 'surface')] }
    case 'spar': {
      const foe = playerName(job.player)
      if (!isBot(foe)) throw new BadJob('Bots only practise against other bots.')
      return { label: `Practice fight with ${foe}${job.friendly ? '' : ', to the death'}`, steps: [job.friendly ? step('duel', 'duel', foe, 'friendly') : step('duel', 'duel', foe)] }
    }
    default: throw new BadJob('Unknown job.')
  }
}

// The command for a step on this bot, or { cant } if it can't do it.
function commandFor (step, state) {
  const can = new Set(commandsOf(state))
  if (step.name === 'collect') {
    if (can.has('get')) return { name: 'get', args: step.args }
    const word = mineWord(step.args[0])
    if (word && can.has('mine')) return { name: 'mine', args: [word, step.args[1]] }
    return { cant: "This bot can't farm that item yet." }
  }
  if (!can.has(step.name)) return { cant: `This bot doesn't know how to "${step.name}".` }
  // "mine wood" brings back whichever logs were nearest.
  if (step.name === 'give' && isLog(step.args[0]) && !can.has('get')) return { name: 'give', args: ['wood', ...step.args.slice(1)] }
  return { name: step.name, args: step.args }
}

const cantDo = (job, state) => job.steps.map(s => commandFor(s, state).cant).find(Boolean) || null

// How many of an item it carries. Older bots only send display names.
function carrying (state, id, items) {
  const name = items.get(id)
  const wood = isLog(id) && !commandsOf(state).includes('get')
  const is = (i) => wood ? (i.id ? isLog(i.id) : /^(?!Stripped).* (Log|Stem)$/.test(i.name)) : i.id ? i.id === id : i.name === name
  return (state.items || []).reduce((n, i) => i && is(i) ? n + i.count : n, 0)
}

// ---- Reading a bot's state ----
// (Falls back to the wording older bots use.)
const jobLabel = (s) => s.job !== undefined ? s.job : /^Job: (.*)/.exec(s.order || '')?.[1] ?? null
const walking = (s) => s.walking !== undefined ? s.walking : /^Walking to /.test(s.task || '') || /^Then: walking to /.test(s.order || '')
const busyWith = (s) => jobLabel(s) || (s.duel ? `duel with ${s.duel}` : s.guarding || s.following ? `${s.guarding ? 'guarding' : 'following'} ${s.guarding || s.following}` : walking(s) ? 'walking somewhere' : null)

// The bot's answer to an order: carry on, try again later, or give up.
function readReply (reply) {
  const r = String(reply || '')
  if (/^(I can't (find|see) |Who should I give)/.test(r)) return { wait: 15000, why: r }
  if (/not ready|not in the game|^I need my map|^I don't know where I am/.test(r)) return { wait: 5000, why: r }
  if (/^(Usage|I only spar|I don't|I can't|Those coordinates)/.test(r)) return { fail: r }
  return {}
}

// Has the step ended? lines: the log since the order was given, oldest first,
// starting with our own order. run: { label, reply, sentAt, idle } for this step.
// Returns null while it goes on, or { result: done | failed | stopped | again, message }.
// Lines of chat start with "<name>", so nobody can fake these by typing them.
function outcome (step, run, state, lines, now = Date.now()) {
  // What a player makes the bot say is no news of its job.
  const repeated = (i) => i > 0 && /^Command from .*?: (?:[!#]\S+ +|\S)say\b/i.test(lines[i - 1].text)
  const text = lines.filter((l, i) => !repeated(i)).map(l => l.text.replace(/^\[says\] /, ''))
  const last = (re) => { for (let i = text.length - 1; i >= 0; i--) { const m = re.exec(text[i]); if (m) return m } return null }
  const others = text.filter(t => /^(Panel: |Command from )/.test(t) && !/^Panel: skill|: (?:[!#]\S+ +|\S)(help|pos|status|map|say|skill)\b/i.test(t)).slice(1)
  const overruled = { result: 'stopped', message: 'It was given another order from the game or its own page.' }
  const quietFor = (polls, then) => { run.idle = (run.idle || 0) + 1; return run.idle >= polls ? then : null }

  if (step.kind === 'work') {
    const label = jobLabel(state)
    if (label && (label === run.label || run.label == null)) { run.idle = 0; return null }
    const gaveUp = last(/^I had to give up on .*?: (.*)/)
    if (gaveUp) return { result: 'failed', message: gaveUp[1] }
    if (step.name === 'give') {
      const ok = last(/^(Here you go: .*)/)
      if (ok) return { result: 'done', message: ok[1] }
      const no = last(/^(I have no .*|I couldn't .*|I can't find you.*)/)
      if (no) return { result: 'failed', message: no[1] }
    }
    if (step.name === 'deposit') {
      const partly = last(/^(I put \d+ stacks in the chest, but .*)/)
      if (partly) return { result: 'failed', message: partly[1] }
    }
    const done = last(/^(Done: .*)/)
    if (done) return { result: 'done', message: done[1] }
    if (others.length) return overruled
    if (step.name === 'surface') return quietFor(2, { result: 'done', message: 'Finished digging.' })
    return quietFor(3, { result: 'failed', message: (run.label == null && run.reply) || "It stopped without saying why. The bot's log may tell." }) // never started: its answer says why
  }
  if (step.kind === 'walk') {
    if (last(/^Arrived at /)) return { result: 'done', message: 'Arrived.' }
    const stuck = last(/^(I'm stuck at .*)/)
    if (stuck) return { result: 'failed', message: stuck[1] }
    if (walking(state) && !others.length) { run.idle = 0; return null }
    if (others.length) return overruled
    return quietFor(3, last(/^Died /) ? { result: 'again', message: 'It died on the way.' } : { result: 'stopped', message: 'It stopped walking.' })
  }
  if (step.kind === 'duel') {
    if (last(/^Duel won /)) return { result: 'done', message: 'Won.' }
    if (last(/^(Died |I yield)/)) return { result: 'done', message: 'Lost.' }
    if (others.length) return overruled
    if (state.duel === undefined) return now - run.sentAt > 130000 ? { result: 'done', message: 'Time is up.' } : null
    if (state.duel) { run.idle = 0; return null }
    return quietFor(3, { result: 'done', message: 'The fight is over.' })
  }
  // stay
  if (others.length) return overruled
  if (state.following || state.guarding || jobLabel(state)) { run.idle = 0; return null }
  return quietFor(3, last(/^Died /) ? { result: 'again', message: 'It died and is going back.' } : { result: 'stopped', message: 'It stopped.' })
}

// ---- Warnings ----
const FOOD = /^(cooked_(beef|porkchop|mutton|chicken|salmon|rabbit|cod)|rabbit_stew|mushroom_stew|beetroot_soup|baked_potato|bread|apple|carrot|beef|porkchop|rabbit|mutton|cod|salmon|melon_slice|cookie|golden_carrot|pumpkin_pie|sweet_berries|glow_berries|beetroot|potato|dried_kelp|tropical_fish|golden_apple|enchanted_golden_apple)$/
const idOf = (i) => i.id || i.name.toLowerCase().replace(/ /g, '_').replace(/^(steak|raw_(?=beef|porkchop|rabbit|mutton|cod|salmon))/, (m) => m === 'steak' ? 'cooked_beef' : '')

function warnings (s) {
  if (!s.online) return []
  const out = []
  const bag = (s.items || []).filter(Boolean)
  if (/^Dead/.test(s.task)) return [{ level: 'bad', text: 'Dead, coming back' }]
  if (s.health <= 8) out.push({ level: 'bad', text: 'Low health' })
  if (s.hunger <= 6) out.push({ level: 'bad', text: 'Starving' })
  if (!bag.some(i => FOOD.test(idOf(i)))) out.push({ level: s.hunger <= 12 ? 'bad' : 'warn', text: 'No food' })
  // Worn out: what it wears, and the best of each kind of tool it carries.
  const left = (i) => (i.max - i.damage) / i.max
  const thin = (s.armour || []).filter(i => i?.max && left(i) < 0.15)
  if (thin.length) out.push({ level: 'warn', text: `${thin.length > 1 ? 'Armour' : thin[0].name} nearly worn out` })
  const best = new Map()
  for (const i of bag) {
    const kind = /(sword|pickaxe)$/.exec(idOf(i))?.[1]
    if (kind && i.max && (!best.has(kind) || i.max - i.damage > best.get(kind).max - best.get(kind).damage)) best.set(kind, i)
  }
  for (const i of best.values()) if (left(i) < 0.15) out.push({ level: 'warn', text: `${i.name} nearly worn out` })
  if (bag.length >= 36) out.push({ level: 'warn', text: 'Bag full' })
  return out
}

module.exports = {
  plan, commandFor, cantDo, carrying, busyWith, jobLabel, walking, readReply, outcome, warnings, commandsOf, mineWord, isBot, named, BOT_NAMES, BadJob,
  BUILT_IN, MOST_LISTENED, badName, badPlayer, botNames, changeListeners, listenedTo, listeners,
  startPanel
}
