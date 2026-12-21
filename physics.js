// Works out where the bot will be after each tick, the way the game does:
// momentum, gravity, jumping and bumping into blocks. The server does its own
// sums and corrects us when we differ by more than half a block, so the closer
// this is, the better the bot knows where its feet really are.

const { kindOf, boxesAt } = require('./blocks')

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

module.exports = { Body }
