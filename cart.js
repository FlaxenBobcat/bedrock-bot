// Fighting with TNT minecarts: a rail by their feet, a cart on it, a burning
// arrow into the cart. Same sums as for crystals (crystal.js), a smaller blast.
// Added to Survival; tactic `cart`, and only with carts, rails, a bow and
// arrows in the bag.
const EYE = 1.62
const REACH = 5
const POWER = 8
const CART = /tnt_minecart/

module.exports = {
  cartKit () { return this.armedWithBow() && this.bagged('tnt_minecart') >= 0 && (this.bagged('rail') >= 0 || this.railNear) },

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
    // The best cart that stands: into it with an arrow.
    let best = null
    for (const c of this.entities.values()) {
      if (!CART.test(c.type) || Math.hypot(c.pos.x - me.x, c.pos.z - me.z) > 9) continue
      if (this.screened(c.pos, e)) continue
      const w = this.blastWorth(c.pos, e.pos, me, POWER, s.cartMin)
      if (w > (best?.w ?? 0)) best = { c, w }
    }
    if (best && this.armedWithBow()) return this.fireAt(best.c, e, d, tick)
    this.cartDraw = null
    if (!this.cartKit() || d > REACH + 3) return null
    if (tick < (this.cartNext ?? 0n)) return this.cartStep(e, d)
    const spot = this.cartSpot(e.pos, me, eye, e)
    if (!spot) return this.cartStep(e, d)
    const slot = this.bagged(spot.ready ? 'tnt_minecart' : 'rail')
    if (slot < 0 || (slot > 8 && inventory.request)) return null
    if (!this.hold(slot)) return this.cartStep(e, d)
    this.clickOn(spot.on, 1, spot.ready ? 'cart' : 'rail')
    if (spot.ready) (this.cartBad ??= new Map()).set(spot.on.x + ',' + spot.on.y + ',' + spot.on.z, tick + 12n)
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
    if (!inventory.holdBow()) return { ...step, slow: undefined }
    if (!this.cartDraw) {
      this.cartDraw = tick
      this.useItem()
      return { ...step, using: true }
    }
    if (tick - this.cartDraw < BigInt(this.tactics.cartDraw)) return step
    this.cartDraw = null
    this.count('cart shot')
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
          if (Math.hypot(x + 0.5 - eye.x, y - eye.y, z + 0.5 - eye.z) > REACH) continue
          if (this.screened({ x: x + 0.5, z: z + 0.5 }, e)) continue
          const w = this.blastWorth({ x: x + 0.5, y: y + 0.3, z: z + 0.5 }, them, me, POWER, this.tactics.cartMin) - (ready ? 0 : 20)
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
