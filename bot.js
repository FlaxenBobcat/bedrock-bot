// Minimal Bedrock bot: joins a server, shows up as a player, logs chat,
// and answers a few chat commands. Built on PrismarineJS/bedrock-protocol.
//
// Run:  node bot.js
// Settings live in config.json.

const nodePath = require('path')
const bedrock = require('bedrock-protocol')
require('./lean.js') // the library takes far too much memory for each packet
const config = require(process.env.BOT_CONFIG || './config.json')

// How button presses (input_data in player_auth_input) are encoded.
// "list": as the protocol data describes it (count, then each button). This
//         is the default, and what 1.26.60 accepted in testing.
// "bitset": one packed number; switches the field to the bitflags type.
//         1.26.60 dropped the connection when sent this way.
const BUTTON_FORMAT = config.buttonFormat || 'list'

function patchInputFlags (version) {
  const proto = require('minecraft-data')('bedrock_' + version).protocol
  const fields = proto.types.packet_player_auth_input?.[1]
  const field = fields?.find(f => f.name === 'input_data')
  const names = proto.types.InputData?.[1]?.mappings
  if (field?.type?.[0] === 'bitflags') return true // already patched
  if (!field || !names || field.type?.[0] !== 'array') return false
  const flags = []
  for (const [bit, name] of Object.entries(names)) flags[Number(bit)] = name
  field.type = ['bitflags', { type: 'varint64', big: true, flags }]
  return true
}

const prefix = config.commandPrefix || '!'
let client = null
let position = null // last known {x, y, z} of the bot
let reconnectTimer = null
let failures = 0 // tries to join since we were last in the game
let joinTimer = null
const JOIN_SECONDS = config.joinSeconds || 45
let tickTimer = null
let tick = 0n // game tick counter sent with each input packet
let dead = false
let stopping = false

const recentLog = []
let logId = 0

function log (...args) {
  const time = new Date().toLocaleTimeString()
  console.log(`[${time}]`, ...args)
  // The control panel shows recent lines, minus the very chatty ones.
  const text = args.join(' ')
  if (/^(Chunk |Server corrected|Step up|Gap ahead|Route to)/.test(text)) return
  recentLog.push({ id: ++logId, time, text })
  if (recentLog.length > 200) recentLog.shift()
}

// Send a chat message as the bot. The field list covers both newer (1.26.x)
// and older packet layouts; fields a version does not use are ignored.
// While orders come from the control panel, replies go there instead.
let quiet = false
let lastReply = ''
function say (message) {
  lastReply = message
  if (quiet) return log(message)
  if (!client) return
  log(`[says] ${message}`)
  client.queue('text', {
    needs_translation: false,
    category: 'authored',
    // Some 1.21.x versions list the authored type names inside the packet.
    chat: 'chat',
    whisper: 'whisper',
    announcement: 'announcement',
    type: 'chat',
    source_name: client.username,
    message,
    xuid: '',
    platform_chat_id: '',
    has_filtered_message: false,
    filtered_message: ''
  })
}

function fmt (p) {
  return p ? `${p.x.toFixed(1)}, ${p.y.toFixed(1)}, ${p.z.toFixed(1)}` : 'unknown'
}

// ---- Other players, so "!come" knows where the sender is ----
const players = new Map() // runtime id (string) -> { name, pos }

const roster = new Map() // everyone online: unique id -> name

// By name, or the start of one if only one player matches. Someone in view
// beats a last known position.
function findPlayer (name) {
  const want = name.toLowerCase()
  const all = [...players.values()].filter(p => p.pos).sort((a, b) => !!a.gone - !!b.gone)
  const exact = all.find(p => p.name.toLowerCase() === want)
  if (exact) return exact
  const close = all.filter(p => want.length >= 3 && p.name.toLowerCase().startsWith(want))
  return new Set(close.map(p => p.name)).size === 1 ? close[0] : null
}

// ---- Walking ----
// The server simulates movement from our inputs. Each tick we face the next
// point on our route, press "forward", and report where we expect to be. When
// the server disagrees it sends a correction, which we take (that also covers
// gravity and slopes).
//
// Routes come from the planner (router.js) over the block map built in world.js,
// and mover.js follows them. Without map data, or with no route, the bot walks straight.
const { Mover, Moves, Body, walker } = require('./mover')
const { Pathfinder, STEP, isWater, goalTest, guess } = require('./router')
const orders = require('./orders')
const { World } = require('./world')
const { useHttpSignalling } = require('./http-signalling')
const { rejoinWait } = require('./server-check')
const { Survival } = require('./survival')
const { loginSkin, skinRefused } = require('./skin')
const AIR = { name: 'air', boundingBox: 'empty' }
const { Worker, SOURCES, ALIASES, STAND_BACK, giveOrder, bench, ITEMS } = require('./worker')
const WALK_SPEED = 0.2158 // blocks per tick: normal walking, about 4.3 blocks a second
const ARRIVE_DISTANCE = 0.6 // horizontal blocks from the target that count as "there"
const EYE_HEIGHT = 1.62 // reported positions are at eye level
const SWIM_SPEED = 0.1 // blocks per tick in water, about half of walking
const MAX_REPLANS = 4 // route attempts before giving up on a !goto
let world = null
let pathfinder = null
let target = null // { x, z, label }: where we're ultimately going
let mover = null // plans and follows routes (mover.js)
const ownBlocks = new Set() // what we've put down on the way, kept when we reconnect
let moves = null // and moves for fighting (Moves in mover.js)
let replans = 0
let yaw = 0
let pitch = 0 // looking up (negative) or down
let worker = null // gathering and crafting jobs (worker.js)
let body = null // momentum and collisions (Body in mover.js)
let survival = null // gear, eating and fighting (survival.js)
let lastProgress = null // { index or dist, tick } for stuck detection
let lastShort = null // { dist, tick } for "should I jump?" checks (straight walking)
let buttonsOK = false // true once input_data can carry button presses

// Following: the route is refreshed as the player moves.
// Stays FOLLOW_DISTANCE away and never gives up until !stop.
const FOLLOW_DISTANCE = 2
let following = null // player name
const BOT_NAMES = orders.botNames(config.namesFile)
// Who may give orders in game chat: nobody, unless "listenTo" in the config names them.
const listensTo = orders.listeners(nodePath.resolve(__dirname, config.listenFile || process.env.BOT_CONFIG || 'config.json'))
const COUNTDOWN = 100n // ticks before a duel with a person starts
let ward = null // the player we're guarding, if any
let lastFollowPlan = 0n
const dist3 = (a, b) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z)

// The block a player's feet are in, from an eye-level position.
function feetOf (pos) {
  return {
    x: Math.floor(pos.x),
    y: Math.floor(pos.y - EYE_HEIGHT + 0.05),
    z: Math.floor(pos.z)
  }
}

// In the air, that's the ground we're above, if it's close.
function feetBlock () {
  const f = feetOf(position)
  if (!body || body.onGround || !world || inWater()) return f
  for (let down = 0; down <= 2; down++) {
    const below = world.getBlock(f.x, f.y - down - 1, f.z)
    if (below?.boundingBox === 'block') return { ...f, y: f.y - down }
  }
  return f
}

// A target at a player: their feet block, reached when the bot stands in it
// or in one of the 8 blocks around it, at the same height (give or take a step).
function playerTarget (p, label) {
  const f = feetOf(p.pos)
  return { x: f.x + 0.5, y: f.y, z: f.z + 0.5, label, near: true }
}

// Whether the bot is at the target: in the right block (or next to it, for a
// player) and at the right height when the height is known.
function atTarget () {
  const f = feetBlock()
  const tx = Math.floor(target.x)
  const tz = Math.floor(target.z)
  const range = target.near ? 1 : 0
  if (target.y != null && Math.abs(f.y - target.y) > 1) return false
  if (target.near) return Math.abs(f.x - tx) <= range && Math.abs(f.z - tz) <= range
  return Math.hypot(target.x - position.x, target.z - position.z) <= ARRIVE_DISTANCE
}

// Plan a route to target, and keep walking the old one meanwhile. A trip of
// ours leaves buildings alone, and rather walks a little further than dig.
const TRIP = { careful: true, digPenalty: 12, placePenalty: 12, near: 2.2 * STEP }
function plan () {
  lastProgress = null
  lastShort = null
  if (!mover || !position || !target) return false
  const goal = { x: Math.floor(target.x), y: target.y, z: Math.floor(target.z) }
  // Something in the way at the very spot: next to it will do. Without a height too, and stepIn() does the rest.
  const there = goal.y != null && mover.router.kind(goal.x, goal.y, goal.z)
  const full = goal.y == null || there && !there.open && !there.climb && !there.low && !there.water && !there.door
  mover.go(goalTest(goal, target.near || full ? 1 : 0), guess(goal), TRIP)
  return true
}

// Next to a place that was given without a height: go on into it if one plain step gets us there.
function stepIn () {
  if (target.y != null || target.near || target.in) return false
  const f = mover.feet()
  const step = mover.router.stepInto(f.x, f.y, f.z, Math.floor(target.x), Math.floor(target.z))
  if (!step) return false
  target.in = true
  mover.take(f, [step])
  return true
}

function goTo (t) {
  worker?.stop()
  ward = null
  following = null
  target = t
  replans = 0
  log(`Walking to ${t.label} (${t.x.toFixed(1)}, ${t.y ?? '?'}, ${t.z.toFixed(1)})`)
  plan()
}

function startGuarding () {
  const begin = () => {
    following = ward
    target = null
    mover?.stop()
    replans = 0
    settled = false
    log(`On guard by ${ward}`)
  }
  if (worker.hasAtLeast('iron', 'sword') && worker.hasAtLeast('iron', 'chestplate')) return begin()
  worker.start(`gearing up to guard ${ward}`, function * () {
    yield * worker.gear('iron')
    begin()
  })
}

function stopWalking (reason) {
  if (!target && !following) return
  log(`Stopped walking: ${reason}`)
  target = null
  following = null
  mover?.stop()
}

function standDown (reason) {
  ward = null
  stopWalking(reason)
}

// Whether we're partway through a gap jump: left the take-off block, not landed.
function midJump () { return !!mover?.jumping || !!moves?.jumping }

// Standing in someone's space: move to the freest spot close by, so bots don't
// pile up on each other or on the player they're with.
let settled = false
let spot = null // { x, y, z, until } we're moving to
const spreadPhase = BigInt([...config.username].reduce((t, c) => t * 7 + c.charCodeAt(0), 0) % 20)
function spreadOut (leader) {
  if (spot && (tick > spot.until || Math.hypot(spot.x + 0.5 - position.x, spot.z + 0.5 - position.z) < 0.3)) spot = null
  if (spot) return walkTo(spot, feetBlock())
  // Bots look at different moments, so two don't dodge the same way together.
  if (!pathfinder || !body?.onGround || (tick + spreadPhase) % 20n) return null
  const others = [...players.values()].filter(p => p.pos && !p.gone && Math.abs(p.pos.y - position.y) < 2)
  const room = (x, z) => Math.min(3, ...others.map(p => Math.hypot(p.pos.x - x, p.pos.z - z)))
  const here = room(position.x, position.z)
  if (here >= 1.8) return null
  const f = feetBlock()
  let best = null
  for (let dx = -3; dx <= 3; dx++) {
    for (let dz = -3; dz <= 3; dz++) {
      if (!dx && !dz) continue
      const x = f.x + dx
      const z = f.z + dz
      // Level ground all the way there.
      const n = Math.max(Math.abs(dx), Math.abs(dz)) * 2
      let clear = true
      for (let i = 1; i <= n && clear; i++) clear = pathfinder.standable(Math.round(f.x + dx * i / n), f.y, Math.round(f.z + dz * i / n))
      if (!clear) continue
      const away = Math.hypot(leader.pos.x - x - 0.5, leader.pos.z - z - 0.5)
      // A little randomness, so two bots don't keep choosing the same spot.
      const score = room(x + 0.5, z + 0.5) - Math.max(away - 3, 0) * 2 + Math.random() * 0.4
      if (!best || score > best.score) best = { x, y: f.y, z, score }
    }
  }
  if (best && best.score > here + 0.4) spot = { ...best, until: tick + 30n }
  return null
}

// Our own spot in a ring around the player when other bots are with them too,
// or null when we're alone. Every bot sorts the same names, so no two pick the
// same one.
function teamAround (p) {
  return [{ name: config.username }, ...[...players.values()].filter(o => o.pos && !o.gone && BOT_NAMES.test(o.name) && o.name !== config.username &&
    Math.hypot(o.pos.x - p.pos.x, o.pos.z - p.pos.z) < 16)].sort((a, b) => a.name < b.name ? -1 : 1)
}

function formationSpot (p) {
  const team = teamAround(p)
  if (team.length < 2 || !pathfinder || dist3(p.pos, position) > 16) return null
  const f = feetOf(p.pos)
  // Every block we could stand on near them.
  const free = []
  for (let dx = -5; dx <= 5; dx++) {
    for (let dz = -5; dz <= 5; dz++) {
      const x = f.x + dx
      const z = f.z + dz
      const away = Math.hypot(x + 0.5 - p.pos.x, z + 0.5 - p.pos.z)
      if (away < 1.5 || away > 5) continue
      const dy = [0, 1, -1, 2, -2].find(y => pathfinder.standable(x, f.y + y, z))
      if (dy !== undefined) free.push({ x, y: f.y + dy, z })
    }
  }
  // Go through the team in order, each taking the free block nearest to its
  // place in the ring and leaving room around it. We all get the same answer.
  for (const [index, mate] of team.entries()) {
    const angle = (index / team.length) * 2 * Math.PI + Math.PI / 4
    const ix = p.pos.x + Math.cos(angle) * 2.8
    const iz = p.pos.z + Math.sin(angle) * 2.8
    let best = null
    for (const c of free) {
      const d = Math.hypot(c.x + 0.5 - ix, c.z + 0.5 - iz)
      if (!best || d < best.d) best = { c, d }
    }
    if (!best) return null
    if (mate.name === config.username) return { x: best.c.x + 0.5, y: best.c.y, z: best.c.z + 0.5, label: following, near: false }
    for (let i = free.length - 1; i >= 0; i--) if (Math.hypot(free[i].x - best.c.x, free[i].z - best.c.z) < 1.9) free.splice(i, 1)
  }
  return null
}

// One tick of following: replan as the player moves.
function stepFollowing () {
  if (!following || !position || dead) return null
  const p = findPlayer(following)
  if (!p || !p.pos) return null // out of sight; wait until they're seen again
  const place = formationSpot(p)
  const want = place || playerTarget(p, following)
  const dist = Math.hypot(p.pos.x - position.x, p.pos.z - position.z)
  if (place) {
    // Several bots with the same person: each keeps to its own spot.
    const off = Math.hypot(place.x - position.x, place.z - position.z)
    if (!midJump() && off <= (settled ? 1.8 : 0.5) && Math.abs(feetBlock().y - place.y) <= 1) {
      settled = true
      target = null
      mover?.stop()
      return null
    }
  } else
  // Close enough: within FOLLOW_DISTANCE and on the same level as them (but
  // finish a jump first, rather than letting go of forward over the gap).
  // Once there, stay put until they've moved off a bit.
    if (!midJump() && dist <= (settled ? FOLLOW_DISTANCE + 2 : FOLLOW_DISTANCE) && Math.abs(feetBlock().y - want.y) <= 1) {
      settled = true
      target = null
      mover?.stop()
      return spreadOut(p)
    }
  settled = false
  // New route when we have none, or every second if they've moved to another block.
  const moved = !target || Math.abs(want.x - target.x) > 1 || Math.abs(want.z - target.z) > 1 || want.y !== target.y
  // Never mid-jump: a route planned from over the gap would steer us into it.
  if (!target || (moved && tick - lastFollowPlan >= 20n && !midJump())) {
    target = want
    lastFollowPlan = tick
    plan()
  }
  return stepWalking()
}

// Called when we've made no progress for a while. Returns false to give up.
function onStuck () {
  replans++
  if (following) {
    if (replans === 3) say(`I can't find a way to you, ${following}. I'll keep trying.`)
    lastFollowPlan = tick
    plan()
    return true
  }
  if (mover || replans > MAX_REPLANS) {
    say(`I'm stuck at ${fmt(position)} and can't find a way to ${target.label}.`)
    stopWalking('stuck')
    return false
  }
  log(`No progress, planning a new route (attempt ${replans})`)
  plan()
  return true
}

// Whether the bot's legs or chest are in water. It then holds jump to float up,
// as a player would; without that it sinks and drowns.
function inWater () {
  if (!world || !position) return false
  const x = Math.floor(position.x)
  const z = Math.floor(position.z)
  const feet = position.y - EYE_HEIGHT
  return isWater(world.getBlock(x, Math.floor(feet + 0.1), z)) || isWater(world.getBlock(x, Math.floor(feet + 1), z))
}

// The direction to look at a point from where we are.
function face (p) {
  const dx = p.x - position.x
  const dy = p.y - position.y
  const dz = p.z - position.z
  return { yaw: Math.atan2(-dx, dz) * 180 / Math.PI, pitch: -Math.atan2(dy, Math.hypot(dx, dz)) * 180 / Math.PI }
}

function moveToward (x, z, jump, speed = WALK_SPEED) {
  const dx = x - position.x
  const dz = z - position.z
  const dist = Math.hypot(dx, dz)
  if (dist < 1e-6) return { move: { x: 0, y: 0, z: 0 }, jump }
  // Bedrock yaw: 0 faces +Z (south), 90 faces -X (west).
  yaw = Math.atan2(-dx, dz) * 180 / Math.PI
  const step = Math.min(inWater() ? SWIM_SPEED : speed, dist)
  return { move: { x: (dx / dist) * step, y: 0, z: (dz / dist) * step }, jump }
}

// Whether the route runs straight and level from here for a few blocks, so
// it's safe to sprint. (Sprinting also needs more than 6 hunger.)
function canSprint (route, i) {
  if (!buttonsOK || !body?.onGround || inWater() || (survival && survival.hunger <= 6)) return false
  const a = route[i]
  const dx = route[i + 1]?.x - a.x
  const dz = route[i + 1]?.z - a.z
  for (let n = i; n < i + 3; n++) {
    const p = route[n]
    const q = route[n + 1]
    if (!q || q.y !== p.y || q.gap || p.gap || p.dig?.length || q.dig?.length || q.x - p.x !== dx || q.z - p.z !== dz) return false
  }
  return Math.abs(a.y - (position.y - EYE_HEIGHT)) < 0.1
}

const walkTo = walker({ position: () => position, body: () => body, buttons: () => buttonsOK, push: moveToward, yaw: () => yaw })

// One tick of walking. Returns { move, jump } for this tick, or null if standing still.
function stepWalking () {
  if (!target || !position || dead) return null
  const finalDist = Math.hypot(target.x - position.x, target.z - position.z)
  if (!midJump() && atTarget()) {
    if (following) return null
    say(`Arrived at ${target.label}.`)
    stopWalking('arrived')
    return null
  }

  if (mover) {
    if (mover.state === 'idle') plan()
    const step = mover.step()
    if (mover.state === 'going') return step
    if (!following && (mover.state === 'arrived' || (mover.state === 'failed' && target.in))) {
      if (stepIn()) return null
      say(`Arrived at ${target.label}.`)
      stopWalking('arrived')
      return null
    }
    if (mover.state === 'failed' && !onStuck()) return null
    if (following) { mover.stop(); target = null } // look at where they are now
    return null
  }

  // No route: walk straight, jumping when progress stalls.
  let jump = false
  if (!lastShort) lastShort = { dist: finalDist, tick }
  else if (tick - lastShort.tick >= 10n) {
    if (buttonsOK && lastShort.dist - finalDist < 0.6) jump = true
    lastShort = { dist: finalDist, tick }
  }
  if (!lastProgress) lastProgress = { dist: finalDist, tick }
  else if (tick - lastProgress.tick >= 60n) {
    if (lastProgress.dist - finalDist < 1) {
      if (!onStuck()) return null
    } else {
      lastProgress = { dist: finalDist, tick }
    }
  }
  return moveToward(target.x, target.z, jump)
}

function parseCoord (text, current) {
  // Supports plain numbers and "~" / "~5" relative to the bot's position.
  if (text.startsWith('~')) return current + (text.length > 1 ? Number(text.slice(1)) : 0)
  return Number(text)
}

// "iron pickaxe 2" -> what to get and how many, or null.
function itemOrder (args, usual) {
  if (!worker) return null
  const last = args[args.length - 1]
  const counted = args.length > 1 && /^\d+$/.test(last)
  const token = args.length ? worker.planner.tokenFor((counted ? args.slice(0, -1) : args).join('_')) : null
  const count = counted ? Math.min(Number(last), 2304) : usual
  if (!token || (counted && !count)) return null
  return { token, count, label: `${count ? count + ' ' : ''}${token.replace(/_/g, ' ')}` }
}

const commands = {
  __proto__: null, // so that "!constructor" is no command
  help: () => say(`Commands: ${prefix}pos, ${prefix}goto <x> <z> (or x y z), ${prefix}come, ${prefix}follow, ${prefix}mine <what> [count], ${prefix}get <item> [count], ${prefix}farm <item> [count], ${prefix}plan <item> [count], ${prefix}home, ${prefix}take <item> [count], ${prefix}harvest, ${prefix}plant <crop>, ${prefix}gear iron|diamond, ${prefix}guard [player], ${prefix}duel [bot], ${prefix}surface, ${prefix}give gear (or <item> [count]), ${prefix}deposit, ${prefix}stop, ${prefix}status, ${prefix}map, ${prefix}say <text>`),
  pos: () => say(`I'm at ${fmt(position)}`),
  map: () => {
    if (!world || !position) return say('I have no map.')
    const f = feetBlock()
    const name = (b) => b ? b.name : 'unknown'
    log('Map stats:', world.statsText())
    say(`Mapped ${world.loadedChunks()} chunks. Standing on ${name(world.getBlock(f.x, f.y - 1, f.z))} at ${f.x}, ${f.y - 1}, ${f.z}; feet in ${name(world.getBlock(f.x, f.y, f.z))}.`)
  },
  status: () => say(survival ? survival.statusText(quiet) : 'I am not ready yet.'),
  say: (args) => { if (args.length) say(args.join(' ')) },
  // For trying out the moves for fighting: move pillar 4, move bridge|wall <their x> <their z>,
  // move high [rise], move down <x> <y> <z>, move reach <x> <y> <z> <look x> <look z>.
  move: ([what, ...args], sender) => {
    if (!moves || (!quiet && sender !== what)) return
    const n = args.map(Number)
    const me = { x: position.x, y: position.y - EYE_HEIGHT, z: position.z }
    const ok = {
      // Take away one block of the kinds we build with, within reach.
      clear: () => /^(dirt|cobblestone)$/.test(world.getBlock(...n)?.name) && (worker.start('clearing up', function * () { yield * worker.dig({ x: n[0], y: n[1], z: n[2] }) }), true),
      pillar: () => moves.pillarUp(n[0] || 3),
      bridge: () => moves.bridgeAway({ x: n[0], z: n[1] }, n[2] || 6),
      wall: () => moves.blockOff({ x: n[0], y: me.y, z: n[1] }),
      high: () => moves.highGround([me], { rise: n[0] || 2 }),
      down: () => moves.jumpDown({ x: n[0], y: n[1], z: n[2] }),
      reach: () => moves.reach({ x: n[0], y: n[1], z: n[2] }, { x: n[3], y: n[1], z: n[4] })
    }[what]?.()
    if (what === 'look') { // what the map says about a column: move look <x> <y> <z>
      for (let y = n[1] + 2; y >= n[1] - 2; y--) {
        const b = world.getBlock(n[0], y, n[2])
        log(`Map: ${n[0]},${y},${n[2]} ${b?.name} ${JSON.stringify(b?._properties)} ${JSON.stringify(b?.shapes)} ${JSON.stringify(mover.router.kind(n[0], y, n[2]))}`)
      }
      return
    }
    moves.ordered = !!ok && !args.includes('loose') // finish it, whatever comes along
    say(ok ? `Move ${what}.` : `Can't ${what} here.`)
  },
  goto: (args) => {
    if (!position) return say("I don't know where I am yet.")
    // Accept "x z" or "x y z". With y, the bot aims for that height (the
    // block its feet should be in, as the game's coordinates show it).
    if (args.length < 2) return say(`Usage: ${prefix}goto <x> <z>  or  ${prefix}goto <x> <y> <z>`)
    const three = args.length >= 3
    const x = parseCoord(args[0], position.x)
    const z = parseCoord(three ? args[2] : args[1], position.z)
    const y = three ? Math.floor(parseCoord(args[1], feetBlock().y)) : null
    if (!Number.isFinite(x) || !Number.isFinite(z) || (three && !Number.isFinite(y))) return say("Those coordinates aren't numbers.")
    const label = three ? `${x.toFixed(1)}, ${y}, ${z.toFixed(1)}` : `${x.toFixed(1)}, ${z.toFixed(1)}`
    say(`On my way to ${label}.`)
    goTo({ x, y, z, label })
  },
  come: (args, sender) => {
    const p = findPlayer(sender)
    if (!p || !p.pos) return say(`I can't see you, ${sender}. Try ${prefix}goto with your coordinates.`)
    say(`Coming, ${sender}!`)
    goTo(playerTarget(p, sender))
  },
  follow: (args, sender) => {
    const name = args[0] || sender
    const p = findPlayer(name)
    if (!p || !p.pos) return say(`I can't see ${name}.`)
    standDown('starting to follow')
    worker?.stop()
    following = p.name
    target = null
    mover?.stop()
    replans = 0
    if (!quiet) log(`Following ${following}`)
    say(quiet ? `Following ${following}.` : `Following you, ${following}. Type ${prefix}stop to make me stay.`)
  },
  // Make and wear a full set: tools, sword and armour.
  gear: (args) => {
    const tier = (args[0] || 'iron').toLowerCase()
    if (!['iron', 'diamond'].includes(tier)) return say(`Usage: ${prefix}gear iron  or  ${prefix}gear diamond`)
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    standDown('starting a job')
    say(`Making a full set of ${tier} gear.`)
    worker.start(`${tier} gear`, () => worker.gear(tier))
  },
  mine: (args) => {
    const asked = (args[0] || '').toLowerCase()
    const what = ALIASES[asked] || asked
    const count = Math.floor(Number(args[1] || 16))
    if (!SOURCES[what] || !(count > 0 && count <= 640)) return say(`Usage: ${prefix}mine <${['wood', 'cobble', 'coal', 'iron', 'copper', 'gold', 'redstone', 'lapis', 'diamond', 'emerald', 'sand', 'dirt'].join('|')}> [how many]`)
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    standDown('starting a job')
    say(`Mining ${count} ${asked}.`)
    const total = worker.count(what) + count
    worker.start(`mining ${count} ${asked}`, () => worker.mine(what, total))
  },
  // Get any item, from scratch if need be.
  get: (args) => {
    const order = itemOrder(args, 1)
    if (!order) return say(`Usage: ${prefix}get <item> [how many]`)
    const { token, count, label } = order
    const plan = worker.explain(token, count)
    if (!plan.ok) return say(plan.text)
    standDown('starting a job')
    say(`Getting ${label}: ${plan.text}.`)
    const total = worker.count(token) + count
    worker.start(`getting ${label}`, () => worker.obtain(token, total))
  },
  // What getting something would take, without doing it.
  plan: (args) => {
    const order = itemOrder(args, 1)
    if (!order) return say(`Usage: ${prefix}plan <item> [how many]`)
    say(worker.explain(order.token, order.count).text)
  },
  // The one order that matters: get this item, however it's done. With a number
  // it stops there, otherwise it goes on until told to stop, filling the chest
  // chosen with `home`.
  farm: (args) => {
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    if (!args.length) return say(`Usage: ${prefix}farm <item> [how many]`)
    const order = itemOrder(args, 0)
    if (!order) return say(`I don't know what "${args.join(' ')}" is.`)
    const { token, count, label } = order
    const plan = worker.explain(token, count || 1)
    if (!plan.ok) return say(plan.text)
    const chest = worker.home()
    standDown('starting a job')
    say(`Farming ${label}${count ? '' : chest ? ` for the chest at ${chest.x}, ${chest.y}, ${chest.z} until you say stop` : ' until you say stop or my bag is full'}. Plan${count ? '' : ' for the first one'}: ${plan.text}.`)
    const state = {}
    worker.start(`farming ${label}`, () => worker.farm(token, chest, count, state))
  },
  // Choose the chest to fill: the one nearest to whoever asks, or to x y z.
  home: (args, sender) => {
    if (!worker) return say('My inventory is not ready yet.')
    if (args[0] === 'new') { // one we make and put down ourselves
      standDown('starting a job')
      return worker.start('setting up a chest', () => worker.ownChest(), true)
    }
    const at = args.length >= 3 ? { x: parseCoord(args[0], position.x), y: parseCoord(args[1], position.y), z: parseCoord(args[2], position.z) } : findPlayer(sender)?.pos || position
    const chest = worker.setHome(at)
    say(chest ? `I'll use the chest at ${chest.x}, ${chest.y}, ${chest.z}.` : "I can't see a chest there.")
  },
  // Fetch something out of the nearest chest, or the home one.
  take: (args, sender) => {
    const order = itemOrder(args, 64)
    if (!order) return say(`Usage: ${prefix}take <item> [how many]`)
    const from = findPlayer(sender)?.pos || position
    standDown('starting a job')
    worker.start(`taking ${order.label}`, function * () {
      const got = yield * worker.take(order.token, order.count, from)
      say(got ? `I took ${got} ${order.token.replace(/_/g, ' ')}.` : 'There is none in the chest.')
    }, true)
  },
  harvest: () => {
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    standDown('starting a job')
    worker.start('harvesting', () => worker.harvest(), true)
  },
  // Start a field by some water.
  plant: (args) => {
    const order = itemOrder(args, 8)
    if (!order) return say(`Usage: ${prefix}plant wheat|carrot|potato|beetroot [how many]`)
    const seed = { wheat: 'wheat_seeds', beetroot: 'beetroot_seeds' }[order.token] || order.token
    standDown('starting a job')
    worker.start(`planting ${seed.replace(/_/g, ' ')}`, () => worker.plant(seed, order.count), true)
  },
  // Stay with a player and fight off whatever comes near them. Gears up first
  // if we have nothing to fight with.
  guard: (args, sender) => {
    const p = findPlayer(args[0] || sender)
    if (!p) return say(`I can't find ${args[0] || sender}.`)
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    stopWalking('starting guard duty')
    worker.stop()
    ward = p.name
    say(`Guarding ${ward}.`)
    startGuarding()
  },
  // Dig a staircase to open sky. If we were following or guarding someone, we
  // go back to them afterwards.
  surface: () => {
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    say('Digging a way up. Follow me!')
    worker.start('digging to the surface', () => worker.surface(), true)
  },
  // Hand over items: "give gear" for armour and tools we don't need, or
  // "give <item> [count]".
  give: (args, sender) => {
    if (!worker) return say('My inventory is not ready yet.')
    const { what, count, to: named } = giveOrder(args, (name) => name === 'gear' || worker.count(name) > 0 || !!worker.planner.tokenFor(name))
    const to = named ? [named, named.split(' ')[0]].find(findPlayer) : findPlayer(sender) ? sender : following
    if (!to || !findPlayer(to)) return say('Who should I give it to?')
    worker.start(`giving ${what} to ${to}`, () => worker.give(what, count, () => { return findPlayer(to)?.pos }), true)
  },
  // Empty our bag into the chest nearest to whoever asked. Keeps armour and a sword.
  deposit: (args, sender) => {
    if (!worker) return say('My inventory is not ready yet.')
    const who = [args[0], sender, following].find(n => n && findPlayer(n))
    worker.start('putting things away', () => worker.deposit(() => who && findPlayer(who)?.pos))
  },
  // Spar: to the death between bots (keep inventory is on), or until one of us
  // is down to 7 health with a person, unless they say "duel death". People get
  // a countdown first. Only with another of our bots, or
  // with whoever asks for it themselves.
  duel: (args, sender) => {
    const rule = /^(friendly|death)$/.test(args[args.length - 1]) ? args[args.length - 1] : ''
    const asked = rule ? args.slice(0, -1) : args
    const foes = (asked.length ? asked : [sender]).map(n => findPlayer(n))
    const missing = foes.findIndex(p => !p || p.gone)
    if (missing >= 0) return say(`I can't see ${asked[missing] || sender}.`)
    const unwilling = foes.find(p => !BOT_NAMES.test(p.name) && p.name !== sender)
    if (unwilling) return say(`I only spar with people who ask for it themselves. ${unwilling.name} can type ${prefix}duel.`)
    const p = foes[0]
    if (!survival) return say('I am not ready yet.')
    worker?.stop()
    const people = foes.some(f => !BOT_NAMES.test(f.name))
    const toDeath = rule === 'death' || (!people && rule !== 'friendly')
    const starts = tick + (people ? COUNTDOWN : 0n)
    survival.duel = { name: p.name, names: foes.map(f => f.name), starts, until: starts + 2400n, toDeath }
    survival.stats = { kills: 0, hits: 0, crits: 0, damage: 0 }
    say(`Duel with ${foes.map(f => f.name).join(' and ')}: ${toDeath ? 'to the death' : 'first to 7 health loses'}!${people ? ' Get ready.' : ''}`)
  },
  skill: (args) => {
    if (survival) survival.skilled = args[0] !== 'off'
    say(`Fighting ${survival?.skilled ? 'with' : 'without'} crits and footwork.`)
  },
  // For testing: time how long a fixed list of items takes (see worker.js).
  bench: (args) => {
    if (!worker) return say('I need my map and inventory for that, and they are not ready.')
    const [version, x, z, ...names] = args
    const list = names[0] === 'all' ? Object.keys(ITEMS) : names.filter(n => ITEMS[n])
    if (!list.length) return say(`Usage: ${prefix}bench <version> <start x> <start z> all|${Object.keys(ITEMS).join('|')}`)
    standDown('starting a job')
    const state = { index: 0 } // kept if we die on the way
    worker.start('benchmark', () => bench(worker, list, { x: Number(x), z: Number(z) }, version, state), true)
  },
  stop: () => {
    ward = null
    if (survival) survival.duel = null
    if (worker?.active) { worker.stop(); return say('Stopped.') }
    if (!target && !following) return say("I'm not walking anywhere.")
    stopWalking('told to stop')
    say('Stopped.')
  }
}

// "!duel" is for whoever has that prefix; "!Rex duel" or "#Rex duel" is for Rex only.
// inLog: for orders from the CMD file. They're answered in the log, and need no place on the list.
function handleChat (sender, message, inLog = false) {
  const words = message.replace(/^[!#]/, '').trim().split(/\s+/)
  const named = /^[!#]/.test(message) && words[0].toLowerCase() === config.username.toLowerCase()
  if (!named && !message.startsWith(prefix)) return
  const [name, ...args] = named ? words.slice(1) : message.slice(prefix.length).trim().split(/\s+/)
  const cmd = commands[(name || '').toLowerCase()]
  if (cmd) {
    if (!inLog && !listensTo(sender)) return log(`Ignored an order from ${sender}, who is not on the list of players to listen to.`)
    log(`Command from ${sender}: ${message}`)
    quiet = inLog
    cmd(args, sender)
  }
}

// ---- Control panel (startPanel in orders.js) ----
// (Some of these may not exist in this version; the state lists those that do.)
const PANEL_COMMANDS = new Set(['duel', 'skill', 'deposit', 'give', 'surface', 'guard', 'follow', 'come', 'goto', 'stop', 'mine', 'gear', 'move', 'get', 'plan', 'farm', 'home', 'take', 'harvest', 'plant'])

// Run an order from the panel and return what the bot would have said.
function panelCommand (name, args) {
  if (!PANEL_COMMANDS.has(name) || !commands[name]) throw new Error('Unknown command')
  if (!client || !position) return 'The bot is not in the game right now.'
  // Nobody in the game is asking, so the panel can't accept a duel for a person.
  if (name === 'duel' && !BOT_NAMES.test(findPlayer(args[0] || '')?.name || '')) return 'I only spar with other bots from here. People can ask me in chat.'
  quiet = true
  lastReply = ''
  log(`Panel: ${name} ${args.join(' ')}`.trim())
  commands[name](args, args[0] || '')
  return lastReply
}

function describeTask () {
  if (!client || !position) return 'Not in the game'
  if (dead) return 'Dead, waiting to respawn'
  const thing = (s) => s.replace(/_/g, ' ')
  if (survival?.eating) return `Eating ${thing(survival.eating.name)}`
  if (survival?.fighting) return `Fighting a ${thing(survival.fighting.type)}`
  if (survival?.errand?.key.startsWith('item')) return 'Picking up an item'
  if (worker?.active) return worker.status || 'Working out what to do'
  if (ward && following === ward) return `Guarding ${ward}`
  if (following) return target ? `Following ${following}` : `Staying close to ${following}`
  if (target) return `Walking to ${target.label}`
  return 'Standing by'
}

function panelState () {
  const inv = survival?.inventory
  const item = (i) => {
    const d = inv.describeItem(i)
    return d && { ...d, id: inv.nameOf(i) }
  }
  const task = describeTask()
  const order = worker?.active ? `Job: ${worker.label}` : following ? `Following ${following}` : target ? `Walking to ${target.label}` : ''
  return {
    name: config.username,
    online: !!(client && position),
    task,
    // The order it will go back to after a fight or a meal.
    order: order.startsWith('Job') ? order : order && !/^(Following|Staying|Walking)/.test(task) ? `Then: ${order.toLowerCase().startsWith('f') ? 'f' : 'w'}${order.slice(1)}` : '',
    following,
    // For the console (console.js): what this bot can do, what it's busy with,
    // who is online, and where its STOP file goes.
    commands: [...PANEL_COMMANDS].filter(c => commands[c]),
    folder: commandDir,
    job: worker?.active ? worker.label : null,
    walking: !!target && !following,
    guarding: ward,
    duel: survival?.duel?.name || null,
    skilled: survival?.skilled ?? null,
    roster: [...new Set(roster.values())],
    position: position && { x: Math.floor(position.x), y: Math.floor(position.y - EYE_HEIGHT + 0.05), z: Math.floor(position.z) },
    health: survival?.health ?? 0,
    stats: survival?.stats,
    absorption: survival?.absorption ?? 0,
    hunger: survival?.hunger ?? 0,
    held: inv?.held ?? 0,
    armour: inv ? inv.armour.map(item) : [null, null, null, null],
    offhand: inv ? item(inv.offhand[0]) : null,
    items: inv ? inv.items.map(item) : new Array(36).fill(null),
    players: position
      ? [...players.values()].filter(p => p.pos && (!p.gone || roster.has(p.unique)))
          .map(p => ({ name: p.name, at: [p.pos.x, p.pos.y, p.pos.z].map(Math.round), x: Math.floor(p.pos.x), y: Math.floor(p.pos.y - EYE_HEIGHT + 0.05), z: Math.floor(p.pos.z), seen: !p.gone, distance: Math.round(Math.hypot(p.pos.x - position.x, p.pos.y - position.y, p.pos.z - position.z)) }))
          .sort((a, b) => a.name.localeCompare(b.name))
      : [],
    log: recentLog
  }
}

// Newer servers run movement on the server ("server-authoritative") and expect
// one player_auth_input packet per game tick (20 a second). A player that sends
// none is never simulated, so this keeps the bot ticking while it stands still.
// While walking, move is this tick's movement and "forward" is held.
let wasSprinting = false
let wasSneaking = false

function authInput (move, jump, sprint, floating, using, actions, sneak) {
  const rad = yaw * Math.PI / 180
  // Which way we're pushing, relative to where we look: z forward, x left.
  const forward = { x: 0, z: 0 }
  const speed = move ? Math.hypot(move.x, move.z) : 0
  if (speed > 1e-6) {
    forward.x = (move.x * Math.cos(rad) + move.z * Math.sin(rad)) / speed
    forward.z = (move.z * Math.cos(rad) - move.x * Math.sin(rad)) / speed
  }
  sprint = !!(sprint && move)
  // Buttons held this tick. Without the bitflags fix, send none.
  const held = {
    up: forward.z > 0.3,
    down: forward.z < -0.3,
    left: forward.x > 0.3,
    right: forward.x < -0.3,
    start_using_item: !!using,
    block_action: !!actions,
    jump_down: !!(jump || floating),
    jumping: !!(jump || floating),
    start_jumping: !!jump,
    want_up: !!(jump || floating),
    sprint_down: sprint,
    sprinting: sprint,
    start_sprinting: sprint && !wasSprinting,
    stop_sprinting: !sprint && wasSprinting,
    // Sneaking raises the shield.
    sneak_down: !!sneak,
    sneaking: !!sneak,
    start_sneaking: !!sneak && !wasSneaking,
    stop_sneaking: !sneak && wasSneaking
  }
  wasSprinting = sprint
  wasSneaking = !!sneak
  let buttons = []
  if (buttonsOK && BUTTON_FORMAT === 'bitset') buttons = held
  else if (buttonsOK) buttons = Object.keys(held).filter(k => held[k])
  return {
    pitch,
    yaw,
    position,
    move_vector: forward,
    head_yaw: yaw,
    input_data: buttons,
    block_action: actions,
    input_mode: 'mouse',
    play_mode: 'normal',
    interaction_model: 'crosshair',
    interact_rotation: { x: 0, z: yaw },
    tick,
    delta: body ? { ...body.vel } : { x: 0, y: 0, z: 0 },
    analogue_move_vector: forward,
    camera_orientation: { x: -Math.sin(rad), y: 0, z: Math.cos(rad) },
    raw_move_vector: forward
  }
}

// Respawning follows the order PocketMine (an open-source Bedrock server) uses:
//  1. Client sends a respawn packet in state 2 ("client ready to spawn").
//  2. Server answers with a respawn packet in state 1 ("ready to spawn")
//     carrying the new spawn point.
//  3. Client sends a "respawn" player_action, which actually revives the player.
// We only call it done when the server sends health above zero. Each step
// repeats every few seconds until the next one happens.
// Input packets keep flowing while dead, because the server only advances
// a player's state when its input arrives.
let respawnRetry = null

function requestRespawn () {
  if (!client || !dead || config.autoRespawn === false) return
  log('Respawn step 1: telling the server we are ready to spawn')
  client.queue('respawn', { position, state: 2, runtime_entity_id: client.entityId })
  clearTimeout(respawnRetry)
  respawnRetry = setTimeout(requestRespawn, 3000)
}

function sendRespawnAction () {
  if (!client || !dead) return
  log('Respawn step 3: sending the respawn action')
  client.queue('player_action', {
    runtime_entity_id: client.entityId,
    action: 'respawn',
    position: { x: 0, y: 0, z: 0 },
    result_position: { x: 0, y: 0, z: 0 },
    face: -1
  })
  clearTimeout(respawnRetry)
  respawnRetry = setTimeout(sendRespawnAction, 3000)
}

function confirmRespawn (spawnPos) {
  if (spawnPos) position = spawnPos
  log(`Respawn step 2: server is ready, spawn point ${fmt(position)}`)
  sendRespawnAction()
}

function markAlive () {
  clearTimeout(respawnRetry)
  respawnRetry = null
  dead = false
  log(`Respawned at ${fmt(position)}`)
  // Back on duty (a job that was running resumes by itself).
  if (ward && worker && !worker.active) startGuarding()
}

function startTicking () {
  clearInterval(tickTimer)
  // The game runs 20 ticks a second, but a 50 ms timer on Windows really fires
  // about every 62 ms. So check often, and go by the clock.
  let due = performance.now()
  tickTimer = setInterval(() => {
    const now = performance.now()
    if (now - due > 500) due = now - 50 // after a pause, don't rush to catch up
    while (due <= now) {
      due += 50
      runTick()
    }
    const spare = due - performance.now() - 2
    if (spare > 4) mover?.ponder(Math.min(spare, 8))
    if (moves?.going && due - performance.now() > 6) moves.mover.ponder(4)
  }, 10)
}

function runTick () {
  if (!client || !position) return
  tick++
  // Staying alive comes first, then whatever we were told to do.
  // (Not mid-jump: turning away over a gap would drop us in it.)
  const step = (midJump() || (moves?.going && moves.ordered) ? null : survival?.step()) || (dead ? null : moves?.step() || worker?.step()) || (following ? stepFollowing() : stepWalking())
  const move = step?.move
  const floating = !dead && buttonsOK && inWater()
  if (body && !dead) position = body.step(position, move, { jump: step?.jump, sprint: step?.sprint, floating, slow: (step?.slow ?? 1) * (survival?.pace?.() ?? 1) })
  if (step?.jump && !step.climbing && process.env.BOT_TRACE) log(`${step.gap ? 'Gap ahead' : 'Step up'} at ${fmt(position)}, jumping`)
  if (process.env.BOT_DEBUG && survival?.duel) {
    const foe = survival.duel.entity?.pos
    console.log(`DUEL ${tick} me ${position.x.toFixed(2)},${(position.y - EYE_HEIGHT).toFixed(2)},${position.z.toFixed(2)} foe ${foe ? `${foe.x.toFixed(2)},${foe.y.toFixed(2)},${foe.z.toFixed(2)}` : '-'} vy ${body.vel.y.toFixed(2)}${step?.jump ? ' JUMP' : ''}${survival.lastAttack === tick ? ' SWING' : ''}${step?.sprint ? ' sprint' : ''}${survival.lastHurt === tick || survival.lastHurt === tick - 1n ? ' HURT' : ''}`)
  }
  if (process.env.BOT_TRACE && (move || following)) console.log(`TRACE ${tick} ${position.x.toFixed(2)},${position.y.toFixed(2)},${position.z.toFixed(2)} ${mover?.path[mover.index] ? `${mover.path[mover.index].kind} ${mover.path[mover.index].x},${mover.path[mover.index].y},${mover.path[mover.index].z}` : '-'}${step?.jump ? ' JUMP' : ''}${step?.sprint ? ' SPRINT' : ''}`)
  // Look at what we're fighting, or the way we're going.
  if (step?.look) ({ yaw, pitch } = step.look)
  else pitch = 0
  client.queue('player_auth_input', authInput(move, step?.jump, step?.sprint, floating, step?.using, step?.actions, step?.sneak))
}

// Ask the server which game version it runs, so the button fix can be
// applied to that version's packet layout before joining.
async function detectVersion () {
  try {
    const ad = await bedrock.ping({ host: config.host, port: config.port })
    const { Versions } = require('bedrock-protocol/src/options')
    return Object.keys(Versions).find(v => Versions[v] === Number(ad.protocol)) || null
  } catch {
    return null
  }
}

function stableId (what) {
  return require('bedrock-protocol/src/datatypes/util').uuidFrom(`${config.username}:${what}`)
}

async function connect () {
  reconnectTimer = null
  position = null
  dead = false
  target = null
  following = null
  mover?.stop()
  world = null
  body = null
  pathfinder = null
  players.clear()
  log(`Connecting to ${config.host}:${config.port} as ${config.username} (${config.offline ? 'offline' : 'Microsoft account'})...`)

  // Set "version" in config.json for a server that isn't visible on the LAN.
  const version = config.version || await detectVersion()
  if (BUTTON_FORMAT === 'bitset') {
    buttonsOK = version ? patchInputFlags(version) : false
    if (!buttonsOK) log('Button presses (jump) are off: could not prepare them for this server version.')
  } else {
    buttonsOK = config.buttons !== false
  }
  if (stopping) return

  client = bedrock.createClient({
    host: config.host,
    port: config.port,
    username: config.username,
    offline: config.offline,
    // The same ids every time, so the server knows it's the same player and
    // keeps its inventory and position. Otherwise they're random per login.
    skinData: { ...loginSkin(config.skinFile, log), SelfSignedId: stableId('self'), DeviceId: stableId('device') },
    ...(version ? { version } : {}),
    ...(config.version ? { transport: 'nethernet', skipPing: true, nethernet: { networkId: 1n } } : {}),
    // Pure-JavaScript networking, so nothing native has to be compiled.
    raknetBackend: 'jsp-raknet',
    // Where the Microsoft sign-in token is cached (online mode only).
    profilesFolder: config.signInFolder || nodePath.join(__dirname, 'auth-cache'),
    // The console looks for this line, and shows the page and code.
    onMsaCode: (c) => { clearTimeout(joinTimer); log(`Microsoft sign-in: open ${c.verification_uri} and enter the code ${c.user_code}`) },
    // When the server can't be found, give up after this long.
    connectTimeout: 15000
  })
  // The library's limit ends once the server picks up, but a server that is still
  // starting picks up and then never answers. So limit each step until we spawn.
  // (Not the wait for a person to enter a sign-in code.)
  const nextStep = () => limitJoining(client)
  nextStep()
  client.on('session', nextStep)
  client.on('start_game', nextStep)
  client.on('spawn', () => {
    client.off('start_game', nextStep) // (it can come after this, though rarely)
    clearTimeout(joinTimer)
    failures = 0
  })
  useHttpSignalling(client)
  survival = config.survival === false ? null : new Survival({
    client,
    log,
    world: () => world,
    pathfinder: () => pathfinder,
    position: () => position,
    tick: () => tick,
    feet: feetBlock,
    players: () => [...players.values()].filter(p => p.pos && !p.gone && Math.abs(p.pos.y - position.y) < 5).map(p => p.pos),
    everyone: () => [...players.values()].filter(p => p.pos && !p.gone).map(p => p.pos),
    walkTo,
    face,
    // Where the player we're guarding is, if we're on duty.
    // Us and any other bots nearby.
    player: (name) => { for (const [id, p] of players) if (p.name === name && p.pos && !p.gone) return { id, pos: p.pos, yaw: p.yaw }; return null },
    announce: (message) => { const was = quiet; quiet = false; say(message); quiet = was },
    onGround: () => !!body?.onGround,
    falling: () => !!body && body.vel.y < 0,
    speedUp: () => body?.vel.y ?? 0,
    // Where we'd be when we've come down to this eye height, pushing this way.
    fallTo: (dir, y) => {
      const ghost = new Body(() => AIR, () => false)
      ghost.vel = { ...body.vel }
      ghost.onGround = false
      let p = position
      let ticks = 0
      do p = ghost.step(p, dir, { sprint: !!dir }); while (++ticks < 60 && !(ghost.vel.y < 0 && p.y <= y))
      return { ...p, ticks }
    },
    lowCeiling: () => { const f = feetOf(position); return world?.getBlock(f.x, f.y + 2, f.z)?.boundingBox === 'block' },
    // Moves for fighting (Moves in mover.js), and the step of the one under way.
    moves: () => moves,
    vantage: (foes) => moves?.vantage(foes.map(f => ({ ...f.e.pos, name: f.e.name, d: f.d, left: f.left }))) ?? null,
    // Whether pushing this way keeps us on solid ground.
    safeStep: (dir) => {
      const len = Math.hypot(dir.x, dir.z)
      if (len < 0.05) return true
      const f = feetBlock()
      for (const reach of [0.7, 1.4]) {
        const x = Math.floor(position.x + dir.x / len * reach)
        const z = Math.floor(position.z + dir.z / len * reach)
        if (![0, -1, 1].some(dy => pathfinder?.standable(x, f.y + dy, z))) return false
      }
      return true
    },
    team: () => [{ name: config.username, pos: position, me: true },
      ...[...players.values()].filter(p => p.pos && !p.gone && BOT_NAMES.test(p.name) && p.name !== config.username)],
    ward: () => ward && following === ward ? findPlayer(ward)?.pos : null,
    alive: () => !dead,
    // Walking somewhere or catching up with someone: don't wander off for items.
    busy: () => !!target || midJump() || !!worker?.active,
    working: () => !!worker?.active,
    // After a fight we may have moved, so plan the old trip again.
    resume: () => { if (target) plan() }
  })

  // Block map for pathfinding. Needs the exact version to decode chunks.
  if (version) {
    try {
      world = new World(client, version, log)
      pathfinder = new Pathfinder(world)
      body = new Body((x, y, z) => world.getBlock(x, y, z), isWater)
    } catch (e) {
      log('Map disabled, walking straight only:', e.message)
      world = null
      pathfinder = null
    }
  } else {
    log('Map disabled (server version unknown), walking straight only.')
  }
  // Gathering and crafting need both the map and the inventory.
  worker = survival && world
    ? new Worker({
      client,
      log,
      say,
      // Said in game chat even when the order came from the panel.
      announce: (message) => { const was = quiet; quiet = false; say(message); quiet = was },
      survival,
      world,
      data: require('minecraft-data')('bedrock_' + version),
      position: () => position,
      feet: feetBlock,
      tick: () => tick,
      onGround: () => !!body?.onGround,
      // Nobody needs us: free to see to our own needs.
      free: () => !target && !following && !ward,
      walkTo,
      canSprint,
      mover: () => mover,
      face
    })
    : null

  const walker = worker && {
    world,
    log,
    position: () => position,
    vel: () => body.vel,
    onGround: () => !!body?.onGround,
    inWater,
    tick: () => tick,
    face,
    walkTo,
    fresh: () => buttonsOK && survival.hunger > 6,
    digTicks: (b) => worker.digTicks(b, worker.bestTool(b)),
    dig: (p) => worker.dig(p),
    ...worker.builder(),
    own: ownBlocks
  }
  mover = walker && new Mover(walker)
  moves = walker && new Moves(new Mover(walker))

  // Set DEBUG_PACKETS=1 to print the name of every packet (chunk data left out).
  if (process.env.DEBUG_PACKETS) {
    const noisy = new Set(['level_chunk', 'subchunk', 'network_chunk_publisher_update', 'update_block', 'level_event', 'move_entity_delta', 'set_entity_motion', 'set_entity_data', 'update_attributes'])
    client.on('packet', (p) => {
      const name = p.data?.name
      if (!noisy.has(name)) log('<-', name)
    })
  }

  client.on('start_game', (packet) => {
    position = packet.player_position
    tick = BigInt(packet.current_tick ?? 0)
    log(`Joined world "${packet.world_name || packet.level_id}" at ${fmt(position)}`)
  })

  client.on('spawn', () => {
    // Tell the server our loading screen is done. Until it hears this, newer
    // servers treat the player as still loading: it can't be hit and mobs ignore it.
    client.queue('serverbound_loading_screen', { type: 1 })
    client.queue('serverbound_loading_screen', { type: 2 })
    startTicking()
    // If we rejoined while still dead, respawn straight away.
    if (dead) requestRespawn()
    log('Spawned. The bot should now be visible in game.')
  })

  // The server owns our position: take every respawn, teleport and correction it sends.
  const isMe = (id) => client && String(id) === String(client.entityId)
  client.on('respawn', (packet) => {
    // state 0 = server searching for a spawn point, 1 = server ready for us.
    if (dead) log(`Server respawn message: state ${packet.state} at ${fmt(packet.position)}`)
    if (dead && packet.state === 1 && config.autoRespawn !== false) confirmRespawn(packet.position)
    else if (isMe(packet.runtime_entity_id) || packet.runtime_entity_id == 0) position = packet.position
  })

  // Death: stop sending movement, then "click Respawn" after a moment.
  client.on('death_info', (packet) => {
    dead = true
    if (survival?.duel) survival.lost(packet.cause)
    stopWalking('died')
    survival?.reset()
    worker?.died(position)
    log(`Died (${packet.cause || 'unknown cause'}).`)
    setTimeout(requestRespawn, 1000)
  })
  client.on('set_health', (packet) => {
    if (dead) log(`Server health update: ${packet.health}`)
    if (packet.health > 0 && dead) markAlive()
    if (packet.health <= 0 && !dead) {
      dead = true
      setTimeout(requestRespawn, 1000)
    }
  })
  client.on('move_player', (packet) => {
    if (isMe(packet.runtime_id)) position = packet.position
    else {
      const p = players.get(String(packet.runtime_id))
      if (p) { p.pos = packet.position; p.yaw = packet.head_yaw ?? packet.yaw }
    }
  })
  // The server ignores where we walk until we say that our loading screen is done and we have arrived.
  client.on('change_dimension', (packet) => {
    const arrived = () => client.queue('player_action', { runtime_entity_id: client.entityId, action: 'dimension_change_ack', position: { x: 0, y: 0, z: 0 }, result_position: { x: 0, y: 0, z: 0 }, face: 0 })
    // After a death the respawn messages give our place, and the server kicks a player who shows a loading screen.
    if (dead) return arrived()
    stopWalking('in another dimension now')
    position = { ...packet.position, y: packet.position.y + EYE_HEIGHT }
    client.queue('serverbound_loading_screen', { type: 1, loading_screen_id: packet.loading_screen_id })
    client.queue('serverbound_loading_screen', { type: 2, loading_screen_id: packet.loading_screen_id })
    arrived()
  })
  let corrections = 0
  client.on('correct_player_move_prediction', (packet) => {
    if (packet.prediction_type !== 'player') return
    if (process.env.BOT_TRACE) console.log(`TRACE corrected to ${packet.position.x.toFixed(2)},${packet.position.y.toFixed(2)},${packet.position.z.toFixed(2)} for tick ${packet.tick} on_ground=${packet.on_ground} delta=${JSON.stringify(packet.delta)}`)
    if (process.env.BOT_DEBUG && survival?.duel) console.log(`FIX ${tick} for ${packet.tick} by ${(packet.position.x - position.x).toFixed(2)},${(packet.position.y - position.y).toFixed(2)},${(packet.position.z - position.z).toFixed(2)}`)
    position = packet.position
    if (body) {
      if (packet.delta) body.vel = { ...packet.delta }
      body.onGround = packet.on_ground
    }
    // A few corrections while walking are normal; log a sample to spot trouble.
    if (target && ++corrections % 20 === 1) log(`Server corrected position to ${fmt(position)} (${corrections} so far)`)
  })

  // Knocked back, by a hit or an explosion.
  client.on('set_entity_motion', (packet) => {
    if (body && isMe(packet.runtime_entity_id)) {
      if (process.env.BOT_DEBUG && survival?.duel) console.log(`KNOCK ${tick} ${packet.velocity.x.toFixed(2)},${packet.velocity.y.toFixed(2)},${packet.velocity.z.toFixed(2)}`)
      // (Still on the ground for this one tick, so friction takes a share of it.)
      body.vel = { ...packet.velocity }
    }
  })

  // Who's online, and where: the server shares positions for its locator bar,
  // so we can find people who are out of sight.
  roster.clear()
  client.on('player_list', (packet) => {
    for (const r of packet.records || []) {
      if (r.username && r.entity_unique_id !== undefined) roster.set(String(r.entity_unique_id), r.username.replace(/§./g, ''))
    }
  })
  client.on('player_location', (packet) => {
    const unique = String(packet.entity_unique_id)
    if (packet.type !== 'coordinates' || !roster.has(unique) || roster.get(unique) === client.username) return
    const seen = [...players.values()].find(p => p.unique === unique)
    if (!seen) players.set('far ' + unique, { name: roster.get(unique), pos: packet.position, unique, gone: true })
    else if (seen.gone) seen.pos = packet.position
  })

  // Track other players so "!come" can find them.
  client.on('add_player', (packet) => {
    const unique = String(packet.unique_id ?? '')
    for (const [k, p] of players) if (p.unique === unique) players.delete(k)
    // (This one message gives the position at the feet, not the eyes.)
    packet.position.y += EYE_HEIGHT
    players.set(String(packet.runtime_id), { name: (packet.username || '').replace(/§./g, ''), pos: packet.position, unique: String(packet.unique_id ?? packet.unique_entity_id ?? '') })
  })
  // Out of sight: keep the last place we saw them, for !follow.
  client.on('remove_entity', (packet) => {
    for (const p of players.values()) if (p.unique === String(packet.entity_id_self)) p.gone = true
  })

  client.on('text', (packet) => {
    if (packet.type !== 'chat' && packet.type !== 'whisper') return
    // Names can carry colour codes like "§r"; strip them before comparing.
    const sender = (packet.source_name || '').replace(/§./g, '')
    if (sender === client.username) return
    log(`<${sender}> ${packet.message}`)
    // Another bot is handing something over: clear the area.
    if (packet.message.startsWith(STAND_BACK) && following && worker && !worker.active) {
      worker.start('standing back', () => worker.standBack(() => findPlayer(following)?.pos, 240), true)
    }
    if (survival?.duel?.names?.length === 1 && survival.duel.name === sender && /^(I yield|Duel with)/.test(packet.message) && /yield|over/.test(packet.message)) {
      survival.duel = null
      survival.fighting = null
      log(`Duel won against ${sender} with ${survival.health.toFixed(1)} health left`)
    }
    handleChat(sender, packet.message)
  })

  client.on('kick', (packet) => {
    log('Kicked:', packet.message || '(no message)', packet.reason ? `[reason: ${packet.reason}]` : '')
    skinRefused(packet.message, packet.reason, log)
  })
  client.on('error', (err) => log('Error:', err.message || err))
  client.on('close', () => {
    log('Disconnected.')
    clearTimeout(joinTimer)
    clearInterval(tickTimer)
    tickTimer = null
    clearTimeout(respawnRetry)
    client = null
    survival = null
    worker = null
    scheduleReconnect()
  })
}

function scheduleReconnect () {
  if (stopping || reconnectTimer || !config.reconnectSeconds) return
  const seconds = rejoinWait(config.reconnectSeconds, failures++)
  log(`Reconnecting in ${Math.round(seconds)}s (Ctrl+C to quit)`)
  reconnectTimer = setTimeout(join, seconds * 1000)
}

function limitJoining (c) {
  clearTimeout(joinTimer)
  joinTimer = setTimeout(() => {
    log('Error: Joining timed out, the server stopped answering')
    c.close()
  }, JOIN_SECONDS * 1000)
}

// A connection that can't even be set up counts as one that failed.
function join () {
  connect().catch((e) => {
    log('Error:', e.message || e)
    clearTimeout(joinTimer)
    const c = client
    client = survival = worker = null
    try { c?.close() } catch {}
    scheduleReconnect()
  })
}

// Leave the server properly. If the process is just killed, the server keeps a
// "ghost" HelperBot for a while and refuses to let it rejoin (server_id_conflict).
function shutdown () {
  if (stopping) return
  stopping = true
  clearTimeout(reconnectTimer)
  clearInterval(tickTimer)
  log('Leaving...')
  if (client) {
    // Send the goodbye, then give it time to actually go out before closing.
    // Closing straight away can drop it, and the server keeps a ghost bot.
    const c = client
    c.write('disconnect', { hide_disconnect_reason: false, reason: 'disconnected', message: 'Bot shutting down', filtered_message: '' })
    setTimeout(() => c.close(), 1000)
  }
  setTimeout(() => process.exit(0), 2000)
}
process.on('SIGINT', shutdown)

// Creating a file named STOP in the bot's folder also makes it leave cleanly.
const commandDir = process.env.BOT_COMMANDS || __dirname
const stopFile = nodePath.join(commandDir, 'STOP')
const fs = require('fs')
if (fs.existsSync(stopFile)) fs.unlinkSync(stopFile)
// A file named CMD runs the command written in it, as if typed in chat,
// e.g. "goto ~5 ~0". Handy for driving the bot from outside the game.
const cmdFile = nodePath.join(commandDir, 'CMD')
if (fs.existsSync(cmdFile)) fs.unlinkSync(cmdFile)
setInterval(() => {
  if (fs.existsSync(stopFile)) { fs.unlinkSync(stopFile); shutdown() }
  if (fs.existsSync(cmdFile)) {
    const text = fs.readFileSync(cmdFile, 'utf8').trim()
    fs.unlinkSync(cmdFile)
    if (text && client) handleChat('console', text.startsWith(prefix) ? text : prefix + text, true)
  }
}, 1000)

const panel = config.panelPort !== false && orders.startPanel({ port: config.panelPort || 8420, state: panelState, command: panelCommand, log })

// In a group (group.js) the process goes on without this bot, so nothing of it may stay open.
process.on('exit', () => {
  stopping = true
  client?.close()
  if (panel) { panel.close(); panel.closeAllConnections() }
})

join()
