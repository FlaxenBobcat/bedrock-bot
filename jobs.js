// The worker's bigger jobs, built on the basic moves in worker.js: getting any
// item (following a plan from planner.js), hunting, harvesting, filling chests,
// keeping itself fed and sitting out a dangerous night.
//
// Everything here is a method of Worker; generators run one step per tick.

const fs = require('fs')
const path = require('path')
const { NATURAL, WALK } = require('./tunnel')
const { isWater } = require('./pathfinder')
const { weaponScore, FOOD, RAW } = require('./inventory')
const { GROUPS, ANIMALS, KEEP_ANIMALS, CROPS, RIPE, PICKS, LUCK, furnacesFor } = require('./planner')
const { Failure, EYE_HEIGHT, REACH, PLACE_SLOT } = require('./common')

let config = {}
try { config = require(process.env.BOT_CONFIG || './config.json') } catch {}
// Places to leave alone: [{ x, z, r }] in config.json.
const KEEP_AWAY = config.keepAway || []

const COMMON = /^(rock|cobblestone|cobbled_deepslate|dirt|netherrack)$/ // picked up along the way to other things
// Signs that someone built here. Mines have planks and rails, so ores don't count.
const BUILT = /planks$|_stairs|_slab|door|glass|fence|bricks$|^bed$|^torch$|chest|barrel|carpet|ladder|lantern|crafting_table|furnace|_wool$|^campfire|_sign|bookshelf/
// Food, in hunger points (a steak is 8, a full bar is 20). Below the first number we
// top up during a job, below the second when idle; then up to the third or fourth.
const LARDER = { low: 24, idleLow: 64, job: 80, full: 160 }
const GAME = ['cow', 'pig', 'sheep', 'chicken', 'rabbit', 'mooshroom']
const MEATS = ['beef', 'porkchop', 'mutton', 'chicken', 'rabbit'].flatMap(n => [n, 'cooked_' + n])
// Ready to eat: raw meat is left alone until we're starving, so it doesn't count.
const mealPoints = (name) => RAW.test(name) ? 0 : FOOD[name] || 0
const thing = (t) => t.replace(/_/g, ' ')
const keyOf = (p) => `${p.x},${p.y},${p.z}`
const HOMES = path.join(process.env.BOT_COMMANDS || __dirname, 'homes.json')

module.exports = {
  // ---- What's around ----
  forbidden (x, z) { return KEEP_AWAY.some(k => Math.hypot(x - k.x, z - k.z) < k.r) },

  growth (stateId) { return this.bot.world.registry.blockStates?.[stateId]?.states?.growth?.value ?? RIPE },

  // How far the nearest of each kind of block is, roughly: from the list of
  // kinds each section of the map keeps, so it's quick.
  census () {
    const t = this.bot.tick()
    const me = this.bot.position()
    const old = this.seen
    if (old && t - old.tick < 200n && Math.hypot(me.x - old.x, me.z - old.z) < 12) return old.near
    const near = new Map()
    const { world } = this.bot
    for (const [k, column] of world.columns) {
      const [cx, cz] = k.split(',').map(Number)
      if (this.forbidden(cx * 16 + 8, cz * 16 + 8)) continue
      const flat = Math.hypot(Math.max(cx * 16 - me.x, me.x - cx * 16 - 16, 0), Math.max(cz * 16 - me.z, me.z - cz * 16 - 16, 0))
      for (let i = 0; i < column.sections.length; i++) {
        const palette = column.sections[i]?.palette?.[0]
        if (!palette) continue
        const y0 = column.minY + i * 16
        const d = 4 + Math.hypot(flat, Math.max(y0 - me.y, me.y - y0 - 16, 0) * 1.2)
        for (const e of palette) {
          const name = world.nameOf(e.stateId)
          if (CROPS[name] && this.growth(e.stateId) < RIPE) continue
          if (!(near.get(name) <= d)) near.set(name, d)
        }
      }
    }
    this.seen = { tick: t, x: me.x, z: me.z, near }
    this.noteHerds()
    return near
  },

  // Remember where animals were, for when we want some.
  noteHerds () {
    const t = this.bot.tick()
    const herds = this.herds ??= new Map()
    for (const e of this.prey()) if (ANIMALS.has(e.type) && e.type !== 'rabbit') herds.set(`${e.type} ${e.pos.x >> 5},${e.pos.z >> 5}`, { type: e.type, x: Math.floor(e.pos.x), z: Math.floor(e.pos.z), tick: t })
  },

  // The nearest of those that would do for these jobs, not in view now.
  herdFor (jobs) {
    const me = this.bot.position()
    const t = this.bot.tick()
    let best = null
    for (const [k, h] of this.herds || []) {
      const d = Math.hypot(h.x - me.x, h.z - me.z)
      if (d < 30 || t - h.tick > 24000n) { this.herds.delete(k); continue } // been there, or long ago
      if (d < 350 && jobs.some(j => j.kind === 'hunt' && j.mobs.includes(h.type)) && !(best?.d <= d)) best = { ...h, d }
    }
    return best
  },

  // How far a kind of block or mob is, or undefined when there's none in view.
  sight () {
    const near = this.census()
    const mobs = new Map()
    for (const e of this.prey(null, true)) if (!(mobs.get(e.type) <= e.d)) mobs.set(e.type, e.d)
    return (name) => name.startsWith('mob ') ? mobs.get(name.slice(4)) : near.get(name)
  },

  // Whether an animal is, or may be, somebody's: marked as such, or near
  // anything built (a pen, a house). Our own table and chest don't count.
  kept (k, e) {
    if (this.owned.has(k)) return true
    const t = this.bot.tick()
    const at = { x: Math.floor(e.pos.x), y: Math.floor(e.pos.y), z: Math.floor(e.pos.z) }
    const checks = this.keptChecks ??= new Map()
    const old = checks.get(k)
    if (old && t - old.t < 200n && Math.hypot(old.at.x - at.x, old.at.z - at.z) < 3) return old.kept
    const ours = [this.table, this.home()].filter(Boolean).map(keyOf)
    let kept = false
    for (let x = -10; x <= 10 && !kept; x++) for (let z = -10; z <= 10 && !kept; z++) for (let y = -4; y <= 5 && !kept; y++) {
      const p = { x: at.x + x, y: at.y + y, z: at.z + z }
      if (BUILT.test(this.bot.world.info(p.x, p.y, p.z)?.name || '') && !ours.includes(keyOf(p))) kept = true
    }
    checks.set(k, { t, at, kept })
    return kept
  },

  // Mobs that may be hunted, nearest first. Only wild animals. With shears and
  // wool wanted, sheep are to be shorn instead.
  prey (kinds, wool) {
    const clip = wool && this.count('shears') > 0
    const all = [...this.bot.survival.entities.entries()].filter(([, e]) => e.type !== 'item')
    const list = []
    for (const [k, e] of all) {
      if (kinds && !kinds.includes(e.type)) continue
      if (this.young.has(e.unique) || this.forbidden(e.pos.x, e.pos.z)) continue
      if ((this.skip.get('mob ' + k) ?? -1n) > this.bot.tick()) continue
      const shear = clip && e.type === 'sheep'
      if (shear && this.shorn.has(k)) continue
      if (ANIMALS.has(e.type)) {
        if (this.kept(k, e)) continue
        // (Nothing here can swim down after a fish.)
        if (/cod|salmon|squid/.test(e.type) && isWater(this.bot.world.getBlock(Math.floor(e.pos.x), Math.floor(e.pos.y + 1), Math.floor(e.pos.z)))) continue
      }
      const me = this.bot.position()
      list.push({ ...e, key: k, entity: e, shear, d: Math.hypot(e.pos.x - me.x, e.pos.y + 1 - me.y, e.pos.z - me.z) })
    }
    list.sort((a, b) => a.d - b.d)
    return this.larder && !this.larder.all ? this.leaveSome(list) : list
  },

  // Without the last few of each kind, so that there will be more later.
  leaveSome (list) {
    const left = new Map()
    for (const e of list) left.set(e.type, (left.get(e.type) || 0) + 1)
    const seen = new Map()
    return list.filter(e => {
      seen.set(e.type, (seen.get(e.type) || 0) + 1)
      return seen.get(e.type) <= left.get(e.type) - KEEP_ANIMALS
    })
  },

  bag () {
    const bag = new Map()
    for (const i of [...this.inv.items, ...this.inv.armour]) {
      const name = this.inv.nameOf(i)
      if (name) bag.set(name, (bag.get(name) || 0) + i.count)
    }
    return bag
  },

  // ---- Getting things ----
  makePlan (targets, blocked) {
    return this.planner.plan(targets, { have: this.bag(), sight: this.sight(), pick: this.pickLevel(), table: !!this.nearTable(), blocked })
  },

  // Say what it would take, without doing it.
  explain (token, count) {
    const plan = this.makePlan({ [token]: this.count(token) + count })
    return plan.missing ? { ok: false, text: `I can't get ${thing(token)}: ${plan.why}.` } : { ok: true, text: this.planner.describe(plan.steps), plan }
  },

  // Hold `count` of something by the end, whatever it takes.
  * obtain (token, count) { yield * this.obtainAll({ [token]: count }) },

  // targets: { item or group: how many to hold }. Plans the whole lot together,
  // does one part, then plans again from what it now has.
  * obtainAll (targets) {
    const blocked = new Set()
    const before = this.trouble
    const ordered = this.inv.ordered
    const wanted = Object.keys(targets).map(t => this.matcher(t))
    if (!ordered && !this.sparing) this.inv.ordered = (n) => wanted.some(is => is(n))
    this.trouble = new Map()
    let last = ''
    let stalls = 0
    let failures = 0
    try {
      for (let round = 0; round < 2000; round++) {
        yield * this.until(() => !this.inv.request, 60)
        let plan = this.makePlan(targets, blocked)
        if (plan.missing || !plan.steps.length) { // be sure, as our record can be behind
          this.inv.refresh()
          yield * this.wait(round ? 8 : 2)
          plan = this.makePlan(targets, blocked)
        }
        if (plan.missing) throw new Failure(plan.why)
        if (!plan.steps.length) return
        if (!round) this.bot.log(`Plan: ${this.planner.describe(plan.steps)}`)
        const now = plan.steps.map(s => s.kind + s.token + s.count).join() + (this.dug || 0)
        stalls = now === last ? stalls + 1 : 0
        last = now
        if (stalls > 12) throw new Failure(`I'm getting nowhere with ${thing(plan.steps[0].token)}`)
        try {
          if (yield * this.lookAfter(plan)) continue
          yield * this.advance(plan)
        } catch (e) {
          if (!(e instanceof Failure) || (e.full && this.farmed)) throw e // farm has a chest for that
          this.bot.log(`Setback: ${e.message}`)
          if (e.blocks) for (const b of e.blocks) blocked.add(b)
          else if (++failures > 6) throw e
          this.inv.closeScreen()
          this.inv.refresh()
          yield * this.wait(22)
        }
      }
      throw new Failure('it is taking forever')
    } finally { this.trouble = before; this.inv.ordered = ordered }
  },

  holdsFor (s) {
    return Object.entries(s.needs).every(([w, n]) => this.count(w) >= n) && (s.size <= 2 || this.nearTable() || this.count('crafting_table'))
  },

  // Do the next useful part of a plan.
  * advance (plan) {
    // A better pickaxe as soon as it can be made: it speeds up the rest.
    const upgrade = plan.steps.find(s => s.kind === 'craft' && /_pickaxe$/.test(s.token))
    const next = upgrade && this.holdsFor(upgrade) ? upgrade : plan.steps[0]
    if (next.kind === 'craft') return yield * this.craftStep(next)
    if (next.kind === 'smelt') return yield * this.smeltStep(next)
    const level = this.pickLevel()
    let jobs = plan.steps.filter(s => (s.kind === 'gather' || s.kind === 'hunt') && (s.pick || 0) <= level)
    if (upgrade && upgrade.needs.rock && jobs.some(j => j.token === 'rock')) {
      // Just enough for the better pickaxe first.
      jobs = [{ ...jobs.find(j => j.token === 'rock'), count: Math.max(1, upgrade.needs.rock - this.count('rock')) }]
    } else if (jobs.some(j => !COMMON.test(j.token) && j.pick)) jobs = jobs.filter(j => !COMMON.test(j.token)) // comes by itself on the way
    // Starting out with a long list, a couple of logs to spare save a trip back to the trees.
    if (!level && plan.steps.length > 3) jobs = jobs.map(j => /^log$|_log$/.test(j.token) ? { ...j, count: j.count + 2 } : j)
    // Two logs make a table and a sword: have that before anything else.
    const wood = this.count('log') * 4 + this.count('planks') + (this.count('crafting_table') ? 4 : 0)
    if (!this.inv.best(weaponScore) && wood < 8) jobs = jobs.map(j => /^log$|_log$/.test(j.token) ? { ...j, count: Math.min(j.count, Math.ceil((8 - wood) / 4)) } : j)
    yield * this.fetch(jobs)
  },

  * craftStep (s) {
    this.say(`Making ${thing(s.token)}`)
    if (s.recipe) return yield * this.craft(s.recipe, Math.ceil(s.count / s.each))
    // Planks of any kind: use up whichever logs we have.
    let times = Math.ceil(s.count / s.each)
    let made = false
    while (times > 0) {
      const logs = [...this.bag()].filter(([n]) => GROUPS.log.test(n)).sort((a, b) => b[1] - a[1])
      const [log, have] = logs[0] || []
      const option = log && [...this.planner.crafts].filter(([t]) => GROUPS.planks.test(t)).flatMap(([, l]) => l).find(o => o.recipe && o.needs[log])
      if (!option && made) return // what we have by now is worth a new plan
      if (!option) throw new Failure('I have no logs for planks')
      made = true
      const n = Math.min(times, have)
      yield * this.craft(option.recipe, n)
      times -= n
    }
  },

  // ---- Gathering ----
  // The best next thing to go for among several jobs: whatever costs the least
  // time for each piece still needed.
  choose (jobs) {
    const t = this.bot.tick()
    const me = this.bot.position()
    const free = (p) => (this.skip.get(keyOf(p)) ?? -1n) < t && !this.forbidden(p.x, p.z)
    const risky = this.isNight() && this.poorlyEquipped()
    let best = null
    for (const job of jobs) {
      if (job.kind === 'hunt') {
        for (const e of this.prey(job.mobs, /wool$/.test(job.token))) {
          const score = e.d * 10 + 80 + (e.type === 'rabbit' ? 400 : 0) // they outrun us
          if (!best || score < best.score) best = { job, prey: e, score }
        }
        continue
      }
      const re = new RegExp(`^(${job.blocks.join('|')})$`)
      const reach = !job.blocks.every(b => NATURAL.test(b)) || /_log|_stem|leaves/.test(job.blocks[0])
      let found = this.bot.world.find(re, me, COMMON.test(job.token) ? 60 : 200).filter(free)
      if (CROPS[job.blocks[0]]) found = found.filter(p => this.growth(this.bot.world.getBlock(p.x, p.y, p.z)?.stateId) >= RIPE)
      // Sand on the beach before sand on the sea bed.
      if (/^(sand|red_sand|gravel|clay|dirt)$/.test(job.blocks[0])) {
        const dry = found.filter(p => !this.inWater(p))
        if (dry.length) found = dry
      }
      // Take the top of a cane or cactus and it grows back.
      if (/^(reeds|bamboo|cactus|kelp)$/.test(job.blocks[0])) {
        const upper = found.filter(p => re.test(this.bot.world.getBlock(p.x, p.y - 1, p.z)?.name) && !re.test(this.bot.world.getBlock(p.x, p.y - 2, p.z)?.name))
        if (upper.length) found = upper
      }
      if (!found.length) continue
      const each = 1 / (LUCK[job.blocks[0]]?.[job.token] || 1)
      const need = Math.max(1, Math.ceil(job.count / each))
      for (const vein of this.veins(found, reach ? 3 : 1).slice(0, 25)) {
        const size = Math.min(vein.length, need)
        const deep = vein[0].y < 55 && !this.bot.world.getBlock(vein[0].x, vein[0].y, vein[0].z)?.name.includes('log')
        const score = (vein[0].d * (deep ? 24 : 12) + size * 25) / size * (risky && !deep ? 4 : 1)
        if (best && score >= best.score) continue
        if (reach && !CROPS[job.blocks[0]] && this.looksBuilt(vein[0])) { for (const p of vein) this.skip.set(keyOf(p), t + 12000n); continue }
        best = { job, vein, reach, re, need, score }
      }
    }
    return best
  },

  inWater (p) {
    return [[0, 1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].some(([x, y, z]) => isWater(this.bot.world.getBlock(p.x + x, p.y + y, p.z + z)))
  },

  looksBuilt (p) {
    for (let x = -3; x <= 3; x++) for (let y = -3; y <= 3; y++) for (let z = -3; z <= 3; z++) if (BUILT.test(this.bot.world.info(p.x + x, p.y + y, p.z + z)?.name || '') && !(this.table && keyOf(this.table) === `${p.x + x},${p.y + y},${p.z + z}`)) return true
    return false
  },

  // Blocks grouped into clumps, nearest clump first.
  veins (found, gap = 1) {
    const left = new Map(found.map(p => [keyOf(p), p]))
    const list = []
    for (const p of found) {
      if (!left.delete(keyOf(p))) continue
      const vein = [p]
      for (let i = 0; i < vein.length && vein.length < 64; i++) {
        const v = vein[i]
        for (let dx = -gap; dx <= gap; dx++) {
          for (let dy = -gap; dy <= gap; dy++) {
            for (let dz = -gap; dz <= gap; dz++) {
              const k = `${v.x + dx},${v.y + dy},${v.z + dz}`
              const n = left.get(k)
              if (n) { vein.push(n); left.delete(k) }
            }
          }
        }
      }
      list.push(vein)
    }
    return list
  },

  trip (token) { // count a wasted trip, and give up on something after a few
    const n = (this.trouble.get(token) || 0) + 1
    this.trouble.set(token, n)
    if (n > 8) throw Object.assign(new Failure(`I keep failing to get ${thing(token)}`), { blocks: ['gather ' + token, 'hunt ' + token] })
  },

  * fetch (jobs) {
    const names = [...new Set(jobs.map(j => thing(j.token)))].join(', ')
    const choice = this.choose(jobs)
    if (!choice) return yield * this.search(jobs)
    const { job } = choice
    this.say(`Getting ${names} (${job.count} ${thing(job.token)} to go)`)
    if (choice.prey) return yield * this.hunt(job, choice.prey)
    const { vein, reach, re, need } = choice
    if (vein[0].d > 6) yield * this.packUp() // quicker than making another
    yield * this.makeRoom(new Set(jobs.map(j => j.token)))
    const near = (x, y, z, p) => reach
      ? Math.hypot(p.x - x, p.y + 0.5 - y - EYE_HEIGHT, p.z - z) <= REACH - 0.4
      : Math.abs(x - p.x) + Math.abs(z - p.z) <= 1 && p.y - y <= 2 && p.y - y >= -1
    const off = reach ? 4 : 1
    const guess = (x, y, z) => {
      let best = Infinity
      for (const p of vein) {
        const d = (Math.max(Math.abs(x - p.x) + Math.abs(z - p.z) - off, 0) + Math.max(Math.abs(y - p.y) - off, 0)) * WALK
        if (d < best) best = d
      }
      return best
    }
    if (process.env.BOT_DEBUG) this.bot.log(`going for ${vein.length} ${job.token} at ${keyOf(vein[0])}, ${vein[0].d.toFixed(0)} away`)
    const t = this.bot.tick()
    const had = this.count(job.token)
    if (!(yield * this.travel((x, y, z) => vein.some(p => near(x, y, z, p)), guess, 2))) {
      for (const p of vein) this.skip.set(keyOf(p), t + 2400n)
      return this.trip(job.token)
    }
    // Everything we're after within reach, before moving on.
    const also = jobs.filter(j => j !== job && j.kind === 'gather' && !COMMON.test(j.token)).map(j => new RegExp(`^(${j.blocks.join('|')})$`))
    const any = (n) => re.test(n) || also.some(r => r.test(n))
    let broke = 0
    const dry = !this.inWater(vein[0]) // digging under water takes five times as long
    let spot = null // where the drops are
    const bare = []
    for (let i = 0; i < 40 && broke < need; i++) {
      if (spot && this.distance(spot) > 7) break // a fight has led us away: go back for what's lying there
      const next = this.within(REACH + 0.3, any).find(p => (this.skip.get(keyOf(p)) ?? -1n) < t && !(dry && this.inWater(p)))
      if (!next) break
      const f = this.bot.feet()
      const mine = re.test(next.name)
      // Keep the floor: don't dig the block we're standing on.
      if (next.x === f.x && next.z === f.z && next.y === f.y - 1) { this.skip.set(keyOf(next), t + 200n); continue }
      if (CROPS[next.name] && this.growth(next.stateId) < RIPE) { this.skip.set(keyOf(next), t + 200n); continue }
      if (job.pick && this.pickUses(job.pick) < 2) break // sort out a new one first
      if (yield * this.dig(next)) { if (mine) { broke++; spot = next } if (CROPS[next.name]) bare.push({ ...next, seed: CROPS[next.name].seed }) } else this.skip.set(keyOf(next), t + 1200n)
    }
    if (!broke) { for (const p of vein) this.skip.set(keyOf(p), t + 600n); return this.trip(job.token) }
    if (spot && this.distance(spot) > 5) yield * this.travel((x, y, z) => Math.hypot(x - spot.x, z - spot.z) <= 2 && Math.abs(y - spot.y) <= 3, this.estimateTo(spot), 2, 400)
    yield * this.wait(6)
    const wants = jobs.map(j => this.matcher(j.token))
    const seeds = new Set(bare.map(b => b.seed))
    yield * this.collect((n) => seeds.has(n) || wants.some(is => is(n)))
    // What we broke by hand shows up in the bag a little later.
    yield * this.until(() => this.count(job.token) >= had + Math.min(broke, need), LUCK[job.blocks[0]] ? 4 : 16)
    for (const b of bare) yield * this.sow(b, b.seed)
    if (this.count(job.token) > had || LUCK[job.blocks[0]]) this.trouble.delete(job.token)
    else this.trip(job.token)
  },

  // Blocks around us whose name passes, nearest first.
  within (range, test) {
    const me = this.bot.position()
    const f = { x: Math.floor(me.x), y: Math.floor(me.y), z: Math.floor(me.z) }
    const r = Math.ceil(range)
    const list = []
    for (let x = f.x - r; x <= f.x + r; x++) {
      for (let y = f.y - r; y <= f.y + r; y++) {
        for (let z = f.z - r; z <= f.z + r; z++) {
          const b = this.bot.world.info(x, y, z)
          if (!b || !test(b.name)) continue
          const d = this.distance({ x, y, z })
          if (d <= range) list.push({ x, y, z, d, name: b.name, stateId: this.bot.world.getBlock(x, y, z)?.stateId })
        }
      }
    }
    return list.sort((a, b) => a.d - b.d)
  },

  // Keep a couple of slots free, throwing away rubbish we have no use for.
  * makeRoom (wanted) {
    for (let i = 0; i < 4 && this.freeSlots() < 2; i++) yield * this.dropJunk(wanted)
  },

  freeSlots () { return this.inv.items.filter(i => !i.network_id).length },

  // ---- Searching ----
  // Nothing in sight: walk until there is. Keeps to one direction, since the
  // map loads about 10 chunks ahead, choosing the one with the least water.
  * search (jobs) {
    const names = jobs.map(j => thing(j.token)).join(', ')
    // Topping up isn't worth a long walk: make do with what there was.
    if (this.larder && !this.larder.far && jobs.some(j => j.kind === 'hunt')) {
      throw Object.assign(new Failure('there is no more game close by'), { blocks: jobs.filter(j => j.kind === 'hunt').map(j => 'hunt ' + j.token) })
    }
    // A field that's still growing is worth waiting for.
    if (jobs.every(j => j.blocks && CROPS[j.blocks[0]]) && this.bot.world.find(new RegExp(`^(${jobs.flatMap(j => j.blocks).join('|')})$`), this.bot.position(), 1).length) {
      this.say(`Waiting for ${names} to grow`)
      yield * this.wait(200)
      this.seen = null
      if (this.trouble) this.dug = (this.dug || 0) + 1 // (patience isn't a stall)
      return
    }
    yield * this.packUp()
    const start = this.bot.feet()
    let turns = 0
    for (let hop = 0; hop < 24; hop++) {
      const f = this.bot.feet()
      // Animals show up from about this far, so there's no use coming back soon.
      const looked = this.looked ??= new Map()
      for (let x = -2; x <= 2; x++) for (let z = -2; z <= 2; z++) looked.set(`${(f.x >> 5) + x},${(f.z >> 5) + z}`, this.bot.tick())
      this.say(`Exploring for ${names} (${Math.round(Math.hypot(f.x - start.x, f.z - start.z))} blocks so far)`)
      const herd = turns < 3 && this.herdFor(jobs)
      this.heading = herd ? Math.atan2(herd.z - f.z, herd.x - f.x) : this.bestHeading(turns)
      if (herd && !hop) this.bot.log(`Going back to the ${herd.type}s seen at ${herd.x}, ${herd.z}`)
      const dx = Math.cos(this.heading)
      const dz = Math.sin(this.heading)
      const along = (x, z) => (x - f.x) * dx + (z - f.z) * dz
      const ok = yield * this.travel((x, y, z) => along(x, z) >= 32 && y >= 50, (x, y, z) => Math.max(32 - along(x, z), 0) * WALK * 1.1, 1)
      this.seen = null
      if (this.choose(jobs)) return
      if (yield * this.lookAfter({ steps: jobs })) return
      if (!ok && ++turns > 6) break
    }
    throw Object.assign(new Failure(`I explored and found no ${names}`), { blocks: jobs.map(j => `${j.kind} ${j.token}`) })
  },

  bestHeading (turns) {
    const f = this.bot.feet()
    const old = this.heading ?? Math.random() * 2 * Math.PI
    let best = null
    for (let i = 0; i < 16; i++) {
      const a = old + i * Math.PI / 8
      let score = Math.abs(Math.atan2(Math.sin(a - old), Math.cos(a - old))) * 2 + (turns ? Math.random() * 6 : 0)
      for (let d = 12; d <= 108; d += 12) {
        const x = Math.round(f.x + Math.cos(a) * d)
        const z = Math.round(f.z + Math.sin(a) * d)
        if (this.forbidden(x, z)) score += 6
        if (this.bot.tick() - (this.looked?.get(`${x >> 5},${z >> 5}`) ?? -12000n) < 12000n) score += 1.5
        if (isWater(this.bot.world.info(x, 62, z)) && !this.isSolid({ x, y: 63, z })) score += d < 60 ? 2 : 1
      }
      if (!best || score < best.score) best = { a, score }
    }
    return best.a
  },

  // ---- Hunting ----
  // Use the shears in our hand on a sheep.
  clip (e) {
    this.bot.client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_use_on_entity',
        actions: [],
        transaction_data: {
          entity_runtime_id: e.id,
          action_type: 'interact',
          hotbar_slot: this.inv.held,
          hand: 'main_hand',
          held_item: this.inv.heldItem(),
          player_pos: this.bot.position(),
          click_pos: { x: 0, y: 1, z: 0 }
        }
      }
    })
  },

  * hunt (job, prey) {
    const { key } = prey
    const entities = this.bot.survival.entities
    const weapon = this.inv.best(weaponScore)
    if (prey.shear) yield * this.hold(this.slotOf('shears'), 4)
    else if (weapon) yield * this.hold(weapon.slot, 0)
    let shorn = false
    const is = this.matcher(job.token)
    const had = this.count(job.token)
    if (prey.d > 14) yield * this.packUp()
    const began = this.bot.tick()
    let last = prey.pos
    let hit = -100n
    let stuck = 0
    while (entities.has(key) && this.bot.tick() - began < 900n) {
      const e = entities.get(key)
      last = { ...e.pos }
      const me = this.bot.position()
      const flat = Math.hypot(e.pos.x - me.x, e.pos.z - me.z)
      const look = this.bot.face({ x: e.pos.x, y: e.pos.y + 0.6, z: e.pos.z })
      if (this.bot.survival.distanceTo(e) <= 2.8 && this.bot.survival.canSee(e)) {
        if (prey.shear) {
          yield { look }
          if (this.inv.nameOf(this.inv.heldItem()) !== 'shears') { yield * this.hold(this.slotOf('shears'), 4); continue }
          this.clip(e)
          this.shorn.add(key)
          shorn = true
          break
        }
        const now = this.bot.tick()
        if (now - hit >= 10n) { hit = now; e.hit = now; this.bot.survival.attack(e) }
        stuck = 0
        if (flat < 1.5) { yield { look }; continue }
      }
      if (flat < 6 && Math.abs(e.pos.y - (me.y - EYE_HEIGHT)) < 1.3 && stuck < 30) {
        const at = { x: Math.floor(e.pos.x), y: Math.floor(e.pos.y + 0.1), z: Math.floor(e.pos.z) }
        stuck++
        yield { ...this.bot.walkTo(at, this.bot.feet()), sprint: this.bot.survival.hunger > 6, look: flat < 3.5 ? look : undefined }
        continue
      }
      stuck = 0
      const p = { x: Math.floor(e.pos.x), y: Math.floor(e.pos.y + 0.1), z: Math.floor(e.pos.z) }
      if (!(yield * this.travel((x, y, z) => Math.hypot(x - p.x, z - p.z) <= 2 && Math.abs(y - p.y) <= 1, this.estimateTo(p), 1)) && !entities.has(key)) break
      yield {}
      if (this.bot.tick() - began > 400n && hit < 0n) break
    }
    if (entities.has(key) && !shorn) { // got away
      this.skip.set('mob ' + key, this.bot.tick() + 1200n)
      return this.trip(job.token)
    }
    this.dug = (this.dug || 0) + 1
    const drops = () => [...entities.values()].some(e => e.type === 'item' && is(this.inv.nameOf(e.item)) && Math.hypot(e.pos.x - last.x, e.pos.z - last.z) < 5)
    yield * this.until(() => drops() || this.count(job.token) > had, 30)
    yield * this.collect((n) => is(n) || /^(leather|feather|beef|porkchop|mutton|chicken|rabbit|string|bone|arrow|gunpowder|\w+_wool)$/.test(n))
    yield * this.until(() => this.count(job.token) > had, 8)
    if (this.count(job.token) > had) this.trouble.delete(job.token)
  },

  // ---- Crops ----
  // Put seeds in the ground. Returns whether something grows there now.
  * sow (p, seed) {
    const slot = this.slotOf(seed)
    const { world } = this.bot
    if (slot < 0 || world.getBlock(p.x, p.y - 1, p.z)?.name !== 'farmland' || world.getBlock(p.x, p.y, p.z)?.name !== 'air') return false
    if (this.distance(p) > REACH + 0.8) yield * this.travel((x, y, z) => Math.hypot(x - p.x, y + EYE_HEIGHT - p.y, z - p.z) <= REACH - 0.6, this.estimateTo(p), 1)
    if (!(yield * this.hold(slot, PLACE_SLOT))) return false
    const below = { x: p.x, y: p.y - 1, z: p.z }
    yield { look: this.bot.face({ x: p.x + 0.5, y: p.y, z: p.z + 0.5 }) }
    this.click(below, 1, this.inv.heldItem())
    const ok = yield * this.until(() => !!CROPS[world.getBlock(p.x, p.y, p.z)?.name], 10)
    this.inv.refresh()
    return ok
  },

  // Harvest every ripe crop in view and plant it again.
  * harvest () {
    let total = 0
    for (let i = 0; i < 200; i++) {
      this.trouble ??= new Map()
      const jobs = Object.keys(CROPS).map(c => ({ kind: 'gather', token: CROPS[c].yields, blocks: [c], pick: 0, count: 40 }))
      const choice = this.choose(jobs)
      if (!choice) break
      const before = this.count(choice.job.token)
      yield * this.fetch([choice.job])
      total += Math.max(0, this.count(choice.job.token) - before)
    }
    this.bot.say(total ? `Harvested ${total} and planted again.` : 'I see no ripe crops.')
  },

  // Make a field beside water: till the soil and plant it.
  * plant (seed, count) {
    const crop = Object.keys(CROPS).find(c => CROPS[c].seed === seed)
    if (!crop) throw new Failure(`I can't plant ${thing(seed)}`)
    const want = { [seed]: count }
    if (!this.slotNames().some(n => /_hoe$/.test(n))) want.wooden_hoe = 1
    yield * this.obtainAll(want)
    const { world } = this.bot
    let sown = 0
    const tried = new Set()
    for (let i = 0; i < count * 4 && sown < count; i++) {
      const plot = this.findPlot(tried)
      if (!plot) { if (sown) break; throw new Failure('I see no soil beside water to plant in') }
      tried.add(keyOf(plot))
      this.say(`Planting ${thing(seed)} (${sown} of ${count})`)
      const above = { ...plot, y: plot.y + 1 }
      if (!(yield * this.travel((x, y, z) => Math.hypot(x - above.x, y + EYE_HEIGHT - above.y, z - above.z) <= REACH - 0.6, this.estimateTo(above), 2))) continue
      const weed = world.getBlock(above.x, above.y, above.z)
      if (weed && weed.name !== 'air') yield * this.dig(above)
      if (world.getBlock(plot.x, plot.y, plot.z)?.name !== 'farmland') {
        const hoe = this.inv.items.findIndex(x => /_hoe$/.test(this.inv.nameOf(x)))
        if (hoe < 0 || !(yield * this.hold(hoe, PLACE_SLOT))) throw new Failure('I have no hoe')
        yield { look: this.bot.face({ x: plot.x + 0.5, y: plot.y + 1, z: plot.z + 0.5 }) }
        this.click(plot, 1, this.inv.heldItem())
        if (!(yield * this.until(() => world.getBlock(plot.x, plot.y, plot.z)?.name === 'farmland', 12))) continue
      }
      if (yield * this.sow(above, seed)) sown++
    }
    this.bot.say(`Planted ${sown} ${thing(seed)}.`)
  },

  slotNames () { return this.inv.items.map(i => this.inv.nameOf(i)) },

  // Soil at the water's edge with open sky above it, nearest first.
  findPlot (tried) {
    const { world } = this.bot
    const me = this.bot.position()
    const soil = world.find(/^(farmland|dirt|grass_block)$/, me, 3000)
    for (const p of soil) {
      if (p.d > 60) break
      if (tried.has(keyOf(p)) || this.forbidden(p.x, p.z)) continue
      const above = world.info(p.x, p.y + 1, p.z)
      if (!above || !(above.name === 'air' || /short_grass|tall_grass|fern|dandelion|poppy/.test(above.name)) || world.info(p.x, p.y + 2, p.z)?.name !== 'air') continue
      let wet = false
      for (let dx = -3; dx <= 3 && !wet; dx++) for (let dz = -3; dz <= 3 && !wet; dz++) wet = isWater(world.info(p.x + dx, p.y, p.z + dz))
      if (wet) return p
    }
    return null
  },

  // ---- Looking after itself ----
  // Returns true if it did something that calls for a new plan.
  * lookAfter (plan) {
    if (yield * this.armUp()) return true
    if (this.sparing) return false
    if (yield * this.beforeDark()) return true
    if (yield * this.shelter()) return true
    if (yield * this.feed()) return true
    const level = Math.max(0, ...plan.steps.filter(s => s.kind === 'gather' && s.pick <= this.pickLevel()).map(s => s.pick))
    if (level && plan.steps.some(s => s.kind === 'gather') && this.pickUses(level) < 12) {
      const spare = level >= 3 ? 'iron_pickaxe' : 'stone_pickaxe'
      this.sparing = true
      this.bot.log(`Making a spare ${thing(spare)}`)
      try { yield * this.obtain(spare, this.count(spare) + 1) } finally { this.sparing = false }
      return true
    }
    return false
  },

  // A sword before dark, or first thing when caught out without one. Failing
  // that, with monsters about, a hole in the ground.
  * beforeDark () {
    const t = this.dayTime()
    if (t < 11000 || t > 22500 || this.inv.best(weaponScore) || (this.nextDark ?? -1n) > this.bot.tick()) return false
    this.nextDark = this.bot.tick() + 1200n
    const wood = ['planks', 'log'].some(k => this.count(k)) || this.bot.world.find(/_log$/, this.bot.position(), 1)[0]?.d < 24
    if (!wood) return this.isNight() && (yield * this.shelter(true))
    this.sparing = true
    this.bot.log('Making a sword before anything else: it is getting dark')
    try { yield * this.obtain(this.count('rock') >= 2 && this.pickLevel() ? 'stone_sword' : 'wooden_sword', 1) } catch (e) {
      if (!(e instanceof Failure)) throw e
      this.bot.log(`No sword: ${e.message}`)
    } finally { this.sparing = false }
    return true
  },

  // Bare hands take half a minute to beat a zombie. As soon as there's a spare
  // moment at a table with the wood or stone in the bag, make a sword.
  * armUp () {
    if (this.inv.best(weaponScore) || (this.nextArm ?? -1n) > this.bot.tick()) return false
    for (const sword of ['stone_sword', 'wooden_sword']) {
      const plan = this.makePlan({ [sword]: 1 })
      if (plan.missing || !plan.steps.every(s => s.kind === 'craft')) continue
      this.nextArm = this.bot.tick() + 1200n
      for (const s of plan.steps) yield * this.craftStep(s)
      return true
    }
    return false
  },

  // How much there is to eat in the bag, in hunger points.
  foodPoints () { return this.inv.items.reduce((t, i) => t + mealPoints(this.inv.nameOf(i)) * (i.count || 0), 0) },

  // During a job: see to food first when there's none and we're hungry, or when
  // it's running low and there's game right here.
  * feed () {
    const t = this.bot.tick()
    if ((this.nextFeed ?? -1n) > t) return false
    if (MEATS.some(n => this.inv.ordered?.(n))) return false // already getting meat, and it isn't ours to cook
    const { hunger } = this.bot.survival
    const points = this.foodPoints()
    const raw = this.count('raw_meat') > 0
    let how = null
    if (!points && hunger <= 10) {
      const far = hunger <= 6
      if (far || raw || this.prey(GAME).some(e => e.d < 20)) how = { all: true, far }
    } else if (config.autoFood !== false && points < LARDER.low && (hunger <= 14 || Date.now() - this.began > 120000)) {
      // (Not for a job of a minute or two on a full stomach.)
      if (raw || this.leaveSome(this.prey(GAME)).some(e => e.d < 24)) how = {}
    }
    if (!how) return false
    yield * this.stockUp(LARDER.job, how)
    this.nextFeed = this.bot.tick() + (this.foodPoints() > points ? 2400n : 12000n)
    return true
  },

  // Hunt and cook until there's this much to eat. A few at a time, so there's
  // something to show for it if we're interrupted.
  // far: go looking when there's no game about. all: also take the last few animals.
  * stockUp (points, { far = false, all = false } = {}) {
    const began = this.bot.tick()
    let hunting = true
    this.sparing = true
    this.larder = { far, all }
    this.bot.log('Seeing to some food first')
    try {
      while (this.bot.tick() - began < 6000n) { // five minutes; orders may be waiting
        const short = points - this.foodPoints()
        if (short <= 0) return
        const raw = this.count('raw_meat')
        const game = hunting ? this.prey(GAME).filter(e => e.d < 60 && e.type !== 'rabbit').length : 0 // at least one piece each
        let n = Math.min(Math.ceil(short / 7), raw + game, 10)
        if (!n && far && hunting && !this.foodPoints()) n = 4
        if (!n) return
        try { yield * this.obtain('cooked_meat', this.count('cooked_meat') + n) } catch (e) {
          if (!(e instanceof Failure)) throw e
          this.bot.log(`No luck with food: ${e.message}`)
          if (!hunting) return
          hunting = false // cook what we did get
        }
      }
    } finally {
      this.sparing = false
      this.larder = null
    }
  },

  // With nothing to do, keep the larder stocked. Called each tick we're free.
  idle () {
    if (config.autoFood === false) return
    const t = this.bot.tick()
    if (t < (this.nextLook ?? 0n)) return
    this.nextLook = t + 200n
    const { hunger } = this.bot.survival
    const points = this.foodPoints()
    const free = !!this.bot.free?.()
    const starving = hunger <= 6 && !points
    if (!starving && !(free && points < LARDER.idleLow)) return
    if (!starving && this.isNight() && this.poorlyEquipped()) return // it can wait until morning
    const far = free && !points && hunger <= 10 // rather than starve on the spot
    const game = starving ? this.prey(GAME) : this.leaveSome(this.prey(GAME))
    if (!far && !this.count('raw_meat') && !game.some(e => e.d < 60)) return
    this.nextLook = t + 6000n // not again for five minutes, if something stops us
    const from = this.bot.feet()
    this.start('stocking up on food', function * () {
      yield * this.stockUp(free ? LARDER.full : LARDER.job, { far, all: starving })
      this.nextLook = this.bot.tick() + (this.foodPoints() > points ? 2400n : 12000n)
      // Back to where we were left.
      const f = this.bot.feet()
      if (free && Math.hypot(f.x - from.x, f.z - from.z) > 16) yield * this.travel((x, y, z) => Math.hypot(x - from.x, z - from.z) <= 4 && Math.abs(y - from.y) <= 4, this.estimateTo(from), 4)
    }.bind(this), true)
  },

  dayTime () { return this.time === undefined ? 0 : (this.time + Math.round((Date.now() - this.timeAt) / 50)) % 24000 },

  isNight () { const t = this.dayTime(); return t > 13000 && t < 23000 },

  poorlyEquipped () {
    const worn = this.inv.armour.filter(i => /^(iron|diamond|netherite|chainmail)_/.test(this.inv.nameOf(i))).length
    return worn < 3 || !this.hasAtLeast('stone', 'sword')
  },

  // Out at night, badly armed and badly hurt: dig in and cover the hole, until
  // it's light or we've recovered.
  * shelter (now) {
    if (!this.isNight() || !this.poorlyEquipped() || (this.bot.survival.health > 10 && !now)) return false
    if ((this.nextShelter ?? -1n) > this.bot.tick()) return false
    this.nextShelter = this.bot.tick() + 1200n
    const f = this.bot.feet()
    const world = this.bot.world
    const covered = () => { const p = this.bot.feet(); return this.isSolid({ ...p, y: p.y + 2 }) && [[1, 0], [-1, 0], [0, 1], [0, -1]].every(([x, z]) => [0, 1].every(y => this.isSolid({ x: p.x + x, y: p.y + y, z: p.z + z }))) }
    if (!covered()) {
      for (let d = 1; d <= 4; d++) if (!this.isSolid({ x: f.x, y: f.y - d, z: f.z }) || (d < 4 && this.tunneller.clear(f.x, f.y - d, f.z) === Infinity)) return false
      this.say('Digging in for the night')
      for (let d = 1; d <= 3; d++) {
        if (!(yield * this.dig({ x: f.x, y: f.y - d, z: f.z }))) return true
        yield * this.until(() => this.bot.feet().y <= f.y - d && this.bot.onGround(), 20)
      }
      yield * this.wait(6)
      const lid = { x: f.x, y: f.y - 1, z: f.z }
      const cover = this.inv.items.find(i => /^(dirt|cobblestone|cobbled_deepslate|andesite|diorite|granite|sandstone|stone)$/.test(this.inv.nameOf(i)))
      if (cover) yield * this.placeAgainst(lid, this.inv.nameOf(cover))
      if (!this.isSolid(lid)) return true
    }
    this.say('Sheltering until it is safe')
    const s = this.bot.survival
    while (this.isNight() && s.health < 18) {
      const before = s.health
      yield * this.wait(400)
      if (s.health <= before && s.hunger < 18 && !this.foodPoints() && !this.isNight()) break
    }
    return true
  },

  // Put a block at p by clicking on a solid neighbour.
  * placeAgainst (p, name) {
    const slot = this.slotOf(name)
    if (slot < 0 || !(yield * this.hold(slot, PLACE_SLOT))) return false
    for (const [dx, dy, dz, face] of [[1, 0, 0, 4], [-1, 0, 0, 5], [0, 0, 1, 2], [0, 0, -1, 3], [0, -1, 0, 1], [0, 1, 0, 0]]) {
      const n = { x: p.x + dx, y: p.y + dy, z: p.z + dz }
      if (!this.isSolid(n)) continue
      yield { look: this.bot.face({ x: n.x + 0.5 - dx / 2, y: n.y + 0.5 - dy / 2, z: n.z + 0.5 - dz / 2 }) }
      this.click(n, face, this.inv.heldItem())
      if (yield * this.until(() => this.isSolid(p), 10)) { this.inv.refresh(); return true }
    }
    return false
  },

  // ---- Smelting ----
  * smeltStep (s) {
    const input = Object.keys(s.needs)[0]
    const is = this.matcher(input)
    // One load for each kind of thing, then split the biggest among spare furnaces.
    let left = s.count
    const loads = []
    for (const [kind, n] of [...this.bag()].filter(([n]) => is(n)).sort((a, b) => b[1] - a[1])) {
      if (left <= 0) break
      loads.push({ kind, n: Math.min(n, left) })
      left -= n
    }
    if (!loads.length) throw new Failure(`I have no ${thing(input)} to smelt`)
    const have = this.count('furnace')
    if (!have) throw new Failure('I have no furnace')
    const total = loads.reduce((t, l) => t + l.n, 0)
    const use = Math.min(have, Math.max(loads.length, furnacesFor(total)))
    loads.splice(use)
    while (loads.length < use) {
      const big = loads.reduce((a, b) => b.n > a.n ? b : a)
      if (big.n < 2) break
      const half = big.n >> 1
      big.n -= half
      loads.push({ kind: big.kind, n: half })
    }
    this.say(`Smelting ${total} ${thing(input)} in ${loads.length} furnace${loads.length > 1 ? 's' : ''}`)
    const running = []
    for (const load of loads) {
      const fuel = this.fuelFor(load.n)
      if (!fuel) { if (running.length) break; throw new Failure('I have nothing to burn') }
      load.n = Math.min(load.n, Math.floor(fuel.count * fuel.each))
      const p = yield * this.place('furnace')
      yield * this.open(p, 'furnace')
      yield * this.load(load.kind, load.n, 'furnace_ingredient', 0)
      yield * this.load(fuel.name, fuel.count, 'furnace_fuel', 1)
      this.inv.closeScreen()
      yield {}
      running.push({ p, ...load, ready: this.bot.tick() + BigInt(load.n * 200 + 4) })
    }
    for (const f of running) {
      if (!/furnace/.test(this.bot.world.getBlock(f.p.x, f.p.y, f.p.z)?.name)) continue
      yield * this.until(() => this.bot.tick() >= f.ready, f.n * 200 + 100)
      if (this.distance(f.p) > REACH) yield * this.travel((x, y, z) => Math.hypot(x - f.p.x, y + 1 - f.p.y, z - f.p.z) <= 2.5, this.estimateTo(f.p), 2)
      yield * this.empty(f)
      yield * this.dig(f.p)
    }
    yield * this.wait(4)
    yield * this.collect('furnace')
    this.inv.refresh()
  },

  // What to burn for n items: enough of one kind.
  fuelFor (n) {
    const bag = [...this.bag()]
    for (const [re, each] of [[GROUPS.fuel, 8], [GROUPS.planks, 1.5], [GROUPS.log, 1.5], [/^stick$/, 0.5]]) {
      const [name, have] = bag.filter(([k]) => re.test(k)).sort((a, b) => b[1] - a[1])[0] || []
      if (name && have * each >= 1 && (have >= Math.ceil(n / each) || re !== GROUPS.fuel)) return { name, each, count: Math.min(have, Math.ceil(n / each)) }
    }
    return null
  },

  * load (item, n, container, slot) {
    while (n > 0) {
      const from = this.slotOf(item)
      if (from < 0) return
      const c = Math.min(n, this.inv.items[from].count)
      const there = this.inv.container[slot]
      if (!(yield * this.ask([{
        type_id: 'place', legacy_type_id: 1, count: c, source: this.slotInfo({ slot: from }),
        destination: { slot_type: { container_id: container }, slot, stack_id: there?.network_id ? there.stack_id : 0 }
      }], `${c} ${item} into the furnace`, this.inv.items[from]))) throw new Failure('the furnace would not take it')
      n -= c
    }
  },

  // Take what a furnace has made.
  * empty (f) {
    let got = 0
    for (let tries = 0; tries < 6 && got < f.n; tries++) {
      yield * this.open(f.p, 'furnace')
      yield * this.until(() => this.inv.container[2]?.count >= f.n - got, tries ? 40 : 60)
      const item = this.inv.container[2]
      if (item?.network_id) {
        let to = this.inv.items.findIndex(i => i.network_id === item.network_id && i.count + item.count <= 64)
        if (to < 0) to = this.inv.items.findIndex(i => !i.network_id)
        if (to < 0) { yield * this.dropJunk(); continue }
        const n = item.count
        if (yield * this.ask([{
          type_id: 'place', legacy_type_id: 1, count: n,
          source: { slot_type: { container_id: 'furnace_output' }, slot: 2, stack_id: item.stack_id },
          destination: this.slotInfo({ slot: to })
        }], `took ${n} ${this.inv.nameOf(item)}`)) got += n
      }
      this.inv.closeScreen()
      yield {}
    }
  },

  // ---- Chests ----
  // The chest to fill: where we were told, kept between runs.
  home () {
    try { return JSON.parse(fs.readFileSync(HOMES, 'utf8'))[config.username] || null } catch { return null }
  },

  setHome (from) {
    const chest = this.findChest(from)
    if (!chest) return null
    let all = {}
    try { all = JSON.parse(fs.readFileSync(HOMES, 'utf8')) } catch {}
    const { x, y, z } = chest
    all[config.username] = { x, y, z }
    fs.writeFileSync(HOMES, JSON.stringify(all))
    return chest
  },

  findChest (from, range = 10) {
    return this.bot.world.find(/^(trapped_chest|chest|barrel|copper_chest)$/, from, 4).find(p => p.d <= range)
  },

  * goToChest (chest) {
    const ok = yield * this.travel((x, y, z) => Math.hypot(x - chest.x, y + EYE_HEIGHT - chest.y - 0.5, z - chest.z) <= 3.2 && !(x === chest.x && z === chest.z), this.estimateTo(chest), 12)
    if (!ok) throw new Failure("I can't get to the chest")
    const name = this.bot.world.getBlock(chest.x, chest.y, chest.z)?.name || ''
    if (!/chest|barrel/.test(name)) throw new Failure('the chest is gone')
    yield * this.open(chest, 'container')
    yield * this.until(() => this.inv.container.length > 0, 20)
    return name === 'barrel' ? 'barrel' : 'container'
  },

  stackSize (name) { return this.bot.data.itemsByName[name]?.stackSize || this.bot.data.blocksByName[name]?.stackSize || 64 },

  // Put the contents of slots that pass into an open chest. Returns counts.
  * store (type, keep) {
    const result = { stored: 0, left: 0, items: 0 }
    for (let slot = 0; slot < 36; slot++) {
      if (!this.inv.items[slot].network_id || keep(slot)) continue
      for (let tries = 0; tries < 4 && this.inv.items[slot].network_id; tries++) {
        const item = this.inv.items[slot]
        const name = this.inv.nameOf(item)
        const max = this.stackSize(name)
        // Top up a matching pile first, then use an empty slot.
        const c = this.inv.container
        let to = c.findIndex(i => i?.network_id === item.network_id && i.metadata === item.metadata && max > 1 && i.count < max)
        if (to < 0) to = c.findIndex(i => !i?.network_id)
        if (to < 0) { result.left++; break }
        const there = c[to]?.network_id ? c[to] : null
        const count = Math.min(item.count, max - (there?.count || 0))
        if (yield * this.ask([{
          type_id: 'place', legacy_type_id: 1, count, source: this.slotInfo({ slot }),
          destination: { slot_type: { container_id: type }, slot: to, stack_id: there?.stack_id || 0 }
        }], `stored ${count} ${name}`, item)) { result.stored++; result.items += count } else { result.left++; break }
      }
    }
    return result
  },

  // Get things out of a chest. Returns how many.
  * take (token, count, from) {
    const chest = this.findChest(from) || this.home()
    if (!chest) throw new Failure("I can't see a chest near you")
    const type = yield * this.goToChest(chest)
    const is = this.matcher(token)
    let got = 0
    for (let slot = 0; slot < this.inv.container.length && got < count; slot++) {
      const item = this.inv.container[slot]
      const name = this.inv.nameOf(item)
      if (!name || !is(name)) continue
      const max = this.stackSize(name)
      let n = Math.min(item.count, count - got)
      let to = this.inv.items.findIndex(i => i.network_id === item.network_id && i.metadata === item.metadata && i.count + n <= max)
      if (to < 0) to = this.inv.items.findIndex(i => !i.network_id)
      if (to < 0) break
      const there = this.inv.items[to]
      n = Math.min(n, max - (there.network_id ? there.count : 0))
      if (yield * this.ask([{
        type_id: 'place', legacy_type_id: 1, count: n,
        source: { slot_type: { container_id: type }, slot, stack_id: item.stack_id }, destination: this.slotInfo({ slot: to })
      }], `took ${n} ${name}`, item)) got += n
    }
    this.inv.closeScreen()
    return got
  },

  // Get `count` of something, or carry on until told to stop. With a chest the
  // bag is emptied into it whenever it's full; without one we keep what we
  // can carry. state: how far we've got, as dying starts the job again.
  * farm (token, chest, count, state = {}) {
    this.farmed = state
    state.trips ??= 0
    state.items ??= 0
    state.start ??= this.count(token)
    const left = () => count ? count - (state.items + this.count(token) - state.start) : Infinity
    let setbacks = 0
    while (left() > 0) {
      try {
        try {
          for (let i = 0; i < 6 && this.freeSlots() <= 2; i++) yield * this.dropJunk(new Set([token]))
        } catch (e) { if (!(e instanceof Failure)) throw e } // nothing left to throw away
        if (this.freeSlots() <= 2) {
          if (!chest) return this.bot.say(`My bag is full: I have ${this.count(token)} ${thing(token)}. Choose a chest with "home" and I can carry on.`)
          if (!(yield * this.unload(token, chest, state))) return this.bot.say(`The chest is full. I brought ${state.items} ${thing(token)} in ${state.trips} trips.`)
          if (this.freeSlots() <= 2) return this.bot.say('My bag is full of things I need, and emptying it into the chest made no room.')
          continue
        }
        yield * this.toolUp(token, left())
        const step = Math.min(this.stackSize(token), /diamond|emerald|gold/.test(token) ? 8 : 32, left())
        yield * this.obtain(token, this.count(token) + step)
        setbacks = 0
      } catch (e) {
        if (e.full && this.freeSlots() <= 2) { this.inv.closeScreen(); continue }
        if (!(e instanceof Failure) || ++setbacks > (count ? 2 : 5)) throw e
        this.bot.log(`Farm setback ${setbacks}: ${e.message}`)
        this.inv.closeScreen()
        yield * this.wait(100 * setbacks)
      }
    }
  },

  // Empty the bag into the chest. Returns false when that's full.
  * unload (token, chest, state) {
    const is = this.matcher(token)
    const have = this.count(token)
    this.say(`Taking ${have} ${thing(token)} to the chest`)
    yield * this.packUp()
    const type = yield * this.goToChest(chest)
    const best = this.keepSlots()
    const r = yield * this.store(type, (slot) => best.has(slot) && !is(this.inv.nameOf(this.inv.items[slot])))
    this.inv.closeScreen()
    this.inv.refresh()
    yield * this.wait(22)
    state.trips++
    state.items += have - this.count(token)
    this.bot.log(`Farm: trip ${state.trips}, ${state.items} ${thing(token)} in the chest so far`)
    return !r.left
  },

  // An axe for a lot of wood, or a shovel for a lot of sand: it pays for itself.
  // (The planner sees to pickaxes.)
  * toolUp (token, n) {
    // Wool without killing the sheep, and they grow it again.
    if (/(^|_)wool$/.test(token) && !this.count('shears') && (n > 8 || !this.prey(['sheep']).length)) return yield * this.makeTool('shears')
    const block = this.planner.sources.get(token)?.[0]?.block
    const kind = /mineable\/(axe|shovel)/.exec(this.bot.data.blocksByName[block]?.material || '')?.[1]
    if (!kind || n < (kind === 'axe' ? 12 : 32)) return
    const uses = this.inv.items.reduce((t, i) => {
      if (!this.inv.nameOf(i)?.endsWith('_' + kind)) return t
      const { max, damage } = this.inv.describeItem(i)
      return t + max - damage
    }, 0)
    if (uses >= Math.min(n, 12)) return
    yield * this.makeTool(`${n >= 48 || this.count('rock') >= 3 ? 'stone' : 'wooden'}_${kind}`)
  },

  * makeTool (tool) {
    this.sparing = true
    try { yield * this.obtain(tool, this.count(tool) + 1) } catch (e) {
      if (!(e instanceof Failure)) throw e
      this.bot.log(`No ${thing(tool)}: ${e.message}`)
    } finally { this.sparing = false }
  },

  // Put down a chest of our own, out in the open, and make it the home one.
  * ownChest () {
    this.say('Setting up a chest')
    yield * this.obtain('chest', 1)
    const out = (x, z) => Math.max(0, ...KEEP_AWAY.map(k => k.r + 4 - Math.hypot(x - k.x, z - k.z)))
    if (out(this.bot.feet().x, this.bot.feet().z) && !(yield * this.travel((x, y, z) => !out(x, z), (x, y, z) => out(x, z) * WALK, 6))) throw new Failure("I can't get away from here to put a chest down")
    if (this.bot.feet().y < 60) yield * this.surface()
    yield * this.packUp()
    const p = yield * this.place('chest')
    let all = {}
    try { all = JSON.parse(fs.readFileSync(HOMES, 'utf8')) } catch {}
    const chest = { x: p.x, y: p.y, z: p.z }
    all[config.username] = chest
    fs.writeFileSync(HOMES, JSON.stringify(all))
    this.bot.say(`My chest is at ${p.x}, ${p.y}, ${p.z}.`)
    return chest
  },

  // What to hang on to when emptying the bag: the best of each tool, our
  // food, and what it takes to replace a tool on the spot.
  keepSlots () {
    const keep = new Set()
    for (const kind of ['sword', 'pickaxe', 'axe', 'shovel', 'hoe']) {
      const best = this.inv.best(n => { const m = new RegExp(`^([a-z]+)_${kind}$`).exec(n); return m ? PICKS[m[1]] || 0 : 0 })
      if (best) keep.add(best.slot)
    }
    const meals = this.inv.items.map((i, slot) => ({ slot, points: mealPoints(this.inv.nameOf(i)) * (i.count || 0) })).filter(m => m.points).sort((a, b) => b.points - a.points)
    for (let i = 0, kept = 0; i < meals.length && kept < LARDER.job; i++) { keep.add(meals[i].slot); kept += meals[i].points }
    for (const test of [n => meals.length ? 0 : FOOD[n] || 0, n => n === 'crafting_table' ? 1 : 0, n => n === 'furnace' ? 1 : 0, n => n === 'shears' ? 1 : 0,
      n => GROUPS.log.test(n) ? 2 : GROUPS.planks.test(n) ? 1 : 0, n => GROUPS.fuel.test(n) ? 1 : 0, n => n === 'bow' ? 1 : 0, n => n === 'arrow' ? 1 : 0]) {
      const best = this.inv.best(test)
      if (best) keep.add(best.slot)
    }
    return keep
  }
}
