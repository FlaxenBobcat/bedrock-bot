// Fighting with end crystals: obsidian by their feet, a crystal on it, set it
// off, again. Whoever is nearer the blast and lower than it is hurt more, so we
// only do it where it costs them clearly more than us, and never where it would
// finish us without a totem in hand. Added to Survival; tactic `crystal`, and
// only with crystals in the bag.
const EYE = 1.62
const REACH = 5
const POWER = 12 // an end crystal's blast reaches this far
const BASE = /^(obsidian|bedrock)$/

module.exports = {
  bagged (name) { return this.inventory.items.findIndex(i => this.inventory.nameOf(i) === name) },

  // How badly a blast at c hurts somebody whose feet are at p, before armour.
  blastAt (c, p, power = POWER) {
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
  blastWorth (c, them, me, power = POWER, least = this.tactics.crystalMin) {
    const s = this.tactics
    const theirs = this.blastAt(c, them, power)
    const ours = this.blastAt(c, me, power)
    const spare = this.inventory.nameOf(this.inventory.offhand?.[0]) === 'totem_of_undying'
    // About a fifth gets through good armour.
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
      // One that is only in the way goes too, if it won't cost us more than them.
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
