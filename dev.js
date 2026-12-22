// Tools for whoever works on the bots. None of this is in the Windows program.
//   node dev.js arena [bots] [minutes] [apples]
//   node dev.js guards <player> [how many]
//   node dev.js trips [--port 8431] [--limit 60] 174,380 230,380 ...
//   node dev.js cmd [order args...] [--wait regex seconds]
//   node dev.js spar [tune|against ...]     see "Fights without a server" below
//   node dev.js bench                        the table of what the bench order measured

const { EventEmitter } = require('events')
const { spawn } = require('child_process')
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')
const { Survival, TACTICS } = require('./survival')
const { kindOf } = require('./world')
const { Body } = require('./mover')
const { Pathfinder } = require('./router')

// Gladiator arena, just for fun: node dev.js arena [bots] [minutes] [apples]
//
// Starts the server itself (close yours first, and stop HelperBot), builds a
// glass arena in the sky, gives every bot enchanted netherite and golden
// apples, then sends bigger and tougher waves until nobody is left.
// Create a file named ARENA_STOP to end early. Afterwards it removes the arena,
// puts the world rules and settings back, and stops the server.
function arena (args) {
  const SERVER = process.env.BDS || 'D:/Chrome Download/bedrock-server-1.26.71.1'
  const COUNT = Number(args[0]) || 12
  const MINUTES = Number(args[1]) || 12
  const NAMES = ['Maximus', 'Spartacus', 'Brutus', 'Nero', 'Titus', 'Cassius', 'Flavius', 'Commodus', 'Crixus', 'Magnus',
    'Octavius', 'Remus', 'Romulus', 'Felix', 'Draco', 'Atticus', 'Lucius', 'Marcus', 'Cato', 'Quintus']
  const APPLES = Number(args[2]) || 5 // enchanted golden apples each
  const MAX_MOBS = 60 // alive at once

  // Arena: centre, floor height and half width.
  const C = { x: -126, y: 150, z: -54, r: 14 }
  const box = (x1, y1, z1, x2, y2, z2) => `${C.x + x1} ${C.y + y1} ${C.z + z1} ${C.x + x2} ${C.y + y2} ${C.z + z2}`
  const MOBS = `@e[family=monster,x=${C.x},y=${C.y + 1},z=${C.z},r=30]`

  const dir = path.join(__dirname, 'arena')
  const stopFile = path.join(__dirname, 'ARENA_STOP')
  const logFile = path.join(__dirname, 'arena.log')
  const sleep = (s) => new Promise(resolve => setTimeout(resolve, s * 1000))
  const start = Date.now()
  fs.mkdirSync(dir, { recursive: true })
  fs.writeFileSync(logFile, '')
  function log (text) {
    const line = `[${((Date.now() - start) / 1000).toFixed(0).padStart(4)}s] ${text}`
    console.log(line)
    fs.appendFileSync(logFile, line + '\n')
  }

  // ---- Server ----
  const props = path.join(SERVER, 'server.properties')
  const originalProps = fs.readFileSync(props, 'utf8')
  let server
  let serverText = ''
  const cmd = (...lines) => server.stdin.write(lines.join('\n') + '\n')

  async function waitFor (pattern, seconds, from = 0) {
    for (let i = 0; i < seconds * 10; i++) {
      const match = pattern.exec(serverText.slice(from))
      if (match) return match
      await sleep(0.1)
    }
    return null
  }

  async function ask (command, pattern) {
    const from = serverText.length
    cmd(command)
    return waitFor(pattern, 3, from)
  }

  async function countMobs () {
    const reply = await ask(`testfor ${MOBS}`, /(Found (.*)|No targets matched selector)\r?\n/)
    return reply?.[2] ? reply[2].split(', ').length : 0
  }

  // ---- Gladiators ----
  const bots = []
  function launch (name) {
    const home = path.join(dir, name)
    fs.mkdirSync(home, { recursive: true })
    for (const f of ['STOP', 'CMD']) fs.rmSync(path.join(home, f), { force: true })
    const config = { host: '127.0.0.1', port: 19132, username: name, offline: true, reconnectSeconds: 0, autoRespawn: true, commandPrefix: '#', panelPort: false }
    fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify(config))
    const out = fs.createWriteStream(path.join(home, 'bot.log'))
    const bot = { name, home, spawned: false, fighting: false, diedAt: null, gapples: 0, fights: 0 }
    bot.process = spawn(process.execPath, process.env.PROFILE && !bots.length ? ['--cpu-prof', `--cpu-prof-dir=${process.env.PROFILE}`, 'bot.js'] : ['bot.js'], {
      cwd: __dirname,
      env: { ...process.env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home }
    })
    const read = (data) => {
      out.write(data)
      for (const line of String(data).split(/\r?\n/)) {
        if (/Spawned\./.test(line)) bot.spawned = true
        if (!bot.fighting || bot.diedAt) continue
        if (/Ate enchanted_golden_apple/.test(line)) bot.gapples++
        if (/Fighting a /.test(line)) bot.fights++
        const died = /Died \((.*)\)/.exec(line)
        if (died || /^.*Disconnected\./.test(line)) fell(bot, died ? died[1].replace('death.attack.', '') : 'disconnected')
      }
    }
    bot.process.stdout.on('data', read)
    bot.process.stderr.on('data', read)
    bot.process.on('exit', () => { if (bot.fighting && !bot.diedAt) fell(bot, 'crashed') })
    bots.push(bot)
  }

  let fightStart = 0
  let wave = 0
  const leave = (bot) => fs.writeFileSync(path.join(bot.home, 'STOP'), '')
  const alive = () => bots.filter(b => b.fighting && !b.diedAt)
  function fell (bot, cause) {
    bot.diedAt = Date.now()
    bot.cause = cause
    bot.wave = wave
    log(`${bot.name} fell in wave ${wave} after ${Math.round((bot.diedAt - fightStart) / 1000)}s (${cause}). ${alive().length} left`)
    cmd(`say ${bot.name} has fallen! ${alive().length} left standing.`)
    setTimeout(() => leave(bot), 4000) // after it has respawned, so it isn't saved as dead
  }

  // ---- The show ----
  function mobsFor (n) {
    const kinds = ['zombie', 'zombie', 'zombie']
    if (n >= 3) kinds.push('husk', 'skeleton')
    if (n >= 5) kinds.push('spider', 'creeper')
    if (n >= 8) kinds.push('vindicator', 'wither_skeleton')
    if (n >= 12) kinds.push('vindicator', 'ravager')
    return kinds
  }

  function seat (who) {
    cmd(`tp ${who} ${C.x} ${C.y + 7} ${C.z}`, `effect ${who} night_vision 1200 0 true`)
  }

  async function run () {
    const set = (text, key, value) => text.replace(new RegExp(`^${key}=.*$`, 'm'), `${key}=${value}`)
    fs.writeFileSync(props, set(set(originalProps, 'max-players', COUNT + 8), 'allow-cheats', 'true'))
    server = spawn(path.join(SERVER, 'bedrock_server.exe'), [], { cwd: SERVER })
    for (const s of [server.stdout, server.stderr]) {
      s.on('data', d => {
        serverText += d
        // Latecomers go straight to the roof.
        const late = /Player Spawned: (.+?) xuid/.exec(String(d))?.[1]
        if (late && fightStart && !bots.some(b => b.name === late)) seat(`"${late}"`)
      })
    }
    server.on('exit', () => log('Server stopped'))
    if (!await waitFor(/Server started/, 60)) throw new Error('The server did not start')
    log('Server up. You can join now.')

    for (const name of NAMES.slice(0, COUNT)) { launch(name); await sleep(1.5) }
    for (let i = 0; i < 60 && bots.some(b => !b.spawned); i++) await sleep(0.5)
    const ready = bots.filter(b => b.spawned)
    log(`${ready.length} of ${COUNT} gladiators joined`)
    if (!ready.length) throw new Error('No bots joined')

    // Keep the arena loaded even when nobody is near it, or the clean-up at the
    // end can't reach it.
    cmd('tickingarea remove arena', `tickingarea add circle ${C.x} ${C.y} ${C.z} 2 arena true`)
    await sleep(2)
    cmd(`kill ${MOBS}`)
    cmd('gamerule domobspawning false', 'gamerule domobloot false', 'gamerule mobgriefing false', 'gamerule dodaylightcycle false', 'time set midnight',
      `fill ${box(-C.r - 1, 0, -C.r - 1, C.r + 1, 6, C.r + 1)} glass hollow`,
      `fill ${box(-C.r, 0, -C.r, C.r, 0, C.r)} stone`,
      `fill ${box(-C.r - 1, 7, -C.r - 1, C.r + 1, 7, C.r + 1)} oak_fence`,
      `fill ${box(-C.r, 7, -C.r, C.r, 7, C.r)} air`)
    for (const x of [-9, 0, 9]) for (const z of [-9, 0, 9]) cmd(`setblock ${C.x + x} ${C.y} ${C.z + z} sea_lantern`)
    ready.forEach((b, i) => {
      const a = i / ready.length * 2 * Math.PI
      cmd(`tag ${b.name} add glad`, `tp ${b.name} ${C.x + Math.round(4 * Math.cos(a))} ${C.y + 1} ${C.z + Math.round(4 * Math.sin(a))}`)
    })
    // Anyone else online gets the best seats: standing on the glass roof.
    seat('@a[tag=!glad]')
    await sleep(2)

    // Enchanting only works on a held item, so hand over one piece at a time;
    // each bot puts its armour on by itself.
    cmd('clear @a[tag=glad]')
    await sleep(1)
    const armour = { netherite_helmet: 'head', netherite_chestplate: 'chest', netherite_leggings: 'legs', netherite_boots: 'feet' }
    const wearing = async (item) => {
      const reply = await ask(`testfor @a[tag=glad,hasitem={item=${item},location=slot.armor.${armour[item]}}]`, /(Found (.*)|No targets.*)\r?\n/)
      return reply?.[2]?.split(', ') || []
    }
    for (const item in armour) {
      // Hand out spares until everyone has it on.
      for (let round = 0; round < 4; round++) {
        const missing = `@a[tag=glad,hasitem={item=${item},location=slot.armor.${armour[item]},quantity=0}]`
        cmd(`replaceitem entity ${missing} slot.weapon.mainhand 0 ${item}`, `enchant ${missing} protection 4`)
        await sleep(2)
        if ((await wearing(item)).length >= ready.length) break
      }
    }
    cmd('replaceitem entity @a[tag=glad] slot.weapon.mainhand 0 netherite_sword', 'enchant @a[tag=glad] sharpness 5')
    await sleep(1)
    cmd(`give @a[tag=glad] enchanted_golden_apple ${APPLES}`, 'give @a[tag=glad] cooked_beef 32', 'effect @a[tag=glad] instant_health 1 5 true')
    for (const item in armour) log(`${(await wearing(item)).length} of ${ready.length} wearing ${item}`)
    cmd('title @a title Fight!')

    fightStart = Date.now()
    for (const b of ready) b.fighting = true
    let spawned = 0
    let mobs = 0
    let lastWave = 0
    while (alive().length && Date.now() - fightStart < MINUTES * 60000 && !fs.existsSync(stopFile)) {
      mobs = await countMobs()
      const size = Math.min(MAX_MOBS, 10 + wave * 4)
      if (!wave || mobs <= size / 4 || Date.now() - lastWave > 25000) {
        wave++
        lastWave = Date.now()
        const kinds = mobsFor(wave)
        const add = Math.min(MAX_MOBS, 10 + wave * 4) - mobs
        for (let i = 0; i < add; i++) {
          // Around the edge, so nobody gets one on the head.
          const side = Math.random() < 0.5
          const edge = (C.r - 1) * (Math.random() < 0.5 ? -1 : 1)
          const along = Math.round((Math.random() * 2 - 1) * (C.r - 1))
          const kind = kinds[Math.floor(Math.random() * kinds.length)]
          cmd(`summon ${kind} ${C.x + (side ? edge : along)} ${C.y + 1} ${C.z + (side ? along : edge)}`)
        }
        spawned += Math.max(add, 0)
        const strength = Math.floor(wave / 3)
        if (strength) cmd(`effect ${MOBS} strength 600 ${Math.min(strength - 1, 9)} true`)
        cmd(`title @a actionbar Wave ${wave}: ${alive().length} gladiators left`)
        log(`Wave ${wave}: ${Math.max(add, 0)} new mobs (${mobs} still up)${strength ? `, strength ${strength}` : ''}, ${alive().length} gladiators left`)
      }
      await sleep(1.5)
    }
    const fought = Math.round((Date.now() - fightStart) / 1000)
    mobs = await countMobs()

    // ---- Results ----
    const survivors = alive().map(b => b.name)
    log(`Finished after ${fought}s: wave ${wave}, ${spawned} mobs sent in, about ${Math.max(spawned - mobs, 0)} killed`)
    log(survivors.length ? `Still standing: ${survivors.join(', ')}` : 'Nobody survived')
    const ranking = [...ready].sort((a, b) => (b.diedAt || Infinity) - (a.diedAt || Infinity))
    ranking.forEach((b, i) => log(`${String(i + 1).padStart(2)}. ${b.name}: ${b.diedAt ? `${Math.round((b.diedAt - fightStart) / 1000)}s, wave ${b.wave}, ${b.cause}` : 'survived'}, ${b.gapples} golden apples eaten`))
    cmd(`say The champion is ${ranking[0].name}! Wave ${wave}, ${fought} seconds.`, `title @a title ${ranking[0].name} wins!`)
    await sleep(8)
  }

  async function cleanUp () {
    for (const b of bots) if (b.process.exitCode === null) { b.fighting = false; leave(b) }
    if (server && server.exitCode === null) {
      cmd('tp @a -125 69 -53', `kill ${MOBS}`, 'gamerule domobspawning true', 'gamerule domobloot true', 'gamerule mobgriefing true', 'gamerule dodaylightcycle true', 'time set day',
        `fill ${box(-C.r - 1, 0, -C.r - 1, C.r + 1, 7, C.r + 1)} air`)
      await sleep(2)
      const left = await countMobs()
      const gone = await ask(`testforblock ${C.x + 1} ${C.y} ${C.z + 1} air`, /Successfully found|did not match|outside of the world|Cannot/i)
      log(`Clean-up: ${left} mobs left, arena ${/Success/i.test(gone?.[0] || '') ? 'removed' : 'NOT removed'}`)
      cmd('tickingarea remove arena')
      await sleep(2)
      for (const b of bots) if (b.process.exitCode === null) b.process.kill()
      cmd('say Arena closed. The server is stopping.', 'stop')
      for (let i = 0; i < 100 && server.exitCode === null; i++) await sleep(0.1)
    }
    // Put the settings back, keeping cheats as they were.
    fs.writeFileSync(props, originalProps)
    fs.rmSync(stopFile, { force: true })
  }

  fs.rmSync(stopFile, { force: true })
  run().catch(e => log(`Error: ${e.message}`)).then(cleanUp).then(() => process.exit())
}

// Bodyguards: node dev.js guards <player> [how many]
//
// Starts extra bots on the server in config.json, each with its own control
// panel, and has them guard a player. They make themselves iron gear first.
// Create a file named GUARDS_STOP to send them home.
function guards (args) {
  const player = args[0]
  const count = Math.min(Number(args[1]) || 3, 8)
  if (!player) { console.log('Usage: node dev.js guards <player> [how many]'); process.exit(1) }

  const NAMES = ['GuardOne', 'GuardTwo', 'GuardThree', 'GuardFour', 'GuardFive', 'GuardSix', 'GuardSeven', 'GuardEight']
  const base = require('./config.json')
  const stopFile = path.join(__dirname, 'GUARDS_STOP')
  fs.rmSync(stopFile, { force: true })
  const guards = []

  function launch (name, i) {
    const home = path.join(__dirname, 'guards', name)
    fs.mkdirSync(home, { recursive: true })
    for (const f of ['STOP', 'CMD']) fs.rmSync(path.join(home, f), { force: true })
    // "#" instead of "!", so orders to HelperBot aren't obeyed by everyone.
    fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ ...base, username: name, commandPrefix: '#', panelPort: 8421 + i }, null, 2))
    const out = fs.createWriteStream(path.join(home, 'bot.log'))
    const bot = spawn(process.execPath, ['bot.js'], {
      cwd: __dirname,
      windowsHide: true,
      env: { ...process.env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home }
    })
    const read = (data) => {
      out.write(data)
      // Also after a reconnect: give it a moment to load the map, then the order.
      if (/Spawned\./.test(data)) setTimeout(() => fs.writeFileSync(path.join(home, 'CMD'), `guard ${player}`), 4000)
      // Not online right now: keep asking until they are.
      if (/I can't find /.test(data)) setTimeout(() => fs.writeFileSync(path.join(home, 'CMD'), `guard ${player}`), 15000)
    }
    bot.stdout.on('data', read)
    bot.stderr.on('data', read)
    bot.on('exit', () => console.log(`${name} has left`))
    guards.push({ name, home, bot })
    console.log(`${name}: http://localhost:${8421 + i}`)
  }

  for (let i = 0; i < count; i++) setTimeout(() => launch(NAMES[i], i), i * 4000)

  setInterval(() => {
    if (!fs.existsSync(stopFile)) return
    fs.rmSync(stopFile, { force: true })
    for (const g of guards) fs.writeFileSync(path.join(g.home, 'STOP'), '')
    setTimeout(() => process.exit(), 5000)
  }, 1000)
}

// Times real trips on the server through the control panel of a running bot:
//   node dev.js trips [--port 8431] [--limit 60] 174,380 230,380 ...
// Each point is x,z or x,y,z. Prints one line for each trip and a total.
function trips (args) {
  const opt = (name, value) => { const i = args.indexOf('--' + name); return i < 0 ? value : Number(args.splice(i, 2)[1]) }
  const port = opt('port', 8431)
  const limit = opt('limit', 60) // seconds for each trip
  const url = `http://localhost:${port}`
  const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
  const state = async () => (await fetch(url + '/state')).json()
  const order = (name, list) => fetch(url + '/command', { method: 'POST', headers: { 'x-panel': '1' }, body: JSON.stringify({ name, args: list }) })

  async function main () {
    let arrived = 0
    let total = 0
    let blocks = 0
    for (const point of args) {
      const to = point.split(',').map(Number)
      const [x, z] = [to[0], to[to.length - 1]]
      const before = await state()
      const last = before.log.at(-1)?.id ?? 0
      const from = before.position
      const began = Date.now()
      await order('goto', point.split(','))
      let now = before
      let still = 0 // ms spent not moving
      let stall = 0 // and in one go
      let seen = Date.now()
      let ended = 'ran out of time'
      const lines = []
      while (Date.now() - began < limit * 1000) {
        await sleep(200)
        const old = now.position
        now = await state()
        for (const l of now.log) if (l.id > Math.max(last, lines.at(-1)?.id ?? 0)) lines.push(l)
        const t = Date.now()
        if (now.position && old && old.x === now.position.x && old.y === now.position.y && old.z === now.position.z) { if (t - began > 600) { still += t - seen; stall += t - seen } } else stall = 0
        seen = t
        const end = lines.find(l => /^(\[says\] )?(Arrived at|I'm stuck|I can't|Died)/.test(l.text))
        if (end) { ended = end.text; break }
        if (stall > 12000) { ended = `stalled: ${now.task}`; break }
      }
      const s = (Date.now() - began) / 1000
      const p = now.position
      const left = Math.hypot(p.x + 0.5 - x, p.z + 0.5 - z)
      const far = Math.hypot(from.x - x, from.z - z)
      const ok = left <= 2 && (to.length < 3 || Math.abs(p.y - to[1]) <= 1)
      const count = (re) => lines.filter(l => re.test(l.text)).length
      if (ok) { arrived++; total += s; blocks += far } else await order('stop', [])
      console.log(`${ok ? 'OK  ' : 'FAIL'} ${from.x},${from.y},${from.z} -> ${point}: ${far.toFixed(0)} blocks, ${s.toFixed(1)} s (${(far / s).toFixed(2)}/s), same block ${(still / 1000).toFixed(1)} s, replans ${count(/^No progress/)}, ended ${p.x},${p.y},${p.z} "${ended}", health ${now.health}`)
    }
    console.log(`${arrived}/${args.length} arrived, ${blocks.toFixed(0)} blocks in ${total.toFixed(1)} s = ${(blocks / total || 0).toFixed(2)} blocks/s`)
  }
  main().catch(e => { console.error(e.message); process.exit(1) })
}

// Sends one order to a running bot and prints where it is: node dev.js cmd [order args...] [--wait regex seconds]
function cmd (args) {
  const a = args
  const w = a.indexOf('--wait')
  const [re, secs] = w < 0 ? [] : a.splice(w, 3).slice(1)
  const url = 'http://localhost:8431'
  const state = async () => (await fetch(url + '/state')).json()
  async function main () {
    const last = (await state()).log.at(-1)?.id ?? 0
    if (a.length) await fetch(url + '/command', { method: 'POST', headers: { 'x-panel': '1' }, body: JSON.stringify({ name: a[0], args: a.slice(1) }) })
    const t = Date.now()
    let s = await state()
    let hit
    while (re && !hit && Date.now() - t < secs * 1000) {
      await new Promise(resolve => setTimeout(resolve, 250))
      s = await state()
      hit = s.log.find(l => l.id > last && new RegExp(re).test(l.text))
    }
    const items = s.items.filter(Boolean).map(i => `${i.name}x${i.count}`).join(', ')
    console.log(`${a.join(' ')}: ${hit?.text ?? '-'} ${((Date.now() - t) / 1000).toFixed(1)} s, at ${Object.values(s.position ?? ['nowhere yet'])}, health ${s.health}, ${s.task} | ${items}`)
  }
  main().catch(e => { console.error(e.message); process.exit(1) })
}

// ---- Skins ----
// Makes skin pictures for the tests, good and bad ones. None of them is anybody's
// real skin: plain colours, with a different one for each part.
function chunk (type, data) {
  const body = Buffer.concat([Buffer.from(type, 'latin1'), data])
  const out = Buffer.alloc(body.length + 8)
  out.writeUInt32BE(data.length, 0)
  body.copy(out, 4)
  out.writeUInt32BE(zlib.crc32(body), body.length + 4)
  return out
}

const COLORS = [[0, 0, 0, 0], [230, 120, 40, 255], [40, 60, 200, 255], [250, 250, 250, 255], [20, 160, 90, 255], [200, 30, 60, 255], [250, 220, 60, 255], [30, 30, 30, 255]]

// Which colour is where.
function pick (x, y, slim) {
  if (y < 16) return x >= 32 || (y < 8 && (x < 8 || x >= 24)) ? 0 : y >= 10 && y < 12 && (x === 10 || x === 13) ? 7 : y === 13 && x > 9 && x < 14 ? 5 : 1
  if (slim && x >= 54 && x < 56 && y < 32) return 0
  if (y < 32) return x < 16 ? 2 : x < 40 ? (y - 20) % 4 < 2 ? 4 : 6 : x < 56 ? (x < 48 ? 5 : x < 52 ? 3 : 1) : 0
  if (y < 48) return 0
  return x >= 16 && x < 32 ? 7 : x >= 32 && x < 48 ? 3 : 0
}

function png ({ height = 64, color = 6, depth = 8, filter = 0, slim, claim, bomb, interlaced, palette = COLORS.length, blank } = {}) {
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[color]
  const line = Math.ceil(64 * channels * depth / 8)
  const step = Math.max(1, channels * depth / 8)
  const rows = []
  for (let y = 0; y < height; y++) {
    const row = Buffer.alloc(line)
    for (let x = 0; x < 64; x++) {
      const i = blank ? 0 : pick(x, y, slim)
      const [r, g, b, a] = COLORS[i]
      const values = color === 3 ? [i] : { 0: [r], 2: [r, g, b], 4: [r, a], 6: [r, g, b, a] }[color].map(v => depth === 16 ? v * 257 : v >> (8 - depth))
      values.forEach((v, n) => {
        const at = x * channels + n
        if (depth === 16) row.writeUInt16BE(v, at * 2)
        else if (depth === 8) row[at] = v
        else row[at * depth >> 3] |= v << (8 - depth - at * depth % 8)
      })
    }
    rows.push(row)
  }
  const packed = rows.map((row, y) => {
    const up = rows[y - 1] || Buffer.alloc(line)
    const out = Buffer.alloc(line + 1)
    out[0] = filter
    for (let i = 0; i < line; i++) {
      const a = i >= step ? row[i - step] : 0; const b = up[i]; const c = i >= step ? up[i - step] : 0
      const p = a + b - c
      const near = [a, b, c].reduce((m, v) => Math.abs(p - v) < Math.abs(p - m) ? v : m)
      out[i + 1] = row[i] - ([0, a, b, (a + b) >> 1, near][filter] || 0)
    }
    return out
  })
  const head = Buffer.alloc(13)
  head.writeUInt32BE(claim?.[0] ?? 64, 0)
  head.writeUInt32BE(claim?.[1] ?? height, 4)
  head.set([depth, color, 0, 0, interlaced ? 1 : 0], 8)
  return Buffer.concat([
    Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'),
    chunk('IHDR', head),
    chunk('tEXt', Buffer.from('Comment\0made for a test')),
    ...(color === 3 ? [chunk('PLTE', Buffer.from(COLORS.slice(0, palette).flatMap(c => c.slice(0, 3)))), chunk('tRNS', Buffer.from([0]))] : []),
    chunk('IDAT', zlib.deflateSync(bomb ? Buffer.alloc(50e6) : Buffer.concat(packed))),
    chunk('IEND', Buffer.alloc(0))
  ])
}

// ---- Fights without a server ----
// Simulated fights: the bot's real fighting code, inventory and physics, far
// faster than real time.
//
//   node dev.js spar                     check the current style in several kinds of fight
//   node dev.js spar tune <s> <kind>     look for better numbers for <kind> of fight
//   node dev.js spar against <folder>    current code against the code in another folder
//
// The "server" here follows what was measured on a real one (Bedrock 1.26.71):
// a player can be hurt every 10 ticks, from up to 6.2 blocks, for 3.8 (iron sword
// on iron armour), half as much again when the attacker is falling; a shield
// works from 6 ticks after it goes up and stops damage and knockback; drawing a
// bow or eating slows you to a fifth; a full-draw arrow does 3.2 to 6.6.

const STONE = { name: 'stone', boundingBox: 'block' }
const AIR = { name: 'air', boundingBox: 'empty' }
const EYE = 1.62
let DELAY = +(process.env.DELAY ?? 0) // how late each sees the others
let OUT = +(process.env.OUT ?? 0) // ticks before what we do reaches the server
let OWN = +(process.env.OWN ?? 2) // ticks before we hear what happened to us
// By the time we see his swing he has already been pushed back by our block, and the hurt or the block is heard in that same tick,
// or BEHIND often one later (measured on 3302 and 922 real swings: guards/lead.js, guards/offsets.js).
let ANIM = +(process.env.ANIM ?? 1) // ticks before a swing is seen
let BEHIND = +(process.env.BEHIND ?? 0.22)
let PUSHED = +(process.env.PUSHED ?? 0) // ticks before who is pushed starts to move
let SOUND = +(process.env.SOUND ?? 0) // ticks more before we hear a block
let JIT = +(process.env.JIT ?? 0.2) // how often what we send is a tick later still
let SHIELD_TICKS = +(process.env.SHIELD_TICKS ?? 6)
let SHIELD_DROP = +(process.env.SHIELD_DROP ?? 11) // and it goes down for as long after a swing
// Both swinging in the same tick are both blocked (1693 real ones: 87%); one tick later it lands (96%).
let SHIELD_LAST = +(process.env.SHIELD_LAST ?? 1)
let REACH = +(process.env.REACH ?? 6.2) // measured: a swing lands up to 6.5 from middle to middle
const USE_TICKS = 32
// A blocked swing protects from nobody else: measured on the server.
const BLOCK_SAFE = +(process.env.BLOCK_SAFE ?? 0)
const PUSH_VARIES = (process.env.PUSH_VARIES || "0.46,0.61").split(",").map(Number)
let BLOCK_PUSH = +(process.env.BLOCK_PUSH ?? 0.53) // but pushes back whoever swung (measured)
const FUEL = +(process.env.FUEL ?? 9) // how much health a full stomach heals
let ARROW_LATE = +(process.env.ARROW_LATE ?? 3) // the real server's arrows arrive this much later than these would
let SPREAD = 0.012 // of an arrow's flight
let HIT_PUSH = 1 // times the push of a hit
// Conditions for one fight, drawn round what was measured, so that nothing learnt depends on one exact setup.
function vary () {
  const r = Math.random; const n = (a, b) => a + r() * (b - a); const pick = l => l[Math.floor(r() * l.length)]
  DELAY = pick([0, 0, 0, 0, 1]); ANIM = DELAY + 1; OWN = ANIM + pick([0, 1, 1]); BEHIND = n(0.1, 0.45); OUT = pick([0, 0, 0, 1]); SOUND = pick([0, 0, 0, 1]); JIT = n(0, 0.4)
  if (process.env.LAG) [DELAY, PUSHED, ANIM, OWN] = process.env.LAG.split(',').map(Number)
  SHIELD_TICKS = pick([5, 6, 6, 7]); SHIELD_DROP = pick([10, 11, 11, 12]); REACH = n(5.6, 6.6); BLOCK_PUSH = n(...PUSH_VARIES); HIT_PUSH = n(0.85, 1.15)
  ARROW_LATE = pick([2, 3, 3, 4]); SPREAD = n(0.008, 0.018)
}

// A messier fight than any measured: up to 200 ms more lag each way, and (in outnumber) nobody starts with the same health or gear.
function mess () {
  const r = Math.random; const pick = l => l[Math.floor(r() * l.length)]
  DELAY = pick([0, 1, 2, 3, 4]); ANIM = DELAY + 1; OWN = ANIM + pick([0, 1, 1, 2]); OUT = pick([0, 0, 1, 2, 3]); JIT = r() * 0.7
}

// ---- Ground ----
const FLAT = () => 64
// Gentle hills with steps, a few pits and pillars, different every time.
function hills (random) {
  const a = Array.from({ length: 4 }, () => [random() * 0.35 - 0.175, random() * 0.35 - 0.175, random() * 6.3, 0.6 + random() * 1.1])
  const posts = new Map()
  for (let i = 0; i < 22; i++) posts.set(Math.floor(random() * 44 - 22) + ',' + Math.floor(random() * 44 - 12), 3 + Math.floor(random() * 2))
  const cache = new Map()
  return (x, z) => {
    const k = x * 4096 + z
    let h = cache.get(k)
    if (h === undefined) {
      h = 64 + Math.round(a.reduce((s, [kx, kz, p, r]) => s + Math.sin(kx * x + kz * z + p) * r, 0)) + (posts.get(x + ',' + z) || 0)
      cache.set(k, h)
    }
    return h
  }
}

// ---- Items ----
const IDS = ['', 'iron_sword', 'bow', 'arrow', 'shield', 'golden_apple', 'enchanted_golden_apple', 'totem_of_undying', 'potion', 'splash_potion', 'cooked_beef', 'iron_axe', 'ender_pearl', 'obsidian', 'end_crystal', 'rail', 'tnt_minecart', 'mace', 'wind_charge']
const item = (name, count = 1, metadata = 0) => ({ network_id: IDS.indexOf(name), count, metadata, has_stack_id: true, stack_id: 1 + Math.floor(Math.random() * 1e6), extra: {} })
const REGISTRY = { itemstates: IDS.map((name, runtime_id) => ({ runtime_id, name: 'minecraft:' + name })) }
// Potion numbers -> what they do: effect id, strength, ticks (0: at once).
const POTIONS = {
  12: [[12, 0, 3600]], 16: [[1, 1, 1800]], 22: [[6, 1, 0]], 24: [[7, 1, 0]], 27: [[19, 1, 440]],
  30: [[10, 1, 440]], 33: [[5, 1, 1800]], 34: [[18, 0, 1800]], 42: [[2, 3, 400]]
}

let nextId = 1

class Fighter {
  constructor (arena, team, name, { tactics, kit, Code }) {
    const f = this
    this.arena = arena
    this.team = team
    this.name = name
    this.kit = kit // deals, takes: how much more or less than with an iron sword and iron armour
    this.id = BigInt(nextId++)
    this.body = new Body((x, y, z) => arena.getBlock(x, y, z), () => false)
    this.pos = { x: 0, y: 0, z: 0 }
    this.trail = []
    this.health = 20
    this.absorption = 0
    this.safeFrom = -1
    this.lastHit = 0
    this.effects = new Map() // id -> { amp, until }
    this.use = null // { name, slot, at }
    this.sneakAt = null
    this.swungAt = -99
    this.out = []
    this.look = { yaw: 0, pitch: 0 }
    this.used = {}
    this.dealt = {}
    this.client = Object.assign(new EventEmitter(), { options: { version: '1.26.70' }, entityId: this.id, queue: (n, p) => f.out.push([n, p]) })
    this.client.setMaxListeners(40)
    const others = () => arena.fighters.filter(o => o !== f && o.alive)
    const seen = (o) => o.trail[Math.max(0, o.trail.length - 1 - DELAY)] || o.pos
    const bot = {
      client: this.client, log () {}, say () {}, announce () {},
      world: () => arena.world, pathfinder: () => arena.pathfinder, position: () => f.pos, tick: () => arena.now,
      feet: () => ({ x: Math.floor(f.pos.x), y: Math.floor(f.pos.y - EYE + 0.05), z: Math.floor(f.pos.z) }),
      walkTo: (wp) => {
        const dx = wp.x + 0.5 - f.pos.x
        const dz = wp.z + 0.5 - f.pos.z
        const ex = Math.max(wp.x - f.pos.x, 0, f.pos.x - wp.x - 1)
        const ez = Math.max(wp.z - f.pos.z, 0, f.pos.z - wp.z - 1)
        return { move: { x: dx, y: 0, z: dz }, jump: wp.y > f.pos.y - EYE + 0.5 && Math.hypot(ex, ez) < 0.55 }
      },
      ward: () => null,
      team: () => [],
      players: () => others().map(seen),
      everyone: () => others().map(seen),
      friends: () => others().filter(o => o.team === f.team).map(seen),
      player: (n) => { const o = others().find(o => o.name === n); return o ? { id: String(o.id), pos: seen(o), yaw: seen(o).yaw } : null },
      face: (p) => { const dx = p.x - f.pos.x; const dy = p.y - f.pos.y; const dz = p.z - f.pos.z; return { yaw: Math.atan2(-dx, dz) * 180 / Math.PI, pitch: -Math.atan2(dy, Math.hypot(dx, dz)) * 180 / Math.PI } },
      alive: () => f.alive, busy: () => true, working: () => false, resume () {},
      onGround: () => f.body.onGround, falling: () => f.body.vel.y < 0, lowCeiling: () => false,
      safeStep: (dir) => {
        const len = Math.hypot(dir.x, dir.z)
        if (len < 0.05) return true
        const y = bot.feet().y
        for (const reach of [0.7, 1.4]) {
          const h = arena.ground(Math.floor(f.pos.x + dir.x / len * reach), Math.floor(f.pos.z + dir.z / len * reach))
          if (Math.abs(h - y) > 1) return false
        }
        return true
      }
    }
    this.survival = new (Code || Survival)(bot)
    const s = this.survival
    if (s.tactics) Object.assign(s.tactics, tactics || {})
    if (tactics === null) s.skilled = false // walks up and swings, no footwork
    this.client.emit('item_registry', REGISTRY)
    const bag = new Array(36).fill(0).map(() => item(''))
    kit.bag.forEach((i, n) => { bag[n] = item(...[].concat(i)) })
    this.emit('inventory_content', { window_id: 'inventory', input: bag })
    this.emit('inventory_content', { window_id: 'offhand', input: [item(kit.offhand || '')] })
    this.inv = s.inventory
    this.inv.wearBest = () => false // no armour in here: the numbers above are with iron on
    this.held = 0
  }

  emit (name, p) { this.client.emit(name, p) }

  get alive () { return this.health > 0 }

  nameOf (slot = this.held) { return this.inv.nameOf(this.inv.items[slot]) }

  offhand () { return this.inv.nameOf((this.inv.offhand || [])[0]) }

  effect (id) { const e = this.effects.get(id); return e && e.until > this.arena.t ? e.amp + 1 : 0 }

  // Tell the bot (and everyone else, about us) what has changed.
  report () {
    const now = { runtime_entity_id: this.id, attributes: [{ name: 'minecraft:health', current: this.health }, { name: 'minecraft:absorption', current: this.absorption }] }
    if (OWN) this.arena.later(OWN + (Math.random() < BEHIND ? 1 : 0), () => this.emit('update_attributes', now))
    else this.emit('update_attributes', now)
    this.show('life', this.health + ' ' + this.absorption)
  }

  show (key, value) {
    if (this['shown_' + key] === value) return
    this['shown_' + key] = value
    const a = this.arena
    a.later(DELAY, () => {
      for (const o of a.fighters) {
        if (o === this) continue
        if (key === 'life') o.emit('update_attributes', { runtime_entity_id: this.id, attributes: [{ name: 'minecraft:health', current: this.health }, { name: 'minecraft:absorption', current: this.absorption }] })
        if (key === 'held') o.emit('mob_equipment', { runtime_entity_id: this.id, window_id: 'inventory', item: { network_id: IDS.indexOf(value) } })
        if (key === 'using') o.emit('set_entity_data', { runtime_entity_id: this.id, metadata: [{ key: 'flags', value: { action: value } }] })
        if (key === 'shield') o.emit('set_entity_data', { runtime_entity_id: this.id, metadata: [{ key: 'flags_extended', value: { transition_blocking: value } }] })
      }
    })
  }

  give (id, amp, ticks) {
    const t = this.arena.t
    if (id === 6) return this.heal(4 << amp)
    if (id === 7) return this.hurt(6 << amp, null, 'magic')
    const old = this.effects.get(id)
    if (old && old.until > t && old.amp > amp) return
    if (id === 22) this.absorption = Math.max(this.absorption, 4 * (amp + 1))
    this.effects.set(id, { amp, until: t + ticks, from: t })
    for (const o of this.arena.fighters) o.emit('mob_effect', { runtime_entity_id: this.id, event_id: 'add', effect_id: id, amplifier: amp, duration: ticks })
    this.report()
  }

  heal (n) { this.health = Math.min(20, this.health + n); this.report() }

  hurt (n, by, how) {
    const t = this.arena.t
    if (this.effect(11)) n *= 1 - 0.2 * this.effect(11)
    if (how === 'sword' || how === 'arrow') n *= this.kit.takes || 1
    if (how !== 'poison') {
      // Within half a second only the part above the last hit counts.
      if (t < this.safeFrom) return false
      this.safeFrom = t + 10
    }
    if (by) by.dealt[how] = (by.dealt[how] || 0) + n
    const soak = Math.min(this.absorption, n)
    this.absorption -= soak
    this.health -= n - soak
    if (how === 'poison') this.health = Math.max(1, this.health)
    if (this.health <= 0) {
      const inHand = this.nameOf() === 'totem_of_undying'
      if (inHand || this.offhand() === 'totem_of_undying') {
        if (inHand) this.spend(this.held)
        else this.emit('inventory_content', { window_id: 'offhand', input: [item('')] })
        this.used.totem_of_undying = (this.used.totem_of_undying || 0) + 1
        this.health = 1
        for (const id of this.effects.keys()) for (const o of this.arena.fighters) o.emit('mob_effect', { runtime_entity_id: this.id, event_id: 'remove', effect_id: id, amplifier: 0, duration: 0 })
        this.effects.clear()
        this.give(10, 1, 900)
        this.give(22, 1, 100)
        for (const o of this.arena.fighters) o.emit('entity_event', { runtime_entity_id: this.id, event_id: 'consume_totem' })
      }
    }
    this.report()
    return true
  }

  spend (slot) {
    const i = this.inv.items[slot]
    const left = i.count > 1 ? { ...i, count: i.count - 1 } : item('')
    this.emit('inventory_slot', { window_id: 'inventory', slot, item: left })
  }

  blocks (from) {
    const t = this.arena.t
    if (this.offhand() !== 'shield' || this.sneakAt === null || t - this.sneakAt < SHIELD_TICKS || (t - this.swungAt < SHIELD_DROP && t - this.swungAt >= SHIELD_LAST) || t < (this.brokenTill || 0) || this.use) return false
    const rad = this.look.yaw * Math.PI / 180
    return -Math.sin(rad) * (from.x - this.pos.x) + Math.cos(rad) * (from.z - this.pos.z) > 0
  }

  stopped () {
    this.blocked = (this.blocked || 0) + 1
    this.arena.later(OWN + SOUND, () => this.emit('level_sound_event', { sound_id: 'item.shield.block', position: this.pos }))
  }

  knock (from, force) {
    if (!PUSHED) return this.pushed(from, force)
    const at = { ...from }
    this.arena.later(PUSHED, () => this.pushed(at, force))
  }

  pushed (from, force) {
    const len = Math.hypot(this.pos.x - from.x, this.pos.z - from.z) || 1
    // Measured: exactly this, whatever speed they had, so a hit right after a block replaces its push.
    this.body.vel = { x: (this.pos.x - from.x) / len * force, y: 0.4, z: (this.pos.z - from.z) / len * force }
  }

  // Time passing: poison, regeneration and food.
  wear () {
    const t = this.arena.t
    const p = this.effects.get(19)
    if (p && p.until > t && (t - p.from) % 12 === 11) this.hurt(1, null, 'poison')
    const r = this.effects.get(10)
    if (r && r.until > t && (t - r.from) % 25 === 24) this.heal(1)
    if (t % 80 === 79 && this.health < 20 && (this.fuel ??= FUEL) > 0) { this.fuel--; this.heal(1) }
    if (this.absorption && !this.effect(22)) { this.absorption = 0; this.report() }
    if (this.use && this.use.name !== 'bow' && t - this.use.at >= USE_TICKS) {
      const { name, slot, metadata } = this.use
      this.use = null
      this.used[name + (metadata ? ':' + metadata : '')] = (this.used[name + (metadata ? ':' + metadata : '')] || 0) + 1
      this.spend(slot)
      if (name === 'golden_apple') { this.give(22, 0, 2400); this.give(10, 1, 100) }
      if (name === 'enchanted_golden_apple') { this.give(22, 3, 2400); this.give(10, 1, 600); this.give(11, 0, 6000) }
      if (name === 'potion') for (const e of POTIONS[metadata] || []) this.give(...e)
    }
  }

  speed () { return (1 + 0.2 * this.effect(1)) * Math.max(0, 1 - 0.15 * this.effect(2)) }

  act () {
    const a = this.arena
    const t = a.t
    this.out.length = 0
    let step = null
    if (t >= this.start) step = this.survival.step()
    if (step?.look) this.look = step.look
    const s = this.speed()
    if (s !== this.toldSpeed) { this.toldSpeed = s; this.emit('update_attributes', { runtime_entity_id: this.id, attributes: [{ name: 'minecraft:movement', current: 0.1 * s }] }) }
    // What slows us is up to the server, whatever the bot thinks.
    const slow = (this.use ? 0.2 : step?.sneak ? 0.3 : 1) * s
    const sent = [...this.out]
    if (OUT || JIT) {
      this.lands = Math.max(this.lands || 0, t + OUT + (Math.random() < JIT ? 1 : 0))
      if (this.lands > t) a.later(this.lands - t, () => this.alive && this.arrive(sent, step))
      else this.arrive(sent, step)
    }
    else this.arrive(sent, step)
    // (after the swing: a blow that's blocked pushes him back before he takes another step, measured)
    this.pos = this.body.step(this.pos, step?.move, { jump: step?.jump, sprint: step?.sprint && !this.use && !step?.sneak, slow })
    this.wear()
  }

  // What the server makes of what we sent.
  arrive (sent, step) {
    const a = this.arena
    const t = a.t
    if (step?.sneak) this.sneakAt ??= t
    else this.sneakAt = null
    this.show('shield', this.sneakAt !== null && this.offhand() === 'shield' && t - this.swungAt >= SHIELD_DROP && !this.use)
    for (const [name, p] of sent) {
      if (name === 'mob_equipment' && p.slot !== this.held) { this.held = p.slot; this.use = null }
      if (name !== 'inventory_transaction') continue
      const { transaction_type: type, transaction_data: d } = p.transaction
      if (type === 'item_use') {
        const what = this.nameOf()
        if (what === 'ender_pearl') this.throwPearl()
        else if (what === 'splash_potion') this.throwPotion()
        else if (what && what !== 'iron_sword' && what !== 'iron_axe' && what !== 'totem_of_undying') this.use = { name: what, slot: this.held, metadata: this.inv.items[this.held].metadata, at: t }
      }
      if (type === 'item_release' && this.use?.name === 'bow') {
        const drawn = t - this.use.at
        this.use = null
        const slot = this.inv.has('arrow')
        if (drawn >= 20 && slot >= 0) { this.spend(slot); a.later(ARROW_LATE, () => this.alive && this.loose()) }
      }
      if (type === 'item_use_on_entity') this.strike(a.fighters.find(o => o.id === d.entity_runtime_id), step)
    }
    this.show('held', this.nameOf())
    this.show('using', !!this.use)
  }

  aimed (speed, up = 0) {
    const yaw = this.look.yaw * Math.PI / 180
    const pitch = (this.look.pitch - up) * Math.PI / 180
    return { x: -Math.sin(yaw) * Math.cos(pitch) * speed, y: -Math.sin(pitch) * speed, z: Math.cos(yaw) * Math.cos(pitch) * speed }
  }

  loose () {
    const v = this.aimed(3)
    const n = () => (Math.random() + Math.random() + Math.random() - 1.5) * 2 * SPREAD * 3
    this.used.arrow = (this.used.arrow || 0) + 1
    this.arena.flying.push({ by: this, type: 'arrow', pos: { x: this.pos.x, y: this.pos.y - 0.1, z: this.pos.z }, vel: { x: v.x + n(), y: v.y + n(), z: v.z + n() }, g: 0.05, drag: 0.99 })
  }

  throwPotion () {
    const i = this.inv.items[this.held]
    const key = 'splash_potion:' + i.metadata
    this.used[key] = (this.used[key] || 0) + 1
    const metadata = i.metadata
    this.spend(this.held)
    this.arena.flying.push({ by: this, type: 'splash', metadata, pos: { x: this.pos.x, y: this.pos.y - 0.1, z: this.pos.z }, vel: this.aimed(0.5, 20), g: 0.05, drag: 0.99 })
  }

  // Where it lands we stand, for 5 health (once a second at most).
  throwPearl () {
    const t = this.arena.t
    if (t < (this.pearlAt || 0)) return
    this.pearlAt = t + 20
    this.used.ender_pearl = (this.used.ender_pearl || 0) + 1
    this.spend(this.held)
    this.arena.flying.push({ by: this, type: 'pearl', pos: { x: this.pos.x, y: this.pos.y - 0.1, z: this.pos.z }, vel: this.aimed(1.5), g: 0.03, drag: 0.99 })
  }

  strike (them, step) {
    const t = this.arena.t
    this.swungAt = t
    this.arena.later(ANIM, () => { for (const o of this.arena.fighters) if (o !== this) o.emit('animate', { action_id: 'swing_arm', runtime_entity_id: this.id }) })
    this.use = null
    if (!them?.alive || t < them.safeFrom) return
    const gap = Math.hypot(Math.max(Math.abs(them.pos.x - this.pos.x) - 0.3, 0), Math.max(Math.abs(them.pos.z - this.pos.z) - 0.3, 0), Math.max(them.pos.y - EYE - this.pos.y, 0, this.pos.y - EYE - (them.pos.y - EYE + 1.8)))
    if (gap > REACH) return // the server allows a little for delay
    const crit = !this.body.onGround && this.body.vel.y < 0
    this.blow(them, step, crit, this.nameOf())
  }

  // What the server makes of a swing, once it's there: their shield and their protection count as they are now.
  blow (them, step, crit, weapon) {
    const t = this.arena.t
    if (!them.alive || t < them.safeFrom) return
    // An axe gets through a raised shield about two times in three, and it stays down for a while (measured: 9 of 14).
    const axe = weapon === 'iron_axe'
    if (axe && them.blocks(this.pos) && Math.random() < 0.65) them.brokenTill = t + 100
    if (them.blocks(this.pos)) { them.safeFrom = t + BLOCK_SAFE; them.stopped(); if (BLOCK_PUSH) this.knock(them.pos, BLOCK_PUSH); return }
    const sword = weapon === 'iron_sword'
    let dmg = (sword ? 3.8 : axe ? 3.2 : 0.4) * (crit ? 1.5 : 1)
    if (this.effect(5)) dmg *= [1, 1.6, 2.55][this.effect(5)]
    if (this.effect(18)) dmg *= 0.68
    if (sword) dmg *= this.kit.deals || 1 // a better sword than iron
    this.hits = (this.hits || 0) + 1
    them.hurt(dmg, this, 'sword')
    if (!them.alive) return
    them.knock(this.pos, (step?.sprint ? 0.63 : 0.4) * HIT_PUSH)
  }
}

class Arena {
  constructor ({ ground = FLAT } = {}) {
    this.t = 0
    this.now = 0n
    this.ground = ground
    this.getBlock = (x, y, z) => y < ground(x, z) ? STONE : AIR
    this.world = { getBlock: this.getBlock, info: this.getBlock, kind: (x, y, z) => kindOf(this.getBlock(x, y, z)) } // kind: for router.js
    this.pathfinder = new Pathfinder(this.world)
    this.fighters = []
    this.flying = []
    this.queue = []
  }

  later (n, f) { n <= 0 ? f() : this.queue.push([this.t + n, f]) }

  place (f, x, z) {
    f.pos = { x, y: this.ground(Math.floor(x), Math.floor(z)) + EYE, z }
    f.start = Math.floor(Math.random() * 4) // nobody starts on the same tick
  }

  fly () {
    for (const a of this.flying) {
      for (let i = 1; i <= 6 && !a.done; i++) {
        const p = { x: a.pos.x + a.vel.x * i / 6, y: a.pos.y + a.vel.y * i / 6, z: a.pos.z + a.vel.z * i / 6 }
        const hit = this.fighters.find(f => f.alive && (f !== a.by || this.t - a.born > 5) && Math.abs(p.x - f.pos.x) < 0.6 && Math.abs(p.z - f.pos.z) < 0.6 && p.y > f.pos.y - EYE - 0.3 && p.y < f.pos.y + 0.48)
        if (!hit && p.y >= this.ground(Math.floor(p.x), Math.floor(p.z))) continue
        a.done = true
        if (a.type === 'pearl') {
          const x = a.pos.x + a.vel.x * (i - 1) / 6
          const z = a.pos.z + a.vel.z * (i - 1) / 6
          if (a.by.alive) { a.by.pos = { x, y: this.ground(Math.floor(x), Math.floor(z)) + EYE, z }; a.by.body.vel = { x: 0, y: 0, z: 0 }; a.by.hurt(5, null, 'pearl') }
        } else if (a.type === 'splash') {
          for (const f of this.fighters) {
            const d = Math.hypot(f.pos.x - p.x, Math.max(0, Math.abs(f.pos.y - 0.7 - p.y) - 0.9), f.pos.z - p.z)
            if (!f.alive || d > 4) continue
            const share = f === hit ? 1 : 1 - d / 4
            for (const [id, amp, ticks] of POTIONS[a.metadata] || []) {
              if (id === 6) f.heal((4 << amp) * share)
              else if (id === 7) f.hurt((6 << amp) * share, a.by, 'magic')
              else f.give(id, amp, Math.round(ticks * 0.75 * share))
              if (f !== a.by && f.team === a.by.team && id !== 6) { a.by.friendly = (a.by.friendly || 0) + 1; a.by.friendlySplash = (a.by.friendlySplash || 0) + 1 }
            }
          }
        } else if (hit) {
          if (hit.team === a.by.team) a.by.friendly = (a.by.friendly || 0) + 1
          if (hit.blocks(a.by.pos)) { hit.stopped(); continue }
          a.by.arrowHits = (a.by.arrowHits || 0) + 1
          if (hit.hurt(3.2 + Math.random() * 3.4, a.by, 'arrow') && hit.alive) hit.knock(a.by.pos, 0.4)
        }
      }
      a.pos.x += a.vel.x; a.pos.y += a.vel.y; a.pos.z += a.vel.z
      a.vel.x *= a.drag; a.vel.z *= a.drag; a.vel.y = a.vel.y * a.drag - a.g
      if (a.pos.y < 40) a.done = true
    }
    this.flying = this.flying.filter(a => !a.done)
  }

  // Runs until one side is gone. Returns the winning team, or -1 for a draw.
  run (limit = 2400) {
    const teams = [...new Set(this.fighters.map(f => f.team))]
    for (; this.t < limit; this.t++) {
      this.now = BigInt(this.t)
      if (this.queue.length) {
        const due = this.queue.filter(q => q[0] <= this.t)
        this.queue = this.queue.filter(q => q[0] > this.t)
        for (const [, f] of due) f()
      }
      this.watch?.(this)
      for (const f of this.fighters) { f.trail.push({ ...f.pos, yaw: f.look.yaw }); if (f.trail.length > 8) f.trail.shift() }
      const order = this.fighters.filter(f => f.alive)
      for (let i = order.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [order[i], order[j]] = [order[j], order[i]] }
      for (const f of order) if (f.alive) f.act()
      for (const a of this.flying) a.born ??= this.t
      this.fly()
      const left = teams.filter(team => this.fighters.some(f => f.team === team && f.alive))
      if (left.length < 2) return left.length ? left[0] : -1
    }
    return -1
  }
}

// ---- Kinds of fight ----
const SWORD = ['iron_sword']
const BOW = ['iron_sword', '', '', '', '', '', 'bow', ['arrow', 64]]
const many = (name, n, metadata) => Array.from({ length: n }, () => [name, 1, metadata])
const KITS = {
  sword: { bag: SWORD },
  shield: { bag: SWORD, offhand: 'shield' },
  bow: { bag: BOW },
  full: { bag: BOW, offhand: 'shield' },
  apples: { bag: ['iron_sword', ['golden_apple', 8], '', '', '', '', 'bow', ['arrow', 64]], offhand: 'shield' }
}
const KINDS = {
  sword: { kit: 'sword', gap: [2, 7] },
  'sword hills': { kit: 'sword', gap: [4, 12], hills: true },
  shield: { kit: 'shield', gap: [2, 12] },
  bow: { kit: 'bow', gap: [12, 22] },
  full: { kit: 'full', gap: [6, 22] },
  'full hills': { kit: 'full', gap: [10, 22], hills: true },
  apples: { kit: 'apples', gap: [8, 22] }
}

// One fight. a and b: { tactics, Code, kit } each. Returns the winner (0, 1, -1 for a draw) and the arena.
function duel (a, b, kind = 'sword', size = 1) {
  const k = typeof kind === 'string' ? KINDS[kind] : kind
  const arena = new Arena({ ground: k.hills ? hills(Math.random) : FLAT })
  const gap = k.gap[0] + Math.random() * (k.gap[1] - k.gap[0])
  const sides = [a, b]
  for (const team of [0, 1]) {
    for (let i = 0; i < size; i++) {
      const f = new Fighter(arena, team, `T${team}N${i}`, { ...sides[team], kit: sides[team].kit || KITS[k.kit] })
      arena.fighters.push(f)
      arena.place(f, 0.5 + Math.random() * 2 - 1 + i * 2.5, team ? 0.5 + gap : 0.5)
    }
  }
  for (const f of arena.fighters) {
    const foes = arena.fighters.filter(o => o.team !== f.team).map(o => o.name)
    f.survival.duel = { name: foes[0], names: foes, until: 100000n, toDeath: true }
  }
  return { winner: arena.run(k.limit), arena }
}

// n fights, swapping sides. Draws count half.
function match (a, b, kind, n, size) {
  const r = { wins: 0, losses: 0, draws: 0, ticks: 0 }
  for (let i = 0; i < n; i++) {
    const flip = i % 2
    const { winner, arena } = flip ? duel(b, a, kind, size) : duel(a, b, kind, size)
    if (winner < 0) r.draws++
    else if (winner === flip) r.wins++
    else r.losses++
    r.ticks += arena.t
  }
  r.rate = (r.wins + r.draws / 2) / n
  r.ticks /= n
  return r
}

// One against a group: me and each of foes are { tactics, Code, kit }. ground: 'open', 'hills', 'room' (walls all
// round, 60 wide), 'ruins' (a small house with one doorway). Returns { won, left, arena }.
function outnumber (me, foes, { ground = 'room', gap = [10, 18], limit = 3600, watch, together = false, varied = false, messy = false } = {}) {
  if (varied || messy) vary()
  if (messy) mess()
  const shape = {
    open: FLAT,
    hills: hills(Math.random),
    room: (x, z) => Math.abs(x) >= 30 || Math.abs(z) >= 30 ? 67 : 64,
    ruins: (x, z) => Math.max(Math.abs(x - 6), Math.abs(z)) === 3 && !(x === 3 && z === 0) ? 67 : 64
  }[ground]
  const arena = new Arena({ ground: shape })
  const from = Math.random() * Math.PI * 2
  const wide = together ? 0.35 : Math.random() * 1.6 // together, or from several sides
  const sx = ground === 'room' ? Math.random() * 40 - 20 : 0
  const sz = ground === 'room' ? Math.random() * 40 - 20 : 0
  const put = (f, x, z) => { const c = v => ground === 'room' ? Math.max(-28, Math.min(28, v)) : v; arena.fighters.push(f); arena.place(f, c(x), c(z)) }
  put(new Fighter(arena, 0, 'ME', me), sx + 0.5, sz + 0.5)
  foes.forEach((o, i) => {
    const a = from + (i - (foes.length - 1) / 2) * wide + Math.random() * 0.4
    const r = gap[0] + Math.random() * (gap[1] - gap[0])
    put(new Fighter(arena, 1, 'F' + i, o), sx + Math.cos(a) * r, sz + Math.sin(a) * r)
  })
  for (const f of arena.fighters) {
    const names = arena.fighters.filter(o => o.team !== f.team).map(o => o.name)
    f.survival.duel = { name: names[0], names, until: 100000n, toDeath: true }
  }
  if (messy) {
    for (const f of arena.fighters) {
      f.health = 12 + Math.floor(Math.random() * 9)
      f.kit = { ...f.kit, deals: (f.kit.deals || 1) * (0.85 + Math.random() * 0.35), takes: (f.kit.takes || 1) * (0.8 + Math.random() * 0.45) }
    }
  }
  arena.watch = watch // called every tick, to measure things
  const won = arena.run(limit) === 0
  return { won, left: arena.fighters.filter(f => f.team === 1 && f.alive).length, arena }
}


// ---- Tuning ----
// Keep changing the best few, and judge them against a pool of different
// opponents, so they don't just learn to beat one of them.
const RANGE = {
  engage: [3, 9], meetMin: [2, 9], meetMax: [3, 14], wait: [0, 7], inLead: [0, 10], near: [0.5, 3.2], mid: [1, 6], far: [1, 6], fear: [0, 8], orbit: [0, 1.5], sprintAt: [-1, 1.1],
  bowFrom: [4, 30], bowKeep: [2, 12], weave: [3, 40], holdFire: [0, 40], rest: [4, 24], rush: [0, 1], coverAt: [4, 30], coverFor: [4, 50],
  guardLead: [-12, 8], guardGap: [2, 6], guardLow: [0, 20], counter: [0, 1], counterGap: [2.5, 7], patience: [5, 80], respect: [0, 80], eatAt: [0, 18], eatGap: [2, 14], firstBite: [6, 30]
}
const WHOLE = new Set(['wait', 'inLead', 'fear', 'holdFire', 'rest', 'weave', 'rush', 'coverAt', 'coverFor', 'guardLead', 'guardLow', 'counter', 'patience', 'respect', 'eatAt'])
function mutate (t, size, keys) {
  const n = { ...t }
  for (const k of keys) {
    if (Math.random() > 0.35) continue
    const [lo, hi] = RANGE[k]
    const from = Math.max(lo, Math.min(hi, n[k] ?? (lo + hi) / 2))
    const v = Math.max(lo, Math.min(hi, from + (Math.random() + Math.random() - 1) * (hi - lo) * size))
    n[k] = WHOLE.has(k) ? Math.round(v) : Math.round(v * 100) / 100
  }
  return n
}

function tune (seconds, kinds, keys, rivals) {
  const end = Date.now() + seconds * 1000
  const judge = (t, n) => {
    let sum = 0
    for (const kind of kinds) for (const r of rivals) sum += match({ tactics: t }, r, kind, n).rate
    return sum / kinds.length / rivals.length
  }
  let pool = Array.from({ length: 20 }, (_, i) => mutate(TACTICS, i ? 1 : 0, i ? keys : [])).map(t => ({ t, score: judge(t, 8) }))
  let gens = 0
  for (; Date.now() < end; gens++) {
    pool.sort((a, b) => b.score - a.score)
    pool = pool.slice(0, 6)
    for (const p of pool) p.score = (p.score + judge(p.t, 16)) / 2 // luck evens out
    const size = Math.max(0.08, 0.5 * (end - Date.now()) / (seconds * 1000))
    for (let i = 0; i < 12; i++) { const t = mutate(pool[i % 6].t, size, keys); pool.push({ t, score: judge(t, 12) }) }
    if (gens % 10 === 9 && rivals.length < 7) rivals.push({ tactics: pool[0].t })
  }
  pool.sort((a, b) => b.score - a.score)
  return pool.slice(0, 4).map(p => ({ t: p.t, score: judge(p.t, 80) })).sort((a, b) => b.score - a.score)[0]
}

function spar (list) {
  const [mode, ...args] = list
  const show = (name, r) => console.log(`${name.padEnd(34)} ${(100 * r.rate).toFixed(0).padStart(3)}%  (${r.wins} won, ${r.draws} drawn, ${r.losses} lost; ${(r.ticks / 20).toFixed(0)} s each)`)
  if (mode === 'tune') {
    const kinds = (args[1] || 'sword').split(',')
    const keys = args[2] ? args[2].split(',') : Object.keys(RANGE)
    const best = tune(Number(args[0]) || 60, kinds, keys, [{ tactics: {} }, { tactics: null }, { tactics: { rush: 1, coverAt: 14, coverFor: 30 } },
      ...(process.env.RIVAL ? [{ Code: require(path.resolve(process.env.RIVAL, 'survival.js')).Survival }] : [])])
    const diff = Object.fromEntries(Object.entries(best.t).filter(([k, v]) => v !== TACTICS[k]))
    console.log(kinds.join(','), best.score.toFixed(3), JSON.stringify(diff))
  } else if (mode === 'against') {
    const Code = require(path.resolve(args[0], 'survival.js')).Survival
    for (const kind of args[1] ? args[1].split(',') : Object.keys(KINDS)) show(`${kind}, against ${args[0]}`, match({}, { Code }, kind, Number(args[2]) || 200))
  } else {
    const t0 = Date.now()
    for (const kind of Object.keys(KINDS)) show(`${kind}, against no footwork`, match({}, { tactics: null }, kind, 100))
    console.log(`${Math.round(100 * Object.keys(KINDS).length / (Date.now() - t0) * 1000)} fights a second`)
  }
}

module.exports = { png, outnumber, Arena, Fighter, duel, match, KITS, KINDS, many, hills, item }

if (require.main === module) {
  const [name, ...args] = process.argv.slice(2)
  const tool = new Map(Object.entries({ arena, guards, trips, cmd, spar, bench: () => console.log(require('./worker').benchTable()) })).get(name)
  if (!tool) { console.log('Usage: node dev.js arena|guards|trips|cmd|spar|bench ... (see the top of dev.js)'); process.exit(1) }
  tool(args)
}
