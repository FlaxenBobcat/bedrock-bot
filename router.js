// Plans the quickest way to get somewhere. Every move is costed in game ticks,
// so walking round, digging through, bridging over and climbing up are weighed
// against each other by how long they really take. Used for all travel: the
// follower of these routes is mover.js.

const STEP = 3.6 // ticks to cross one block at a run
const SWIM = 9 // and in water
const CLIMB = 8.5 // and up a ladder
const DOOR = 12 // to open a door and shut it behind us
const MAX_GAP = 4 // widest gap to jump
const SIDES = [[1, 0], [-1, 0], [0, 1], [0, -1]]
const CORNERS = [[1, 1], [1, -1], [-1, 1], [-1, -1]]

const keyOf = (x, y, z) => (x & 0xfffff) * 536870912 + (z & 0xfffff) * 512 + y + 64 // one number per block

class Router {
  // digTicks(block) is how long the bot needs to break it with its best tool.
  constructor (world, digTicks = () => Infinity) {
    this.world = world
    this.digTicks = digTicks
    this.times = new Map()
    this.own = new Set() // blocks we put down ourselves, which we may always take away
    this.options = {}
  }

  kind (x, y, z) { return this.world.kind(x, y, z) }

  // Room for a body to pass.
  open (x, y, z) {
    const k = this.kind(x, y, z)
    return !!k && (k.open || k.climb)
  }

  // Whether the ground under a feet block holds us up.
  floor (x, y, z) {
    const k = this.kind(x, y, z)
    return !!k && (k.low > 0 || k.climb || !!this.kind(x, y - 1, z)?.solid)
  }

  // Whether the bot can be in a feet block without doing anything to it first.
  stand (x, y, z) {
    const k = this.kind(x, y, z)
    if (!k || !(k.open || k.climb || k.low)) return false
    return this.open(x, y + 1, z) && (k.low <= 0.2 || this.open(x, y + 2, z)) && this.floor(x, y, z)
  }

  // How to go through a door or gate this way: 'open' or 'shut' is what it has
  // to be. A door fitted sideways is in the way when it's open. Null if we can't.
  doorway (x, y, z, dx) {
    const k = this.kind(x, y, z)
    if (!k?.door || k.upper || !this.kind(x, y - 1, z)?.solid) return null
    const want = (k.axis === 'x') === !!dx ? 'open' : 'shut'
    if (!k.opens && want !== (k.isOpen ? 'open' : 'shut')) return null
    if (k.door === 'door') return this.kind(x, y + 1, z)?.door === 'door' ? want : null
    return want === 'open' && this.open(x, y + 1, z) ? want : null
  }

  float (x, y, z) { return !!this.kind(x, y, z)?.water && this.open(x, y + 1, z) }

  // Ticks to empty a cell: 0 if it's open, Infinity if it must be left alone.
  clear (x, y, z) {
    const k = this.kind(x, y, z)
    if (!k) return Infinity
    if (k.open || k.climb) return 0
    const o = this.options
    if (!o.dig || !k.natural || k.water || k.danger || k.web) return Infinity
    if (o.careful && k.maybeBuilt && !this.own.has(keyOf(x, y, z))) return Infinity
    // Never open the side of a lake or a lava pool, nor touch a building.
    for (const [dx, dy, dz] of [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]]) {
      const n = this.kind(x + dx, y + dy, z + dz)
      if (!n || (dy >= 0 && n.water) || n.lava || (o.careful && n.built)) return Infinity
    }
    let t = this.times.get(k)
    if (t === undefined) this.times.set(k, t = this.digTicks(this.world.info(x, y, z)) + 4)
    t += o.digPenalty ?? 2
    for (let i = 1; i < 8 && this.kind(x, y + i, z)?.falling; i++) t += 25
    return t
  }

  // A* from a feet block. isGoal(x, y, z) tests a feet block; estimate(x, y, z)
  // guesses the ticks left. Runs in slices: it yields when it has used its share
  // of a tick (the caller sends how many ms the next share is), and returns a
  // list of steps, or null. A route marked `partial` only goes part of the way.
  // options: dig, careful (touch nothing near a building), digPenalty, blocks
  // (how many we can place), placePenalty, maxDrop, maxMs, slice, section (stop
  // after this many ticks' worth of progress), bad (block key -> extra ticks),
  // avoid (ends of earlier routes that led nowhere).
  * find (start, isGoal, estimate, options = {}) {
    this.options = options
    this.times.clear()
    const { maxMs = 1500, maxDrop = 3, blocks = 0, placePenalty = 8, section = Infinity, bad, avoid = [] } = options
    let budget = options.slice ?? 8
    let spent = 0
    let slice = performance.now()
    const distance = estimate(start.x, start.y, start.z)
    let best = null
    let bestScore = distance - 3 * STEP
    let total = 0
    // Look carefully first. If that takes too long (a running pace is a hopeful
    // guess when the way is solid rock), lean harder towards the target.
    for (const [weight, limit] of [[distance > 40 * STEP ? 1.4 : 1.05, 5000], [4, 6000], [12, Infinity]]) {
      const nodes = new Map()
      const heap = new Heap()
      const first = { x: start.x, y: start.y, z: start.z, g: 0, f: 0, from: null, kind: 'start', used: 0 }
      let c
      const reach = (kind, x, y, z, cost, need, extra) => {
        const k = keyOf(x, y, z)
        if (bad) cost += bad.get(k) ?? 0
        const g = c.g + cost
        const old = nodes.get(k)
        if (old && old.g <= g) return
        const n = { x, y, z, g, f: g + weight * estimate(x, y, z), from: c, kind, need, cost, used: c.used }
        if (extra) Object.assign(n, extra)
        if (n.place) n.used++
        nodes.set(k, n)
        heap.push(n)
      }
      nodes.set(keyOf(first.x, first.y, first.z), first)
      heap.push(first)
      let seen = 0
      let late = false
      while (heap.size) {
        if ((seen & 15) === 0 && performance.now() - slice > budget) {
          spent += performance.now() - slice
          if (spent > maxMs) { late = true; break }
          budget = (yield {}) || budget
          slice = performance.now()
        }
        c = heap.pop()
        if (nodes.get(keyOf(c.x, c.y, c.z)) !== c || c.done) continue
        c.done = true
        seen++
        if (isGoal(c.x, c.y, c.z)) { this.stats = `${total + seen} looked at, ${(spent + performance.now() - slice).toFixed(0)} ms`; return this.trace(c) }
        const left = estimate(c.x, c.y, c.z)
        const restful = c.kind !== 'climb' && c.kind !== 'start'
        if (restful) {
          const score = left + c.g * 0.15
          if (score < bestScore && !avoid.some(a => Math.abs(a.x - c.x) + Math.abs(a.y - c.y) + Math.abs(a.z - c.z) < 4)) { best = c; bestScore = score }
          if (c === best && distance - left >= section && !c.place) break
        }
        if (seen > limit) { late = true; break }
        this.expand(c, reach, maxDrop, blocks, placePenalty)
      }
      total += seen
      if (!late) { if (!heap.size) this.options.exhausted = true; break }
      if (spent > maxMs) break
    }
    this.stats = `${total} looked at, ${(spent + performance.now() - slice).toFixed(0)} ms, part way`
    // Out of time or options: go as far as helps and look again from there.
    if (!best) return null
    const path = this.trace(best)
    path.partial = true
    path.left = estimate(best.x, best.y, best.z)
    return path
  }

  // Every move from one feet block.
  expand (c, reach, maxDrop, blocks, placePenalty) {
    const { x, y, z } = c
    const k0 = this.kind(x, y, z)
    const wet = !!k0?.water
    // Under water we float up before anything else.
    if (wet && this.kind(x, y + 1, z)?.water) return reach('swim', x, y + 1, z, SWIM, [])
    const low = k0?.low ?? 0
    const hanging = !!k0?.climb
    const full = c.place || !!this.kind(x, y - 1, z)?.solid
    const canPlace = c.used < blocks
    const price = placePenalty + c.used * 0.3
    const run = wet ? SWIM : STEP
    const sum = (cells) => {
      let t = 0
      for (const [a, b, d] of cells) { t += this.clear(a, b, d); if (t === Infinity) break }
      return t
    }
    // The feet cell may have a carpet or slab in it.
    const feet = (a, b, d) => this.kind(a, b, d)?.low ? 0 : this.clear(a, b, d)
    const head = (a, b, d) => (this.kind(a, b, d)?.low ?? 0) > 0.2 ? this.clear(a, b + 2, d) : 0

    const lane = k0?.door && (c.kind === 'door' ? c.x !== c.from.x : (k0.axis === 'x') === k0.isOpen) // along x?
    for (const [dx, dz] of SIDES) {
      const nx = x + dx
      const nz = z + dz
      const kn = this.kind(nx, y, nz)
      if (!kn) continue
      // In a doorway the only ways are on and back.
      if (k0?.door && lane !== !!dx) continue
      const step = this.doorway(nx, y, nz, dx) ? y : kn.solid && !k0?.door && this.open(x, y + 2, z) && this.doorway(nx, y + 1, nz, dx) ? y + 1 : null
      if (step !== null && !wet && !hanging) {
        const want = this.doorway(nx, step, nz, dx)
        const ready = this.kind(nx, step, nz).isOpen === (want === 'open')
        reach('door', nx, step, nz, run + (step - y) * 3 + (ready ? 0 : DOOR), [], { door: [nx, step, nz], want })
        continue
      }
      if (kn.water && (this.kind(nx, y + 1, nz)?.water || this.open(nx, y + 1, nz))) { reach('swim', nx, y, nz, SWIM, [[nx, y + 1, nz]].filter(() => !this.kind(nx, y + 1, nz).water)); continue }
      let t = feet(nx, y, nz) + this.clear(nx, y + 1, nz) + head(nx, y, nz)
      let gap = false
      if (t < Infinity) {
        const need = [[nx, y + 1, nz], [nx, y, nz]]
        const below = this.kind(nx, y - 1, nz)
        if (kn.low || kn.climb || below?.solid) reach('walk', nx, y, nz, run + t, need)
        else {
          gap = t === 0
          for (let d = 1; d <= 100; d++) {
            const b = this.kind(nx, y - d, nz)
            if (!b) break
            if (b.water) { reach('drop', nx, y - d, nz, run + t + 2 + 5 * Math.sqrt(d), need); break }
            if (b.climb ? d <= 3 : d <= maxDrop && (b.low || (b.open && this.kind(nx, y - d - 1, nz)?.solid))) { reach('drop', nx, y - d, nz, run + t + 2 + 4 * Math.sqrt(d), need); break }
            if (!b.open) break
          }
          // Put down a floor and carry on.
          if (canPlace && full && !low && !wet && below?.replaceable && !below.lava) {
            reach('bridge', nx, y, nz, STEP + 2 + t + price, need, { place: { on: [x, y - 1, z], at: [nx, y - 1, nz], side: dx ? (dx > 0 ? 5 : 4) : (dz > 0 ? 3 : 2) } })
          }
        }
      }
      // Step up, as on a staircase.
      const rise = 1 + (this.kind(nx, y + 1, nz)?.low ?? 0) - low
      if (kn.solid && rise <= 1.2) {
        // Onto a slab we end up half a block higher, and the head reaches into one more cell at both ends.
        const head = (this.kind(nx, y + 1, nz)?.low ?? 0) - 0.2
        const over = [[x, y + 3, z], [nx, y + 3, nz]].filter(p => (this.kind(...p)?.under ?? 0) < head)
        t = feet(nx, y + 1, nz) + this.clear(nx, y + 2, nz) + this.clear(x, y + 2, z) + sum(over)
        if (t < Infinity) reach(hanging ? 'mount' : 'up', nx, y + 1, nz, (hanging ? CLIMB + 4 : run + 3) + t, [[x, y + 2, z], [nx, y + 2, nz], [nx, y + 1, nz], ...over])
      }
      // Step down, cutting a stair.
      const kd = this.kind(nx, y - 1, nz)
      if (kd && !kd.open && this.options.dig && this.kind(nx, y - 2, nz)?.solid) {
        t = sum([[nx, y + 1, nz], [nx, y, nz], [nx, y - 1, nz]])
        if (t < Infinity) reach('drop', nx, y - 1, nz, run + 5 + t, [[nx, y + 1, nz], [nx, y, nz], [nx, y - 1, nz]])
      }
      if (gap && full && !wet && !low) this.jumps(c, dx, dz, reach)
    }

    if (k0?.door) return
    for (const [dx, dz] of CORNERS) {
      const nx = x + dx
      const nz = z + dz
      const kn = this.kind(nx, y, nz)
      if (!kn) continue
      const through = (a, b) => { const k = this.kind(a, y, b); return !!k && (k.open || k.climb || k.low || k.water) && this.open(a, y + 1, b) && (k.low <= 0.2 || this.open(a, y + 2, b)) }
      if (!through(nx, nz) || !through(nx, z) || !through(x, nz)) continue
      if (kn.water) reach('swim', nx, y, nz, SWIM * 1.414, [])
      else if (this.floor(nx, y, nz)) reach('walk', nx, y, nz, run * 1.414, [])
      else if (full && !wet && !low) this.cornerJump(c, dx, dz, reach)
    }

    // Straight down, onto something safe.
    const kb = this.kind(x, y - 1, z)
    if (kb?.climb) reach('climb', x, y - 1, z, CLIMB, [])
    else if (hanging && kb?.open && this.floor(x, y - 1, z)) reach('climb', x, y - 1, z, CLIMB, [])
    else if (kb && !kb.open && !c.place && this.kind(x, y - 2, z)?.solid) {
      const t = this.clear(x, y - 1, z)
      if (t < Infinity) reach('down', x, y - 1, z, 6 + t, [[x, y - 1, z]])
    }
    // Straight up: a ladder, or a block under our feet.
    if (hanging && this.kind(x, y + 1, z)?.climb) {
      const t = this.clear(x, y + 2, z)
      if (t < Infinity) reach('climb', x, y + 1, z, CLIMB + t, [[x, y + 2, z]])
    } else if (canPlace && full && !wet && !low && !hanging && k0?.replaceable) {
      const t = this.clear(x, y + 2, z)
      if (t < Infinity) reach('pillar', x, y + 1, z, 11 + t + price, [[x, y + 2, z]], { place: { on: [x, y - 1, z], at: [x, y, z], side: 1 } })
    }
  }

  // The one plain step from a feet block into the column gx, gz, as a step of a route, or null. It digs and builds
  // nothing, opens no door, and ends on firm ground (not on leaves, nor holding on to a ladder) or in water.
  stepInto (x, y, z, gx, gz) {
    let step = null
    this.expand({ x, y, z, used: 0 }, (kind, a, b, c, cost, need) => {
      if (step || a !== gx || c !== gz || kind === 'door' || Math.abs(b - y) > 1) return
      const low = this.kind(a, b, c)?.low ?? 0
      const ground = this.kind(a, b - 1, c)
      if (!low && !this.float(a, b, c) && (!ground?.solid || ground.leaves)) return
      // On a slab the head is higher, also on the way there and across the corner of one.
      if (low > 0.2 && !this.open(x, y + 2, z)) return
      if (a !== x && c !== z && [[a, y, z], [x, y, c]].some(p => this.kind(...p)?.low > 0.2)) return
      if (need.every(p => this.open(...p) || (low && p[0] === a && p[1] === b && p[2] === c))) step = { x: a, y: b, z: c, kind, cost, need, dig: [] }
    }, 1, 0, 0)
    return step
  }

  // Jumps from c across a gap of 1 to MAX_GAP blocks, down one, (up to 3)
  // on the level or (up to 2) up one. More falls a hair short. The longest need a run-up of two blocks.
  jumps (c, dx, dz, reach) {
    const { x, y, z } = c
    if (!this.open(x, y + 2, z)) return
    const runway = this.stand(x - dx, y, z - dz) && this.stand(x - 2 * dx, y, z - 2 * dz)
    let high = this.open(x, y + 3, z)
    for (let gap = 1; gap <= MAX_GAP; gap++) {
      const gx = x + dx * gap
      const gz = z + dz * gap
      if (this.floor(gx, y, gz) || !this.open(gx, y, gz) || !this.open(gx, y + 1, gz) || !this.open(gx, y + 2, gz)) return
      high &&= this.open(gx, y + 3, gz)
      const lx = gx + dx
      const lz = gz + dz
      for (const ly of gap < 3 ? [y, y - 1, y + 1] : gap === 3 ? [y, y - 1] : [y - 1]) {
        const sprint = gap > 1 || ly > y
        const far = gap === 4 || (gap > 1 && ly > y)
        if (far && !(runway && high)) continue
        if (!this.stand(lx, ly, lz) || this.kind(lx, ly, lz).low || (ly <= y && !this.open(lx, y + 2, lz))) continue
        reach('gap', lx, ly, lz, (gap + 1) * STEP + 5 + gap * 2 + (far ? 10 : 0), [], { gap, sprint, far })
        break
      }
    }
  }

  // A sprinting jump across one block diagonally. The corner block and those
  // beside it must be open air, since the body passes close to them.
  cornerJump (c, dx, dz, reach) {
    const { x, y, z } = c
    if (!this.open(x, y + 2, z)) return
    for (const [a, b] of [[x + dx, z + dz], [x + dx, z], [x, z + dz], [x + dx, z + 2 * dz], [x + 2 * dx, z + dz]]) {
      for (let dy = 0; dy <= 2; dy++) if (!this.open(a, y + dy, b)) return
    }
    const lx = x + 2 * dx
    const lz = z + 2 * dz
    if (!this.open(lx, y + 2, lz)) return
    for (const ly of [y, y - 1]) {
      if (this.stand(lx, ly, lz)) return reach('gap', lx, ly, lz, 2.83 * STEP + 8, [], { gap: 1, sprint: true })
    }
  }

  trace (node) {
    const path = []
    for (let n = node; n.from; n = n.from) {
      const step = { x: n.x, y: n.y, z: n.z, kind: n.kind, cost: n.cost, need: n.need, dig: n.need.filter(p => !this.open(...p) && !this.kind(...p)?.low) }
      if (n.place) step.place = n.place
      if (n.door) { step.door = n.door; step.want = n.want }
      if (n.gap) { step.gap = n.gap; step.sprint = n.sprint; step.far = n.far }
      path.push(step)
    }
    return path.reverse()
  }
}

// Small binary heap ordered by f.
class Heap {
  constructor () { this.a = [] }
  get size () { return this.a.length }
  push (n) {
    const a = this.a
    let i = a.push(n) - 1
    while (i > 0) {
      const p = (i - 1) >> 1
      if (a[p].f <= n.f) break
      a[i] = a[p]
      i = p
    }
    a[i] = n
  }

  pop () {
    const a = this.a
    const top = a[0]
    const last = a.pop()
    const len = a.length
    if (len) {
      let i = 0
      for (;;) {
        let m = 2 * i + 1
        if (m >= len) break
        if (m + 1 < len && a[m + 1].f < a[m].f) m++
        if (a[m].f >= last.f) break
        a[i] = a[m]
        i = m
      }
      a[i] = last
    }
    return top
  }
}

// ---- Short walks ----
// Short walks, planned at once: for fights, spreading out and fetching items.
// Longer trips go through mover.js.
const MAX_DROP = 3
const MAX_MS = 12 // the bot can't move while this runs
const WATER = /^(flowing_)?water$|bubble_column|kelp|seagrass/

function isWater (block) { return !!block && WATER.test(block.name) }

class Pathfinder {
  constructor (world) { this.router = new Router(world) }

  standable (x, y, z) { return this.router.stand(x, y, z) }
  floatable (x, y, z) { return this.router.float(x, y, z) }

  // Where the bot ends up after moving sideways from (x, y, z) to column (nx, nz):
  // returns the new feet y, or null if that move isn't possible.
  landing (x, y, z, nx, nz) {
    const r = this.router
    if (r.stand(nx, y, nz) || r.float(nx, y, nz)) return y
    if (r.stand(nx, y + 1, nz) && r.open(x, y + 2, z)) return y + 1
    if (!r.open(nx, y, nz) || !r.open(nx, y + 1, nz)) return null
    for (let d = 1; d <= MAX_DROP; d++) {
      if (r.stand(nx, y - d, nz) || r.float(nx, y - d, nz)) return y - d
      if (!r.open(nx, y - d, nz)) return null
    }
    return null
  }

  // A path from feet block `start` to within `range` blocks (horizontally) of
  // goal {x, z} (and goal.y if given), or to the closest reachable spot.
  find (start, goal, range = 1, options = {}) {
    const search = this.router.find(start, goalTest(goal, range), guess(goal), { maxMs: MAX_MS, slice: MAX_MS, ...options })
    for (;;) {
      const r = search.next()
      if (r.done) return r.value
    }
  }
}

const goalTest = (goal, range) => (x, y, z) => Math.abs(x - goal.x) <= range && Math.abs(z - goal.z) <= range &&
  (goal.y == null || Math.abs(y - goal.y) <= 1)

// Ticks left to a place, at a run.
const guess = (goal) => (x, y, z) => {
  const dx = Math.abs(x - goal.x)
  const dz = Math.abs(z - goal.z)
  return (Math.max(dx, dz) + 0.414 * Math.min(dx, dz) + (goal.y == null ? 0 : Math.abs(y - goal.y) * 0.8)) * STEP
}

// ---- Routes for jobs, which may dig ----
class Tunneller extends Router {
  constructor (world, digTicks) {
    super(world, digTicks)
    this.options = { dig: true }
  }

  solid (x, y, z) { return !!this.kind(x, y, z)?.solid }

  // Old form: the last value is the most ms to spend.
  * find (start, isGoal, estimate, options = {}) {
    if (typeof options === 'number') options = { maxMs: options }
    return yield * super.find(start, isGoal, estimate, { dig: true, ...options })
  }
}

module.exports = { Router, Pathfinder, Tunneller, STEP, keyOf, isWater, goalTest, guess }
