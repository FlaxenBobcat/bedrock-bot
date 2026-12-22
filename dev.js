// Tools for whoever works on the bots. None of this is in the Windows program.
//   node dev.js arena [bots] [minutes] [apples]
//   node dev.js guards <player> [how many]
//   node dev.js trips [--port 8431] [--limit 60] 174,380 230,380 ...
//   node dev.js cmd [order args...] [--wait regex seconds]

const { spawn } = require('child_process')
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')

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

module.exports = { png }

if (require.main === module) {
  const [name, ...args] = process.argv.slice(2)
  const tool = new Map(Object.entries({ arena, guards, trips, cmd })).get(name)
  if (!tool) { console.log('Usage: node dev.js arena|guards|trips|cmd ... (see the top of dev.js)'); process.exit(1) }
  tool(args)
}
