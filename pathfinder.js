// Short walks, planned at once: for fights, spreading out and fetching items.
// Longer trips go through mover.js. The planning is in router.js.
const { Router, STEP } = require('./router')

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

module.exports = { Pathfinder, isWater, goalTest, guess }
