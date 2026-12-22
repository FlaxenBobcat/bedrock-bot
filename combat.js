// The parts of fighting that take special gear or technique, each switched on by its own settings in TACTICS (survival.js, which adds
// all of this to Survival).

const EYE = 1.62
const REACH = 5 // for putting crystals and carts down

// ---- Mace ----
// Fighting with and against a mace. A mace hits harder the further you've
// fallen, so whoever is in the air above the other has the upper hand:
//  - ours: a wind charge at our own feet, steer in the air so that we come down
//    on them, hit in the last moment. Wind Burst then throws us up again.
//  - theirs: when they come down on us, run beneath them (in the air nobody can
//    turn round), or keep the shield up and facing them.
// Added to Survival; only does anything when somebody has a mace.
const MACE_REACH = 2.9

const has = (inv, name, most = 9) => inv.items.findIndex((i, n) => n < most && inv.nameOf(i) === name)

const smash = {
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
    // Steer: of 17 ways to push, the one that brings us closest when we're down at their height.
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
    if (falling && fell > 1.5 && mace >= 0 && gap <= (s.smashReach || MACE_REACH) && Number(tick - (e.hit ?? -1000n)) >= 10 && tick - this.lastAttack >= 2n) {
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

// ---- Technique ----
// Fighting technique against any opponent, each part with its own switch in
// TACTICS (0: off). Everything here goes by what any player could see: where
// they are, what they hold and use, their health bar, a totem going off.
//  pearl     after them with an ender pearl when they run or have just been hurt, from this far off
//  pearlFlee away with one when health and absorption are down to this
//  press     straight at them for so many ticks after their totem went off
//  punishEat straight at them while they eat or drink, from up to this far off
//  save      below this: drop whatever attack is being prepared, and heal first
//  tidy      whatever was cut short, the right item back in hand
//  stall     no blow landed for so many ticks: forget what we were waiting for and go in
//  bail      stop eating when they're this near, unless life is down to bailLife
//  mix       change rhythm, distance and side every few seconds
//  refill    keep totems, apples and pearls in the hotbar as they run out
// Added to Survival.
const PEARL = 'ender_pearl'
const PEARL_SPEED = 1.5
const FALL = 0.03
const COOL = 20n
const COST = 5 // what landing costs
const MEAL = /apple|^potion$|stew|beef|bread|porkchop|carrot|chicken|mutton|cod|salmon|potato/

const press = {
  // One tick of it: a step, or null to carry on as usual (this.pressing says whether at full tilt).
  technique (e, d, tick) {
    const s = this.tactics
    const { inventory } = this
    this.pressing = false
    if (!(s.pearl || s.pearlFlee || s.press || s.punishEat || s.save || s.tidy || s.stall || s.bail || s.refill || s.pearlSave)) return null
    const foe = this.others.get(String(e.id))
    this.watchBlows(e, foe, tick)
    if (this.casting) return this.cast(tick)
    const back = s.pearlSave && this.overNothing(tick)
    if (back) return back
    if (this.leaping) return null
    const life = this.health + this.absorption
    const busy = this.throwing || this.eating || this.draw
    if (s.save && life <= s.save && (this.draw || this.throwing)) { this.draw = this.throwing = null; this.count('saved'); this.holdReady() }
    if (s.tidy && !busy && inventory.held !== this.readySlot()) this.holdReady()
    if ((s.refill || s.pearl || s.pearlFlee || s.pearlSave) && !busy && !inventory.request) this.refill()
    if (s.bail && this.eating && d < s.bail && life > s.bailLife && tick - this.eating.began < 22n) {
      this.eating = null
      this.nextRescue = tick + 20n
      this.count('bailed')
      this.holdReady()
    }
    const pearl = this.pearls(e, d, foe, life, tick)
    if (pearl) return pearl
    // Straight at them, unless we're about to go down ourselves or more of them are near.
    const alone = !(this.duel.names?.length > 1) || this.foes().filter(f => f.d < 7).length < 2
    if (!alone || life <= s.pressLife) return null
    const popped = s.press && tick - (foe?.popAt ?? -1000n) <= BigInt(s.press)
    const eats = s.punishEat && d <= s.punishEat && this.feeding(foe, tick)
    const stale = s.stall && d < 8 && this.stalled(tick) && s.stallPress
    if (popped || eats || stale) {
      this.pressing = true
      this.draw = null
      if (this.eating && tick - this.eating.began < 22n) { this.eating = null; this.holdReady() }
      const why = popped ? 'press' : eats ? 'punish' : 'stall'
      if (this.why !== why) this.count(why)
      this.why = why
      if (this.plans('smash') && d <= s.smashMax && this.canSmash()) return null // from above then
      if (d > s.engage) {
        const look = this.bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
        this.holdReady()
        return this.charge(e, look, true) || null
      }
    } else this.why = null
    return null
  },

  // They're eating or drinking, and won't be done before we're there.
  feeding (foe, tick) { return !!foe?.using && MEAL.test(foe.held) && tick - foe.since < 34n },

  // When a blow of ours last took something off them.
  watchBlows (e, foe, tick) {
    const left = (foe?.health ?? 20) + (foe?.absorption ?? 0)
    const b = this.blows?.id === e.id && this.blows.duel === this.duel ? this.blows : (this.blows = { id: e.id, duel: this.duel, left, at: tick, landed: -1000n })
    if (left < b.left - 0.5 && tick - (e.hit ?? -1000n) < 12n) { b.landed = b.at = tick; b.took = b.left - left }
    b.left = left
    b.far = this.gapSeen?.id === e.id ? this.gapSeen.d : undefined
    return b
  },

  stalled (tick) {
    const s = this.tactics
    const b = this.blows
    if (tick < (this.stallUntil ?? -1n)) return true
    if (tick - b.at <= BigInt(s.stall)) return false
    b.at = tick
    this.stallUntil = tick + BigInt(s.stallFor)
    this.hideSince = this.coverFrom = this.chasing = this.draw = this.casting = null
    this.burstUntil = tick + 10n
    this.side = -this.side
    return true
  },

  readySlot () {
    const { inventory } = this
    const t = this.tactics.totem ? inventory.items.findIndex((i, n) => n < 9 && inventory.nameOf(i) === 'totem_of_undying') : -1
    return t >= 0 ? t : inventory.held
  },

  // ---- Pearls ----
  // In the air with nothing to land on: a pearl to the nearest ground, or at least steer that way.
  overNothing (tick) {
    const { bot } = this
    const me = bot.position()
    if (bot.onGround()) { this.lastFooting = { ...me }; this.noGround = 0; return null }
    if (!bot.falling() || this.groundUnder(me, 20)) { this.noGround = 0; return null }
    if ((this.noGround = (this.noGround || 0) + 1) < 3) return null
    // The nearest footing round about, at the height we last stood; failing that, where we stood.
    const base = this.lastFooting?.y ?? me.y
    let to = null
    for (let far = 1; far <= 24 && !to; far += far < 6 ? 1 : 3) for (let i = 0; i < 16 && !to; i++) {
      const x = me.x + Math.cos(i * Math.PI / 8) * far
      const z = me.z + Math.sin(i * Math.PI / 8) * far
      const f = this.footing({ x, y: base - EYE, z })
      // Not the very edge.
      if (f && this.footing({ x: x + (x - me.x) / far * 1.5, y: base - EYE, z: z + (z - me.z) / far * 1.5 })) to = { x: x + (x - me.x) / far, y: f.y, z: z + (z - me.z) / far }
    }
    to ??= this.lastFooting && { x: this.lastFooting.x, y: this.lastFooting.y - EYE, z: this.lastFooting.z }
    if (!to) return null
    const slot = this.inventory.items.findIndex((i, n) => n < 9 && this.inventory.nameOf(i) === PEARL)
    this.eating = this.draw = this.throwing = null
    if (slot >= 0 && tick >= (this.nextPearl ?? 0n)) {
      this.leaping = null
      const thrown = this.lob(slot, to, { x: 0, z: 0 }, tick, 'pearl back')
      if (thrown) return thrown
    }
    return { look: bot.face({ x: to.x, y: to.y + EYE, z: to.z }), move: { x: to.x - me.x, y: 0, z: to.z - me.z }, sprint: true }
  },

  pearls (e, d, foe, life, tick) {
    const s = this.tactics
    if (!(s.pearl || s.pearlFlee) || this.throwing || tick < (this.nextPearl ?? 0n) || !this.bot.onGround()) return null
    const slot = this.inventory.items.findIndex((i, n) => n < 9 && this.inventory.nameOf(i) === PEARL)
    if (slot < 0 || this.health + this.absorption <= COST + 0.5) return null
    const foes = this.duel.names?.length > 1 ? this.foes() : [{ e, d }]
    // Away: to wherever is furthest from all of them.
    if (s.pearlFlee && life <= s.pearlFlee && foes[0]?.d < 6 && !this.eating) {
      const me = this.bot.position()
      let best = null
      for (let i = 0; i < 16; i++) {
        const a = i * Math.PI / 8
        for (const far of [24, 16]) {
          const to = this.footing({ x: me.x + Math.cos(a) * far, y: me.y - 1.62, z: me.z + Math.sin(a) * far })
          if (!to) continue
          const gap = Math.min(...foes.map(f => Math.hypot(f.e.pos.x - to.x, f.e.pos.z - to.z)))
          if (!best || gap > best.gap + 0.5) best = { to, gap }
          break
        }
      }
      if (best && best.gap > 12) return this.lob(slot, best.to, { x: 0, z: 0 }, tick, 'pearl away')
    }
    if (!s.pearl || d < s.pearl || d > 40 || life < s.pearlLife || foes.length > 1) return null
    // After them: hurt, healing, or running.
    const m = this.motion?.id === e.id ? this.motion : { x: 0, z: 0 }
    const me = this.bot.position()
    const going = (m.x * (e.pos.x - me.x) + m.z * (e.pos.z - me.z)) / (d || 1)
    const left = (foe?.health ?? 20) + (foe?.absorption ?? 0)
    const hurt = left <= s.pearlHurt || tick - (this.blows?.landed ?? -1000n) < 60n || tick - (foe?.popAt ?? -1000n) < 60n
    if (!(hurt || going > 0.12 || this.feeding(foe, tick)) || !this.canSee(e)) return null
    // Just short of them, so we land facing them.
    const k = Math.max(0, d - 1.5) / (d || 1)
    const to = this.footing({ x: me.x + (e.pos.x - me.x) * k, y: e.pos.y, z: me.z + (e.pos.z - me.z) * k })
    return to && this.lob(slot, to, m, tick, 'pearl')
  },

  // Ground to land on there, or null.
  footing (at) {
    const pf = this.bot.pathfinder()
    const x = Math.floor(at.x)
    const z = Math.floor(at.z)
    const y = Math.floor(at.y + 0.05)
    for (const dy of [0, 1, -1, 2, -2]) if (pf?.standable(x, y + dy, z)) return { x: at.x, y: y + dy, z: at.z }
    return null
  },

  // Which way to throw to land there; they go on moving while it flies.
  lob (slot, to, m, tick, what) {
    const me = this.bot.position()
    let best = null
    for (let up = -60; up <= 50; up += 1) {
      const a = up * Math.PI / 180
      let x = 0
      let y = 0
      let vx = Math.cos(a) * PEARL_SPEED
      let vy = Math.sin(a) * PEARL_SPEED
      let t = 0
      while (t < 80 && !(vy < 0 && me.y + y <= to.y)) { x += vx; y += vy; vx *= 0.99; vy = vy * 0.99 - FALL; t++ }
      const far = Math.hypot(to.x + m.x * t - me.x, to.z + m.z * t - me.z)
      const miss = Math.abs(far - x) + t * 0.03 // the flatter the sooner
      if (!best || miss < best.miss) best = { miss, up, t }
    }
    if (best.miss - best.t * 0.03 > 3) return null
    if (!this.hold(slot)) return null
    this.draw = this.eating = null
    const x = to.x + m.x * best.t
    const z = to.z + m.z * best.t
    const look = { yaw: Math.atan2(-(x - me.x), z - me.z) * 180 / Math.PI, pitch: -best.up }
    this.casting = { slot, look, at: tick + 1n, what }
    this.nextPearl = tick + COOL
    return { look }
  },

  cast (tick) {
    const c = this.casting
    if (tick < c.at) return { look: c.look }
    this.casting = null
    if (this.inventory.held === c.slot && this.inventory.nameOf(this.inventory.heldItem()) === PEARL) {
      this.useItem()
      this.count(c.what)
      this.nextPearl = tick + COOL
    }
    return { look: c.look }
  },

  // ---- Hotbar ----
  // Whatever we still carry but can't reach in a hurry, one move at a time.
  refill () {
    const { inventory } = this
    const name = n => inventory.nameOf(inventory.items[n])
    const s = this.tactics
    const want = [...(s.refill ? [['totem_of_undying', 2], ['golden_apple', 1], ['enchanted_golden_apple', 1]] : []), [PEARL, 1]]
    for (const [what, most] of want) {
      let near = 0
      for (let n = 0; n < 9; n++) if (name(n) === what) near++
      if (near >= most) continue
      const from = inventory.items.findIndex((i, n) => n > 8 && inventory.nameOf(i) === what)
      if (from < 0) continue
      const to = [7, 6, 5, 4, 3, 2].find(n => !name(n)) ?? [7, 6, 5].find(n => !/totem|apple|pearl|sword|mace|bow|wind_charge/.test(name(n)))
      if (to !== undefined && inventory.move({ slot: from }, { slot: to }, `${what} ready`)) return true
    }
    return false
  },

  // Footwork that isn't the same twice: some of the numbers drawn afresh every few seconds.
  mixed (tick) {
    const s = this.tactics
    if (!s.mix) return s
    if (!this.blend || this.blend.of !== s || tick >= this.blend.until) {
      const r = (a, b) => a + Math.random() * (b - a)
      const k = s.mix
      this.blend = { of: s, until: tick + BigInt(Math.round(r(25, 80))), s: { ...s, orbit: Math.max(0, s.orbit + r(0, 0.8) * k), wait: Math.round(s.wait + r(0, 3) * k), near: s.near + r(-0.3, 0.5) * k, mid: s.mid + r(-0.3, 1) * k, fear: Math.round(s.fear + r(-2, 2) * k), meetMin: s.meetMin + r(-1.5, 2) * k, meetMax: s.meetMax + r(-0.5, 3) * k } }
      if (Math.random() < 0.5) this.side = -this.side
    }
    return this.blend.s
  }
}

// ---- Crystals ----
// Fighting with end crystals: obsidian by their feet, a crystal on it, set it
// off, again. Whoever is nearer the blast and lower than it is hurt more, so we
// only do it where it costs them clearly more than us, and never where it would
// finish us without a totem in hand. Added to Survival; tactic `crystal`, and
// only with crystals in the bag.
const CRYSTAL_POWER = 12 // an end crystal's blast reaches this far
const BASE = /^(obsidian|bedrock)$/

const crystal = {
  bagged (name) { return this.inventory.items.findIndex(i => this.inventory.nameOf(i) === name) },

  // How badly a blast at c hurts somebody whose feet are at p, before armour.
  blastAt (c, p, power = CRYSTAL_POWER) {
    const far = Math.hypot(c.x - p.x, c.y - p.y, c.z - p.z) / power
    if (far >= 1) return 0
    const world = this.bot.world()
    let open = 0
    for (const h of [0.1, 0.9, 1.7]) {
      const n = Math.ceil(Math.hypot(c.x - p.x, c.y - p.y - h, c.z - p.z) * 4)
      let clear = true
      for (let i = 1; i < n && clear; i++) {
        const t = i / n
        const b = world.getBlock(Math.floor(c.x + (p.x - c.x) * t), Math.floor(c.y + 0.3 + (p.y + h - c.y - 0.3) * t), Math.floor(c.z + (p.z - c.z) * t))
        if (b?.boundingBox === 'block') clear = false
      }
      if (clear) open++
    }
    const k = (1 - far) * open / 3
    return (k * k + k) / 2 * 7 * power + 1
  },

  // Is a blast there worth it: what it does to them less what it does to us.
  blastWorth (c, them, me, power = CRYSTAL_POWER, least = this.tactics.crystalMin) {
    const s = this.tactics
    const theirs = this.blastAt(c, them, power)
    const ours = this.blastAt(c, me, power)
    const spare = this.inventory.nameOf(this.inventory.offhand?.[0]) === 'totem_of_undying'
    // About a quarter gets through good armour.
    if (!spare && ours * 0.25 >= this.health + this.absorption - 2) return -1
    return theirs < least ? -1 : theirs - ours * s.crystalOwn
  },

  clickOn (block, face, why) {
    const { bot, inventory } = this
    const world = bot.world()
    bot.client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_use',
        actions: [],
        transaction_data: {
          action_type: 'click_block',
          trigger_type: 'player_input',
          block_position: block,
          face,
          hotbar_slot: inventory.held,
          hand: 'main_hand',
          held_item: inventory.heldItem(),
          player_pos: bot.position(),
          click_pos: { x: 0.5, y: 1, z: 0.5 },
          block_runtime_id: world.runtimeIdOf(world.getBlock(block.x, block.y, block.z)),
          client_prediction: 'success',
          client_cooldown_state: 'off'
        }
      }
    })
    this.count(why)
  },

  // One tick of it, or null to carry on as usual.
  crystalFight (e, d, tick) {
    const { bot, inventory } = this
    if (this.bagged('end_crystal') < 0 || this.eating || this.throwing) return null
    const eye = bot.position()
    const me = { x: eye.x, y: eye.y - EYE, z: eye.z }
    const near = (p) => Math.hypot(p.x - eye.x, p.y - eye.y, p.z - eye.z)
    // One that stands already: set it off.
    let best = null
    const stood = [...this.entities.values()].filter(c => c.type === 'ender_crystal')
    // Did the last one we put down turn up? If not, that place is no good for a while.
    const put = this.crystalPut
    if (put && tick - put.at >= 8n) {
      if (!put.came) this.crystalBad.set(put.key, tick + 60n)
      this.crystalPut = null
    } else if (put && stood.some(c => Math.hypot(c.pos.x - put.x, c.pos.z - put.z) < 0.6 && c.born >= put.at)) put.came = true
    // Hurt again only half a second after the last time.
    const fresh = tick - (this.blastedAt ?? -100n) >= 10n
    for (const c of stood) {
      if (near(c.pos) > REACH || c.hitAt > tick - 4n) continue
      let w = this.blastWorth(c.pos, e.pos, me)
      // One that is only in the way goes too, if it won't nearly finish us.
      if (w <= 0 && tick - c.born > 30n && this.clears(c.pos, me)) w = 0.1
      if (w > (best?.w ?? 0)) best = { c, w }
    }
    if (best && fresh) {
      best.c.hitAt = tick
      this.blastedAt = tick
      this.hitWith({ id: best.c.id })
      this.count('blast')
      return { ...this.crystalStep(e, d, tick), look: bot.face(best.c.pos) }
    }
    if (best) return this.crystalStep(e, d, tick)
    if (d > REACH + 3) return null
    if (tick < (this.crystalAt ?? 0n)) return this.crystalStep(e, d, tick)
    const spot = this.crystalSpot(e.pos, me, near, tick, stood)
    if (!spot) return d < 3.2 || this.bagged('obsidian') < 0 ? null : this.crystalStep(e, d, tick, true)
    const what = spot.ready ? 'end_crystal' : 'obsidian'
    const slot = this.bagged(what)
    if (slot < 0 || (slot > 8 && inventory.request)) return null
    if (!this.hold(slot)) return this.crystalStep(e, d, tick)
    this.clickOn(spot.on, 1, spot.ready ? 'crystal' : 'obsidian')
    if (spot.ready) this.crystalPut = { key: spot.on.x + ',' + spot.on.y + ',' + spot.on.z, x: spot.on.x + 0.5, z: spot.on.z + 0.5, at: tick }
    this.crystalAt = tick + (spot.ready ? 3n : 2n)
    return { ...this.crystalStep(e, d, tick), look: bot.face({ x: spot.on.x + 0.5, y: spot.on.y + 1, z: spot.on.z + 0.5 }) }
  },

  // The best place in reach: something a crystal can stand on, or solid ground to put obsidian on.
  crystalSpot (them, me, near, tick = 0n, stood = []) {
    const world = this.bot.world()
    const name = (x, y, z) => world.getBlock(x, y, z)
    const free = (x, y, z) => name(x, y, z)?.name === 'air'
    const stands = (p, x, z) => Math.abs(p.x - x - 0.5) < 0.82 && Math.abs(p.z - z - 0.5) < 0.82
    const cx = Math.floor(them.x)
    const cy = Math.floor(them.y + 0.1)
    const cz = Math.floor(them.z)
    const building = this.bagged('obsidian') >= 0
    let best = null
    for (let x = cx - 3; x <= cx + 3; x++) {
      for (let z = cz - 3; z <= cz + 3; z++) {
        for (let y = cy - 3; y <= cy + 1; y++) {
          const b = name(x, y, z)
          if (!b || b.boundingBox !== 'block') continue
          const ready = BASE.test(b.name)
          if (!ready && !building) continue
          if (ready && (this.crystalBad.get(x + ',' + y + ',' + z) ?? -1n) > tick) continue
          if (stood.some(c => Math.abs(c.pos.x - x - 0.5) < 1.5 && Math.abs(c.pos.z - z - 0.5) < 1.5 && Math.abs(c.pos.y - y - 1) < 2)) continue
          const top = ready ? y + 1 : y + 2
          if (!free(x, y + 1, z) || !free(x, y + 2, z) || (!ready && !free(x, y + 3, z))) continue
          if (near({ x: x + 0.5, y: y + 1, z: z + 0.5 }) > REACH) continue
          const inWay = p => stands(p, x, z) && p.y < top + 2 && p.y + 1.8 > y + 1
          if (inWay(them) || inWay(me)) continue
          const w = this.blastWorth({ x: x + 0.5, y: top, z: z + 0.5 }, them, me) - (ready ? 0 : 6)
          if (w > (best?.w ?? 0)) best = { w, ready, on: { x, y, z } }
        }
      }
    }
    return best
  },

  // Could we set this one off without much harm to ourselves.
  clears (c, me) { return this.blastAt(c, me) * 0.25 < this.health + this.absorption - 4 },

  // Our feet meanwhile: at arm's length from them, no nearer; round them when there's nowhere to build.
  crystalStep (e, d, tick, round) {
    const { bot } = this
    const at = bot.position()
    const look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    const s = this.tactics
    if (d > s.crystalFar) return this.charge(e, look) || { look }
    if (d >= s.crystalNear && !round) return { look }
    const len = Math.hypot(at.x - e.pos.x, at.z - e.pos.z) || 1
    const away = { x: (at.x - e.pos.x) / len, y: 0, z: (at.z - e.pos.z) / len }
    if (round) {
      const side = (tick / 40n) % 2n ? 1 : -1
      const move = { x: -away.z * side - away.x * 0.4, y: 0, z: away.x * side - away.z * 0.4 }
      return bot.safeStep(move) ? { look, move, sprint: true } : this.charge(e, look) || { look }
    }
    return bot.safeStep(away) ? { look, move: away } : { look }
  }
}

// ---- Carts ----
// Fighting with TNT minecarts: a rail by their feet, a cart on it, a burning
// arrow into the cart. Same sums as for crystals (above), a smaller blast.
// Added to Survival; tactic `cart`, and only with carts, rails, arrows and a
// bow with Flame in the bag: a plain arrow doesn't set a cart off.
const CART_POWER = 8
const CART = /tnt_minecart/
const FLAME = 21
const CART_TRIES = 3 // arrows for one cart before we leave it alone
const CART_IDLE = 100n // ticks without one going off before we take the sword instead
const CART_PAUSE = 160n // and for how long

const cart = {
  flameBow () { return this.inventory.items.findIndex(i => this.inventory.nameOf(i) === 'bow' && i.extra?.nbt?.nbt?.value?.ench?.value?.value?.some(x => x.id?.value === FLAME)) },

  cartKit () { return this.flameBow() >= 0 && this.bagged('arrow') >= 0 && this.bagged('tnt_minecart') >= 0 && (this.bagged('rail') >= 0 || this.railNear) },

  // One tick of it, or null to carry on as usual.
  cartFight (e, d, tick) {
    if (this.eating || this.throwing) return null
    const { bot, inventory } = this
    const eye = bot.position()
    const me = { x: eye.x, y: eye.y - EYE, z: eye.z }
    const s = this.tactics
    // On top of us: the sword between carts, or theirs lands for free.
    if (s.cartHit && !this.cartDraw && d <= 2.9 && tick - this.lastAttack >= 10n && !inventory.request && (!this.others.get(String(e.id))?.blocking || this.canBreak(e))) {
      this.lastAttack = tick
      this.count('cart sword')
      this.attack(e)
      return this.cartStep(e, d)
    }
    // Did the one we shot at go off?
    if (this.cartAim && ![...this.entities.values()].includes(this.cartAim)) { this.cartAim = null; this.cartSince = tick; this.count('cart blown') }
    // The best cart that stands: into it with an arrow.
    let best = null
    for (const c of this.entities.values()) {
      if (!CART.test(c.type) || Math.hypot(c.pos.x - me.x, c.pos.z - me.z) > 9) continue
      if (c.shots >= CART_TRIES || this.screened(c.pos, e)) continue
      const w = this.blastWorth(c.pos, e.pos, me, CART_POWER, s.cartMin)
      if (w > (best?.w ?? 0)) best = { c, w }
    }
    if (best && this.flameBow() >= 0 && this.bagged('arrow') >= 0) return this.fireAt(best.c, e, d, tick)
    this.cartDraw = null
    if (!this.cartKit() || d > REACH + 3 || tick < (this.cartOff ?? 0n)) return null
    this.cartSince ??= tick
    if (tick - this.cartSince > CART_IDLE) { this.cartSince = null; this.cartOff = tick + CART_PAUSE; this.count('cart pause'); return null }
    if (tick < (this.cartNext ?? 0n)) return this.cartStep(e, d)
    const spot = this.cartSpot(e.pos, me, eye, e)
    if (!spot) return this.cartStep(e, d)
    const slot = this.bagged(spot.ready ? 'tnt_minecart' : 'rail')
    if (slot < 0 || (slot > 8 && inventory.request)) return null
    if (!this.hold(slot)) return this.cartStep(e, d)
    this.clickOn(spot.on, 1, spot.ready ? 'cart' : 'rail')
    // Not there again at once: a cart has to go off first, and a rail may have been refused.
    ;(this.cartBad ??= new Map()).set((spot.ready ? '' : 'rail ') + spot.on.x + ',' + spot.on.y + ',' + spot.on.z, tick + (spot.ready ? 12n : 20n))
    this.cartNext = tick + (spot.ready ? 3n : 2n)
    return { ...this.cartStep(e, d), look: bot.face({ x: spot.on.x + 0.5, y: spot.on.y + 1, z: spot.on.z + 0.5 }) }
  },

  // A raised shield takes a blast from in front of them: only one beside or behind them counts.
  screened (c, e) {
    if (!this.tactics.cartBehind || !this.others.get(String(e.id))?.blocking) return false
    const yaw = this.bot.player(e.name)?.yaw
    if (yaw == null) return false
    const a = yaw * Math.PI / 180
    return -Math.sin(a) * (c.x - e.pos.x) + Math.cos(a) * (c.z - e.pos.z) > 0
  },

  // A short draw is enough for something this near.
  fireAt (c, e, d, tick) {
    const { bot, inventory } = this
    const pull = this.tactics.cartDraw / 20
    const look = this.lobArrow(c.pos, Math.min(1, (pull * pull + pull * 2) / 3) * 3)
    const step = { ...this.cartStep(e, d), look, slow: 0.2, sprint: false }
    if (!inventory.holdBow(this.flameBow())) return { ...step, slow: undefined }
    if (!this.cartDraw) {
      this.cartDraw = tick
      this.useItem()
      return { ...step, using: true }
    }
    if (tick - this.cartDraw < BigInt(this.tactics.cartDraw)) return step
    this.cartDraw = null
    this.count('cart shot')
    c.shots = (c.shots || 0) + 1
    this.cartAim = c
    if (process.env.BOT_TRACE) this.bot.log(`CART ${c.shots} from ${JSON.stringify(this.bot.position())} at ${JSON.stringify(c.pos)} look ${JSON.stringify(look)} arrows ${this.inventory.items[this.bagged('arrow')]?.count}`)
    bot.client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_release',
        actions: [],
        transaction_data: { action_type: 'release', hotbar_slot: inventory.held, held_item: inventory.heldItem(), head_pos: bot.position(), hand: 'main_hand' }
      }
    })
    return step
  },

  // Which way to look for a slow arrow to come down on it.
  lobArrow (to, speed) {
    const { bot } = this
    const me = bot.position()
    const far = Math.max(0.1, Math.hypot(to.x - me.x, to.z - me.z) - 0.4)
    const up = to.y + 0.3 - (me.y - 0.1)
    let lo = -1.4
    let hi = 0.7
    for (let i = 0; i < 12; i++) {
      const a = (lo + hi) / 2
      let vx = Math.cos(a) * speed
      let vy = Math.sin(a) * speed
      let y = 0
      for (let x = 0, n = 0; x < far && n < 40; n++) {
        const part = Math.min(1, (far - x) / vx)
        x += vx * part
        y += vy * part
        vx *= 0.99
        vy = vy * 0.99 - 0.05
      }
      if (y < up) lo = a
      else hi = a
    }
    return { ...bot.face(to), pitch: -(lo + hi) / 2 * 180 / Math.PI }
  },

  // Where a cart would do most: a rail that lies there already, or ground for one.
  cartSpot (them, me, eye, e) {
    const world = this.bot.world()
    const cx = Math.floor(them.x)
    const cy = Math.floor(them.y + 0.1)
    const cz = Math.floor(them.z)
    const rails = this.bagged('rail') >= 0
    let best = null
    for (let x = cx - 2; x <= cx + 2; x++) {
      for (let z = cz - 2; z <= cz + 2; z++) {
        for (let y = cy - 2; y <= cy + 1; y++) {
          const here = world.getBlock(x, y, z)
          const ready = /rail$/.test(here?.name || '')
          if (!ready && !(rails && here?.name === 'air' && world.getBlock(x, y - 1, z)?.boundingBox === 'block')) continue
          if (ready && (this.cartBad?.get(x + ',' + y + ',' + z) ?? -1n) > this.bot.tick()) continue
          if (!ready && (this.cartBad?.get('rail ' + x + ',' + (y - 1) + ',' + z) ?? -1n) > this.bot.tick()) continue
          if (Math.hypot(x + 0.5 - eye.x, y - eye.y, z + 0.5 - eye.z) > REACH) continue
          if (this.screened({ x: x + 0.5, z: z + 0.5 }, e)) continue
          const w = this.blastWorth({ x: x + 0.5, y: y + 0.3, z: z + 0.5 }, them, me, CART_POWER, this.tactics.cartMin) - (ready ? 0 : 20)
          if (w > (best?.w ?? 0)) best = { w, ready, on: ready ? { x, y, z } : { x, y: y - 1, z } }
        }
      }
    }
    return best
  },

  cartStep (e, d) {
    const { bot } = this
    const at = bot.position()
    const look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    if (d > this.tactics.cartFar) return this.charge(e, look) || { look }
    if (d >= this.tactics.cartNear) return { look }
    const len = Math.hypot(at.x - e.pos.x, at.z - e.pos.z) || 1
    const away = { x: (at.x - e.pos.x) / len, y: 0, z: (at.z - e.pos.z) / len }
    return bot.safeStep(away) ? { look, move: away } : { look }
  }
}

module.exports = [smash, press, crystal, cart]
