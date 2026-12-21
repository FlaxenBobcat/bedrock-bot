// Walking from one block to the next, and jumping gaps. Needs momentum and
// collisions (physics.js) to know where a jump will come down.
const EYE_HEIGHT = 1.62
const WALK_SPEED = 0.2158
const SPRINT_SPEED = 0.2806
const JUMP_EDGE_DISTANCE = 0.55 // jump when the bot's centre is this close to a step's edge
// Gap jumps: jump once the bot's centre is this far past the take-off block's
// centre. The body hangs 0.3 over the edge before falling, so 0.5 (the edge)
// still leaves time for one more tick of movement.
const GAP_JUMP_AT = 0.4

// bot: position(), body(), buttons() (whether we can jump), push(x, z, jump, speed), yaw()
module.exports = (bot) => function walkTo (wp, from) {
  const position = bot.position()
  const body = bot.body()
  const buttonsOK = bot.buttons()
  const cx = wp.x + 0.5
  const cz = wp.z + 0.5
  const feetY = position.y - EYE_HEIGHT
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

