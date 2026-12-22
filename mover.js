// Takes the bot along a route from router.js, one tick at a time: walking,
// jumping, digging, bridging, pillaring, climbing. It keeps planning while it
// walks, so long trips are done in sections without stopping, and it looks
// again as soon as the world no longer matches the route.

const { Router, STEP, keyOf, goalTest, guess } = require('./router')
const { kindOf, boxesAt } = require('./world')

const EYE = 1.62
const REACHED = 0.3 // from a route point's centre
const PLAIN = { walk: true, up: true, drop: true }

class Mover {
  // bot: { world, log, position(), vel(), onGround(), inWater(), tick(), face(),
  //   walkTo(step, from), fresh() (enough food to sprint), digTicks(block),
  //   dig(p) and holdBlock() as generators, blocks() (how many we can place),
  //   put(on, side), use(p) (click on a door) }
  constructor (bot) {
    this.bot = bot
    this.router = new Router(bot.world, bot.digTicks)
    if (bot.own) this.router.own = bot.own
    this.state = 'idle'
    this.totals = { plans: 0, lost: 0, slowest: 0 }
    this.clear()
  }

  clear () {
    this.goal = null
    this.path = []
    this.index = 0
    this.search = null
    this.run = null
    this.leaping = false
  }

  stop () { this.clear(); this.state = 'idle' }

  // Head for wherever isGoal(x, y, z) accepts. options are those of Router.find,
  // and `near`: how close (in ticks) is good enough if there's no way there.
  // While already under way it keeps walking until the new route is ready.
  go (isGoal, estimate, options = {}) {
    const moving = this.state === 'going' && this.bot.tick() - this.lastTick < 5n
    if (!moving) this.clear()
    this.goal = { isGoal, estimate, options }
    this.state = 'going'
    this.search = null
    this.misses = 0
    this.changes = 0
    this.bad = new Map()
    this.avoid = []
    this.nearest = Infinity
    this.rest = 0
    this.lastTick = this.bot.tick()
    this.partial = false
    this.plan(moving)
  }

  // Follow steps worked out by someone else (Moves), and don't look for
  // another way if they turn out to be impossible.
  take (start, path) {
    const end = path.at(-1)
    this.go((x, y, z) => x === end.x && y === end.y && z === end.z, () => 0, { dig: false, fixed: true })
    this.search = null
    this.path = path
    this.path.start = { x: start.x, y: start.y, z: start.z }
    this.index = 0
    this.run = null
  }

  get jumping () { return this.state === 'going' && this.leaping && this.bot.tick() - this.lastTick < 5n }

  // The block our feet are in. Soul sand and paths are a little lower than a
  // block, and on stairs the feet are inside the stairs' own block.
  feet () {
    const p = this.bot.position()
    const f = { x: Math.floor(p.x), y: Math.floor(p.y - EYE + 0.15), z: Math.floor(p.z) }
    const k = this.bot.world.kind(f.x, f.y, f.z)
    if (k && !k.open && !k.climb && !k.low && !k.water && !k.door) f.y++
    // Hanging over an edge: the block that holds us up.
    if (this.bot.onGround() && !this.router.floor(f.x, f.y, f.z) && !k?.water) {
      let best = null
      for (const dx of [-0.3, 0, 0.3]) {
        for (const dz of [-0.3, 0, 0.3]) {
          const x = Math.floor(p.x + dx)
          const z = Math.floor(p.z + dz)
          const d = Math.hypot(x + 0.5 - p.x, z + 0.5 - p.z)
          if (this.router.stand(x, f.y, z) && (!best || d < best.d)) best = { x, y: f.y, z, d }
        }
      }
      if (best) return { x: best.x, y: best.y, z: best.z }
    }
    return f
  }

  // Start looking for a route: from a little further along the one we're on, or
  // from its end, or from where we are.
  plan (moving, fromEnd) {
    let joint = -1
    let start = this.feet()
    if (moving && this.index < this.path.length) {
      joint = this.path.length - 1
      if (!fromEnd) {
        for (let i = this.index + (this.ahead || 2); i < this.path.length; i++) if (PLAIN[this.path[i].kind]) { joint = i; break }
      }
      start = this.path[joint]
    } else this.path = []
    const o = { dig: true, section: 60 * STEP, ...this.goal.options, bad: this.bad, avoid: this.avoid, blocks: this.goal.options.build === false ? 0 : Math.max(this.bot.blocks() - 2, 0) }
    this.search = { joint, start: { x: start.x, y: start.y, z: start.z }, options: o, run: this.router.find(start, this.goal.isGoal, this.goal.estimate, o) }
    this.totals.plans++
  }

  // Go on thinking between ticks while we stand waiting for a route, so that the
  // wait is short without holding up any one tick.
  ponder (ms) {
    if (this.state === 'going' && this.search && this.bot.tick() - this.lastTick < 2n) this.think(this.index < this.path.length ? ms / 3 : ms)
  }

  // Put a block down, and remember that it's ours.
  put (place) {
    this.bot.put(place.on, place.side)
    this.router.own.add(keyOf(...place.at))
  }

  think (ms) {
    const s = this.search
    const t = performance.now()
    const r = s.run.next(ms)
    this.totals.slowest = Math.max(this.totals.slowest, performance.now() - t)
    if (!r.done) return
    this.search = null
    if (s.joint >= 0 && s.joint < this.index) { // we walked past the joint meanwhile
      this.ahead = Math.min((this.ahead || 2) * 2, 12)
      return this.plan(this.index < this.path.length)
    }
    this.ahead = 2
    const found = r.value
    this.bot.log(`Route to: ${found ? `${found.length} steps${found.partial ? ' part of the way' : ''}, ${this.count(found)}` : 'none'} (${this.router.stats}, at most ${this.totals.slowest.toFixed(0)} ms a tick)`)
    if (!found) {
      if (s.joint >= 0) { this.partial = false; return } // carry on to the end of this one
      const f = this.feet()
      if (this.goal.isGoal(f.x, f.y, f.z) || this.goal.estimate(f.x, f.y, f.z) <= (this.goal.options.near ?? 0)) { this.finish('arrived'); return }
      this.miss()
      this.rest = 10
      return
    }
    if (found.partial) {
      const end = found.at(-1)
      this.avoid.push({ x: end.x, y: end.y, z: end.z })
      // Sections that keep ending no nearer than before lead nowhere.
      if (found.left > this.nearest - 2 * STEP) this.miss()
      else this.nearest = found.left
    }
    this.partial = !!found.partial
    if (s.joint >= 0) {
      const start = this.path.start
      this.path = this.path.slice(0, s.joint + 1).concat(found)
      this.path.start = start
    } else {
      this.path = found
      this.path.start = s.start
      this.index = 0
      this.run = null
    }
    if (!this.path.start) this.path.start = s.start
  }

  count (path) {
    const n = {}
    for (const p of path) { n[p.kind] = (n[p.kind] || 0) + 1; if (p.dig.length) n.dug = (n.dug || 0) + p.dig.length }
    return Object.entries(n).map(([k, v]) => `${v} ${k}`).join(', ')
  }

  miss () { if (++this.misses > 8) this.finish('failed') }

  finish (state) { this.clear(); this.state = state }

  // Something went wrong on the way to a step: make it dearer and look again.
  lost (why) {
    const n = this.path[this.index]
    const f = this.feet()
    this.totals.lost++
    this.bot.log(`Route to change: ${why} at ${f.x},${f.y},${f.z}${n ? ` going to ${n.x},${n.y},${n.z} (${n.kind})` : ''}`)
    if (n && why !== 'the world changed') { const k = keyOf(n.x, n.y, n.z); this.bad.set(k, (this.bad.get(k) ?? 0) + 40) }
    if (this.goal.options.fixed) return this.finish('failed')
    this.run = null
    this.search = null
    this.leaping = false
    this.path = []
    this.index = 0
    // A changed world isn't a failed try, unless it keeps on changing.
    if (why !== 'the world changed' || ++this.changes % 6 === 0) this.miss()
    if (this.state === 'going') this.plan(false)
  }

  // One tick. Returns what to do, as { move, jump, sprint, look, actions }.
  step () {
    if (this.state !== 'going') return null
    const tick = this.bot.tick()
    // Back from a fight or a meal: we're probably not where we were.
    if (tick - this.lastTick > 5n) {
      this.run = null
      this.search = null
      this.leaping = false
      // A route that was given to us is taken up again where we are on it.
      const f = this.feet()
      const on = this.goal.options.fixed ? this.path.findLastIndex(p => p.x === f.x && p.y === f.y && p.z === f.z) : -1
      const start = this.path.start
      if (on >= 0) this.index = on + 1
      else if (this.goal.options.fixed && start?.x === f.x && start.y === f.y && start.z === f.z) this.index = 0
      else { this.path = []; this.index = 0 }
    }
    this.lastTick = tick
    if (this.index >= this.path.length && !this.search) {
      const f = this.feet()
      const settled = this.bot.onGround() || this.bot.inWater() || this.bot.world.kind(f.x, f.y, f.z)?.climb
      if (!settled) return {}
      if (this.goal.isGoal(f.x, f.y, f.z)) { this.finish('arrived'); return {} }
      if (this.goal.options.fixed) { this.finish('failed'); return {} }
      if (this.rest-- > 0) return {}
      this.plan(false)
    }
    if (this.search) {
      this.think(this.path.length ? 4 : 8)
      if (this.state !== 'going') return {}
    } else if (this.partial && this.index < this.path.length) {
      // Near the end of a section: plan the next before we get there.
      let left = 0
      for (let i = this.index; i < this.path.length && left < 80; i++) left += this.path[i].cost
      if (left < 80) { this.partial = false; this.plan(true, true) }
    }
    if (this.index >= this.path.length) return {}
    if (!this.run) this.run = this.follow()
    const r = this.run.next()
    if (r.done) this.run = null
    return r.value || {}
  }

  // ---- Following the route ----
  * follow () {
    let since = 0 // ticks on this step
    let off = 0
    let idle = 0 // ticks without getting nearer
    let nearest = Infinity
    let last = null
    let began = null // where we were when we set out for it
    while (this.index < this.path.length) {
      const n = this.path[this.index]
      const from = this.path[this.index - 1] || this.path.start
      const me = this.bot.position()
      if (n !== last) { since = 0; off = 0; idle = 0; nearest = Infinity; last = n; began = { x: me.x - 0.5, z: me.z - 0.5 } }
      const f = this.feet()
      const ground = this.bot.onGround()
      const wet = this.bot.inWater()
      this.shutBehind(me)

      if (this.done(n, from, f, ground, wet, me)) { this.index++; this.leaping = false; continue }
      // Cut corners: go straight for the furthest step that's all level ground.
      if (PLAIN[n.kind] && ground && !wet) {
        const j = this.furthest(f, me)
        if (j > this.index) { this.index = j; continue }
      }
      // Not where this route expects us.
      if (ground && !wet) {
        const astray = (f.y !== n.y && f.y !== from.y) || Math.min(this.away(me, from, n), this.away(me, began, n)) > 1.3
        if (astray && ++off > 2) return this.lost('off the route')
        if (!astray) off = 0
      }
      since++
      const left = Math.hypot(n.x + 0.5 - me.x, n.y - me.y + EYE, n.z + 0.5 - me.z)
      if (left < nearest - 0.2) { nearest = left; idle = 0 } else if (++idle > 45) return this.lost('no progress')
      const at = (p) => f.x === p.x && f.y === p.y && f.z === p.z
      const before = at(from) || since === 1

      // Empty the way first, looking again each time: gravel keeps coming down.
      if (before && n.need.length && (ground || wet || n.kind === 'climb' || n.kind === 'mount')) {
        const shut = n.need.find(p => !this.router.open(...p) && !this.passes(n, p))
        if (shut) {
          const k = this.bot.world.kind(...shut)
          this.router.options = { dig: true, ...this.goal.options }
          if (!k || this.goal.options.dig === false || this.router.clear(...shut) === Infinity) return this.lost('the world changed')
          if (!(yield * this.bot.dig({ x: shut[0], y: shut[1], z: shut[2] }))) return this.lost('could not dig')
          for (let i = 0; i < 12 && this.bot.world.kind(shut[0], shut[1] + 1, shut[2])?.falling; i++) yield {}
          since = 1
          idle = 0
          continue
        }
      }
      if ((since & 3) === 1 && !this.leaping && !this.holds()) return this.lost('the world changed')

      // Drifted, or the straight way is no longer level: aim for an earlier step.
      if ((since & 3) === 2 && n.kind === 'walk' && ground && !wet && f.y === n.y && this.away(me, n, n) > 1.6 && !this.visible(me, n, f.y)) {
        let j = this.index - 1
        while (j >= 0 && this.index - j < 12 && !this.visible(me, this.path[j], f.y)) j--
        if (j >= 0 && this.index - j < 12) { this.index = j; last = this.path[j]; since = idle = 0; nearest = Infinity; began = { x: me.x - 0.5, z: me.z - 0.5 } } else if (this.away(me, n, n) > 2.5) return this.lost('the world changed')
        yield this.towards(this.path[this.index], this.path[this.index - 1] || this.path.start, f, ground, wet, me)
        continue
      }

      if (n.kind === 'gap' && n.far && this.ranUp !== n) {
        this.ranUp = n
        if (!this.bot.fresh()) return this.lost('too hungry to run')
        yield * this.runUp(n, from)
        began = { x: this.bot.position().x - 0.5, z: this.bot.position().z - 0.5 }
        nearest = Infinity
        idle = 0
        continue
      }
      if (n.kind === 'door') {
        const ready = () => this.bot.world.kind(...n.door)?.isOpen === (n.want === 'open')
        if (!ready()) {
          // Wait between clicks: a second one would undo the first.
          for (let i = 0; i < 48 && !ready(); i++) {
            if (i % 16 === 0) this.bot.use(n.door)
            yield this.settle(from.x + 0.5, from.z + 0.5, { look: this.bot.face({ x: n.x + 0.5, y: n.y + 1, z: n.z + 0.5 }) })
          }
          if (!ready()) return this.lost('could not open the door')
          this.opened = n.door
          this.wanted = n.want
          idle = 0
        }
        yield this.through(n, from, f, ground, me)
        continue
      }
      if (n.kind === 'pillar') { yield * this.pillar(n); continue }
      if (n.kind === 'bridge') {
        const floor = () => this.bot.world.kind(n.x, n.y - 1, n.z)?.solid
        if (!floor()) {
          if (!(yield * this.bot.holdBlock())) return this.lost('no blocks left')
          let tries = 0
          for (; tries < 24 && !floor(); tries++) {
            // Something else may have changed what we hold.
            if (tries % 8 === 0 && (yield * this.bot.holdBlock())) this.put(n.place)
            // Up to the edge, not over it.
            yield this.settle(from.x + 0.5, from.z + 0.5, { look: this.bot.face({ x: n.x + 0.5, y: n.y - 0.5, z: n.z + 0.5 }) })
          }
          if (!floor()) return this.lost('could not place')
        }
        // Lay the next ones while walking, so there's no need to stop.
        const next = this.path[this.index + 1]
        if (next?.kind === 'bridge' && !this.bot.world.kind(next.x, next.y - 1, next.z)?.solid && since % 6 === 1 && (yield * this.bot.holdBlock())) this.put(next.place)
      }
      yield this.towards(n, from, f, ground, wet, me)
    }
  }

  // Leave the door as we found it once we're clear of it.
  shutBehind (me) {
    const p = this.opened
    if (!p) return
    const far = Math.max(Math.abs(me.x - p[0] - 0.5), Math.abs(me.z - p[2] - 0.5))
    if (far < 0.85) return
    const ahead = this.path[this.index]
    if (far < 1.6 && ahead?.door && ahead.door.every((v, i) => v === p[i])) return // not through it yet
    this.opened = null
    if (far < 4 && this.bot.world.kind(...p)?.isOpen === (this.wanted === 'open')) this.bot.use(p)
  }

  // Through an open door, keeping clear of the door itself at the side.
  through (n, from, f, ground, me) {
    const along = n.x !== from.x ? 'x' : 'z'
    const side = along === 'x' ? 2 : 0
    const across = along === 'x' ? 'z' : 'x'
    let low = 0
    let high = 1
    const get = (x, y, z) => this.bot.world.getBlock(x, y, z)
    for (const b of boxesAt(get, get(...n.door), ...n.door)) if (b[side] > 0.5) high = Math.min(high, b[side]); else low = Math.max(low, b[side + 3])
    const off = n[across] + (low + high) / 2 - me[across]
    const on = n[along] + 0.5 - me[along]
    const jump = n.y > f.y && ground && Math.abs(on) < 1.4
    const go = { [along]: Math.sign(on) * (Math.abs(off) > 0.08 && Math.abs(on) > 0.75 ? 0.03 : 0.2), [across]: off }
    return this.push(go.x, go.z, { jump })
  }

  // Step back for the longest jumps, unless we're already running that way.
  * runUp (n, from) {
    const d = Math.hypot(n.x - from.x, n.z - from.z)
    const ux = (n.x - from.x) / d
    const uz = (n.z - from.z) / d
    const v = this.bot.vel()
    if (v.x * ux + v.z * uz > 0.14) return
    const x = from.x + 0.5 - ux * 2
    const z = from.z + 0.5 - uz * 2
    for (let i = 0; i < 40; i++) {
      const me = this.bot.position()
      if (Math.hypot(me.x - x, me.z - z) < 0.25) break
      yield this.settle(x, z)
    }
  }

  passes (n, p) { return p[0] === n.x && p[1] === n.y && p[2] === n.z && this.bot.world.kind(...p)?.low > 0 }

  // Whether a step and the few after it are still possible.
  holds () {
    for (let i = this.index; i < Math.min(this.index + 5, this.path.length); i++) {
      const n = this.path[i]
      if (n.place || n.dig.length || n.kind === 'down') return true // the rest depends on what we change first
      if (n.need.some(p => !this.router.open(...p) && !this.passes(n, p))) return true // dug when we get there
      if (n.kind !== 'swim' && !this.router.floor(n.x, n.y, n.z) && !this.bot.world.kind(n.x, n.y, n.z)?.water) return false
    }
    return true
  }

  away (me, a, b) {
    const ax = a.x + 0.5
    const az = a.z + 0.5
    const dx = b.x - a.x
    const dz = b.z - a.z
    const t = Math.max(0, Math.min(1, ((me.x - ax) * dx + (me.z - az) * dz) / (dx * dx + dz * dz || 1)))
    return Math.hypot(me.x - ax - dx * t, me.z - az - dz * t)
  }

  done (n, from, f, ground, wet, me) {
    const d = Math.hypot(n.x + 0.5 - me.x, n.z + 0.5 - me.z)
    const feetY = me.y - EYE
    if (n.kind === 'climb') return n.y > from.y ? feetY >= n.y - 0.05 : f.y <= n.y && d < 0.45
    if (n.kind === 'swim') return d < 0.5 && feetY > n.y - 0.6
    if (n.kind === 'pillar' || n.kind === 'down') return ground && f.y === n.y
    if (wet && this.bot.world.kind(n.x, n.y, n.z)?.water) return d < 0.5
    if (this.bot.world.kind(n.x, n.y, n.z)?.climb && f.x === n.x && f.z === n.z && f.y === n.y) return d < REACHED
    if (!ground || f.y !== n.y) return false
    if (d < REACHED) return true
    if (f.x !== n.x || f.z !== n.z) return false
    // Straight on through a staircase, without finding the middle of each step.
    const next = this.path[this.index + 1]
    return !!next && !next.place && PLAIN[next.kind] && next.x - n.x === Math.sign(n.x - from.x) && next.z - n.z === Math.sign(n.z - from.z) &&
      next.need.every(p => this.router.open(...p))
  }

  furthest (f, me) {
    let best = this.index
    for (let j = this.index; j < Math.min(this.index + 10, this.path.length); j++) {
      const n = this.path[j]
      // A step down or up may be the start of it, but not in between.
      if ((n.kind !== 'walk' && j > this.index) || n.y !== f.y || n.need.some(p => !this.router.open(...p))) break
      if (this.visible(me, n, f.y)) best = j
    }
    return best
  }

  // Level ground for the whole width of the body, in a straight line.
  visible (me, n, y) {
    if (n.y !== y) return false
    const dx = n.x + 0.5 - me.x
    const dz = n.z + 0.5 - me.z
    const steps = Math.ceil(Math.hypot(dx, dz) / 0.3) || 1
    let lx
    let lz
    for (let i = 1; i <= steps; i++) {
      for (const [a, b] of [[-0.32, -0.32], [0.32, -0.32], [-0.32, 0.32], [0.32, 0.32]]) {
        const x = Math.floor(me.x + dx * i / steps + a)
        const z = Math.floor(me.z + dz * i / steps + b)
        if (x === lx && z === lz) continue
        lx = x
        lz = z
        if (!this.router.stand(x, y, z)) return false
      }
    }
    return true
  }

  // Push one way. Looks where it's going unless told otherwise.
  push (dx, dz, more = {}) {
    const len = Math.hypot(dx, dz)
    if (len < 1e-4) return more
    const look = more.look || (this.goal.options.look && this.goal.options.look()) || { yaw: Math.atan2(-dx, dz) * 180 / Math.PI, pitch: 0 }
    const speed = Math.min(0.2158, len)
    // Nobody sprints sideways or backwards.
    if (more.sprint && Math.cos(look.yaw * Math.PI / 180 - Math.atan2(-dx, dz)) < 0.7) more = { ...more, sprint: false }
    return { ...more, look, move: { x: dx / len * speed, y: 0, z: dz / len * speed } }
  }

  // Come to rest over a point.
  settle (x, z, more = {}) {
    const me = this.bot.position()
    const v = this.bot.vel()
    const glide = this.bot.onGround() ? 1.2 : 4
    const dx = x - me.x - v.x * glide
    const dz = z - me.z - v.z * glide
    return Math.hypot(dx, dz) < 0.08 ? more : this.push(dx, dz, more)
  }

  towards (n, from, f, ground, wet, me) {
    const x = n.x + 0.5
    const z = n.z + 0.5
    const dx = x - me.x
    const dz = z - me.z
    const d = Math.hypot(dx, dz)
    if (n.kind === 'gap') {
      const step = this.bot.walkTo(n, from)
      if (step.jump || !ground) this.leaping = true
      return step
    }
    if (n.kind === 'climb') return this.settle(x, z, { jump: n.y > from.y, climbing: true })
    if (n.kind === 'mount') return this.push(dx, dz, { jump: true, climbing: true })
    if (n.kind === 'down') return this.settle(x, z)
    if (wet) return this.push(dx, dz, { jump: n.y > f.y, climbing: true })
    const fresh = this.bot.fresh()
    if (n.y > f.y && n.kind === 'up') {
      // Jump early enough to be over the edge when we get to it.
      const edge = Math.hypot(Math.max(n.x - me.x, 0, me.x - n.x - 1), Math.max(n.z - me.z, 0, me.z - n.z - 1))
      const v = this.bot.vel()
      const fast = Math.hypot(v.x, v.z) > 0.09 // what's left after a tick's drag
      const jump = ground && edge < (fast ? 0.95 : 0.6) && this.router.open(f.x, f.y + 2, f.z)
      return this.push(dx, dz, { jump, sprint: fresh && !jump && edge > 0.95 })
    }
    if (!ground) {
      // Steer to come down on the spot rather than beyond it.
      return this.settle(x, z)
    }
    const next = this.path[this.index + 1]
    const straight = next && (next.x - n.x) * dx + (next.z - n.z) * dz > 0.7 * d * Math.hypot(next.x - n.x, next.z - n.z)
    const sprint = fresh && n.kind === 'walk' && (d > 1.3 || (straight && PLAIN[next.kind] && !next.place))
    return this.push(dx, dz, { sprint })
  }

  // Jump and put a block where our feet were.
  * pillar (n) {
    const x = n.x + 0.5
    const z = n.z + 0.5
    if (!(yield * this.bot.holdBlock())) return this.lost('no blocks left')
    const look = { yaw: 0, pitch: 89 }
    for (let i = 0; i < 25; i++) {
      const me = this.bot.position()
      const v = this.bot.vel()
      if (Math.hypot(me.x - x, me.z - z) < 0.2 && Math.hypot(v.x, v.z) < 0.04 && this.bot.onGround()) break
      yield this.settle(x, z, { look })
    }
    yield { jump: true, look, climbing: true }
    let put = false
    for (let i = 0; i < 14; i++) {
      if (!put && !(yield * this.bot.holdBlock())) return this.lost('no blocks left')
      if (!put && this.bot.position().y - EYE >= n.y - 0.01) {
        this.put(n.place)
        this.bot.world.placed(...n.place.at) // stand on it at once; the server corrects us if not
        put = true
      }
      yield this.settle(x, z, { look })
      if (put && this.bot.onGround()) break
    }
    if (this.feet().y < n.y) { this.lost('could not pillar') }
  }
}

// ---- Moves for a fight ----
// Moves for a fight, on top of the route planner: up on a pillar, away over a
// bridge, a wall between us and them, to high ground and down again, and to a
// spot while facing someone. Start one, then use step() every tick for as long
// as `going` is true.
const SIDES = [[1, 0, 5], [-1, 0, 4], [0, 1, 3], [0, -1, 2]] // and the face of a block on that side

class Moves {
  // mover: a Mover of our own, so that a trip under way isn't disturbed.
  constructor (mover) {
    this.mover = mover
    this.bot = mover.bot
    this.router = mover.router
    this.clear('idle')
  }

  clear (state) {
    this.mover.stop()
    this.name = null
    this.run = null
    this.state = state // idle, going, done or failed
    this.made = null
    this.ordered = false
  }

  stop () { this.clear('idle') }
  get going () { return this.state === 'going' }
  get jumping () { return this.going && this.mover.jumping }

  begin (name, limit, run) {
    this.name = name
    this.run = run
    this.state = 'going'
    this.last = this.bot.tick()
    this.until = this.last + BigInt(limit)
    this.made = null
    this.bot.log(`Move: ${name}`)
    return true
  }

  // What to do this tick, or null when no move is under way. Asking twice in
  // one tick gives the same answer.
  step () {
    const tick = this.bot.tick()
    if (this.made?.tick === tick) return this.made.step
    if (!this.going) return null
    let step = null
    let end = null
    // Time spent on something else (a mob, a swing) doesn't count.
    if (tick - this.last > 1n) this.until += tick - this.last
    this.last = tick
    if (tick > this.until && !this.mover.jumping) end = 'failed'
    else if (this.run) {
      const r = this.run.next()
      if (r.done) end = r.value ? 'done' : 'failed'
      else step = r.value
    } else {
      step = this.mover.step()
      if (this.mover.state !== 'going') end = this.mover.state === 'arrived' ? 'done' : 'failed'
    }
    if (end) {
      this.bot.log(`Move: ${this.name} ${end}`)
      this.clear(end)
      step = null
    }
    this.made = { tick, step }
    return step
  }

  // The hook in the fighting code: the step of whatever move is under way. If
  // `choose(foes, moves)` is set it is asked when there is none, and may start one.
  vantage (foes) {
    if (!this.going && this.bot.onGround()) this.choose?.(foes, this)
    return this.step()
  }

  // Up on our own blocks. Goes as high as there's room and blocks for.
  pillarUp (height = 3) {
    const f = this.mover.feet()
    const { router } = this
    if (!this.settled() || !router.kind(f.x, f.y - 1, f.z)?.solid || !router.kind(f.x, f.y, f.z)?.replaceable || router.kind(f.x, f.y, f.z).water) return false
    const path = []
    for (let y = f.y; path.length < Math.min(height, this.bot.blocks()) && router.open(f.x, y + 2, f.z); y++) {
      path.push({ x: f.x, y: y + 1, z: f.z, kind: 'pillar', cost: 11, need: [[f.x, y + 2, f.z]], dig: [], place: { on: [f.x, y - 1, f.z], at: [f.x, y, f.z], side: 1 } })
    }
    if (!path.length) return false
    this.mover.take(f, path)
    return this.begin(`up ${path.length}`, 30 + path.length * 20)
  }

  // Out over a drop, away from someone: up to `length` new blocks, or to the
  // other side. False if there's no edge close by on the far side from them.
  bridgeAway (from, length = 6) {
    const f = this.mover.feet()
    const { router } = this
    if (!this.settled()) return false
    const me = this.bot.position()
    const away = ([dx, dz]) => (me.x - from.x) * dx + (me.z - from.z) * dz
    const most = Math.min(length, this.bot.blocks())
    let best = null
    for (const side of SIDES.filter(s => away(s) > 0).sort((a, b) => away(b) - away(a))) {
      const [dx, dz, face] = side
      const path = []
      let laid = 0
      for (let i = 1; i < 6 + length; i++) {
        const x = f.x + dx * i
        const z = f.z + dz * i
        if (router.stand(x, f.y, z)) {
          if (!laid && i > 5) break
          path.push({ x, y: f.y, z, kind: 'walk', cost: STEP, need: [], dig: [] })
          if (laid) break // across
          continue
        }
        const below = router.kind(x, f.y - 1, z)
        if (laid >= most || !router.open(x, f.y, z) || !router.open(x, f.y + 1, z) || !below?.replaceable || below.lava) break
        if (!laid && !router.kind(x - dx, f.y - 1, z - dz)?.solid) break
        laid++
        path.push({ x, y: f.y, z, kind: 'bridge', cost: 8, need: [], dig: [], place: { on: [x - dx, f.y - 1, z - dz], at: [x, f.y - 1, z], side: face } })
      }
      // Straight away from them first, then the longest or the one that gets across.
      const score = away(side) / (Math.hypot(me.x - from.x, me.z - from.z) || 1) * 10 + laid + (path.at(-1)?.kind === 'walk' ? 4 : 0)
      if (laid && (!best || score > best.score)) best = { laid, path, score }
    }
    if (!best) return false
    this.mover.take(f, best.path)
    return this.begin(`bridge ${best.laid}`, 60 + best.path.length * 20)
  }

  // Two blocks, one on the other, between us and someone. Prefers the narrow
  // place just behind us (a doorway, a tunnel, a bridge), up to 2 blocks away.
  blockOff (from) {
    const f = this.mover.feet()
    const { router } = this
    if (!this.settled()) return false
    const me = this.bot.position()
    const toward = ([dx, dz]) => (from.x - me.x) * dx + (from.z - me.z) * dz
    const filled = (x, y, z) => !!router.kind(x, y, z)?.full
    let best = null
    for (const s of SIDES.filter(s => toward(s) > 0.5)) {
      const [dx, dz] = s
      for (let i = 1; i <= 2; i++) {
        const x = f.x + dx * i
        const z = f.z + dz * i
        const room = [f.y, f.y + 1].every(y => filled(x, y, z) || (router.kind(x, y, z)?.replaceable && !router.kind(x, y, z).water))
        if (!room || (!filled(x, f.y, z) && !router.kind(x, f.y - 1, z)?.full)) break
        // Nobody can be walled in: the server refuses a block where someone stands.
        if (Math.abs(from.x - x - 0.5) < 0.85 && Math.abs(from.z - z - 0.5) < 0.85) break
        const shut = (a, b) => !router.open(a, f.y, b) || !router.floor(a, f.y, b)
        const narrow = shut(x + dz, z + dx) && shut(x - dz, z - dx)
        const score = toward(s) / (Math.hypot(from.x - me.x, from.z - me.z) || 1) + (narrow ? 2 : 0) - i * 0.1
        if (!best || score > best.score) best = { x, z, score }
      }
    }
    if (!best) return false
    const cells = [f.y, f.y + 1].filter(y => !filled(best.x, y, best.z)).map(y => [best.x, y, best.z])
    if (!cells.length || this.bot.blocks() < cells.length) return false
    return this.begin(`wall at ${best.x},${f.y},${best.z}`, 80, this.wall(f, cells))
  }

  * wall (f, cells) {
    const look = this.bot.face({ x: cells[0][0] + 0.5, y: f.y + 0.5, z: cells[0][2] + 0.5 })
    const clear = () => { const p = this.bot.position(); return Math.abs(p.x - cells[0][0] - 0.5) > 0.82 || Math.abs(p.z - cells[0][2] - 0.5) > 0.82 }
    for (const [x, y, z] of cells) {
      for (let i = 0; i < 24 && !this.router.kind(x, y, z)?.full; i++) {
        if (clear() && i % 6 === 0 && (yield * this.bot.holdBlock())) this.mover.put({ on: [x, y - 1, z], side: 1, at: [x, y, z] })
        yield this.mover.settle(f.x + 0.5, f.z + 0.5, { look })
      }
      if (!this.router.kind(x, y, z)?.full) return false
    }
    return true
  }

  // To somewhere at least `rise` above all of them and within `radius` of us:
  // a hill, a ledge, or a pillar if that's quicker.
  highGround (foes, { rise = 2, radius = 12 } = {}) {
    const f = this.mover.feet()
    const top = Math.floor(Math.max(...foes.map(p => p.y)) + 0.1) + rise
    if (f.y >= top) return false
    this.mover.go((x, y, z) => y >= top && Math.hypot(x - f.x, z - f.z) <= radius, (x, y) => Math.max(top - y, 0) * (STEP + 3), { dig: false, placePenalty: 2, maxMs: 120 })
    return this.begin(`high ground, ${top} or up`, 240)
  }

  // Quickly to a spot, dropping further than usual: `hurt` is how many health
  // points a fall may cost (each block beyond 3 costs one).
  jumpDown (spot, { hurt = 2, range = 1 } = {}) {
    return this.reach(spot, null, { range, maxDrop: 3 + hurt, name: 'down' })
  }

  // To a spot, facing someone all the way. `who` is a place, or a function that
  // gives one, so that we keep looking at them as they move. Feet positions.
  reach (spot, who, { range = 0, name = 'reach', build = false, maxDrop = 3 } = {}) {
    const to = { x: Math.floor(spot.x), y: spot.y === undefined ? undefined : Math.floor(spot.y + 0.1), z: Math.floor(spot.z) }
    const look = who && (() => {
      const p = typeof who === 'function' ? who() : who
      return p && this.bot.face({ x: p.x, y: p.y + 1.2, z: p.z })
    })
    this.mover.go(goalTest(to, range), guess(to), { dig: false, build, maxDrop, look, maxMs: 300 })
    return this.begin(`${name} ${to.x},${to.y},${to.z}`, 400)
  }

  settled () { return this.bot.onGround() && !this.bot.inWater() }
}

// ---- One step ----
// Walking from one block to the next, and jumping gaps. Needs momentum and
// collisions (Body) to know where a jump will come down.
const WALK_SPEED = 0.2158
const SPRINT_SPEED = 0.2806
const JUMP_EDGE_DISTANCE = 0.55 // jump when the bot's centre is this close to a step's edge
// Gap jumps: jump once the bot's centre is this far past the take-off block's
// centre. The body hangs 0.3 over the edge before falling, so 0.5 (the edge)
// still leaves time for one more tick of movement.
const GAP_JUMP_AT = 0.4

// bot: position(), body(), buttons() (whether we can jump), push(x, z, jump, speed), yaw()
const walker = (bot) => function walkTo (wp, from) {
  const position = bot.position()
  const body = bot.body()
  const buttonsOK = bot.buttons()
  const cx = wp.x + 0.5
  const cz = wp.z + 0.5
  const feetY = position.y - EYE
  if (wp.gap) {
    // Gap jump: run straight at the landing spot and jump as the body
    // reaches the edge of the take-off block. The take-off block is the
    // previous route point (or where we started).
    const len = Math.hypot(wp.x - from.x, wp.z - from.z) || 1
    const ux = (wp.x - from.x) / len
    const uz = (wp.z - from.z) / len
    // How far past the take-off block's centre we are, per axis we're
    // moving along. The bot falls once either one passes 0.8 (centre to
    // edge, plus half the body), so that's the deadline for jumping, also
    // on diagonal jumps.
    const ox = ux ? (position.x - (from.x + 0.5)) * Math.sign(ux) : -Infinity
    const oz = uz ? (position.z - (from.z + 0.5)) * Math.sign(uz) : -Infinity
    const along = Math.max(ox, oz)
    // For the longest jumps wait for the last tick on the edge.
    const pace = body ? Math.abs(body.vel.x * ux + body.vel.z * uz) + 0.127 : 0
    const jump = buttonsOK && along >= GAP_JUMP_AT && along < 0.8 && (!wp.far || along + pace >= 0.79)
    const step = bot.push(cx, cz, jump, wp.sprint ? SPRINT_SPEED : WALK_SPEED)
    step.sprint = !!wp.sprint
    step.gap = true
    if (body && !body.onGround && along > 0.4) {
      // In the air: steer so we come down on the landing block, not past it.
      const past = (p) => (p.x - cx) * ux + (p.z - cz) * uz
      if (past(body.landing(position, step.move, { sprint: step.sprint }, wp.y)) > 0.1) {
        step.sprint = false
        step.look = { yaw: bot.yaw(), pitch: 0 }
        const coasting = past(body.landing(position, null, {}, wp.y))
        step.move = coasting > 0.1 ? { x: -ux * WALK_SPEED, y: 0, z: -uz * WALK_SPEED } : null
      }
    }
    return step
  }
  // Jump when the next point is a block up and we're about to touch its
  // edge. Measured to the block's nearest edge, not its centre: the player
  // is 0.6 wide, so the body meets the block 0.3 before the edge.
  const edgeX = Math.max(wp.x - position.x, 0, position.x - (wp.x + 1))
  const edgeZ = Math.max(wp.z - position.z, 0, position.z - (wp.z + 1))
  const jump = buttonsOK && wp.y > feetY + 0.5 && Math.hypot(edgeX, edgeZ) < JUMP_EDGE_DISTANCE
  return bot.push(cx, cz, jump)
}

// ---- The body ----
// Works out where the bot will be after each tick, the way the game does:
// momentum, gravity, jumping and bumping into blocks. The server does its own
// sums and corrects us when we differ by more than half a block, so the closer
// this is, the better the bot knows where its feet really are.
const EYE_HEIGHT = 1.62
const HALF_WIDTH = 0.3
const HEIGHT = 1.8
const GRAVITY = 0.08
const JUMP = 0.42
const SPRINT_JUMP_BOOST = 0.2
const STEP_HEIGHT = 0.5625
const WALK = 0.1
const SPRINT = 0.13
const EPS = 1e-4
const CLIMB = /^(ladder|vine|cave_vines\w*|twisting_vines|weeping_vines)$/

class Body {
  // getBlock(x, y, z) returns a block, or null where nothing is known.
  constructor (getBlock, isWater) {
    this.getBlock = getBlock
    this.isWater = isWater
    this.vel = { x: 0, y: 0, z: 0 }
    this.onGround = true
  }

  stop () { this.vel = { x: 0, y: 0, z: 0 } }

  // Solid boxes touching an area.
  boxes (a) {
    const found = []
    for (let x = Math.floor(a.x1); x <= Math.floor(a.x2); x++) {
      for (let z = Math.floor(a.z1); z <= Math.floor(a.z2); z++) {
        for (let y = Math.floor(a.y1) - 1; y <= Math.floor(a.y2); y++) { // fences reach up from the block below
          const b = this.getBlock(x, y, z)
          if (b && kindOf(b).door) {
            for (const s of boxesAt(this.getBlock, b, x, y, z)) found.push({ x1: x + s[0], y1: y + s[1], z1: z + s[2], x2: x + s[3], y2: y + s[4], z2: z + s[5] })
            continue
          }
          if (!b || (b.boundingBox !== 'block' && b.name !== 'ladder')) continue
          if (b.name === 'ladder' && !b.shapes?.length) continue
          const shapes = b.shapes?.length ? b.shapes : [[0, 0, 0, 1, 1, 1]]
          for (const s of shapes) found.push({ x1: x + s[0], y1: y + s[1], z1: z + s[2], x2: x + s[3], y2: y + s[4], z2: z + s[5] })
        }
      }
    }
    return found
  }

  static area (p) {
    return { x1: p.x - HALF_WIDTH, x2: p.x + HALF_WIDTH, y1: p.y, y2: p.y + HEIGHT, z1: p.z - HALF_WIDTH, z2: p.z + HALF_WIDTH }
  }

  // Move feet position p by d, stopping at blocks. Returns the new position.
  slide (p, d) {
    const a = Body.area(p)
    const boxes = this.boxes({
      x1: a.x1 + Math.min(d.x, 0), x2: a.x2 + Math.max(d.x, 0),
      y1: a.y1 + Math.min(d.y, 0), y2: a.y2 + Math.max(d.y, 0),
      z1: a.z1 + Math.min(d.z, 0), z2: a.z2 + Math.max(d.z, 0)
    })
    const at = { ...p }
    for (const axis of ['y', 'x', 'z']) {
      let move = d[axis]
      const me = Body.area(at)
      const others = ['x', 'y', 'z'].filter(o => o !== axis)
      for (const b of boxes) {
        if (others.some(o => me[o + '2'] <= b[o + '1'] + EPS || me[o + '1'] >= b[o + '2'] - EPS)) continue
        if (move > 0 && b[axis + '1'] >= me[axis + '2'] - EPS) move = Math.min(move, Math.max(b[axis + '1'] - me[axis + '2'], 0))
        if (move < 0 && b[axis + '2'] <= me[axis + '1'] + EPS) move = Math.max(move, Math.min(b[axis + '2'] - me[axis + '1'], 0))
      }
      at[axis] += move
    }
    return at
  }

  // Where we'd come down if we pushed this way for the rest of the jump,
  // counting only as far as feet height y.
  landing (pos, dir, opts, y) {
    const ghost = new Body(this.getBlock, this.isWater)
    ghost.vel = { ...this.vel }
    ghost.onGround = false
    let p = pos
    for (let i = 0; i < 30; i++) {
      p = ghost.step(p, dir, opts)
      if (ghost.onGround || (ghost.vel.y < 0 && p.y - EYE_HEIGHT <= y)) break
    }
    return p
  }

  // One tick. pos is at eye level; dir is the way we push (any length) or null.
  step (pos, dir, { jump, sprint, floating, slow = 1 }) { // slow: sneaking or using an item
    const p = { x: pos.x, y: pos.y - EYE_HEIGHT, z: pos.z }
    const v = this.vel
    const below = this.getBlock(Math.floor(p.x), Math.floor(p.y - 0.1), Math.floor(p.z))
    if (below === null) { // the map isn't loaded here: stay put and let the server say
      this.stop()
      return pos
    }
    const len = dir ? Math.hypot(dir.x, dir.z) : 0
    const ux = len > 1e-6 ? dir.x / len : 0
    const uz = len > 1e-6 ? dir.z / len : 0
    const wet = this.isWater(this.getBlock(Math.floor(p.x), Math.floor(p.y + 0.4), Math.floor(p.z)))
    const ground = this.onGround

    const slip = ground ? (/(^|_)ice$/.test(below.name) ? 0.98 : 0.6) : 1
    const drag = wet ? 0.8 : slip * 0.91
    const speed = (sprint ? SPRINT : WALK) * slow
    const push = wet ? 0.02 : ground ? speed * 0.98 * (0.546 / (slip * 0.91)) ** 3 : (sprint ? 0.026 : 0.02) * 0.98 * slow

    if (wet) { if (jump || floating) v.y += 0.04 } else if (jump && ground) {
      v.y = JUMP
      if (sprint) { v.x += ux * SPRINT_JUMP_BOOST; v.z += uz * SPRINT_JUMP_BOOST }
    }
    v.x += ux * push
    v.z += uz * push

    // On a ladder or a vine we slide down slowly.
    const rung = CLIMB.test(this.getBlock(Math.floor(p.x), Math.floor(p.y), Math.floor(p.z))?.name)
    if (rung) {
      v.x = Math.max(-0.15, Math.min(0.15, v.x))
      v.z = Math.max(-0.15, Math.min(0.15, v.z))
      v.y = Math.max(v.y, -0.15)
    }
    let at = this.slide(p, v)
    // Walk up slabs and stairs without jumping.
    const blocked = Math.abs(at.x - p.x - v.x) > EPS || Math.abs(at.z - p.z - v.z) > EPS
    if (blocked && ground && v.y <= 0) {
      const up = this.slide(p, { x: 0, y: STEP_HEIGHT, z: 0 })
      const over = this.slide(up, { x: v.x, y: 0, z: v.z })
      const down = this.slide(over, { x: 0, y: p.y - over.y, z: 0 })
      if (Math.hypot(down.x - p.x, down.z - p.z) > Math.hypot(at.x - p.x, at.z - p.z) + EPS) at = down
    }
    const bumped = Math.abs(at.x - p.x - v.x) > EPS || Math.abs(at.z - p.z - v.z) > EPS
    // Pushing against the bank lifts a swimmer out of the water.
    const lifted = Body.area({ x: p.x + v.x, y: at.y + 0.6, z: p.z + v.z })
    const hop = bumped && wet && !this.boxes(lifted).some(b => ['x', 'y', 'z'].every(a => b[a + '1'] < lifted[a + '2'] && b[a + '2'] > lifted[a + '1']))
    if (Math.abs(at.x - p.x - v.x) > EPS) v.x = 0
    if (Math.abs(at.z - p.z - v.z) > EPS) v.z = 0
    const stopped = Math.abs(at.y - p.y - v.y) > EPS
    this.onGround = stopped && v.y <= 0
    if (stopped) v.y = 0
    if (rung && (bumped || jump)) v.y = 0.2
    v.y = wet ? v.y * 0.8 - 0.02 : (v.y - GRAVITY) * 0.98
    if (hop) v.y = 0.3
    v.x *= drag
    v.z *= drag
    return { x: at.x, y: at.y + EYE_HEIGHT, z: at.z }
  }
}

module.exports = { Mover, Moves, Body, walker }
