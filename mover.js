// Takes the bot along a route from router.js, one tick at a time: walking,
// jumping, digging, bridging, pillaring, climbing. It keeps planning while it
// walks, so long trips are done in sections without stopping, and it looks
// again as soon as the world no longer matches the route.

const { Router, STEP, keyOf } = require('./router')
const { boxesAt } = require('./blocks')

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

  // Follow steps worked out by someone else (moves.js), and don't look for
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

module.exports = { Mover }
