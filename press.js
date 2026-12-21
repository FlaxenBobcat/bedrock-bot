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
//  refill    keep totems, apples, pearls and the weapon in the hotbar as they run out
// Added to Survival.
const PEARL = 'ender_pearl'
const SPEED = 1.5
const EYES = 1.62
const FALL = 0.03
const COOL = 20n
const COST = 5 // what landing costs
const MEAL = /apple|^potion$|stew|beef|bread|porkchop|carrot|chicken|mutton|cod|salmon|potato/

module.exports = {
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
      const f = this.footing({ x, y: base - EYES, z })
      // Not the very edge.
      if (f && this.footing({ x: x + (x - me.x) / far * 1.5, y: base - EYES, z: z + (z - me.z) / far * 1.5 })) to = { x: x + (x - me.x) / far, y: f.y, z: z + (z - me.z) / far }
    }
    to ??= this.lastFooting && { x: this.lastFooting.x, y: this.lastFooting.y - EYES, z: this.lastFooting.z }
    if (!to) return null
    const slot = this.inventory.items.findIndex((i, n) => n < 9 && this.inventory.nameOf(i) === PEARL)
    this.eating = this.draw = this.throwing = null
    if (slot >= 0 && tick >= (this.nextPearl ?? 0n)) {
      this.leaping = null
      const thrown = this.lob(slot, to, { x: 0, z: 0 }, tick, 'pearl back')
      if (thrown) return thrown
    }
    return { look: bot.face({ x: to.x, y: to.y + EYES, z: to.z }), move: { x: to.x - me.x, y: 0, z: to.z - me.z }, sprint: true }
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
      let vx = Math.cos(a) * SPEED
      let vy = Math.sin(a) * SPEED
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
