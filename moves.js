// Moves for a fight, on top of the route planner: up on a pillar, away over a
// bridge, a wall between us and them, to high ground and down again, and to a
// spot while facing someone. Start one, then use step() every tick for as long
// as `going` is true. See NOTES.md.

const { STEP } = require('./router')
const { goalTest, guess } = require('./pathfinder')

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

module.exports = { Moves }
