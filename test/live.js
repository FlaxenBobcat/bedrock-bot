// Tries the bot on a real Bedrock server: node test/live.js --server <folder> [--bot <folder>] [--keep]
// See docs/live-test.md. Not part of "npm test", because it needs the server's program.
//
// The server folder is only read. The run uses a copy with a new world and its own ports.

const { spawn } = require('node:child_process')
const { parseArgs } = require('node:util')
const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')

const { values: opt } = parseArgs({
  options: {
    server: { type: 'string', default: process.env.BDS },
    bot: { type: 'string', default: path.join(__dirname, '..') },
    home: { type: 'string', default: path.join(os.homedir(), 'bedrock-bot-live') },
    seed: { type: 'string', default: '1' },
    food: { type: 'string' }, // only watch how much food an idle bot lays in, for this many seconds
    duels: { type: 'string' }, // only fight, in these styles: crystals,mace,carts,pearls
    rounds: { type: 'string', default: '1' }, // how often to fight in each style
    pairs: { type: 'string', default: '2' }, // how many of the fights go on at the same time
    tactics: { type: 'string', default: '{}' }, // changes to the settings for a duel to the death (when.oneDeath), for the first of each pair
    against: { type: 'string', default: '{}' }, // and for the other
    restart: { type: 'boolean', default: false }, // only the restart of the server
    keep: { type: 'boolean', default: false } // leave the server and the bots running until Ctrl+C
  }
})

const MARK = 'made-by-live-test.txt' // only a folder with this file in it is ever cleaned
const RUN_LIMIT = (opt.duels ? 120000 + 200000 * Math.ceil(opt.duels.split(',').length * opt.rounds / opt.pairs) : 240000) + (Number(opt.food) || 0) * 1000
const EXE = process.platform === 'win32' ? 'bedrock_server.exe' : 'bedrock_server'
const NAMES = ['TestBotWalk', 'TestBotMine', 'TestBotFood', 'TestBotDie'] // names the bot knows as its own kind
const RETRY = [10, 1, 10, 1] // seconds before rejoining: 10 is the usual, those with 1 go through the gate
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const began = Date.now()
const say = (text) => console.log(`[${((Date.now() - began) / 1000).toFixed(0).padStart(3)}s] ${text}`)
const children = new Set()
const results = []

async function until (what, seconds, look) {
  for (const end = Date.now() + seconds * 1000; ;) {
    const hit = await look()
    if (hit) return hit
    if (Date.now() > end) throw new Error(`${what}: not within ${seconds} s`)
    await sleep(200)
  }
}

// One check. A failure is noted and the rest goes on.
async function check (name, run) {
  const start = Date.now()
  let error = null
  let note = ''
  try { note = await run() || '' } catch (e) { error = e }
  results.push({ name, ok: !error })
  say(`${error ? 'FAIL' : 'pass'}  ${name} (${((Date.now() - start) / 1000).toFixed(1)} s)${error ? `: ${error.message}` : note && `: ${note}`}`)
  return !error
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

async function copyServer (base) {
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
    'max-players': 40,
    'view-distance': 10,
    'player-idle-timeout': 0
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

// A server takes connections a while before it has finished starting. This door in front of it opens at that very moment,
// so that the bots behind it always come too early.
function gate (port, to) {
  const g = { waiting: [], open: true }
  g.pass = (c) => { const s = net.connect(to, '127.0.0.1'); for (const [a, b] of [[c, s], [s, c]]) a.on('error', () => b.destroy()).pipe(b) }
  g.server = net.createServer((c) => { c.on('error', () => {}); if (g.open) g.pass(c); else g.waiting.push(c) }).listen(port, '127.0.0.1')
  g.unlock = () => { g.open = true; for (const c of g.waiting.splice(0)) g.pass(c) }
  return g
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

function startBot (name, folder, port, panelPort, settings, env = {}) {
  const home = path.join(folder, name)
  fs.mkdirSync(home)
  const config = { host: '127.0.0.1', port, version: '1.26.70', username: name, offline: true, autoRespawn: true, autoFood: false, commandPrefix: '!', panelPort, signInFolder: path.join(home, 'sign-in'), ...settings }
  const configure = (more) => fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ ...config, ...more }))
  configure()
  const b = start(process.execPath, [path.join(path.resolve(opt.bot), 'bot.js')], {
    cwd: home,
    env: { ...process.env, ...env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home }
  }, path.join(home, 'bot.log'))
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

// Loading this holds everything up for seconds, so it's done before the clocks run.
function library () {
  const folder = path.resolve(opt.bot)
  const { createClient } = require(require.resolve('bedrock-protocol', { paths: [folder] }))
  require(require.resolve('minecraft-data', { paths: [folder] }))('bedrock_1.26.70').protocol // eslint-disable-line no-unused-expressions
  return { createClient, useHttpSignalling: require(path.join(folder, 'http-signalling.js')).useHttpSignalling }
}

// Somebody who only joins and types, for trying out orders in chat.
async function joinPlayer (name, port) {
  const { createClient, useHttpSignalling } = library()
  const client = createClient({ host: '127.0.0.1', port, username: name, offline: true, version: '1.26.70', transport: 'nethernet', skipPing: true, nethernet: { networkId: 1n }, connectTimeout: 15000 })
  let spawned = false
  let error = null
  client.on('error', (e) => { error = e })
  client.on('spawn', () => {
    client.queue('serverbound_loading_screen', { type: 1 })
    client.queue('serverbound_loading_screen', { type: 2 })
    spawned = true
  })
  useHttpSignalling(client)
  await until(`${name} joining`, 30, () => { if (error) throw error; return spawned })
  return {
    name,
    type: (message) => client.queue('text', { needs_translation: false, category: 'authored', chat: 'chat', whisper: 'whisper', announcement: 'announcement', type: 'chat', source_name: name, message, xuid: '', platform_chat_id: '', has_filtered_message: false, filtered_message: '' }),
    leave: () => client.disconnect()
  }
}

// ---- What is tried ----

const apart = (a, b) => Math.hypot(a.x - b.x, a.z - b.z)

// The bot and the server have to agree on where it is.
async function agree (server, bot, within = 1.5) {
  let gap
  await until('the bot and the server agreeing on the place', 10, async () => {
    const [there, { position }] = await Promise.all([server.where(bot.name), bot.state()])
    gap = Math.max(apart(there, { x: position.x + 0.5, z: position.z + 0.5 }), Math.abs(there.y - position.y))
    return gap <= within
  }).catch((e) => { throw new Error(`${e.message} (${gap?.toFixed(1)} blocks apart)`) })
}

async function seesGround (bot) {
  const reply = await bot.ask('map', /Mapped \d+ chunks.*/)
  return !/Mapped 0 |unknown/.test(reply) && reply
}

async function walking (server, bot) {
  await check('reads the map', async () => {
    const reply = await until('the map', 20, () => seesGround(bot))
    await agree(server, bot)
    return reply
  })
  await check('walks to a place', async () => {
    const from = await server.where(bot.name)
    const to = { x: Math.floor(from.x) + 12, z: Math.floor(from.z) + 6 }
    await bot.order('goto', String(to.x), String(to.z))
    await until('arriving, as the server sees it', 45, async () => apart(await server.where(bot.name), { x: to.x + 0.5, z: to.z + 0.5 }) < 2)
    await agree(server, bot)
    return `${apart(from, to).toFixed(0)} blocks`
  })
}

async function mining (server, bot) {
  await check('mines wood', async () => {
    await bot.order('mine', 'wood', '3')
    await until('3 logs in its bag', 75, async () => await bot.has(/_(log|stem)$/) >= 3)
  })
  await check('crafts a pickaxe', async () => {
    const reply = await bot.order('get', 'wooden_pickaxe')
    await until(`a pickaxe (it said: ${reply})`, 60, () => bot.has(/^wooden_pickaxe$/))
    await server.ask(`testfor @a[name=${bot.name},hasitem={item=wooden_pickaxe}]`, /Found/)
  })
}

async function eating (server, bot) {
  await check('eats when hungry', async () => {
    await server.ask(`give ${bot.name} cooked_beef 8`, /Gave|given/i)
    await until('the food in its bag', 10, () => bot.has(/^cooked_beef$/))
    server.tell(`effect ${bot.name} hunger 20 255 true`)
    const low = await until('getting hungry', 30, async () => { const { hunger } = await bot.state(); return hunger < 15 && { hunger } })
    server.tell(`effect ${bot.name} clear`)
    await until('a meal', 30, async () => await bot.has(/^cooked_beef$/) < 8 && (await bot.state()).hunger > low.hunger)
  })
}

async function dying (server, bot) {
  await check('respawns after dying', async () => {
    await server.ask(`kill ${bot.name}`, /Killed/)
    await until('noticing its death', 10, () => /Died \(/.test(bot.log))
    await until('being alive again', 20, async () => { const s = await bot.state(); return s.health > 0 && !/^Dead/.test(s.task) })
    await agree(server, bot)
    const from = await server.where(bot.name)
    await bot.order('goto', '~3', '~0')
    await until('walking after the respawn, as the server sees it', 20, async () => apart(await server.where(bot.name), from) > 1.5)
  })
  await check('goes to the Nether and back', async () => {
    for (const [name, id] of [['nether', 1], ['overworld', 0]]) {
      await server.ask(`execute in ${name} run tp ${bot.name} 0 ${id ? 129 : 200} 0`, /Teleported/)
      await until(`being in the ${name}`, 20, async () => (await server.where(bot.name)).dimension === id)
      if (id) await until('the map there', 20, () => seesGround(bot))
      await agree(server, bot)
    }
  })
}

// Bots that have a list of who may give orders in chat have to keep to it. Older ones obey everyone.
async function chatting (food, port) {
  let people = []
  await check('takes orders in chat', async () => {
    people = await Promise.all(['TestPlayer', 'TestStranger'].map(n => joinPlayer(n, port)))
    const [player, other] = people
    const hasList = ['orders.js', 'names.js'].map(f => path.join(path.resolve(opt.bot), f)).some(f => fs.existsSync(f) && require(f).listeners) // names.js: in older branches
    const obeys = async (from) => {
      const start = food.log.length
      from.type('!pos')
      await until(`hearing ${from.name}`, 10, () => food.log.includes(`<${from.name}> !pos`, start))
      await sleep(1000)
      return food.log.includes(`Command from ${from.name}`, start)
    }
    const listed = await obeys(player)
    const stranger = await obeys(other)
    if (!listed) throw new Error('ignored a player on its list')
    if (!hasList) return `no list, so it obeys ${stranger ? 'anyone' : 'some'}`
    if (stranger) throw new Error('obeyed a player who is not on its list')
    food.configure({ listenTo: ['TestStranger'] })
    await sleep(2500)
    if (!await obeys(other)) throw new Error('ignored a player added while it was playing')
    if (await obeys(player)) throw new Error('obeyed a player taken off while it was playing')
    return 'only from players on its list, also after changing the list'
  })
  for (const p of people) p.leave()
}

// How much food a bot with nothing to do lays in, with animals around it.
async function stocking (server, bot) {
  await check('lays in food', async () => {
    const at = await server.where(bot.name)
    for (const [animal, n] of [['cow', 8], ['sheep', 6], ['pig', 6], ['chicken', 6]]) {
      for (let i = 0; i < n; i++) server.tell(`execute as ${bot.name} at @s run summon ${animal} ~${8 + i % 4 * 2} ~2 ~${(i >> 2) * 3 - 4}`)
    }
    say(`Animals put down near ${Math.round(at.x)}, ${Math.round(at.z)}; watching for ${opt.food} s`)
    const { FOOD, RAW } = { FOOD: { cooked_beef: 8, cooked_porkchop: 8, cooked_mutton: 6, cooked_chicken: 6, cooked_rabbit: 5, bread: 5, apple: 4, baked_potato: 5, carrot: 3 }, RAW: /^(beef|porkchop|mutton|chicken|rabbit)$/ }
    let points = 0
    let raw = 0
    for (const end = Date.now() + opt.food * 1000; Date.now() < end; await sleep(30000)) {
      const s = await bot.state()
      const items = s.items.filter(Boolean)
      points = items.reduce((n, i) => n + (FOOD[i.id] || 0) * i.count, 0)
      raw = items.filter(i => RAW.test(i.id)).reduce((n, i) => n + i.count, 0)
      say(`  ${points} food points ready to eat, ${raw} raw meat, hunger ${s.hunger}, health ${s.health}, ${s.task}`)
    }
    if (!points) throw new Error('nothing to eat in its bag at the end')
    return `${points} food points, ${(points / 20).toFixed(1)} full hunger bars`
  })
}

// What the special ways of fighting need, and what has to have happened for one to count as used (survival.stats.used).
const STYLES = {
  crystals: { kit: { obsidian: 64, end_crystal: 64 }, used: ['obsidian', 'crystal', 'blast'] },
  carts: { kit: { rail: 32, tnt_minecart: 6, arrow: 64 }, flame: true, used: ['rail', 'cart', 'cart shot', 'cart blown'] },
  mace: { kit: { mace: 1, wind_charge: 64 }, used: ['launch', 'smash'] },
  pearls: { kit: { ender_pearl: 16, bow: 1, arrow: 32 }, used: ['pearl'] }
}

// Two bots with the same things in a walled place in the air. Each pair has a place of its own.
const fights = [] // { style, end, seconds, used }, end as the first of the pair sees it
async function dueling (server, pair, style, x) {
  const { kit, flame } = STYLES[style]
  await check(`fights with ${style}`, async () => {
    const at = pair.map((b, i) => ({ x, z: 1000 + i * 16 }))
    // A stone floor in a box of bedrock, or they blow a hole in it, or knock each other off.
    // The first try may be too early: whoever died has to be back, and the place loaded.
    await until('the floor', 40, async () => {
      for (const [i, b] of pair.entries()) {
        server.tell(`clear ${b.name}`)
        server.tell(`effect ${b.name} resistance 30 255 true`)
        server.tell(`tp ${b.name} ${at[i].x} 151 ${at[i].z}`)
      }
      await sleep(1000)
      const from = server.log.length
      server.tell(`fill ${x - 20} 145 988 ${x + 20} 158 1028 bedrock`)
      server.tell(`fill ${x - 19} 146 989 ${x + 19} 149 1027 stone`)
      server.tell(`fill ${x - 19} 150 989 ${x + 19} 158 1027 air`)
      await sleep(700)
      return (server.log.slice(from).match(/[1-9]\d* blocks filled/g) || []).length === 3
    })
    for (const [i, b] of pair.entries()) {
      server.tell(`tp ${b.name} ${at[i].x} 150 ${at[i].z}`)
      for (const [slot, piece] of [['head', 'helmet'], ['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots']]) server.tell(`replaceitem entity ${b.name} slot.armor.${slot} 0 diamond_${piece}`)
      // (it only enchants what's in the hand, so the bow comes first)
      if (flame) {
        let slot = -1
        await until('the bow enchanted', 20, () => {
          if (slot >= 0) server.tell(`replaceitem entity ${b.name} slot.hotbar ${slot} air`)
          slot = (slot + 1) % 9 // whichever it holds
          server.tell(`replaceitem entity ${b.name} slot.hotbar ${slot} bow`)
          return server.ask(`enchant ${b.name} flame 1`, /Enchanting succeeded for (\S+)/i, 0.6).then(m => m[1] === b.name, () => null)
        })
      }
      for (const [item, n] of Object.entries({ diamond_sword: 1, shield: 1, golden_apple: 8, totem_of_undying: 3, ...kit })) {
        if (/totem|shield|sword|cart|mace/.test(item)) for (let k = 0; k < n; k++) server.tell(`give ${b.name} ${item} 1`)
        else server.tell(`give ${b.name} ${item} ${n}`)
      }
    }
    await until('their things', 15, async () => (await Promise.all(pair.map(b => b.has(new RegExp(`^(${Object.keys(kit).join('|')})$`))))).every(n => n > 0))
    await Promise.all(pair.map(b => until('the map there', 15, () => seesGround(b))))
    await sleep(3000) // to put on the shield, and to sort the hotbar
    for (const b of pair) server.tell(`effect ${b.name} clear`)
    const from = pair.map(b => b.log.length)
    const start = Date.now()
    await Promise.all(pair.map((b, i) => b.order('duel', pair[1 - i].name)))
    const result = b => /RESULT (\{.*\})/.exec(b.log.slice(from[pair.indexOf(b)]))
    await until('the end of the duel', 160, () => pair.every(b => result(b)))
    const [mine, theirs] = pair.map(b => JSON.parse(result(b)[1]))
    const total = {}
    for (const r of [mine, theirs]) for (const [k, n] of Object.entries(r.used || {})) total[k] = (total[k] || 0) + n
    const end = mine.end === theirs.end ? mine.end === 'lost' ? 'both died' : mine.end : mine.end === 'won' || theirs.end === 'lost' ? 'won' : 'lost'
    fights.push({ style, end, seconds: (Date.now() - start) / 1000, used: total })
    return `${end}, ${JSON.stringify(total)}`
  })
}

// All the fights, several at a time, each pair with a place of its own.
async function duels (server, bots) {
  const todo = Array.from({ length: Number(opt.rounds) }, () => opt.duels.split(',')).flat()
  const cores = () => os.cpus().reduce(([idle, all], { times }) => [idle + times.idle, all + Object.values(times).reduce((a, b) => a + b)], [0, 0])
  const [idle, all] = cores()
  await Promise.all(Array.from({ length: bots.length / 2 }, async (_, n) => {
    // (three places in turn: what lies about from one round isn't there in the next)
    for (let i = 0; todo.length; i++) await dueling(server, bots.slice(n * 2, n * 2 + 2), todo.shift(), 1000 + n * 200 + i % 3 * 60)
  }))
  const [idle2, all2] = cores()
  for (const style of new Set(fights.map(f => f.style))) {
    const mine = fights.filter(f => f.style === style)
    const n = end => mine.filter(f => f.end === end).length
    say(`${style}: ${n('won')} won, ${n('lost')} lost, ${n('both died')} both died, ${n('time is up')} out of time, of ${mine.length}; ${(mine.reduce((a, f) => a + f.seconds, 0) / mine.length).toFixed(0)} s each`)
    if (opt.against === '{}') {
      await check(`used its ${style}`, async () => {
        const missing = STYLES[style].used.filter(u => !mine.some(f => f.used[u]))
        if (missing.length) throw new Error(`never did: ${missing.join(', ')}`)
      })
    }
  }
  say(`The PC was ${(100 - 100 * (idle2 - idle) / (all2 - all)).toFixed(0)}% busy`)
}

async function main () {
  if (!opt.server || !fs.existsSync(path.join(opt.server, EXE))) throw new Error(`Say where the server is: --server <folder with ${EXE}>, or set BDS`)
  const odd = (opt.duels || '').split(',').filter(s => s && !STYLES[s])
  if (odd.length || opt.duels === '') throw new Error(`--duels takes one or more of ${Object.keys(STYLES).join(',')}`)
  if (!fs.existsSync(path.join(opt.bot, 'bot.js'))) throw new Error(`No bot.js in ${opt.bot}`)
  const { base, lock } = await claimPorts()
  const folder = await copyServer(base)
  const logs = path.join(path.resolve(opt.home), 'logs', `${new Date().toISOString().replace(/[:.]/g, '-')}-${base}`)
  fs.mkdirSync(logs, { recursive: true })
  say(`Bot: ${path.resolve(opt.bot)}`)
  say(`Server: ${folder}, port ${base}. Logs: ${logs}`)

  let server = await startServer(folder, path.join(logs, 'server.log'))
  say(`The server runs (${/Version:? ([\d.]+)/.exec(server.log)?.[1] ?? 'version unknown'})`)
  for (const rule of ['gamerule domobspawning false', 'gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'gamerule keepinventory true', 'gamerule spawnradius 3', 'time set day']) server.tell(rule)

  library()
  const door = gate(base + 6, base)
  const settings = opt.duels && JSON.parse(fs.readFileSync(path.join(opt.bot, 'combat-settings.json'), 'utf8')).when
  const sided = more => ({ BOT_TACTICS: JSON.stringify({ when: { ...settings, oneDeath: { ...settings.oneDeath, ...JSON.parse(more) } } }) })
  const bots = opt.duels
    ? Array.from({ length: opt.pairs * 2 }, (_, i) => startBot(`TestBot${(i >> 1) + 1}${'AB'[i % 2]}`, logs, base, 19200 + (base - 19150) * 4 + i, { reconnectSeconds: 10 }, sided(i % 2 ? opt.against : opt.tactics)))
    : (opt.food ? NAMES.slice(0, 1) : NAMES).map((name, i) => startBot(name, logs, RETRY[i] === 10 ? base : base + 6, base + 2 + i, { reconnectSeconds: RETRY[i], listenTo: ['TestPlayer'], autoFood: !!opt.food, joinSeconds: 15 }))
  const joined = await check('connects and spawns', async () => {
    await until('all bots spawning', opt.duels ? 120 : 45, () => {
      const lost = bots.find(b => b.exit !== undefined)
      if (lost) throw new Error(`${lost.name} ended (${lost.exit}): ${lost.log.slice(-800)}`)
      return bots.every(b => b.spawns() > 0)
    })
    await until('health and inventory', 15, async () => (await Promise.all(bots.map(b => b.state()))).every(s => s.online && s.health > 0))
    return `${bots.length} bots`
  })

  if (joined && opt.food) await stocking(server, bots[0])
  else if (joined && opt.duels) await duels(server, bots)
  else if (joined) {
    const [walk, mine, food, die] = bots
    if (!opt.restart) await Promise.all([
      walking(server, walk),
      mining(server, mine),
      eating(server, food).then(() => chatting(food, base)),
      dying(server, die)
    ])
    if (opt.keep) {
      say(`Left running. Join 127.0.0.1, port ${base}. Ctrl+C ends it.`)
      clearTimeout(limit)
      await new Promise(() => {})
    }
    const before = bots.map(b => b.spawns())
    door.open = false
    await stopServer(server)
    server = await startServer(folder, path.join(logs, 'server.log'), door.unlock)
    await Promise.all([true, false].map(usual => check(usual ? 'rejoins after a server restart' : 'rejoins if it tried while the server was still starting', async () => {
      const some = bots.filter((b, i) => (RETRY[i] === 10) === usual)
      await until('spawning again', 40, () => some.every(b => b.spawns() > before[bots.indexOf(b)]))
      await Promise.all(some.map(b => agree(server, b)))
      if (!usual) return `${some.filter(b => b.log.includes('Joining timed out')).length} of ${some.length} got no answer at first`
    })))
  }
  const inside = joined ? (await Promise.all(bots.map(async b => b.exit === undefined && (await b.state()).online && b))).filter(Boolean) : []
  await check('leaves cleanly', async () => {
    for (const b of bots) if (b.exit === undefined) b.leave()
    await until('the bots ending', 15, () => bots.every(b => b.exit !== undefined))
    const bad = bots.filter(b => b.exit !== 0)
    if (bad.length) throw new Error(bad.map(b => `${b.name} ended with ${b.exit}`).join(', '))
    await until('the server seeing them go', 10, () => inside.every(b => new RegExp(`Player disconnected: ${b.name}`).test(server.log)))
  })
  await check('no errors in the logs', async () => {
    const bad = bots.flatMap((b, i) => b.log.split(/\r?\n/).filter(l => /Error|Kicked|Unhandled/.test(l) && !/fetch failed|ECONNREFUSED|host_disconnected/.test(l) && !(RETRY[i] !== 10 && /Joining timed out/.test(l))).map(l => `${b.name} ${l}`))
    if (bad.length) throw new Error(`${bad.length} lines, such as:\n  ${bad.slice(0, 5).join('\n  ')}`)
  })
  await stopServer(server)
  lock.close()
  door.server.close()
  const failed = results.filter(r => !r.ok)
  say(failed.length ? `${failed.length} of ${results.length} failed: ${failed.map(r => r.name).join(', ')}` : `All ${results.length} passed`)
  process.exitCode = failed.length ? 1 : 0
}

// Whatever happens, nothing we started stays behind.
process.on('exit', () => { for (const c of children) c.kill() })
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(130))
const limit = setTimeout(() => { say(`Not done after ${RUN_LIMIT / 1000} s, giving up`); process.exit(2) }, RUN_LIMIT)
main().then(() => clearTimeout(limit), (e) => { say(e.stack); process.exit(2) })
