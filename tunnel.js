// Routes for jobs, which may dig. The planning is in router.js; this keeps the
// names the jobs use.
const { Router, STEP } = require('./router')
const { NATURAL } = require('./blocks')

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

module.exports = { Tunneller, NATURAL, WALK: STEP }
