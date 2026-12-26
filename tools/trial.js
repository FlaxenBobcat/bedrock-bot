// Tries features side by side, many bots each, and lets the server say what came of it:
//   node tools/trial.js wood,eat --bots 8 --builds old=<program>,new=<program> --server <folder>
// See docs/trials.md. Every build gets a server of its own with the same world, so that they compare fairly.

const { parseArgs } = require('node:util')
const fs = require('node:fs')
const http = require('node:http')
const path = require('node:path')
const { EXE, PROGRAM, HOME, sleep, say, until, freePorts, copyServer, startServer, stopServer, startBot, startCrowd } = require('./test-server')

const { values: opt, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    server: { type: 'string', default: process.env.BDS },
    home: { type: 'string', default: HOME },
    builds: { type: 'string', default: `this=${PROGRAM}` }, // name=program, name=program
    bots: { type: 'string', default: '5' }, // how many places every trial runs at
    rounds: { type: 'string', default: '1' }, // how often, each time in a new world
    file: { type: 'string', multiple: true, default: [] }, // more trials than those in trials.js
    out: { type: 'string' }, // where to keep the results as well, as JSON
    make: { type: 'boolean', default: false }, // only make the worlds the trials need
    list: { type: 'boolean', default: false },
    hold: { type: 'boolean', default: false } // leave it all running afterwards, and answer questions over HTTP
  }
})

const WITNESS = { id: '6f0c1c1e-5a0b-4c57-9a53-3a4d2d1b7a10', folder: path.join(__dirname, 'witness') }
const SEED = '12'
const LANE = 256 // blocks between places, further than bots see
const RULES = { domobspawning: false, dodaylightcycle: false, doweathercycle: false, keepinventory: true, spawnradius: 3, sendcommandfeedback: true }
const LAND = /^(grass_block|podzol|dirt|coarse_dirt|sand|snow_layer|short_grass|tall_grass|fern|leaf_litter)$/
const FLAT = 1 // where one stands in the flat world

const median = (list) => { const s = [...list].sort((a, b) => a - b); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : NaN }

// ---- A server that tells the truth ----

const worldFolder = (folder) => path.join(folder, 'worlds', 'live-test')

async function witnessed (label, extra, logs, prepare) {
  const [port, port6] = await freePorts(2)
  const folder = await copyServer({ ...opt, seed: SEED }, label, { 'server-port': port, 'server-portv6': port6, 'view-distance': 6, 'content-log-console-output-enabled': true, 'persistent-ticking-area-max-count': 100, 'persistent-ticking-area-max-chunks': 10000, ...extra.properties })
  fs.rmSync(path.join(folder, 'behavior_packs', 'witness'), { recursive: true, force: true })
  fs.cpSync(WITNESS.folder, path.join(folder, 'behavior_packs', 'witness'), { recursive: true })
  fs.mkdirSync(worldFolder(folder), { recursive: true })
  if (prepare) prepare(worldFolder(folder))
  fs.writeFileSync(path.join(worldFolder(folder), 'world_behavior_packs.json'), JSON.stringify([{ pack_id: WITNESS.id, version: [1, 0, 0] }]))
  const server = await startServer(folder, path.join(logs, 'server.log'))
  const world = { server, port, folder, label }
  let asked = 0
  const waiting = new Map()
  let rest = ''
  server.child.stdout.on('data', (d) => {
    const lines = (rest + d).split('\n')
    rest = lines.pop()
    for (const line of lines) {
      const m = /WITNESS (\d+) (\d+) (\d+) (.*)<<\s*$/.exec(line)
      const w = m && waiting.get(m[1])
      if (!w) continue
      w.parts[m[2]] = m[4]
      if (Object.keys(w.parts).length < Number(m[3])) continue
      waiting.delete(m[1])
      w.resolve(JSON.parse(w.parts.join('')))
    }
  })
  // Asks the script inside the server, see tools/witness/scripts/main.js. The console takes one order a tick, so whatever
  // is asked in the meantime goes along in one.
  let list = []
  let sending = null
  const send = () => {
    const some = list
    list = []
    sending = null
    const number = String(++asked)
    const pieces = JSON.stringify(some.map(q => q.ask)).match(/[^]{1,1500}/g)
    const late = setTimeout(() => { if (waiting.delete(number)) for (const q of some) q.reject(new Error(`witness: no answer to "${q.ask.what}" within 40 s`)) }, 40000)
    waiting.set(number, {
      parts: [],
      resolve: (all) => { clearTimeout(late); all.forEach((a, i) => a.error ? some[i].reject(new Error(`witness: ${a.error}`)) : some[i].resolve(a.ok)) }
    })
    pieces.forEach((p, i) => server.tell(`scriptevent witness:ask ${number} ${i} ${pieces.length} ${p}`))
  }
  world.see = (what, ...args) => new Promise((resolve, reject) => {
    list.push({ ask: { what, args }, resolve, reject })
    sending ||= setTimeout(send, 60)
  })
  // Gives the server many orders at once, and minds the ones it didn't understand.
  world.run = async (...lines) => {
    const said = await world.see('run', lines.flat())
    const bad = said.findIndex(s => typeof s === 'string' && !/No targets matched|has no|0 blocks|already/i.test(s))
    if (bad >= 0) throw new Error(`"${lines.flat()[bad]}" was answered with "${said[bad].trim()}"`)
    return said
  }
  await world.see('clock')
  return world
}

// Making new land takes a server minutes with many bots on it, so it's made once, and every run starts with a copy.
// Flat: nothing but grass, down to bedrock. Land: ordinary land, with the open places that were found on it.
const template = (kind) => path.join(path.resolve(opt.home), `world-${kind}`)

async function makeWorld (kind, logs) {
  const kept = template(kind)
  if (fs.existsSync(path.join(kept, 'places.json'))) return
  say(`Making the ${kind} world (only the first time)`)
  const world = await witnessed(`making-${kind}`, {}, logs)
  const places = []
  if (kind === 'land') {
    // In rounds outward from the middle, 320 apart, which is further than bots see.
    const spots = []
    for (let ring = 0; spots.length < 80; ring++) for (let x = -ring; x <= ring; x++) for (let z = -ring; z <= ring; z++) if (Math.max(Math.abs(x), Math.abs(z)) === ring) spots.push([x * 320, z * 320])
    for (let i = 0; i < spots.length; i += 20) {
      const some = spots.slice(i, i + 20)
      some.forEach(([x, z], n) => world.server.tell(`tickingarea add circle ${x} 64 ${z} 4 a${n}`))
      await Promise.all(some.map(async ([x, z]) => {
        for (const [dx, dz] of [[60, 0], [-60, 0], [0, 60], [0, -60], [0, 0]]) await until(`the land at ${x}, ${z}`, 180, async () => { const g = await world.see('ground', x + dx, z + dz); if (!g) await sleep(500); return g })
        // Open ground: nearly level for seven blocks round, and no water or treetop.
        for (const [dx, dz] of [0, 12, -12, 24, -24, 36, -36].flatMap(a => [0, 12, -12, 24, -24].map(b => [a, b]))) {
          const all = await Promise.all([[0, 0], [7, 0], [-7, 0], [0, 7], [0, -7], [5, 5], [-5, -5], [5, -5], [-5, 5]].map(([a, b]) => world.see('ground', x + dx + a, z + dz + b)))
          if (all.every(g => g && LAND.test(g.id) && Math.abs(g.y - all[0].y) <= 3)) return places.push([x + dx, all[0].y, z + dz])
        }
      }))
      some.forEach((_, n) => world.server.tell(`tickingarea remove a${n}`))
      await world.see('clock')
    }
    places.sort((a, b) => Math.hypot(a[0], a[2]) - Math.hypot(b[0], b[2]))
    say(`${places.length} open places on it`)
  }
  await stopServer(world.server)
  fs.rmSync(kept, { recursive: true, force: true })
  fs.cpSync(worldFolder(world.folder), kept, { recursive: true })
  if (kind === 'flat') {
    // The server has no setting for this any more, but it still does as the world's own file says.
    const file = path.join(kept, 'level.dat')
    let data = fs.readFileSync(file)
    const layers = JSON.stringify({ biome_id: 1, block_layers: [['bedrock', 1], ['stone', 60], ['dirt', 3], ['grass_block', 1]].map(([b, count]) => ({ block_name: `minecraft:${b}`, count })), encoding_version: 6, structure_options: null, world_version: 'version.post_1_18' })
    const at = data.indexOf('FlatWorldLayers') + 15
    const text = Buffer.from(layers)
    const size = Buffer.alloc(2)
    size.writeUInt16LE(text.length)
    data = Buffer.concat([data.subarray(0, at), size, text, data.subarray(at + 2 + data.readUInt16LE(at))])
    data.writeInt32LE(2, data.indexOf('Generator') + 9)
    data.writeInt32LE(data.length - 8, 4)
    fs.writeFileSync(file, data)
    fs.rmSync(path.join(kept, 'db'), { recursive: true })
    fs.rmSync(path.join(kept, 'level.dat_old'), { force: true })
  }
  fs.writeFileSync(path.join(kept, 'places.json'), JSON.stringify(places)) // last: without it the world is made again
  fs.rmSync(world.folder, { recursive: true, force: true })
}

async function openWorld (label, extra, logs) {
  const kind = extra.land ? 'land' : 'flat'
  const world = await witnessed(label, extra, logs, (folder) => fs.cpSync(template(kind), folder, { recursive: true }))
  world.places = JSON.parse(fs.readFileSync(path.join(template(kind), 'places.json'), 'utf8'))
  for (const [rule, on] of Object.entries({ ...RULES, ...extra.rules })) world.server.tell(`gamerule ${rule} ${on}`)
  world.server.tell(`time set ${extra.time ?? 'noon'}`)
  return world
}

// ---- One place, with the bots of one trial ----

function lane (world, trial, number, bots, spot) {
  const [bot] = bots
  const c = { world, bots, bot, number, spot, trial }
  c.at = (dx = 0, dy = 0, dz = 0) => [c.origin[0] + dx, c.origin[1] + dy, c.origin[2] + dz]
  c.see = world.see
  c.run = world.run
  c.put = (dx, dy, dz, block) => world.run(`setblock ${c.at(dx, dy, dz).join(' ')} ${block}`)
  c.fill = (a, b, block) => world.run(`fill ${c.at(...a).join(' ')} ${c.at(...b).join(' ')} ${block}`)
  c.chest = async (dx, dy, dz, items = {}, block = 'chest') => {
    await c.put(dx, dy, dz, block)
    let slot = 0
    if (Object.keys(items).length) await world.run(Object.entries(items).map(([item, n]) => `replaceitem block ${c.at(dx, dy, dz).join(' ')} slot.container ${slot++} ${item} ${n}`))
  }
  c.summon = (type, dx, dy, dz, event = '') => world.run(`summon ${type} ${c.at(dx, dy, dz).join(' ')} 0 0 ${event}`.trim())
  c.give = (items, who = bot) => Object.keys(items).length ? world.run(Object.entries(items).map(([item, n]) => `give ${who.name} ${item} ${n}`)) : null
  c.player = (who = bot) => world.see('player', who.name)
  c.tally = (who = bot) => world.see('tally', who.name)
  // What the server has in its bag, on its body and in its other hand.
  c.count = async (item, who = bot) => {
    const p = await c.player(who)
    return p ? [...p.bag, ...Object.values(p.worn)].filter(t => item instanceof RegExp ? item.test(t.id) : t.id === item).reduce((n, t) => n + t.n, 0) : 0
  }
  c.blocks = async (a, b) => (await world.see('count', c.at(...a), c.at(...b))).counts
  c.chests = (a, b) => world.see('chests', c.at(...a), c.at(...b))
  c.near = (type, r = 30) => world.see('near', ...c.at(), r, type)
  c.order = (...words) => { c.working = true; return bot.order(...words.map(String)) } // its job, whose end counts as its word that it's done
  c.say = (sentence, who = bot) => who.order('tell', sentence)
  c.ask = (order, answer = /Command from console: .*/, who = bot) => who.ask(order, answer) // orders a page doesn't take, as if typed in the console
  c.orderOf = function* (wide, deep) { for (let x = 0; x < wide; x++) for (let z = 0; z < deep; z++) yield [x, z] } // within a layer, as `see blocks` gives them
  c.far = async (dx, dz, who = bot) => { const p = await c.player(who); const [x, , z] = c.at(dx, 0, dz); return p ? Math.hypot(p.at.x - x - 0.5, p.at.z - z - 0.5) : Infinity }
  return c
}

async function settle (c) {
  const { world, bots, trial } = c
  const names = bots.map(b => b.name)
  await world.run(names.map(n => `effect ${n} resistance 1000 255 true`))
  c.origin = trial.land ? world.places[c.number] : [(c.number % 8) * LANE, FLAT, Math.floor(c.number / 8) * LANE]
  if (!c.origin) throw new Error(`there are only ${world.places.length} open places`)
  const [x, y, z] = c.origin
  await until('the land', 60, async () => {
    await world.run(names.map(n => `tp ${n} ${x} ${y + 1} ${z}`))
    await sleep(700)
    return await world.see('ground', x + 24, z) && world.see('ground', x - 24, z)
  })
  if (!trial.land && trial.pad?.floor) await c.fill([-(trial.pad.half ?? 14), -1, -(trial.pad.half ?? 14)], [trial.pad.half ?? 14, -1, trial.pad.half ?? 14], trial.pad.floor)
  if (trial.prepare) await trial.prepare(c)
  await until('standing in its place', 90, async () => {
    await world.run(bots.map((b, i) => `tp ${b.name} ${x + i % 4} ${y} ${z + (i >> 2)}`))
    await sleep(1500)
    const s = await Promise.all(bots.map(b => b.state()))
    if (s.some(s => !s.position || Math.abs(s.position.y - y) > 2)) return false
    const maps = await Promise.all(bots.map(b => b.ask('map', /Mapped \d+ chunks.*/)))
    return maps.every(m => !/Mapped 0 |unknown/.test(m))
  })
  for (const b of bots) if (trial.kit) await c.give(trial.kit, b)
  if (trial.wear) await world.run(names.flatMap(n => Object.entries(trial.wear).map(([slot, item]) => `replaceitem entity ${n} slot.armor.${slot} 0 ${item}`)))
  await sleep(1500)
  await world.run(names.map(n => `effect ${n} clear`))
  if (trial.ready) await trial.ready(c)
  for (const n of names) await world.see('forget', n)
  c.working = false
}

// The bot has ended its job, if it had one.
const idle = (s) => !s.job && !s.walking && !s.order

async function attempt (c) {
  const { trial, bots, bot } = c
  const row = { trial: trial.name, spot: c.spot + 1, end: 'done' }
  try { await settle(c) } catch (e) { return { ...row, end: 'not set up', note: e.message, seconds: 0, deaths: 0, damage: 0 } }
  row.at = c.origin
  const from = bots.map(b => b.log.length)
  const began = Date.now()
  const limit = trial.seconds ?? 120
  let ended = 0
  let last = null
  try {
    if (typeof trial.order === 'function') row.said = await trial.order(c)
    else if (trial.order) row.said = await c.order(...trial.order)
    for (;;) {
      last = await trial.check(c)
      const now = Date.now()
      if (last === true || last?.ok) break
      if (now - began > limit * 1000) { row.end = 'out of time'; break }
      const lost = bots.find(b => b.exit !== undefined)
      if (lost) { row.end = 'the program ended'; row.note = lost.log.slice(-300); break }
      // It thinks it's finished, but the server doesn't. Things on their way get ten seconds.
      if (c.working && !trial.long) {
        const s = await bot.state().catch(() => null)
        if (s && idle(s)) { ended ||= now; if (now - ended > 10000) { row.end = 'stopped short'; break } } else ended = 0
      }
      await sleep(500)
    }
  } catch (e) { row.end = 'failed'; row.note = e.message }
  row.seconds = (Date.now() - began) / 1000
  if (last?.note && !row.note) row.note = last.note
  if (last?.score !== undefined) row.score = last.score
  if (row.end === 'done' && trial.after) {
    try { const n = await trial.after(c); if (typeof n === 'string') row.note = n } catch (e) { row.end = 'spoiled'; row.note = e.message }
  }
  const tallies = await Promise.all(bots.map(b => c.tally(b).catch(() => ({}))))
  row.deaths = tallies.reduce((n, t) => n + (t.deaths?.length || 0), 0)
  row.damage = Math.round(tallies.reduce((n, t) => n + (t.damage || 0), 0))
  const log = bots.map((b, i) => b.log.slice(from[i])).join('')
  const lines = log.trim().split(/\r?\n/).filter(l => !/\] (Route|Server corrected|Panel|Command from|<)/.test(l))
  row.last = lines.at(-1)?.replace(/^\[[\d:]+\] /, '')
  if (row.end !== 'done') { row.tail = lines.slice(-12); row.tally = tallies }
  return row
}

// ---- One build in one kind of world ----

const worlds = new Map() // for --hold

async function runWorld (build, extra, trials, round, logs, keep) {
  const label = `trial-${build.name}-${process.pid}-${worlds.size}`
  const spots = Number(opt.bots)
  worlds.set(label, null)
  const home = path.join(logs, `${build.name}-${round}-${worlds.size}`)
  fs.mkdirSync(home)
  const world = await openWorld(label, extra, home)
  worlds.set(label, world)
  world.build = build.name
  const lanes = []
  let made = 0
  for (const trial of trials) for (let spot = 0; spot < (trial.most ? Math.min(trial.most, spots) : spots); spot++) lanes.push({ trial, spot, team: trial.team || 1 })
  const ports = await freePorts(lanes.reduce((n, l) => n + l.team, 0))
  const bots = world.bots = []
  const joined = []
  for (const l of lanes) {
    l.bots = []
    if (l.trial.together) {
      const names = Array.from({ length: l.team }, () => `TestBot${++made}`)
      l.bots = await startCrowd(build.program, names, home, world.port, ports[made - 1], { autoFood: false, autoChores: false, autoGear: false, listenTo: ['TestPlayer'], ...l.trial.settings }, l.trial.plans)
      for (const b of l.bots) {
        bots.push(b)
        await b.join()
        joined.push(until(`${b.name} joining`, 150, () => b.spawns() > 0))
        joined.at(-1).catch(() => {})
      }
      continue
    }
    for (let i = 0; i < l.team; i++) {
      // Bots take each other for friends by their names, so one that plays a person needs another kind of name.
      const name = `${l.trial.person && i === l.team - 1 ? 'Walker' : 'TestBot'}${++made}`
      const b = startBot(build.program, name, home, world.port, ports[made - 1], { autoFood: false, autoChores: false, autoGear: false, reconnectSeconds: 0, joinSeconds: 120, listenTo: ['TestPlayer'], ...l.trial.settings })
      bots.push(b); l.bots.push(b)
      joined.push(until(`${name} joining`, 150, () => { if (b.exit !== undefined) throw new Error(`${name} ended: ${b.log.slice(-300)}`); return b.spawns() > 0 }))
      joined.at(-1).catch(() => {})
      await sleep(200)
      // The server sends each of them the world around it: four on their way at once is enough.
      await until('room to join', 150, () => bots.filter(b => b.exit === undefined && !b.spawns()).length < 4)
    }
  }
  await Promise.all(joined)
  say(`${build.name}: ${bots.length} bots are in, for ${trials.map(t => t.name).join(', ')}`)
  const clock = async () => ({ ...await world.see('clock'), at: Date.now() })
  const from = await clock()
  const rows = await Promise.all(lanes.map(async (l, i) => {
    const row = { build: build.name, round, ...await attempt(lane(world, l.trial, i, l.bots, l.spot)) }
    keep(row)
    say(`  ${row.build} ${row.trial} #${row.spot}: ${row.end} in ${row.seconds.toFixed(0)} s${row.score !== undefined ? `, score ${row.score}` : ''}${row.deaths ? `, died ${row.deaths}x` : ''}${row.end === 'done' ? row.note ? `. ${row.note}` : '' : `. ${row.note || ''} | ${row.last || row.said || ''}`}`)
    return row
  }))
  const to = await clock()
  const pace = (to.tick - from.tick) / (to.at - from.at) * 1000
  for (const r of rows) r.pace = pace
  if (pace < 19) say(`  ${build.name}: the server only managed ${pace.toFixed(1)} of 20 ticks a second, so times are too long. Use fewer bots.`)
  if (!opt.hold) await closeWorld(label)
}

async function closeWorld (label) {
  const world = worlds.get(label)
  for (const b of world.bots) b.leave()
  await until('the bots leaving', 10, () => world.bots.every(b => b.exit !== undefined)).catch(() => {})
  await stopServer(world.server)
  fs.rmSync(world.folder, { recursive: true, force: true })
}

// ---- The results ----

function table (head, rows) {
  const all = [head, ...rows].map(r => r.map(String))
  const wide = head.map((_, i) => Math.max(...all.map(r => r[i].length)))
  for (const r of all) console.log(r.map((c, i) => c.padEnd(wide[i])).join('  '))
}

function show (rows, trials) {
  const builds = opt.builds.split(',').map(b => b.split('=')[0]).filter(b => rows.some(r => r.build === b)) // the first is what the others are held against
  console.log()
  table(['Trial', 'Build', 'Done', 'Usual time', 'Slowest', 'Score', 'Deaths', 'Damage', 'What went wrong'], trials.flatMap(t => builds.map(b => {
    const mine = rows.filter(r => r.trial === t.name && r.build === b)
    const good = mine.filter(r => r.end === 'done')
    const wrong = {}
    for (const r of mine) if (r.end !== 'done') wrong[r.end] = (wrong[r.end] || 0) + 1
    const scores = mine.map(r => r.score).filter(s => s !== undefined)
    return [t.name, b, `${good.length}/${mine.length}`, good.length ? `${median(good.map(r => r.seconds)).toFixed(1)} s` : '-', good.length ? `${Math.max(...good.map(r => r.seconds)).toFixed(1)} s` : '-', scores.length ? median(scores).toFixed(1) : '-', mine.reduce((n, r) => n + r.deaths, 0), mine.reduce((n, r) => n + r.damage, 0), Object.entries(wrong).map(([k, n]) => `${n}x ${k}`).join(', ')]
  })))
  if (builds.length < 2) return
  console.log()
  for (const t of trials) {
    const line = builds.slice(1).map(b => `${b}: ${verdict(rows.filter(r => r.trial === t.name), builds[0], b, t)}`)
    console.log(`${t.name}, against ${builds[0]}. ${line.join('. ')}`)
  }
}

// How often it works comes first, then the score or the time at the places both finished.
function verdict (rows, old, now, trial) {
  const of = (b) => rows.filter(r => r.build === b && r.end !== 'not set up')
  const rate = (b) => of(b).filter(r => r.end === 'done').length / of(b).length
  const n = Math.min(of(old).length, of(now).length)
  if (n < 5) return 'too few places to say'
  const gap = rate(now) - rate(old)
  if (Math.abs(gap) >= 0.3) return gap > 0 ? 'BETTER, works more often' : 'WORSE, works less often'
  const by = trial.higher !== undefined ? 'score' : 'seconds'
  const pairs = of(now).flatMap(a => { const b = of(old).find(b => b.spot === a.spot && b.round === a.round); return b && a.end === 'done' && b.end === 'done' && b[by] ? [a[by] / b[by]] : [] })
  if (pairs.length < 4) return 'too few places where both finished'
  const middle = median(pairs)
  const agree = pairs.filter(r => (r < 1) === (middle < 1)).length / pairs.length
  if (Math.abs(middle - 1) < 0.1 || agree < 0.75) return 'about the same'
  const good = by === 'score' ? (middle > 1) === trial.higher : middle < 1
  return `${good ? 'BETTER' : 'WORSE'}, ${Math.round(Math.abs(1 - middle) * 100)}% ${middle < 1 ? 'less' : 'more'} ${by === 'score' ? 'score' : 'time'}`
}

// ---- Questions while it's held open ----

function answering (port) {
  const HELP = 'server <order> | see <what> <JSON values> | bot <name> <order> | tell <name> <sentence> | state <name> | log <name> [lines] | worlds | stop'
  http.createServer(async (q, r) => {
    let body = ''
    for await (const d of q) body += d
    const reply = (v) => r.end((typeof v === 'string' ? v : JSON.stringify(v, null, 1)) + '\n')
    try {
      const open = [...worlds.values()].filter(Boolean)
      const name = q.url.slice(1)
      const world = open.find(w => w.label === name || w.build === name) || open[0]
      const [, word, rest] = /^(\S*)\s*([^]*)$/.exec(body.trim())
      const [who, ...args] = rest.split(/\s+/)
      const bot = world.bots.find(b => b.name === who)
      if (/^(bot|tell|state|log)$/.test(word) && !bot) return reply(`No bot called ${who}. There are ${world.bots.map(b => b.name).join(', ')}`)
      switch (word) {
        case 'worlds': return reply(open.map(w => ({ label: w.label, build: w.build, port: w.port, folder: w.folder })))
        case 'server': { const from = world.server.log.length; world.server.tell(rest); await sleep(700); return reply(world.server.log.slice(from)) }
        case 'see': return reply(await world.see(who, ...JSON.parse(`[${args.join(' ')}]`)))
        case 'bot': return reply(await bot.order(...args))
        case 'tell': return reply(await bot.order('tell', args.join(' ')))
        case 'state': return reply(await bot.state())
        case 'log': return reply(bot.log.split('\n').slice(-(Number(args[0]) || 30)).join('\n'))
        case 'stop': reply('Stopping'); for (const w of open) await closeWorld(w.label); return process.exit()
        default: return reply(HELP)
      }
    } catch (e) { reply(`Error: ${e.message}`) }
  }).listen(port, '127.0.0.1', () => say(`Held open. Ask with: curl -d 'see clock' http://127.0.0.1:${port}/  (${HELP}). With several builds, put the build's name after the slash.`))
}

async function main () {
  const known = {}
  for (const f of [path.join(__dirname, 'trials.js'), ...opt.file.map(f => path.resolve(f))]) for (const [name, t] of Object.entries(require(f))) known[name] = { ...t, name }
  if (opt.list || !positionals.length) return table(['Trial', 'What has to be true'], Object.values(known).map(t => [t.name, t.about]))
  if (!opt.server || !fs.existsSync(path.join(opt.server, EXE))) throw new Error(`Say where the server is: --server <folder with ${EXE}>, or set BDS`)
  const trials = positionals.flatMap(p => p.split(',')).filter(Boolean).map(n => { if (!known[n]) throw new Error(`There's no trial called ${n}. --list shows them`); return known[n] })
  const builds = opt.builds.split(',').map(b => { const [name, ...p] = b.split('='); const program = path.resolve(p.join('=')); if (!fs.existsSync(program)) throw new Error(`${program} isn't there`); return { name, program } })
  const logs = path.join(path.resolve(opt.home), 'logs', `trial-${new Date().toISOString().replace(/[:.]/g, '-')}`)
  fs.mkdirSync(logs, { recursive: true })
  say(`Logs: ${logs}`)
  // Trials that need another kind of world, such as one at night, get a server of their own.
  const kinds = new Map()
  for (const t of trials) { const key = JSON.stringify({ land: !!t.land, ...t.world }); kinds.set(key, [...(kinds.get(key) || []), t]) }
  for (const kind of new Set(trials.map(t => t.land ? 'land' : 'flat'))) await makeWorld(kind, logs)
  if (opt.make) return
  const rows = []
  // Written down one by one, so that there's something to show if it's broken off.
  const keep = (row) => { if (row) rows.push(row); for (const f of [path.join(logs, 'results.json'), opt.out].filter(Boolean)) fs.writeFileSync(f, JSON.stringify(rows, null, 1)) }
  let shown = false
  process.on('exit', () => { if (!shown) show(rows, trials) })
  for (let round = 1; round <= Number(opt.rounds); round++) {
    await Promise.all(builds.flatMap(b => [...kinds].map(async ([key, list]) => {
      try { await runWorld(b, JSON.parse(key), list, round, logs, keep) } catch (e) { say(`${b.name}: this one didn't work out: ${e.message}`); process.exitCode = 2 }
      keep()
    })))
  }
  show(rows, trials)
  shown = true
  console.log(`\nLogs and results: ${logs}`)
  if (opt.hold) { const [port] = await freePorts(1); answering(port); await new Promise(() => {}) }
  if (rows.some(r => r.end !== 'done')) process.exitCode ||= 1
}

main().then(() => process.exit(), (e) => { console.error(e.message); process.exit(2) })
