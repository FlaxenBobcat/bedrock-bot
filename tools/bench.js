// Times the bot at its usual jobs, always on the same land: node tools/bench.js --server <folder> [--bot <program>] --name <name>
// Then sets two versions side by side: node tools/bench.js --compare <old name>,<new name>
// See docs/benchmarks.md. The idea comes from RAZKOM's BedrockBot (https://github.com/RAZKOM/BedrockBot).

const { parseArgs } = require('node:util')
const fs = require('node:fs')
const path = require('node:path')
const { EXE, PROGRAM, HOME, sleep, say, until, claimPorts, freePorts, copyServer, startServer, stopServer, startBot } = require('./test-server')

const { values: opt } = parseArgs({
  options: {
    server: { type: 'string', default: process.env.BDS },
    bot: { type: 'string', default: PROGRAM },
    home: { type: 'string', default: HOME },
    name: { type: 'string' }, // what to keep the results under
    jobs: { type: 'string' }, // only these, such as wood,iron
    rounds: { type: 'string', default: '1' }, // how often to do it all
    compare: { type: 'string' } // two names: don't run anything, only show the difference
  }
})

// Spots in the world with this seed: where a bot starts, and where it walks to. They are on open land with trees near.
const SEED = '12'
const SPOTS = [
  { x: 250, y: 67, z: 0, to: [250, -110] },
  { x: -240, y: 74, z: 180, to: [-335, 204] },
  { x: 45, y: 90, z: -320, to: [39, -220] },
  { x: 401, y: 125, z: -255, to: [291, -249] },
  { x: -607, y: 64, z: 361, to: [-607, 250] }
]

const TOOLS = { stone_pickaxe: 2, stone_axe: 1, stone_shovel: 1 }
const IRON_TOOLS = { iron_pickaxe: 1, iron_axe: 1, iron_shovel: 1 }
const LOOT = ['dirt', 'cobblestone', 'oak_log', 'sand', 'gravel', 'coal', 'raw_iron', 'raw_copper', 'raw_gold', 'redstone', 'lapis_lazuli', 'diamond', 'string', 'bone', 'gunpowder', 'rotten_flesh', 'leather', 'feather', 'wheat', 'wheat_seeds']

const mine = (what, count, item, limit, kit = TOOLS) => ({ order: ['mine', what, String(count)], item, want: count, limit, kit })

// `order` is what the bot is told, `item` what it should have `want` more of afterwards (`gives`: fewer of), `kit` what it
// starts with. After `limit` seconds it is told to stop.
const JOBS = {
  wood: mine('wood', 16, /_(log|stem)$/, 240),
  cobble: mine('cobble', 32, /^cobble(stone|d_deepslate)$/, 240),
  coal: mine('coal', 16, /^(char)?coal$/, 300),
  iron: mine('iron', 8, /^raw_iron$/, 420),
  diamond: mine('diamond', 2, /^diamond$/, 600, IRON_TOOLS),
  pickaxe: { order: ['get', 'iron_pickaxe'], item: /^iron_pickaxe$/, want: 1, limit: 600, kit: {} }, // from nothing
  harvest: { order: ['harvest'], item: /^wheat$/, want: 80, limit: 300, kit: {}, prepare: field },
  chest: { order: ['deposit'], item: new RegExp(`^(${LOOT.join('|')})$`), want: LOOT.length * 16, gives: true, limit: 60, kit: Object.fromEntries(LOOT.map(i => [i, 16])), prepare: chest },
  walk: { order: (spot) => ['goto', ...spot.to.map(String)], limit: 240, kit: {} }
}

// ---- What a job needs in the world ----

// Changes blocks, and makes sure that it worked.
async function change (server, line) {
  const [answer] = await server.ask(line, /blocks filled|Block placed|Cannot place.*|Syntax error.*|could not.*/i, 10)
  if (!/filled|Block placed/.test(answer)) throw new Error(`"${line}" was answered with "${answer}"`)
}

// A flat, empty square of grass beside the bot, `size` blocks wide. Returns its corner.
async function clearing (server, { x, y, z }, size) {
  const [a, b] = [x + 2, z - (size >> 1)]
  await change(server, `fill ${a} ${y - 3} ${b} ${a + size - 1} ${y - 1} ${b + size - 1} grass_block`)
  await change(server, `fill ${a} ${y} ${b} ${a + size - 1} ${y + 7} ${b + size - 1} air`)
  return [a, b]
}

// 80 ripe wheat around one block of water.
async function field (server, spot) {
  const [a, b] = (await clearing(server, spot, 13)).map(v => v + 2)
  const { y } = spot
  await change(server, `fill ${a} ${y - 1} ${b} ${a + 8} ${y - 1} ${b + 8} farmland ["moisturized_amount"=7]`)
  await change(server, `setblock ${a + 4} ${y - 1} ${b + 4} water`)
  await change(server, `fill ${a} ${y} ${b} ${a + 8} ${y} ${b + 8} wheat ["growth"=7]`)
}

async function chest (server, spot) {
  const [a, b] = await clearing(server, spot, 13)
  await change(server, `setblock ${a + 5} ${spot.y} ${b + 6} chest`)
}

// ---- One run ----

const apart = (a, b) => Math.hypot(a.x - b.x, a.z - b.z)
const median = (list) => { const s = [...list].sort((a, b) => a - b); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : NaN }

const count = (state, item) => item ? state.items.filter(i => i && item.test(i.id)).reduce((n, i) => n + i.count, 0) : 0

// What it's doing, without the numbers: "Getting coal (3 coal to go)" is "Getting coal".
const activity = (state) => state.task.replace(/\(.*|[-\d.,]+/g, '').replace(/\s+/g, ' ').trim()

// Puts the bot at its spot, once the land there is ready.
async function place (server, bot, spot) {
  await until(`${bot.name} at its spot`, 90, async () => {
    // Too early, and it falls through land that isn't there yet.
    server.tell(`tp ${bot.name} ${spot.x} ${spot.y} ${spot.z}`)
    await sleep(3000)
    const { position } = await bot.state()
    if (!position || apart(position, spot) > 2 || Math.abs(position.y - spot.y) > 1) return false
    return !/Mapped 0 |unknown/.test(await bot.ask('map', /Mapped \d+ chunks.*/))
  })
}

async function equip (server, bot, job) {
  for (const [item, n] of Object.entries(job.kit)) server.tell(`give ${bot.name} ${item} ${n}`)
  await until(`the things for ${bot.name}`, 20, async () => {
    const s = await bot.state()
    return Object.entries(job.kit).every(([item, n]) => count(s, new RegExp(`^${item}$`)) >= n)
  })
}

// From the order to the end of the job, as the bot's own log tells it.
async function time (bot, spot, name, job) {
  const before = await bot.state()
  const from = bot.log.length
  const row = { job: name, spot: SPOTS.indexOf(spot) + 1, end: 'done', damage: 0, walked: 0, doing: {} }
  let last = before
  const began = Date.now()
  const order = typeof job.order === 'function' ? job.order(spot) : job.order
  let label = null
  try {
    row.said = await bot.order(...order)
    label = (await bot.state()).job
  } catch (e) { row.end = 'failed'; row.said = e.message }
  let look = began
  while (row.end === 'done') {
    const s = await bot.state().catch(() => null)
    const now = Date.now()
    if (!s?.online) { row.end = 'left the game'; break }
    const what = activity(s)
    row.doing[what] = (row.doing[what] || 0) + (now - look) / 1000
    look = now
    row.walked += Math.hypot(s.position.x - last.position.x, s.position.y - last.position.y, s.position.z - last.position.z)
    row.damage += Math.max(0, last.health - s.health)
    last = s
    // Afterwards it may start something of its own.
    if (order[0] === 'goto' ? !s.walking : s.job !== label || !label) break
    if (now - began > job.limit * 1000) { row.end = 'out of time'; await bot.order('stop').catch(() => {}); break }
    await sleep(100)
  }
  row.seconds = (Date.now() - began) / 1000
  const log = bot.log.slice(from)
  const gaveUp = /(I had to give up on|I'm stuck at) .*/.exec(log)
  if (gaveUp && row.end === 'done') row.end = 'failed'
  row.deaths = log.split('Died (').length - 1
  if (job.item) {
    await sleep(500) // the last of it may still be on its way into the bag
    const change = count(await bot.state().catch(() => last), job.item) - count(before, job.item)
    row.got = Math.max(0, job.gives ? -change : change)
    row.want = job.want
    if (row.end === 'done' && row.got < row.want) row.end = 'too few'
  } else if (row.end === 'done' && apart(last.position, { x: spot.to[0], z: spot.to[1] }) > 3) row.end = 'not there'
  const lines = log.trim().split(/\r?\n/).filter(l => !/\] (Route|Server corrected|Panel|Command from|<)/.test(l))
  row.said = gaveUp?.[0] || lines.at(-1)?.replace(/^\[[\d:]+\] /, '') || row.said
  return row
}

// One job at all spots at once, each with a bot of its own, in a world nobody has touched.
async function runJob (name, base, logs) {
  const job = JOBS[name]
  // Ports of its own every time: Linux keeps a port for a minute after a server has ended.
  const [port, port6] = await freePorts(2)
  const folder = await copyServer({ ...opt, seed: SEED }, base, { 'server-port': port, 'server-portv6': port6, difficulty: 'peaceful', 'view-distance': 10 })
  const home = path.join(logs, `${name}-${fs.readdirSync(logs).length}`)
  fs.mkdirSync(home)
  const server = await startServer(folder, path.join(home, 'server.log'))
  for (const rule of ['domobspawning false', 'dodaylightcycle false', 'doweathercycle false', 'keepinventory true', 'spawnradius 3']) server.tell(`gamerule ${rule}`)
  server.tell('time set noon')
  const version = /Version:? ([\d.]+)/.exec(server.log)?.[1]
  const bots = SPOTS.map((_, i) => startBot(opt.bot, `TestBot${i + 1}`, home, port, base + 2 + i, { autoFood: false, reconnectSeconds: 0 }))
  try {
    await until('the bots joining', 60, () => {
      const lost = bots.find(b => b.exit !== undefined)
      if (lost) throw new Error(`${lost.name} ended (${lost.exit}): ${lost.log.slice(-800)}`)
      return bots.every(b => b.spawns() > 0)
    })
    await Promise.all(bots.map((b, i) => place(server, b, SPOTS[i])))
    // One after the other, to know which answer belongs to what.
    if (job.prepare) for (const spot of SPOTS) await job.prepare(server, spot)
    await Promise.all(bots.map(b => equip(server, b, job)))
    await sleep(2000)
    const clock = async () => { const m = await server.ask('time query gametime', /(?:Gametime|game ?time)\D*(\d+)/i, 20); return { ticks: Number(m[1]), at: Date.now() } }
    const from = await clock()
    const rows = await Promise.all(bots.map((b, i) => time(b, SPOTS[i], name, job)))
    const to = await clock()
    const pace = (to.ticks - from.ticks) / (to.at - from.at) * 1000
    for (const row of rows) {
      Object.assign(row, { version, pace })
      say(`  spot ${row.spot}: ${row.end} in ${row.seconds.toFixed(1)} s${row.want ? `, got ${row.got} of ${row.want}` : ''}${row.deaths ? `, died ${row.deaths}x` : ''}${row.end === 'done' ? '' : `. ${row.said}`}`)
    }
    if (pace < 19) say(`  The server only managed ${pace.toFixed(1)} of 20 ticks a second, so these times are too long. Close other programs.`)
    return rows
  } finally {
    for (const b of bots) b.leave()
    await until('the bots leaving', 10, () => bots.every(b => b.exit !== undefined)).catch(() => {})
    await stopServer(server)
  }
}

// ---- The results ----

const resultFile = (name) => path.join(path.resolve(opt.home), 'bench', `${name}.json`)

function readRows (name) {
  if (!fs.existsSync(resultFile(name))) throw new Error(`There are no results called ${name}. Make them with --name ${name}`)
  return JSON.parse(fs.readFileSync(resultFile(name), 'utf8'))
}

function table (head, rows) {
  const all = [head, ...rows].map(r => r.map(String))
  const wide = head.map((_, i) => Math.max(...all.map(r => r[i].length)))
  for (const r of all) console.log(r.map((c, i) => i ? c.padStart(wide[i]) : c.padEnd(wide[i])).join('  '))
}

const jobsIn = (...lists) => Object.keys(JOBS).filter(j => lists.every(rows => rows.some(r => r.job === j)))
const sum = (rows, key) => rows.reduce((n, r) => n + (r[key] || 0), 0)
const done = (rows) => rows.filter(r => r.end === 'done')
const seconds = (rows) => rows.length ? `${median(rows.map(r => r.seconds)).toFixed(1)} s` : '-'

function show (rows) {
  table(['Job', 'Done', 'Usual time', 'Quickest', 'Slowest', 'Got an hour', 'Deaths', 'Most time went to'], jobsIn(rows).map(j => {
    const mine = rows.filter(r => r.job === j)
    const times = done(mine).map(r => r.seconds)
    const doing = {}
    for (const r of mine) for (const [k, s] of Object.entries(r.doing)) doing[k] = (doing[k] || 0) + s
    const all = Object.values(doing).reduce((a, b) => a + b, 0)
    const most = Object.entries(doing).sort((a, b) => b[1] - a[1]).filter(([, s]) => s > all / 20).slice(0, 3).map(([k, s]) => `${k} ${Math.round(100 * s / all)}%`)
    return [j, `${times.length} of ${mine.length}`, seconds(done(mine)), ...[Math.min, Math.max].map(f => times.length ? `${f(...times).toFixed(1)} s` : '-'),
      JOBS[j].item && !JOBS[j].gives ? Math.round(sum(mine, 'got') / sum(mine, 'seconds') * 3600) : '-', sum(mine, 'deaths'), most.join(', ')]
  }))
}

// Times differ from run to run, so a difference only counts if it's over 10% and nearly all the spots agree.
function verdict (old, now) {
  const [a, b] = [old, now].map(rows => done(rows).length / rows.length)
  if (a !== b && Math.abs(a - b) >= 0.4) return b > a ? 'better: finishes more often' : 'worse: finishes less often'
  const ratios = SPOTS.flatMap((_, i) => {
    const [x, y] = [old, now].map(rows => median(done(rows).filter(r => r.spot === i + 1).map(r => r.seconds)))
    return x && y ? [y / x] : []
  })
  if (ratios.length < 3) return 'too few finished to say'
  const middle = median(ratios)
  const agree = ratios.filter(r => (r < 1) === (middle < 1)).length
  if (Math.abs(middle - 1) < 0.1 || agree < ratios.length * 0.8) return 'about the same'
  return `${Math.round(Math.abs(1 - middle) * 100)}% ${middle < 1 ? 'less' : 'more'} time`
}

function compare (a, b) {
  const [old, now] = [readRows(a), readRows(b)]
  const versions = new Set([...old, ...now].map(r => r.version))
  if (versions.size > 1) console.log(`Careful: these ran on different versions of the game (${[...versions].join(', ')}), where the land can differ.\n`)
  table(['Job', `Done: ${a}`, b, `Usual time: ${a}`, b, 'Verdict'], jobsIn(old, now).map(j => {
    const [x, y] = [old, now].map(rows => rows.filter(r => r.job === j))
    return [j, `${done(x).length} of ${x.length}`, `${done(y).length} of ${y.length}`, seconds(done(x)), seconds(done(y)), verdict(x, y)]
  }))
}

async function main () {
  if (opt.compare) {
    const names = opt.compare.split(',')
    if (names.length !== 2) throw new Error('--compare takes two names, such as --compare old,new')
    return compare(...names)
  }
  if (!opt.server || !fs.existsSync(path.join(opt.server, EXE))) throw new Error(`Say where the server is: --server <folder with ${EXE}>, or set BDS`)
  if (!/^[\w.-]+$/.test(opt.name || '')) throw new Error('Say what to call the results: --name before, for example')
  if (!fs.existsSync(opt.bot)) throw new Error(`${opt.bot} isn't there. Make it first: cargo build --release`)
  if (!(Number(opt.rounds) >= 1)) throw new Error('--rounds takes a number, such as 3')
  const jobs = opt.jobs ? opt.jobs.split(',') : Object.keys(JOBS)
  const odd = jobs.filter(j => !JOBS[j])
  if (odd.length) throw new Error(`There's no job called ${odd[0]}. There are: ${Object.keys(JOBS).join(', ')}`)
  const { base, lock } = await claimPorts()
  const logs = path.join(path.resolve(opt.home), 'logs', `bench-${opt.name}-${new Date().toISOString().replace(/[:.]/g, '-')}`)
  fs.mkdirSync(logs, { recursive: true })
  fs.mkdirSync(path.dirname(resultFile(opt.name)), { recursive: true })
  say(`Bot: ${path.resolve(opt.bot)}. Logs: ${logs}`)
  const rows = []
  for (let round = 0; round < Number(opt.rounds); round++) {
    for (const name of jobs) {
      say(`${name}, round ${round + 1} of ${opt.rounds}`)
      try { rows.push(...await runJob(name, base, logs)) } catch (e) { say(`  This one didn't work out: ${e.message}`); process.exitCode = 1 }
      if (rows.length) fs.writeFileSync(resultFile(opt.name), JSON.stringify(rows, null, 1))
    }
  }
  lock.close()
  console.log()
  show(rows)
  console.log(`\nKept as ${resultFile(opt.name)}`)
}

main().then(() => process.exit(), (e) => { console.error(e.message); process.exit(2) })
