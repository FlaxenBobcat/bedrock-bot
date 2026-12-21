// Fighting with and against a mace. A mace hits harder the further you've
// fallen, so whoever is in the air above the other has the upper hand:
//  - ours: a wind charge at our own feet, steer in the air so that we come down
//    on them, hit in the last moment. Wind Burst then throws us up again.
//  - theirs: when they come down on us, run beneath them (in the air nobody can
//    turn round), or keep the shield up and facing them.
// Added to Survival; only does anything when somebody has a mace.
const REACH = 2.9
const EYE = 1.62

const has = (inv, name, most = 9) => inv.items.findIndex((i, n) => n < most && inv.nameOf(i) === name)

module.exports = {
  // How they move through the air, from what we've seen of them.
  watchAir (e, tick) {
    const w = this.air?.id === String(e.id) ? this.air : (this.air = { id: String(e.id), pos: { ...e.pos }, vel: { x: 0, y: 0, z: 0 }, at: tick, low: e.pos.y, top: e.pos.y })
    const n = Number(tick - w.at)
    if (n > 0) {
      const mix = n > 5 ? 1 : 0.5
      for (const a of ['x', 'y', 'z']) w.vel[a] += ((e.pos[a] - w.pos[a]) / n - w.vel[a]) * mix
      w.pos = { ...e.pos }
      w.at = tick
    }
    const under = this.bot.position().y - EYE
    w.up = e.pos.y - under
    if (w.up < 0.3) w.top = e.pos.y
    w.top = Math.max(w.top, e.pos.y)
    return w
  },

  // Where they'll be in n ticks.
  ahead (w, n) { return { x: w.pos.x + w.vel.x * n, y: w.pos.y, z: w.pos.z + w.vel.z * n } },

  // One tick of mace fighting, or null to carry on as usual.
  maceFight (e, d, tick) {
    const s = this.tactics
    const { bot, inventory } = this
    const life = this.others.get(String(e.id))
    if (life?.held === 'mace' || life?.held === 'wind_charge') this.maceFoe = String(e.id)
    const mace = this.plans('smash') ? has(inventory, 'mace') : -1
    if (mace < 0 && this.maceFoe !== String(e.id)) return null
    const w = this.watchAir(e, tick)
    if (this.maceReady(tick)) return {}
    if (this.leaping) return this.fly(e, w, mace, tick)
    if (this.throwing || this.eating) { if (!(w.up > 3 && s.dropBite)) return null }
    const dive = s.dodge && this.under(e, w, tick)
    if (dive) return dive
    return mace >= 0 ? this.takeOff(e, d, w, tick) : null
  },

  // Totems, wind charges and apples within reach of the hand, a move at a time.
  maceReady () {
    const { inventory } = this
    if (inventory.request) return false
    const name = n => inventory.nameOf(inventory.items[n])
    const find = what => inventory.items.findIndex((i, n) => n > 8 && inventory.nameOf(i) === what)
    if (has(inventory, 'mace', 36) >= 0) {
      for (const [slot, what] of [[8, 'mace'], [1, 'wind_charge'], [2, 'golden_apple'], [3, 'totem_of_undying'], [4, 'totem_of_undying'], [5, 'totem_of_undying']]) {
        if (name(slot) === what) continue
        const from = what === 'totem_of_undying' ? find(what) : inventory.items.findIndex((i, n) => n !== slot && inventory.nameOf(i) === what)
        if (from >= 0 && inventory.move({ slot: from }, { slot }, `${what} ready`)) return false
      }
    }
    return false
  },

  // They're above and coming down on us: be somewhere else.
  under (e, w, tick) {
    const s = this.tactics
    const { bot } = this
    if (w.up < s.dodgeUp || this.others.get(String(e.id))?.held === 'elytra') return null
    const me = bot.position()
    const dx = w.pos.x - me.x
    const dz = w.pos.z - me.z
    const far = Math.hypot(dx, dz) || 0.01
    if (far > 14) return null
    this.draw = null
    this.eating = null
    this.holdReady()
    // (The way they're drifting; if they hardly are, from them to us.)
    const v = Math.hypot(w.vel.x, w.vel.z)
    const to = v > 0.08 ? { x: w.vel.x / v, z: w.vel.z / v } : { x: -dx / far, z: -dz / far }
    const look = bot.face({ x: w.pos.x, y: w.pos.y + 1, z: w.pos.z })
    // Falling, and near: the shield, if it's what we trust.
    if (s.dodge === 'shield' || (this.shielded() && s.dropGuard && w.vel.y < 0 && Math.hypot(far, w.up) < s.dropGuard)) return { look: { ...look, pitch: Math.max(-60, look.pitch) }, sneak: true, slow: 0.3 }
    const side = { x: -to.z, z: to.x }
    const turn = (dx * side.x + dz * side.z) > 0 ? -1 : 1 // away from the side they're on
    let best = null
    for (const [f, c] of s.dodge === 'side' ? [[-0.3, 1], [-0.3, -1], [-1, 0]] : s.dodge === 'away' ? [[1, 0], [0.5, 1], [0.5, -1]] : [[-1, 0], [-1, 0.6], [-1, -0.6], [0, 1], [0, -1]]) {
      const dir = { x: to.x * f + side.x * c * turn, y: 0, z: to.z * f + side.z * c * turn }
      if (bot.safeStep(dir)) { best = dir; break }
    }
    this.count('dodge')
    return { look: best ? bot.face({ x: me.x + best.x * 4, y: me.y, z: me.z + best.z * 4 }) : look, move: best || undefined, sprint: true, jump: !!s.dodgeJump && bot.onGround() }
  },

  // A wind charge at our feet, when they're at the right distance.
  takeOff (e, d, w, tick) {
    const s = this.tactics
    const { bot, inventory } = this
    const charge = has(inventory, 'wind_charge')
    if (charge < 0 || !bot.onGround() || d > s.smashMax || d < s.smashMin || (tick < (this.nextSmash ?? 0n) && !this.pressing)) return null
    if (w.up > s.smashUp || this.health + this.absorption < s.smashLife || !this.canSee(e) || !this.headroom()) return null
    this.draw = null
    this.eating = null
    this.leaping = { stage: 'look', at: tick, top: bot.position().y, slot: charge }
    inventory.hold(charge)
    return { look: { ...bot.face(e.pos), pitch: 89.9 } }
  },

  canSmash () { return has(this.inventory, 'mace') >= 0 && has(this.inventory, 'wind_charge') >= 0 },

  // Something to land on below this spot, not too far down; unloaded counts as none.
  groundUnder (at, deep = 12) {
    const world = this.bot.world()
    const x = Math.floor(at.x)
    const z = Math.floor(at.z)
    for (let y = Math.floor(at.y - EYE + 0.5), n = 0; n < deep; n++, y--) if (world?.getBlock(x, y, z)?.boundingBox === 'block') return true
    return false
  },

  // How far it is from there to the nearest spot with ground below.
  offGround (at) {
    for (const far of [1, 2, 3, 5, 8, 12]) for (let i = 0; i < 8; i++) if (this.groundUnder({ x: at.x + Math.cos(i * Math.PI / 4) * far, y: at.y, z: at.z + Math.sin(i * Math.PI / 4) * far })) return far
    return 20
  },

  headroom () {
    const world = this.bot.world()
    const p = this.bot.position()
    for (let y = 1; y <= 8; y++) if (world?.getBlock(Math.floor(p.x), Math.floor(p.y) + y, Math.floor(p.z))?.boundingBox === 'block') return false
    return true
  },

  fly (e, w, mace, tick) {
    const s = this.tactics
    const { bot, inventory } = this
    const f = this.leaping
    const me = bot.position()
    const down = { ...bot.face(e.pos), pitch: 89.9 }
    const since = Number(tick - f.at)
    if (f.stage === 'look') {
      if (since < 1) return { look: down }
      if (inventory.held !== f.slot) inventory.hold(f.slot)
      this.useItem()
      this.count('launch')
      f.stage = 'up'
      f.at = tick
      return { look: down, jump: true }
    }
    if (f.stage === 'up') {
      if (since > 12) { this.leaping = null; this.nextSmash = tick + 10n; this.count('no lift'); return null }
      if (bot.speedUp() > 0.6) { f.stage = 'air'; f.at = tick; f.top = me.y; f.hits = 0 }
    }
    if (f.stage === 'air' && bot.onGround() && since > 2) {
      this.leaping = null
      this.nextSmash = tick + BigInt(s.smashRest)
      return null
    }
    f.top = Math.max(f.top, me.y)
    const falling = bot.falling()
    const fell = f.top - me.y
    // Steer: of nine ways to push, the one that brings us closest when we're down at their height.
    const goal = w.pos.y + s.smashAt + EYE
    let best = null
    for (let i = -1; i < 16; i++) {
      const dir = i < 0 ? null : { x: Math.cos(i * Math.PI / 8), y: 0, z: Math.sin(i * Math.PI / 8) }
      const at = bot.fallTo(dir, goal)
      const them = this.ahead(w, Math.min(at.ticks, s.smashLead))
      const miss = Math.hypot(at.x - them.x, at.z - them.z) + (this.groundUnder(at) ? 0 : 100 + this.offGround(at))
      if (!best || miss < best.miss) best = { miss, dir }
    }
    const look = bot.face({ x: w.pos.x, y: w.pos.y + 1, z: w.pos.z })
    const flat = Math.hypot(w.pos.x - me.x, w.pos.z - me.z)
    const over = me.y - (w.pos.y + 1.8) // our eyes above their head
    const gap = Math.hypot(Math.max(0, flat - 0.3), Math.max(0, over))
    if (falling && fell > 1.5 && mace >= 0 && gap <= (s.smashReach || REACH) && Number(tick - (e.hit ?? -1000n)) >= 10 && tick - this.lastAttack >= 2n) {
      this.lastAttack = tick
      e.hit = tick
      f.hits++
      f.top = me.y
      this.smite(e, mace)
      this.count('smash')
      ;(this.stats.falls ??= []).push(+fell.toFixed(1))
    } else if (!this.eating) this.holdReady()
    return { look, move: best.dir || undefined, sprint: !!best.dir }
  },

  // One blow with the mace, and back to what we held.
  smite (e, slot) {
    this.stats.hits++
    this.lastTarget = String(e.id)
    this.inventory.hold(slot)
    this.hitWith(e)
    this.holdReady()
  }
}
