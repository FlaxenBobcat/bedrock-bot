// Keeps the bot alive: wears armour, eats, picks up useful items nearby and
// fights hostile mobs. step() runs every tick and returns a movement to make
// this tick, or null when the bot is free to get on with what it was told to do.

const { Inventory, weaponScore } = require('./inventory')

// Attacked on sight when close.
const HOSTILE = new Set(['zombie', 'husk', 'drowned', 'zombie_villager', 'zombie_villager_v2', 'skeleton', 'stray',
  'bogged', 'parched', 'wither_skeleton', 'spider', 'cave_spider', 'creeper', 'silverfish', 'endermite', 'witch', 'slime',
  'magma_cube', 'phantom', 'pillager', 'vindicator', 'evocation_illager', 'vex', 'ravager', 'hoglin', 'zoglin',
  'piglin_brute', 'blaze', 'guardian', 'breeze', 'creaking'])
// Only fought once something has hurt the bot and one of these is right there.
const NEUTRAL = new Set(['enderman', 'zombie_pigman', 'piglin', 'polar_bear'])
// How it fights one or two opponents. Found by playing thousands of simulated
// duels (sparring.js), not by guessing.
const TACTICS = { engage: 9, meetMin: 5.78, meetMax: 3.47, wait: 1, inLead: 6, near: 1.82, mid: 1.45, far: 5.53, fear: 4, orbit: 0, sprintAt: 0.57,
  // Bow: start drawing from this far, and keep at it down to that distance.
  bowFrom: 6.5, bowKeep: 4, weave: 17, holdFire: 0, rest: 4,
  // Shield: run in behind it instead of shooting back (rush), and against a drawn bow: up this many ticks into their draw, for at most so long.
  rush: 1, coverAt: 12, coverFor: 30,
  // Shield, sword fighting: up this many ticks before they can hurt us, when this close.
  guardLead: -99, guardGap: 4.5, guardLow: 0,
  // Wait behind the shield and strike back after each block; give up waiting after so long.
  counter: 1, counterGap: 6.5, patience: 40, respect: 60,
  // Golden apple in a duel: at this health, with them at least this far off.
  eatAt: 10, eatGap: 5, firstBite: 8,
  // Items are for fights to the death only; friendly sparring does not use them up.
  // Potions, each used from this far off (99: never). heal, regen: at this health.
  totem: 1, healAt: 9, harmMax: 6, curseMax: 5, buffGap: 7, regenAt: 0, finish: 4,
  // Outnumbered: stand where few can reach us (spot: how far we'll go for it), swing at everyone in reach this
  // many ticks apart, behind the shield between (turtle), open for so long after a block, keep this far from the nearest.
  many: 1, spot: 0, swingGap: 2, turtle: 1, openFor: 5, openHurt: 4, waitOut: 1000000, burst: 1, openMost: 5, hold: 3.2, stringOut: 0, jumpHit: 0,
  // Stay behind the shield below this health, until we're back up to that, or for so long without healing.
  hideAt: 0, showAt: 16, hideFor: 200,
  // In a group ourselves: spread round the target instead of queueing up.
  surround: 0, fallHit: 0, lunge: 0, riposte: 3, brave: 12, skipShield: 1,
  // Someone who keeps away and shoots: run them down, the shield up only from this many ticks into their draw, for at most so long.
  // lead: aim this many ticks ahead of them. dodge: sidestep while they draw. back: shoot back after this long without getting closer.
  chase: 1, upAt: 8, upMax: 20, lead: 8, hop: 1, dodge: 0.3, back: 45, swerve: 9, coverFrom: 0 }
// Potion numbers by what they do.
const POTION = { heal: [22, 21], harm: [24, 23], poison: [27, 26, 25], regen: [30, 29, 28], strength: [33, 32, 31], speed: [16, 15, 14], fire: [13, 12], weakness: [35, 34], slowness: [42, 18, 17] }
const EFFECT = { speed: 1, slowness: 2, strength: 5, regen: 10, fire: 12, weakness: 18, poison: 19 }
const SPLASH_SPEED = 0.5 // blocks per tick, and thrown 20 degrees higher than we look
const SPLASH_RADIUS = 4
const SNEAK_SLOW = 0.3 // how much slower sneaking is
const USE_SLOW = 0.2 // and drawing a bow or eating
const DRAW_LIMIT = 16n // a drawn bow with no clear shot is put away after this
const BOW_REST = 60n // and left alone this long
const BOW_RANGE = 28
const DRAW_TICKS = 22n // a full draw takes a second
const ARROW_SPEED = 3 // blocks per tick at full draw
const HURT_START = 15 // below this a duel starts badly: heal while it counts down, and say so
const DUEL_YIELD = 7 // give in at this health, so nobody dies sparring
const RANGED = new Set(['skeleton', 'stray', 'bogged', 'parched', 'pillager', 'witch', 'blaze'])

const EYE_HEIGHT = 1.62
const SKILLED_REACH = 3 // the game's full reach
const REACH = 2.9 // blocks from the bot's eyes to the mob
const FIGHT_RANGE = 7 // go after mobs this close
const RANGED_FIGHT_RANGE = 12 // further for ones that shoot
// Creepers blow up about 30 ticks after getting within 3 blocks: hit, then get clear.
const CREEPER_CONTACT = 3.2
const CREEPER_HIT_TICKS = 14n
const CREEPER_RETREAT_TICKS = 40n
const LOSE_SIGHT_TICKS = 40n // keep after a mob this long once it's out of sight
const ATTACK_TICKS = 10n // a mob can only be hurt twice a second
const SWING_TICKS = 3n // but different mobs can be hit in between
const SURROUNDED = 3 // mobs this many or more up close: keep moving
const BIG_FIGHT = 5 // mobs nearby that make an early golden apple worth it
const EAT_TICKS = 40n // eating takes 32 ticks; leave a margin
const PICKUP_RANGE = 8
const CLOSE_RANGE = 5 // the one who stays close only deals with mobs this near them
const LEASH = 12 // and nobody chases anything further from them than this
const GUARD_RANGE = 10 // attack mobs this close to someone we're guarding

class Survival {
  // bot: { client, log, say, world(), pathfinder(), position(), tick(), feet(), walkTo(), face(), busy(), alive() }
  constructor (bot) {
    this.bot = bot
    this.inventory = new Inventory(bot.client, bot.log)
    this.entities = new Map() // runtime id -> { id, unique, type, pos, item }
    this.health = 20
    this.hunger = 20
    this.stats = { kills: 0, hits: 0, crits: 0, damage: 0 }
    this.tactics = { ...TACTICS, ...JSON.parse(process.env.BOT_TACTICS || '{}') }
    this.others = new Map() // other players: runtime id -> { held, using, since, blocking }
    this.effects = new Map() // ours: id -> { level, until }
    this.throwing = null // { slot, look, at } a splash potion about to go
    this.noBowUntil = -1n // the bow isn't working out: leave it alone until then
    this.skilled = true // crits, strafing and spacing; off for comparing
    this.duel = null // { name, until } when sparring with a player
    this.side = 1 // which way we're circling
    this.lastTarget = null
    this.jumpedAt = -1000n
    this.absorption = 0 // extra hearts from golden apples
    this.lastHurt = -1000n
    this.lastAttack = -1000n
    this.lastTidy = 0n
    this.leaveItems = 0n // don't pick things up before this tick: we just gave some away
    this.eating = null // { until, name, hunger }
    this.nextMeal = 0n
    this.resistUntil = 0n // when the last enchanted apple's resistance runs out
    this.nextRescue = 0n // earliest next golden apple in a fight
    this.errand = null // { key, path, index, start, planned, began }
    this.skip = new Map() // item entities we couldn't get to -> tick
    this.fighting = null // { id, type, seen } of the mob being fought
    this.contact = null // tick a creeper got close
    this.retreatUntil = -1n
    this.listen(bot.client)
  }

  listen (client) {
    const key = (id) => String(id)
    const add = (p, extra) => this.entities.set(key(extra.id), { pos: { ...p.position }, ...extra, id: extra.id, vel: p.velocity, born: this.bot.tick() })
    client.on('add_entity', (p) => add(p, { id: p.runtime_id, unique: key(p.unique_id), type: p.entity_type.replace(/^minecraft:/, '') }))
    client.on('add_item_entity', (p) => add(p, { id: p.runtime_entity_id, unique: key(p.entity_id_self), type: 'item', item: p.item }))
    client.on('remove_entity', (p) => {
      for (const [k, e] of this.entities) if (e.unique === key(p.entity_id_self)) this.entities.delete(k)
    })
    client.on('add_entity', (p) => {
      if (process.env.BOT_DEBUG && /arrow/.test(p.entity_type)) this.bot.log(`arrow at ${p.position.x.toFixed(1)},${p.position.y.toFixed(1)},${p.position.z.toFixed(1)} speed ${Math.hypot(p.velocity.x, p.velocity.y, p.velocity.z).toFixed(2)}`)
    })
    client.on('move_entity', (p) => {
      const e = this.entities.get(key(p.runtime_entity_id))
      if (e) e.pos = { ...p.position }
    })
    client.on('move_entity_delta', (p) => {
      const e = this.entities.get(key(p.runtime_entity_id))
      if (e) for (const axis of ['x', 'y', 'z']) if (p[axis] !== undefined) e.pos[axis] = p[axis]
    })
    client.on('entity_event', (p) => {
      if (p.event_id === 'consume_totem' && key(p.runtime_entity_id) === key(client.entityId)) this.count('totem')
      if (p.event_id !== 'death_animation') return
      const e = this.entities.get(key(p.runtime_entity_id))
      if (e?.hit !== undefined && this.bot.tick() - e.hit < 60n) this.stats.kills++
      this.entities.delete(key(p.runtime_entity_id))
    })
    // What other players hold and whether they're using it: a drawn bow, a raised shield.
    const look = (id, change) => {
      if (key(id) === key(client.entityId)) return
      const o = this.others.get(key(id)) || { held: '', using: false, since: 0n, blocking: false, health: 20, absorption: 0, effects: new Map() }
      if (change.using && !o.using) o.since = this.bot.tick()
      this.others.set(key(id), Object.assign(o, change))
    }
    const flags = (id, metadata) => {
      for (const m of metadata || []) {
        if (m.key === 'flags') look(id, { using: !!m.value.action })
        if (m.key === 'flags_extended') look(id, { blocking: !!(m.value.blocking || m.value.transition_blocking) }) // (only the second is ever on)
      }
    }
    client.on('add_player', (p) => { look(p.runtime_id, { held: this.inventory.nameOf(p.held_item) }); flags(p.runtime_id, p.metadata) })
    client.on('mob_equipment', (p) => { if (p.window_id === 'inventory') look(p.runtime_entity_id, { held: this.inventory.nameOf(p.item) }) })
    // Effects, ours and theirs (the server tells everyone nearby).
    client.on('mob_effect', (p) => {
      const mine = key(p.runtime_entity_id) === key(client.entityId)
      if (!mine) look(p.runtime_entity_id, {})
      const list = mine ? this.effects : this.others.get(key(p.runtime_entity_id)).effects
      if (p.event_id === 'remove') list.delete(p.effect_id)
      else list.set(p.effect_id, { level: p.amplifier + 1, until: this.bot.tick() + BigInt(Math.max(p.duration, 0)) })
    })
    client.on('set_entity_data', (p) => flags(p.runtime_entity_id, p.metadata))
    // Our shield stopped something.
    client.on('level_sound_event', (p) => {
      const me = this.bot.position()
      if (p.sound_id === 'item.shield.block' && me && Math.hypot(p.position.x - me.x, p.position.z - me.z) < 1) { this.blockedAt = this.bot.tick(); this.stats.blocks = (this.stats.blocks || 0) + 1 }
    })
    // The server shows sparks over whoever was hit critically.
    client.on('animate', (p) => {
      if (p.action_id === 'critical_hit' && this.lastTarget === key(p.runtime_entity_id) && this.bot.tick() - this.lastAttack < 8n) this.stats.crits++
    })
    client.on('change_dimension', () => this.entities.clear())
    client.on('update_attributes', (p) => {
      if (key(p.runtime_entity_id) !== key(client.entityId)) {
        if (this.others.has(key(p.runtime_entity_id))) {
          for (const a of p.attributes) {
            if (a.name === 'minecraft:health') look(p.runtime_entity_id, { health: a.current })
            if (a.name === 'minecraft:absorption') look(p.runtime_entity_id, { absorption: a.current })
          }
        }
        return
      }
      for (const a of p.attributes) {
        if (a.name === 'minecraft:health') this.setHealth(a.current)
        if (a.name === 'minecraft:absorption') {
          if (a.current < this.absorption) {
            this.lastHurt = this.bot.tick()
            this.stats.damage += this.absorption - a.current
          }
          this.absorption = a.current
        }
        if (a.name === 'minecraft:player.hunger') this.hunger = a.current
      }
    })
    client.on('set_health', (p) => this.setHealth(p.health))
  }

  setHealth (value) {
    if (value < this.health) {
      this.lastHurt = this.bot.tick()
      this.stats.damage += this.health - value
      if (process.env.BOT_DEBUG && this.duel) this.bot.log(`took ${(this.health - value).toFixed(1)}`)
    }
    this.health = value
  }

  // Forget what we were doing, e.g. after dying.
  reset () {
    this.resistUntil = 0n
    this.absorption = 0
    this.eating = null
    this.errand = null
    this.fighting = null
    this.duel = null
    this.draw = null
    this.throwing = null
    this.effects.clear()
  }

  // The full list of items is too long for game chat.
  statusText (full) {
    return `Health ${Math.ceil(this.health)}/20, hunger ${Math.ceil(this.hunger)}/20. ${this.inventory.describe(full)}`
  }

  // Returns a step to make this tick, or null if nothing needs doing.
  step () {
    const { bot, inventory } = this
    const tick = bot.tick()
    if (!bot.alive() || !bot.position() || !inventory.ready) return null

    const mob = this.threat()
    if (mob) {
      // Badly hurt in a fight: eat a golden apple while backing away.
      if (!this.duel && this.emergencyMeal(tick)) {
        const step = this.eat(tick, true)
        if (step) return { ...this.backAway(), ...step }
      }
      return this.fight(mob, tick)
    }
    if (this.fighting) {
      bot.log(`Fight over (health ${Math.ceil(this.health)})`)
      this.fighting = null
      this.errand = null
      bot.resume()
    }

    const heal = this.duel?.starts > tick && this.topUp()
    if ((!this.duel && (this.eating || this.shouldEat())) || heal) {
      const step = this.eat(tick, false, heal)
      if (step) return step
    }
    // Sort out gear a couple of times a second.
    if (tick - this.lastTidy >= 10n) {
      this.lastTidy = tick
      // (A job looks after its own hands.)
      if (!bot.working() && !inventory.wearBest() && !inventory.readyWeapon() && !inventory.readyShield?.() && !this.readyKit()) inventory.holdWeapon()
    }
    return this.collect(tick)
  }

  // ---- Fighting ----
  distanceTo (e) {
    const p = this.bot.position()
    const feet = p.y - EYE_HEIGHT
    // Nearest point of the mob's body, taking it as about 0.6 wide and 1.8 tall.
    const dx = Math.max(Math.abs(e.pos.x - p.x) - 0.3, 0)
    const dz = Math.max(Math.abs(e.pos.z - p.z) - 0.3, 0)
    const dy = Math.max(e.pos.y - p.y, 0, feet - (e.pos.y + 1.8))
    return Math.hypot(dx, dy, dz)
  }

  // The mob to deal with now: the closest one that's dangerous and in sight.
  threat () {
    const rival = this.rival()
    if (rival) return rival
    const hurt = this.bot.tick() - this.lastHurt < 100n
    const near = []
    const ward = this.bot.ward()
    const duty = ward && this.duty(ward)
    for (const e of this.entities.values()) {
      const hostile = HOSTILE.has(e.type)
      if (!hostile && !(hurt && NEUTRAL.has(e.type))) continue
      let range = !hostile ? 4 : RANGED.has(e.type) ? RANGED_FIGHT_RANGE : FIGHT_RANGE
      if (this.fighting?.id === e.id) range += 4 // see a fight through
      const d = this.distanceTo(e)
      // Guarding someone: whatever comes near them is our business too.
      const toWard = ward && hostile ? Math.hypot(e.pos.x - ward.x, e.pos.y + EYE_HEIGHT - ward.y, e.pos.z - ward.z) : Infinity
      const threatens = toWard <= GUARD_RANGE && d <= GUARD_RANGE * 2
      // On guard, only leave their side for what's ours to deal with.
      if (duty && d > REACH + 0.5) {
        if (duty.close ? toWard > (this.armedWithBow() ? LEASH : CLOSE_RANGE) : toWard > LEASH) continue
        if (!duty.close && duty.mine && duty.mine !== e.id && toWard > CLOSE_RANGE) continue
      }
      // Anything on top of us comes first, then whatever is closest to them.
      if (d <= range || threatens) near.push({ e, d, order: ward && d > REACH ? (duty.mine === e.id ? 2.9 : 3 + Math.min(toWard, d)) : d })
    }
    // Closest first, so sight usually only needs checking once.
    near.sort((a, b) => a.order - b.order)
    for (const { e, d } of near) {
      if (this.canSee(e) || (ward && this.canSee(e, ward))) e.seen = this.bot.tick()
      // One we're already fighting may duck behind something for a moment.
      else if (this.fighting?.id !== e.id || this.bot.tick() - (e.seen ?? -1000n) > LOSE_SIGHT_TICKS) continue
      this.holdPost = !!duty?.close && Math.hypot(e.pos.x - ward.x, e.pos.z - ward.z) > CLOSE_RANGE
      return { e, d }
    }
    return null
  }

  // ---- Bow ----
  armedWithBow () { return this.inventory.has('bow') >= 0 && this.inventory.has('arrow') >= 0 }

  // How fast something is moving, to aim where it will be.
  trackMotion (e, tick) {
    const last = this.motion
    if (last?.id === e.id && tick > last.tick) {
      const n = Number(tick - last.tick)
      const k = 0.25
      last.x = last.x * (1 - k) + (e.pos.x - last.pos.x) / n * k
      last.z = last.z * (1 - k) + (e.pos.z - last.pos.z) / n * k
      last.pos = { ...e.pos }
      last.tick = tick
    } else if (last?.id !== e.id) this.motion = { id: e.id, x: 0, z: 0, pos: { ...e.pos }, tick }
  }

  // Draw, aim and release. Returns what to do this tick, or null when the bow
  // isn't the right choice.
  shoot (e, d, tick) {
    const { bot, inventory } = this
    const s = this.tactics
    const drawing = this.draw?.id === e.id ? this.draw : null
    const min = this.duel ? (drawing ? s.bowKeep : s.bowFrom) : drawing ? 4 : 6.5
    let aim = null
    if (d >= min && d <= BOW_RANGE && tick >= this.noBowUntil && this.armedWithBow() && !(HOSTILE.has(e.type) && this.crowd(4).length)) {
      // A drawn bow stays drawn while they're behind something for a moment.
      if (this.canSee(e)) this.sighted = tick
      if (tick - (this.sighted ?? -1000n) <= (drawing ? 8n : 0n)) aim = this.aim(e)
      // Don't start on a shot we couldn't take.
      if (aim && !drawing && !this.clearShot(e)) aim = null
    }
    if (!aim) {
      this.draw = null // changing items lets the string down
      return null
    }
    if (!inventory.holdBow()) return { look: aim }
    // Fully drawn but no clear shot: stop waiting and go at them instead.
    if (drawing && tick - drawing.at > DRAW_TICKS + DRAW_LIMIT + BigInt(s.holdFire)) {
      this.draw = null
      this.noBowUntil = tick + BOW_REST
      return null
    }
    let move
    if (this.duel) {
      // Keep moving so we're no easy target ourselves.
      if (tick % BigInt(s.weave) === 0n && Math.random() < 0.5) this.side = -this.side
      const rad = aim.yaw * Math.PI / 180
      const dir = { x: Math.cos(rad) * this.side, z: Math.sin(rad) * this.side }
      if (bot.safeStep(dir)) move = { x: dir.x, y: 0, z: dir.z }
      else this.side = -this.side
    }
    if (!drawing) {
      if (tick - (this.lastShot ?? -1000n) < BigInt(s.rest)) return { look: aim, move }
      this.draw = { id: e.id, at: tick }
      this.useItem()
      return { look: aim, move, using: true, slow: USE_SLOW }
    }
    // (No use shooting at a raised shield, for a while.)
    const blocked = this.duel && this.others.get(String(e.id))?.blocking && tick - drawing.at < DRAW_TICKS + BigInt(s.holdFire)
    if (tick - drawing.at >= DRAW_TICKS && !blocked && this.sighted === tick && this.clearShot(e)) {
      this.draw = null
      this.lastShot = tick
      this.stats.shots = (this.stats.shots || 0) + 1
      bot.client.queue('inventory_transaction', {
        transaction: {
          legacy: { legacy_request_id: 0 },
          transaction_type: 'item_release',
          actions: [],
          transaction_data: { action_type: 'release', hotbar_slot: inventory.held, held_item: inventory.heldItem(), head_pos: bot.position(), hand: 'main_hand' }
        }
      })
    }
    return { look: aim, move, slow: USE_SLOW }
  }

  // Which way to look so that an arrow lands on them: allows for the arrow's
  // drop and for where they'll have moved to.
  aim (e) {
    const me = this.bot.position()
    const m = this.motion?.id === e.id ? this.motion : { x: 0, z: 0 }
    let flight = 5
    let angle = 0
    let at = e.pos
    for (let round = 0; round < 3; round++) {
      at = { x: e.pos.x + m.x * (flight + 2), y: e.pos.y + 1.1, z: e.pos.z + m.z * (flight + 2) }
      const far = Math.hypot(at.x - me.x, at.z - me.z)
      const up = at.y - me.y + 0.1 // arrows leave just below the eyes
      let lo = -1.2
      let hi = 0.8
      for (let i = 0; i < 14; i++) {
        angle = (lo + hi) / 2
        let x = 0
        let y = 0
        let vx = Math.cos(angle) * ARROW_SPEED
        let vy = Math.sin(angle) * ARROW_SPEED
        for (flight = 0; x < far && flight < 60; flight++) {
          const part = Math.min(1, (far - x) / vx)
          x += vx * part
          y += vy * part
          vx *= 0.99
          vy = vy * 0.99 - 0.05
        }
        if (y < up) lo = angle
        else hi = angle
      }
    }
    return { yaw: Math.atan2(-(at.x - me.x), at.z - me.z) * 180 / Math.PI, pitch: -angle * 180 / Math.PI }
  }

  // Whether this is the place of someone we've agreed to fight. Everyone else counts as friendly.
  isFoe (p) {
    const names = this.duel?.names || (this.duel ? [this.duel.name] : [])
    return names.some(n => { const o = this.bot.player(n); return o && o.pos.x === p.x && o.pos.y === p.y && o.pos.z === p.z })
  }

  // Nobody friendly anywhere near the arrow's way, this side of the target or
  // a little beyond it.
  clearShot (e) {
    const me = this.bot.position()
    const dx = e.pos.x - me.x
    const dz = e.pos.z - me.z
    const len = Math.hypot(dx, dz) || 1
    for (const p of this.bot.everyone()) {
      if (this.isFoe(p)) continue // that's who we're sparring with
      const along = ((p.x - me.x) * dx + (p.z - me.z) * dz) / len
      if (along < -1 || along > len + 12) continue
      if (Math.abs((p.x - me.x) * dz - (p.z - me.z) * dx) / len < 1.6 + along * 0.15) return false // they may run into its way while it flies
    }
    return true
  }

  // ---- Sparring ----
  // The player we agreed to spar with, dressed up as something to fight.
  rival () {
    if (!this.duel) return null
    const { duel } = this
    const wait = Number((duel.starts ?? 0n) - this.bot.tick())
    if (wait > 0) {
      const left = Math.ceil(wait / 20)
      if (left !== duel.left) this.bot.announce(`${duel.left = left}...`)
      return null
    }
    if (duel.left) { duel.left = 0; this.bot.announce(this.health < HURT_START ? `Fight! (I'm starting with ${Math.ceil(this.health)} health.)` : 'Fight!') }
    if (this.bot.tick() > duel.until) { this.endDuel('time is up'); return null }
    if (!duel.toDeath && this.health <= DUEL_YIELD) { this.endDuel('yield'); return null }
    duel.names ??= [duel.name]
    if (!duel.begun) {
      duel.begun = true
      // Last seen dead, and back since: they don't count as beaten before we've started.
      for (const name of duel.names) {
        const life = this.others.get(String(this.bot.player(name)?.id))
        if (life?.health <= 0) life.health = 20
      }
    }
    // Whoever has gone down is out of it, also once they're back on their feet.
    duel.names = duel.names.filter(name => {
      const p = this.bot.player(name)
      return !(p && this.others.get(String(p.id))?.health <= 0)
    })
    if (!duel.names.length) { this.endDuel('won'); return null }
    let p = null
    let least = Infinity
    for (const name of duel.names) {
      const o = this.bot.player(name)
      if (!o) continue
      const me = this.bot.position()
      // The nearest, or a weak one not much further off; don't keep changing.
      const life = this.others.get(String(o.id))
      const cost = Math.hypot(o.pos.x - me.x, o.pos.z - me.z) + ((life?.health ?? 20) + (life?.absorption ?? 0)) * 0.15 - (duel.name === name ? 1.5 : 0)
      if (cost < least) { least = cost; p = { ...o, name } }
    }
    if (!p) { this.endDuel('time is up'); return null }
    if (p.name !== duel.name) { duel.name = p.name; duel.entity = null; this.draw = null }
    const e = duel.entity ??= { id: BigInt(p.id), type: 'player', name: p.name }
    // Work out how they're moving, to aim where they'll be.
    const pos = { x: p.pos.x, y: p.pos.y - EYE_HEIGHT, z: p.pos.z }
    e.pos = pos
    const d = this.distanceTo(e)
    return d < 48 ? { e, d } : null
  }

  // We died in a duel.
  lost (cause) {
    this.bot.log(`RESULT ${JSON.stringify({ against: this.duel.name, end: 'lost', cause, ...this.stats })}`)
    this.duel = null
  }

  endDuel (why) {
    const { name, left } = this.duel
    this.bot.log(`RESULT ${JSON.stringify({ against: name, end: why, health: +this.health.toFixed(1), absorption: this.absorption, ...this.stats })}`)
    this.duel = null
    this.draw = null
    this.throwing = null
    this.fighting = null
    // With a person there was a countdown. Between bots nobody needs to read who won (giving in does count: the other bot listens for that).
    const tell = left === undefined && why === 'won' ? this.bot.log : this.bot.announce
    tell(why === 'won' ? `Duel won against ${name} (health ${Math.ceil(this.health)})` : why === 'yield' ? `I yield to ${name}! (health ${Math.ceil(this.health)})` : `Duel with ${name} over: ${why}. (health ${Math.ceil(this.health)})`)
  }

  // Who does what when several bots guard the same person. Every bot works this
  // out for itself from what they can all see, so they agree without talking:
  // one stays close, and the others share out the mobs, nearest bot first.
  duty (ward) {
    const team = this.bot.team().filter(t => Math.hypot(t.pos.x - ward.x, t.pos.z - ward.z) < 24)
    const me = team.find(t => t.me)
    if (!me || team.length < 2) return { close: false, mine: null }
    team.sort((a, b) => a.name < b.name ? -1 : 1)
    if (team[0] === me) return { close: true, mine: null }
    const free = team.slice(1)
    const mobs = []
    for (const e of this.entities.values()) {
      if (!HOSTILE.has(e.type)) continue
      const d = Math.hypot(e.pos.x - ward.x, e.pos.y + EYE_HEIGHT - ward.y, e.pos.z - ward.z)
      if (d <= LEASH) mobs.push({ e, d })
    }
    mobs.sort((a, b) => a.d - b.d)
    for (const { e } of mobs) {
      if (!free.length) break
      const gap = (t) => Math.hypot(t.pos.x - e.pos.x, t.pos.z - e.pos.z)
      const nearest = free.reduce((a, b) => gap(b) < gap(a) ? b : a)
      if (nearest === me) return { close: false, mine: e.id }
      free.splice(free.indexOf(nearest), 1)
    }
    return { close: false, mine: null } // more bots than mobs: help out anywhere close by
  }

  // Dangerous mobs within a distance, closest first.
  crowd (range) {
    const list = []
    for (const e of this.entities.values()) {
      if (!HOSTILE.has(e.type)) continue
      const d = this.distanceTo(e)
      if (d <= range) list.push({ e, d })
    }
    return list.sort((a, b) => a.d - b.d)
  }

  canSee (e, from = this.bot.position()) {
    const world = this.bot.world()
    if (!world) return false
    const a = from
    const b = { x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }
    const steps = Math.ceil(Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z) * 4)
    for (let i = 1; i < steps; i++) {
      const t = i / steps
      const block = world.getBlock(Math.floor(a.x + (b.x - a.x) * t), Math.floor(a.y + (b.y - a.y) * t), Math.floor(a.z + (b.z - a.z) * t))
      if (block && block.boundingBox === 'block') return false
    }
    return true
  }

  fight ({ e, d }, tick) {
    const { bot, inventory } = this
    if (this.fighting?.id !== e.id) {
      bot.log(`Fighting a ${e.type.replace(/_/g, ' ')} ${d.toFixed(1)} blocks away`)
      this.fighting = { id: e.id, type: e.type }
      this.contact = null
      this.errand = null
    }
    this.trackMotion(e, tick)
    // A shield or a piece of armour has worn out: the spare one on, without stopping.
    if (!inventory.request && !this.throwing && !this.eating && !inventory.readyShield?.()) inventory.wearBest()
    if (this.duel?.toDeath) {
      if (this.duel.names?.length > 1 && this.tactics.many) {
        // What matters for eating and throwing is the nearest, not who we were after.
        const n = this.foes()[0]
        if (n) { e = n.e; d = n.d }
        // Against several the apple comes before anything to drink.
        const bite = !this.throwing && this.duelMeal(e, d, tick)
        if (bite) return bite
      }
      const potion = this.potions(e, d, tick)
      if (potion) return potion
      const bite = this.duelMeal(e, d, tick)
      if (bite) return bite
    }
    const group = this.duel && this.tactics.many && this.foes()
    if (group && group.length > 1) return this.outnumbered(group, tick)
    this.eating = null
    const s0 = this.tactics
    const run = this.duel && s0.chase && this.closeIn(e, d, tick)
    if (run) return run
    const cover = this.duel && !s0.chase && this.behindShield(e, d, tick)
    if (cover) return cover
    const shot = this.duel && this.tactics.rush && this.shielded() ? null : this.shoot(e, d, tick)
    if (shot) return shot
    inventory.readyWeapon()
    this.holdReady()
    // The one who stays close shoots at what's further off, but doesn't chase it.
    if (this.holdPost && d > REACH) return { look: bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }) }

    let look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    if (e.type === 'creeper') {
      if (d < CREEPER_CONTACT) this.contact ??= tick
      else if (tick >= this.retreatUntil) this.contact = null
      if (this.contact !== null && tick - this.contact >= CREEPER_HIT_TICKS) {
        this.retreatUntil = tick + CREEPER_RETREAT_TICKS
        this.contact = null
      }
    }
    // Hit whichever mob in reach is ready to be hurt again.
    const reach = this.skilled ? SKILLED_REACH : REACH
    const close = this.crowd(reach)
    if (!HOSTILE.has(e.type) && d <= reach) close.unshift({ e, d })
    if (this.skilled && e.type !== 'creeper' && close.length < SURROUNDED && this.health > 6 && !RANGED.has(e.type)) {
      const step = this.skilledFight(e, d, close, tick)
      if (step) return step
    }
    if (tick - this.lastAttack >= SWING_TICKS) {
      const next = close.find(m => tick - (m.e.hit ?? -1000n) >= ATTACK_TICKS && this.canSee(m.e))
      if (next) {
        this.lastAttack = tick
        next.e.hit = tick
        look = bot.face({ x: next.e.pos.x, y: next.e.pos.y + 1, z: next.e.pos.z })
        this.attack(next.e)
      }
    }
    const unarmed = !inventory.best(weaponScore)
    const flee = e.type === 'creeper' && (unarmed || this.health <= 8) && d < 6
    if (flee || tick < this.retreatUntil) return { ...this.backAway(), look: close.length ? look : undefined }
    // Outnumbered: keep giving ground while swinging, so they can't surround us.
    if (close.length >= SURROUNDED || (close.length && this.health <= 8)) return { ...this.backAway(), look }
    if (d <= REACH - 0.6) return { look }
    const charge = this.duel && this.charge(e, look)
    if (charge) return charge
    const step = this.travel(`mob ${e.id}`, e.pos, tick)
    if (step) return { ...step, look: d < 4 ? look : undefined }
    // No route: at least go their way, if the ground allows.
    return this.duel ? this.charge(e, look, true) || { look } : { look }
  }

  // Behind the shield: let them hit it, then strike before they can swing again.
  // (A swing lowers it for 6 ticks, and they need 10.)
  counter (e, d, target, look, tick) {
    const s = this.tactics
    if (!this.shielded() || d > s.counterGap) { this.waiting = null; return null }
    this.waiting ??= tick
    const ready = target && tick - (target.e.hit ?? -1000n) >= ATTACK_TICKS && this.canSee(target.e)
    const open = tick - (this.blockedAt ?? -1000n) <= 5n || tick - this.lastHurt <= 4n
    if (!open && tick - this.waiting > BigInt(s.patience)) return null
    if (open && ready) {
      this.waiting = tick
      this.lastAttack = tick
      target.e.hit = tick
      this.attack(target.e)
    }
    const me = this.bot.position()
    const push = Math.max(-1, Math.min(1, (d - s.near) * 1.5))
    const dir = { x: (e.pos.x - me.x) / (d || 1) * push, y: 0, z: (e.pos.z - me.z) / (d || 1) * push }
    return { look, sneak: true, slow: SNEAK_SLOW, move: this.bot.safeStep(dir) ? dir : undefined }
  }

  // Everyone still against us in this duel, nearest first.
  foes () {
    const { duel } = this
    duel.known ??= new Map()
    const list = []
    for (const name of duel.names || [duel.name]) {
      const o = this.bot.player(name)
      if (!o) continue
      const life = this.others.get(String(o.id))
      if (life?.health <= 0) continue
      let e = duel.known.get(name)
      if (!e || e.id !== BigInt(o.id)) duel.known.set(name, e = { id: BigInt(o.id), type: 'player', name })
      e.pos = { x: o.pos.x, y: o.pos.y - EYE_HEIGHT, z: o.pos.z }
      const d = this.distanceTo(e)
      if (d < 48) list.push({ e, d, life, left: (life?.health ?? 20) + (life?.absorption ?? 0) })
    }
    return list.sort((a, b) => a.d - b.d)
  }

  // One against several. We can only be hurt twice a second however many there
  // are, but can hit each of them twice a second: so have few angles to cover,
  // keep the shield up, and swing at all of them in the moments it has to be down.
  outnumbered (list, tick) {
    const { bot } = this
    const s = this.tactics
    this.eating = null
    this.draw = null
    // A better idea from whoever knows the ground (high ground, pillars, bridges): bot.vantage(list) -> a step or null.
    const plan = bot.vantage?.(list)
    if (plan) return plan
    this.inventory.readyWeapon()
    const me = bot.position()
    const near = list[0]
    const close = list.filter(f => f.d <= SKILLED_REACH)
    // Face the middle of whoever can get at us, the closer the more it counts.
    let x = 0; let z = 0
    for (const f of list) { const w = 1 / Math.max(0.6, f.d) ** 3; x += (f.e.pos.x - me.x) / (f.d || 1) * w; z += (f.e.pos.z - me.z) / (f.d || 1) * w }
    let look = bot.face({ x: me.x + x / (Math.hypot(x, z) || 1) * 4, y: me.y - 0.5, z: me.z + z / (Math.hypot(x, z) || 1) * 4 })
    const shield = this.shielded() && s.turtle
    const after = tick - (this.blockedAt ?? -1000n)
    // A block protects us from nobody else, but being hurt does, for ten ticks: that's the time to swing.
    const hurt = tick - this.lastHurt
    const strong = this.health + this.absorption
    if (strong <= s.hideAt && shield) { if (this.hideSince == null) { this.hideSince = tick; this.hideBest = strong } } else if (strong >= s.showAt) this.hideSince = null
    if (this.hideSince != null) {
      if (strong > this.hideBest) { this.hideBest = strong; this.hideSince = tick }
      else if (tick - this.hideSince > BigInt(s.hideFor)) this.hideSince = null
    }
    const hiding = this.hideSince != null
    const open = !shield || hurt <= BigInt(s.openHurt) || (!hiding && close.length <= s.openMost && (after <= BigInt(s.openFor) && s.openFor > 0 || tick < (this.burstUntil ?? -1n)))
    if (near.d > 4.5) this.waiting = null
    else this.waiting ??= tick
    // Nobody has got at us for a while: start it ourselves, when as many are in reach as we can expect.
    const late = !hiding && close.length > 0 && close.length <= s.openMost && this.waiting != null && tick - this.waiting > BigInt(s.waitOut) && tick - this.lastAttack > BigInt(s.waitOut)
    if (late) this.burstUntil = tick + BigInt(s.burst)
    let swung = false
    // Being hurt throws us up in the air: hitting on the way down does half as much again, and nobody can hurt us yet.
    const rising = s.fallHit && hurt <= BigInt(s.fallHit) && !bot.onGround() && !bot.falling()
    if (!rising && (open || late) && tick - this.lastAttack >= BigInt(s.swingGap)) {
      const ready = close.filter(f => tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS && this.canSee(f.e))
        .filter(f => !s.skipShield || !f.life?.blocking || (f === near && after <= BigInt(s.riposte))) // who has just swung can't block yet
        .sort((a, b) => (a.life?.blocking ? 100 : 0) + a.left - (b.life?.blocking ? 100 : 0) - b.left)
      const t = ready[0]
      if (t) {
        this.lastAttack = tick
        t.e.hit = tick
        swung = true
        look = bot.face({ x: t.e.pos.x, y: t.e.pos.y + 1, z: t.e.pos.z })
        this.attack(t.e)
      }
    }
    if (process.env.BOT_DEBUG) console.log(`MANY ${tick} block ${after < 99n ? after : '-'} hurt ${hurt < 99n ? hurt : '-'} ${list.map(f => `${f.d.toFixed(1)}${f.life?.blocking ? 'b' : ''}/${tick - (f.e.hit ?? -1000n) < 99n ? tick - f.e.hit : '-'}`).join(' ')}${swung ? ' SWUNG' : ''}`)
    if (!swung) this.holdReady()
    // Somewhere with walls at our back, if we can be there before they're on us.
    const spot = s.spot ? this.corner(s.spot, list, tick) : null
    if (spot) {
      const at = { x: spot.x + 0.5, z: spot.z + 0.5 }
      const off = Math.hypot(at.x - me.x, at.z - me.z)
      if (off > 1.6) {
        const step = this.travel(`corner ${spot.x},${spot.z}`, { x: at.x, y: spot.y, z: at.z }, tick, 0)
        if (step) return { ...step, look: near.d < 4 ? look : undefined }
      }
      if (off > 0.25) return { look, sneak: shield, slow: shield ? SNEAK_SLOW : 1, move: { x: at.x - me.x, y: 0, z: at.z - me.z } }
      return { look, sneak: shield }
    }
    // In the open: give ground so that they come one after another.
    const away = { x: -x, y: 0, z: -z }
    const run = s.stringOut && list.filter(f => f.d < 5).length > s.stringOut
    if (run && bot.safeStep(away)) return { move: away, sprint: true, look: bot.face({ x: me.x - x, y: me.y, z: me.z - z }), jump: false }
    // Blocked, but pushed out of our reach: after them while they're open.
    if (s.lunge && !swung && !hiding && after <= BigInt(s.lunge) && near.d > SKILLED_REACH && near.d < SKILLED_REACH + 1 && bot.safeStep({ x: near.e.pos.x - me.x, z: near.e.pos.z - me.z })) return { look, sprint: true, move: { x: near.e.pos.x - me.x, y: 0, z: near.e.pos.z - me.z } }
    const push = Math.max(-1, Math.min(1, near.d - s.hold))
    const len = Math.hypot(near.e.pos.x - me.x, near.e.pos.z - me.z) || 1
    const dir = { x: (near.e.pos.x - me.x) / len * push, y: 0, z: (near.e.pos.z - me.z) / len * push }
    const jump = s.jumpHit && bot.onGround() && near.d < 3.6 && !shield
    return { look, jump, sneak: shield && near.d < 6, slow: shield && near.d < 6 ? SNEAK_SLOW : 1, sprint: near.d > 6, move: bot.safeStep(dir) ? dir : undefined }
  }

  // The spot nearby that can be reached from the fewest sides: a corner, a
  // dead end, a doorway. Null if there's nothing better than open ground.
  corner (range, list, tick) {
    if (this.cornerAt !== undefined && tick - this.cornerAt < 60n) return this.cornerSpot
    this.cornerAt = tick
    this.cornerSpot = null
    const world = this.bot.world()
    const f = this.bot.feet()
    if (!world) return null
    if (!this.walls || this.wallsFor !== this.duel) { this.walls = new Map(); this.wallsFor = this.duel }
    const solid = (x, y, z) => world.getBlock(x, y, z)?.boundingBox === 'block'
    const me = this.bot.position()
    let best = 4 // at least this many of the 16 directions closed off
    for (let dx = -range; dx <= range; dx++) {
      for (let dz = -range; dz <= range; dz++) {
        const x = f.x + dx; const z = f.z + dz
        let y = null
        for (const h of [0, 1, -1, 2, -2]) if (!solid(x, f.y + h, z) && !solid(x, f.y + h + 1, z) && solid(x, f.y + h - 1, z)) { y = f.y + h; break }
        if (y === null) continue
        const key = x + "," + y + "," + z
        let shut = this.walls?.get(key)
        if (shut === undefined) {
        shut = 0
        for (let i = 0; i < 16; i++) {
          const a = i * Math.PI / 8
          if ([1, 2].some(r => { const bx = Math.floor(x + 0.5 + Math.cos(a) * r); const bz = Math.floor(z + 0.5 + Math.sin(a) * r); return solid(bx, y, bz) && solid(bx, y + 1, bz) })) shut++
        }
        this.walls.set(key, shut)
        }
        if (shut > 14) continue // nothing in or out
        const far = Math.hypot(dx, dz)
        // Not if one of them is nearer to it than we are.
        if (far > 2 && list.some(o => Math.hypot(o.e.pos.x - x - 0.5, o.e.pos.z - z - 0.5) < far * 0.9)) continue
        const score = shut - far * 0.15
        if (score > best) { best = score; this.cornerSpot = { x, y, z } }
      }
    }
    return this.cornerSpot
  }

  // Run straight at them when nothing is in between.
  charge (e, look, blind = false) {
    const { bot } = this
    if (!this.skilled || (!blind && !this.canSee(e))) return null
    const me = bot.position()
    const dir = { x: e.pos.x - me.x, y: 0, z: e.pos.z - me.z }
    const len = Math.hypot(dir.x, dir.z) || 1
    for (const turn of [0, 0.6, -0.6, 1.2, -1.2]) {
      const c = Math.cos(turn)
      const s = Math.sin(turn)
      const way = { x: (dir.x * c - dir.z * s) / len, y: 0, z: (dir.x * s + dir.z * c) / len }
      if (!bot.safeStep(way)) continue
      // A step up needs a jump.
      const f = bot.feet()
      const ahead = bot.world().getBlock(Math.floor(me.x + way.x * 0.8), f.y, Math.floor(me.z + way.z * 0.8))
      return { look, move: way, sprint: true, jump: ahead?.boundingBox === 'block' && bot.onGround() }
    }
    return null
  }

  // ---- Totems and potions ----
  // Between swings we hold a totem if we have one: it works from either hand,
  // and changing to the sword for just the tick we swing costs nothing. That
  // leaves the off hand for the shield.
  holdReady () {
    const { inventory } = this
    const slot = this.tactics.totem && this.duel?.toDeath ? inventory.items.findIndex((i, n) => n < 9 && inventory.nameOf(i) === 'totem_of_undying') : -1
    if (slot < 0) inventory.holdWeapon()
    else if (inventory.held !== slot) inventory.hold(slot)
  }

  // Keep one of each thing we might want in a hurry in the hotbar. Returns true
  // if it started a move.
  readyKit () {
    const { inventory } = this
    const kind = (i) => {
      const name = inventory.nameOf(i)
      if (name === 'totem_of_undying' || name === 'enchanted_golden_apple' || name === 'golden_apple') return name
      if (!/^(splash_)?potion$/.test(name)) return ''
      const what = Object.keys(POTION).find(k => POTION[k].includes(i.metadata))
      return what && what !== 'fire' ? name + ' ' + what : ''
    }
    const order = ['totem_of_undying', 'splash_potion heal', 'splash_potion harm', 'potion strength', 'enchanted_golden_apple', 'golden_apple', 'potion speed', 'potion regen', 'splash_potion poison', 'splash_potion slowness', 'splash_potion weakness', 'potion heal']
    const carried = [...new Set(inventory.items.map(kind))].filter(Boolean).sort((a, b) => order.indexOf(a) - order.indexOf(b)).slice(0, 7)
    for (const k of carried) {
      if (inventory.items.slice(0, 9).some(i => kind(i) === k)) continue
      const from = inventory.items.findIndex(i => kind(i) === k)
      const to = [2, 3, 4, 5, 7, 8, 1].find(n => {
        const there = kind(inventory.items[n])
        return !there || !carried.includes(there) || inventory.items.slice(0, n).some(i => kind(i) === there)
      })
      if (to !== undefined) return inventory.move({ slot: from }, { slot: to }, `${k} ready to use`)
    }
    return false
  }

  has (effect, who = this) {
    const e = who?.effects?.get(EFFECT[effect])
    return !!e && e.until > this.bot.tick()
  }

  // How much faster or slower than usual our potions make us.
  pace () {
    const level = (id) => { const e = this.effects.get(id); return e && e.until > this.bot.tick() ? e.level : 0 }
    return (1 + 0.2 * level(1)) * Math.max(0, 1 - 0.15 * level(2))
  }

  // Where we carry a potion that does this, or -1.
  potion (kind, splash) {
    const { inventory } = this
    for (const n of POTION[kind]) {
      const slot = inventory.items.findIndex(i => i.metadata === n && inventory.nameOf(i) === (splash ? 'splash_potion' : 'potion'))
      if (slot >= 0) return slot
    }
    return -1
  }

  // Get a slot into the hand, by way of the hotbar. Returns true once it's held.
  hold (slot) {
    const { inventory } = this
    if (slot >= 9) {
      const free = [7, 8, 5, 4, 3, 2].find(n => !inventory.items[n].network_id) ?? 8
      inventory.move({ slot }, { slot: free }, 'potion ready to use')
      return false
    }
    if (inventory.held !== slot) inventory.hold(slot)
    return true
  }

  // Nobody friendly where a splash would reach them.
  clearSplash (at) {
    for (const p of this.bot.everyone()) {
      if (this.isFoe(p)) continue
      // It can burst anywhere on the way, and friends can run towards it while it flies.
      const me = this.bot.position()
      const dx = at.x - me.x
      const dz = at.z - me.z
      const far = Math.hypot(dx, dz) || 1
      const t = Math.max(0, Math.min(1, ((p.x - me.x) * dx + (p.z - me.z) * dz) / far / far))
      if (Math.hypot(p.x - me.x - dx * t, p.z - me.z - dz * t) < SPLASH_RADIUS + 1.5 + far / SPLASH_SPEED * 0.35) return false
    }
    return true
  }

  // Use a potion if this is the moment. Returns the step, or null.
  potions (e, d, tick) {
    const s = this.tactics
    const { bot } = this
    if (this.throwing) return this.toss(tick)
    if (this.eating) return null
    const foe = this.others.get(String(e.id))
    const facing = { x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }
    const life = this.health + this.absorption
    if (life <= s.healAt && this.health <= 14) {
      const slot = this.potion('heal', true)
      if (slot >= 0) return this.toss(tick, slot, { yaw: bot.face(facing).yaw, pitch: 89 })
    }
    // Throw at them: not so close that we'd get a good part of it ourselves.
    if (d >= 3.5 && d <= Math.max(s.harmMax, s.curseMax) && this.canSee(e) && this.clearSplash(e.pos) && this.clearShot(e)) {
      let slot = -1
      if (d <= s.harmMax && tick - (this.lastHarm ?? -1000n) >= 12n) {
        slot = this.potion('harm', true)
        if (slot >= 0 && slot < 9) this.lastHarm = tick
      }
      if (slot < 0 && d <= s.curseMax) {
        for (const kind of ['slowness', 'weakness', 'poison']) {
          if (slot >= 0 || this.has(kind, foe) || tick - (this['last ' + kind] ?? -1000n) < 40n) continue
          slot = this.potion(kind, true)
          if (slot >= 0 && slot < 9) this['last ' + kind] = tick
        }
      }
      if (slot >= 0) return this.toss(tick, slot, this.aimSplash(e), e.pos)
    }
    // Drinking takes 32 ticks, so only with room to spare.
    if (d >= s.buffGap && !foe?.using) {
      for (const kind of ['strength', 'speed']) {
        const slot = this.has(kind) ? -1 : this.potion(kind, false)
        if (slot >= 0) return this.drink(slot, e, d, tick)
      }
    }
    if (this.health <= s.regenAt && d >= s.eatGap) {
      const slot = !this.has('regen') && this.potion('regen', false) >= 0 ? this.potion('regen', false) : this.potion('heal', false)
      if (slot >= 0) return this.drink(slot, e, d, tick)
    }
    return null
  }

  drink (slot, e, d, tick) {
    this.draw = null
    if (!this.hold(slot)) return null
    const item = this.inventory.items[slot]
    this.eating = { until: tick + EAT_TICKS, began: tick, name: 'potion ' + item.metadata, hunger: 99, slot, urgent: true, count: item.count }
    this.useItem()
    return { using: true, slow: USE_SLOW, look: this.bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }) }
  }

  // Splash potions: look first, throw on the next tick.
  toss (tick, slot, look, at) {
    if (slot !== undefined) {
      this.draw = null
      if (!this.hold(slot)) return null
      this.throwing = { slot, look, at: tick + 1n, target: at }
      return { look }
    }
    const t = this.throwing
    if (tick >= t.at) {
      this.throwing = null
      const item = this.inventory.items[t.slot]
      const safe = !t.target || this.clearSplash(t.target)
      if (safe && this.inventory.held === t.slot && this.inventory.nameOf(item) === 'splash_potion') {
        this.bot.log(`Throwing potion ${item.metadata}`)
        this.useItem()
        this.count('splash ' + item.metadata)
      }
    }
    return { look: t.look }
  }

  // What we've used up, for the record.
  count (what) { const u = this.stats.used ??= {}; u[what] = (u[what] || 0) + 1 }

  aimSplash (e) {
    const me = this.bot.position()
    const m = this.motion?.id === e.id ? this.motion : { x: 0, z: 0 }
    let best = null
    // Try a fan of angles; take the one that lands nearest their chest.
    for (let up = -30; up <= 60; up += 3) {
      const a = up * Math.PI / 180
      let x = 0
      let y = 0
      let vx = Math.cos(a) * SPLASH_SPEED
      let vy = Math.sin(a) * SPLASH_SPEED
      for (let t = 1; t < 50; t++) {
        x += vx
        y += vy
        vx *= 0.99
        vy = vy * 0.99 - 0.05
        const far = Math.hypot(e.pos.x + m.x * (t + 2) - me.x, e.pos.z + m.z * (t + 2) - me.z)
        const miss = Math.hypot(far - x, e.pos.y + 0.7 - me.y - y)
        if (!best || miss < best.miss) best = { miss, up, t }
      }
    }
    const at = { x: e.pos.x + m.x * (best.t + 2), z: e.pos.z + m.z * (best.t + 2) }
    return { yaw: Math.atan2(-(at.x - me.x), at.z - me.z) * 180 / Math.PI, pitch: -(best.up - 20) }
  }

  shielded () { return !!this.inventory.hasShield?.() }

  // They keep their distance, or shoot: get to them.
  closeIn (e, d, tick) {
    const s = this.tactics
    const { bot } = this
    const foe = this.others.get(String(e.id))
    const bow = foe?.held === 'bow'
    const c = this.chasing?.id === e.id && tick - this.chasing.seen < 40n ? this.chasing : (this.chasing = { id: e.id, best: d, since: tick })
    c.seen = tick
    if (d < c.best - 1) { c.best = d; c.since = tick }
    const stuck = tick - c.since > BigInt(s.back)
    if (d < 4.5 || (!bow && !stuck)) { if (d < 4.5) this.chasing = null; c.drawn = null; this.draw = null; return null }
    // When their arrow can be here: from nearly drawn until it has had time to fly.
    if (foe.using) c.drawn = foe.since
    else if (c.drawn) { if (tick - c.drawn >= 8n) c.lands = tick + BigInt(Math.ceil(d / ARROW_SPEED) + 2); c.drawn = null }
    const drawn = c.drawn ? Number(tick - c.drawn) : -1
    const due = (drawn >= s.upAt && drawn <= s.upAt + s.upMax) || tick <= (c.lands ?? -1n)
    const look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    if (due && d >= s.coverFrom && this.shielded() && !this.draw) {
      this.stats.covers = (this.stats.covers || 0) + 1
      this.holdReady()
      const step = this.charge(e, look)
      return { look, move: step?.move, jump: step?.jump, sneak: true, slow: SNEAK_SLOW }
    }
    // We don't get any closer: an arrow in the back then.
    if (stuck && s.back < 1000) {
      const shots = this.stats.shots
      const shot = this.shoot(e, d, tick)
      if (this.stats.shots !== shots) { c.since = tick; c.best = d }
      if (shot) return shot
    }
    this.draw = null
    this.holdReady()
    const m = this.motion?.id === e.id ? this.motion : { x: 0, z: 0 }
    const ahead = Math.min(s.lead, d)
    let to = { x: e.pos.x + m.x * ahead, y: e.pos.y, z: e.pos.z + m.z * ahead }
    if (s.dodge && (drawn >= 0 || due)) {
      const me = bot.position()
      const side = (tick / BigInt(s.swerve)) % 2n ? s.dodge : -s.dodge
      to = { x: to.x - (to.z - me.z) * side, y: to.y, z: to.z + (to.x - me.x) * side }
    }
    const step = (this.canSee(e) && this.charge({ ...e, pos: to }, look, true)) || this.travel(`mob ${e.id}`, e.pos, tick)
    if (!step) return null
    return { ...step, look, sprint: true, jump: step.jump || (!!s.hop && bot.onGround() && d > 5 && !bot.lowCeiling?.()) }
  }

  // They've nearly drawn their bow: shield up until the arrow has come.
  behindShield (e, d, tick) {
    const s = this.tactics
    const foe = this.others.get(String(e.id))
    if (!this.shielded() || this.draw || d < 5 || foe?.held !== 'bow') { this.coverFrom = null; return null }
    const drawn = foe.using ? Number(tick - foe.since) : 0
    if (foe.using) this.coverFrom = drawn >= s.coverAt ? foe.since + BigInt(s.coverAt) : null
    // Once they've let go, long enough for the arrow to get here.
    else if (this.coverFrom && this.loosed === undefined) this.loosed = tick
    if (foe.using) this.loosed = undefined
    if (!this.coverFrom || tick - this.coverFrom > BigInt(s.coverFor) || (this.loosed !== undefined && tick - this.loosed > BigInt(Math.ceil(d / ARROW_SPEED)))) return null
    this.stats.covers = (this.stats.covers || 0) + 1
    this.holdReady()
    const look = this.bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    const step = this.charge(e, look)
    return { look, move: step?.move, jump: step?.jump, sneak: true, slow: SNEAK_SLOW }
  }

  // A golden apple in the middle of a duel, when they're far enough off.
  duelMeal (e, d, tick) {
    const s = this.tactics
    // The enchanted one first of all; ordinary ones only once we need them.
    const first = d >= s.firstBite && this.absorption <= 0 && this.inventory.items.some(i => this.inventory.nameOf(i) === 'enchanted_golden_apple')
    // With several on us there's never any room: the enchanted one is worth being hit for.
    const brave = s.brave && this.duel?.names?.length > 1 && this.health + this.absorption <= s.brave && this.inventory.items.some(i => this.inventory.nameOf(i) === 'enchanted_golden_apple')
    if (!this.eating && !((this.health <= s.eatAt && d >= s.eatGap) || first || brave)) return null
    if (tick < this.nextRescue || (!this.eating && !this.inventory.healingFood())) return null
    if (this.eating && !s.brave && d < 3.2 && tick - this.eating.began < 22n) { this.eating = null; this.nextRescue = tick + 40n; return null } // caught: fight on
    this.draw = null
    const step = this.eat(tick, true)
    if (!step) return null
    const me = this.bot.position()
    const len = Math.hypot(e.pos.x - me.x, e.pos.z - me.z) || 1
    const away = { x: -(e.pos.x - me.x) / len, y: 0, z: -(e.pos.z - me.z) / len }
    return { ...step, move: this.bot.safeStep(away) ? away : undefined, look: this.bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }), slow: USE_SLOW }
  }

  // One or two opponents: hit as we fall for half as much damage again, keep at
  // the edge of our reach, and circle so we're hard to hit.
  skilledFight (e, d, close, tick) {
    const { bot } = this
    // Straight at them from further out only over open ground.
    if (d > this.tactics.engage || (d > 4.5 && !this.canSee(e))) return null
    const look = bot.face({ x: e.pos.x, y: e.pos.y + 1.1, z: e.pos.z })
    const target = close.find(m => m.e.id === e.id) || close[0]
    const ready = tick - ((target?.e || e).hit ?? -1000n)
    const s = this.tactics
    const back = this.duel && s.counter && this.counter(e, d, target, look, tick)
    if (back) return back
    // Don't swing at a raised shield, unless they hide behind it for long.
    if (this.duel && s.respect && this.others.get(String(e.id))?.blocking) this.hiding = (this.hiding || 0) + 1
    else this.hiding = 0
    // One more hit finishes them: no more holding back.
    const foe = this.duel && this.others.get(String(e.id))
    const finish = foe && foe.health + foe.absorption <= s.finish
    const wall = !finish && this.hiding > 0 && this.hiding < s.respect
    const air = !bot.onGround()
    const since = tick - this.lastHurt // they can hurt us again ten ticks after a hit
    if (target && !wall && ready >= ATTACK_TICKS && tick - this.lastAttack >= SWING_TICKS && this.canSee(target.e) &&
      // On the way down it's a critical. On the way up, wait a moment at most.
      (!air || bot.falling() || Number(tick - this.jumpedAt) >= 7 - s.wait)) {
      this.lastAttack = tick
      target.e.hit = tick
      this.attack(target.e)
    }
    // When will we meet? Jump if that leaves time to be coming down by then.
    const closing = this.gapTick === tick - 1n ? this.gap - d : 0
    this.gap = d
    this.gapTick = tick
    this.closing = (this.closing || 0) * 0.5 + closing * 0.5
    const meet = Math.max((d - SKILLED_REACH) / Math.max(this.closing, 0.12), 10 - Number(ready))
    const jump = !air && meet >= s.meetMin && meet <= s.meetMax && !bot.lowCeiling()
    if (jump) this.jumpedAt = tick
    if (tick % 23n === 0n || since === 1n) this.side = Math.random() < 0.5 ? -this.side : this.side
    const me = bot.position()
    const len = Math.hypot(e.pos.x - me.x, e.pos.z - me.z) || 1
    const to = { x: (e.pos.x - me.x) / len, z: (e.pos.z - me.z) / len }
    // Close in when we can hit; hang back when only they can.
    const going = finish || Number(ready) >= 10 - s.inLead
    const want = going ? s.near : Number(since) >= 10 - s.fear ? s.far : s.mid
    if (this.duel && s.surround) {
      // Away from where our friends are, as seen from the target.
      let turn = 0
      for (const p of bot.friends?.() || []) {
        const px = p.x - e.pos.x; const pz = p.z - e.pos.z
        const pd = Math.hypot(px, pz)
        if (pd > 6 || pd < 0.1) continue
        const cross = (-to.x * pz + to.z * px) / pd
        const dot = (-to.x * px - to.z * pz) / pd
        if (dot > -0.3) turn += cross >= 0 ? 1 : -1
      }
      if (turn) { const k = 0.9 * Math.sign(turn); const ox = to.x; to.x = ox + -to.z * k; to.z = to.z + ox * k; const l = Math.hypot(to.x, to.z); to.x /= l; to.z /= l }
    }
    const push = Math.max(-1, Math.min(1, (d - want) * 1.5))
    // Shield up while only they can hit.
    const sneak = !going && this.shielded() && d <= s.guardGap && Number(since) >= 10 - s.guardLead && (!s.guardLow || this.health <= s.guardLow)
    const slow = sneak ? SNEAK_SLOW : 1
    for (const side of [this.side, -this.side]) {
      const dir = { x: to.x * push - to.z * s.orbit * side, z: to.z * push + to.x * s.orbit * side }
      if (!bot.safeStep(dir)) continue
      this.side = side
      return { look, jump, sneak, slow, sprint: !sneak && push > s.sprintAt, move: { x: dir.x, y: 0, z: dir.z } }
    }
    return { look, jump, sneak, slow, move: bot.safeStep({ x: to.x * push, z: to.z * push }) ? { x: to.x * push, y: 0, z: to.z * push } : undefined }
  }

  attack (e) {
    this.stats.hits++
    if (process.env.BOT_DEBUG && this.duel) this.bot.log(`swing at ${e.type}, ${this.distanceTo(e).toFixed(2)} away, ${this.bot.onGround() ? "on the ground" : this.bot.falling() ? "falling" : "rising"}`)
    this.lastTarget = String(e.id)
    const { client } = this.bot
    this.inventory.holdWeapon()
    client.queue('animate', { action_id: 'swing_arm', runtime_entity_id: client.entityId, data: 0, has_swing_source: false, hand: 'main_hand' })
    client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_use_on_entity',
        actions: [],
        transaction_data: {
          entity_runtime_id: e.id,
          action_type: 'attack',
          hotbar_slot: this.inventory.held,
          hand: 'main_hand',
          held_item: this.inventory.heldItem(),
          player_pos: this.bot.position(),
          click_pos: { x: 0, y: 0, z: 0 }
        }
      }
    })
    this.holdReady()
  }

  // One step towards the safest open ground nearby: away from mobs, not into a
  // dead end, and towards other players when there are any.
  backAway () {
    const { bot } = this
    const pf = bot.pathfinder()
    const f = bot.feet()
    if (!pf) return {}
    const mobs = this.crowd(10)
    const friends = bot.players()
    const score = (x, z) => {
      let danger = 0
      for (const { e } of mobs) {
        const d2 = (x + 0.5 - e.pos.x) ** 2 + (z + 0.5 - e.pos.z) ** 2
        danger += (e.type === 'creeper' ? 3 : 1) / (d2 + 1)
      }
      const nearest = Math.min(...friends.map(p => Math.hypot(x + 0.5 - p.x, z + 0.5 - p.z)), 16)
      return danger + nearest * 0.015
    }
    let best = null
    for (let dx = -1; dx <= 1; dx++) {
      for (let dz = -1; dz <= 1; dz++) {
        if (!dx && !dz) continue
        // Look a few steps ahead this way.
        let at = f
        let first = null
        let total = 0
        for (let i = 1; i <= 4; i++) {
          const nx = at.x + dx
          const nz = at.z + dz
          // (Corners need ground beside them too, or we could slip off an edge.)
          const clear = !(dx && dz) || (pf.standable(nx, at.y, at.z) && pf.standable(at.x, at.y, nz))
          const y = clear ? pf.landing(at.x, at.y, at.z, nx, nz) : null
          if (y === null || y < at.y - 1 || (dx && dz && y !== at.y)) {
            total += (5 - i) * (score(at.x, at.z) + 0.15) // blocked: we'd be stuck here
            break
          }
          at = { x: nx, y, z: nz }
          first ??= at
          total += score(nx, nz)
        }
        if (first && (!best || total < best.total)) best = { ...first, total }
      }
    }
    return best ? bot.walkTo(best, f) : {}
  }

  // ---- Short trips of its own, to a mob or an item ----
  travel (key, pos, tick) {
    const { bot } = this
    const pf = bot.pathfinder()
    if (!pf) return null
    let t = this.errand
    if (!t || t.key !== key) t = this.errand = { key, path: null, index: 0, planned: -1000n, began: tick }
    // Plan again as the mob moves, but not in the middle of a jump.
    const at = t.path?.[t.index]
    const jumping = at?.gap && tick - t.planned < 40n
    if (!jumping && tick - t.planned >= (t.path?.length ? 10n : 20n)) {
      t.planned = tick
      t.start = bot.feet()
      t.path = pf.find(t.start, { x: Math.floor(pos.x), y: Math.floor(pos.y + 0.1), z: Math.floor(pos.z) }, t.range ?? 0)
      t.index = 0
    }
    if (!t.path) return null
    const me = bot.position()
    while (t.index < t.path.length && Math.hypot(t.path[t.index].x + 0.5 - me.x, t.path[t.index].z + 0.5 - me.z) < 0.3) t.index++
    if (t.index >= t.path.length) return null
    return bot.walkTo(t.path[t.index], t.index ? t.path[t.index - 1] : t.start)
  }

  // Walk over to useful things lying nearby, when not doing anything else.
  collect (tick) {
    const { bot, inventory } = this
    if (bot.busy() || tick < this.leaveItems) { this.errand = null; return null }
    const me = bot.position()
    let found = null
    for (const [k, e] of this.entities) {
      if (e.type !== 'item' || !inventory.wants(inventory.nameOf(e.item))) continue
      if (tick - (this.skip.get(k) ?? -1000n) < 600n) continue
      const d = Math.hypot(e.pos.x - me.x, e.pos.y - (me.y - EYE_HEIGHT), e.pos.z - me.z)
      if (d <= PICKUP_RANGE && (!found || d < found.d)) found = { k, e, d }
    }
    if (!found) { this.errand = null; return null }
    const key = `item ${found.k}`
    if (this.errand?.key !== key) bot.log(`Picking up ${inventory.nameOf(found.e.item)}`)
    const step = this.travel(key, found.e.pos, tick)
    if (tick - this.errand.began > 160n) { // 8 seconds: can't reach it or no room for it
      this.skip.set(found.k, tick)
      this.errand = null
    }
    return step
  }

  // ---- Eating ----
  shouldEat () {
    if (this.bot.tick() < this.nextMeal || this.hunger >= 20) return false
    // Health only comes back by itself with hunger at 18 or more.
    return this.hunger <= 14 || (this.health < 19 && this.hunger < 18) || this.health <= 8
  }

  // Golden apples work on a full stomach, and their effects last a while.
  emergencyMeal (tick) {
    if (this.eating?.urgent) return true
    if (tick < this.nextRescue || !this.inventory.healingFood()) return false
    // The more mobs around, the sooner: a crowd can do a lot of damage while we chew.
    const crowd = this.crowd(6).length
    if (this.health + this.absorption <= 10 + Math.min(crowd, 4)) return true
    // Enchanted ones also give five minutes of resistance, so have one early.
    const item = this.inventory.healingFood().name
    return item === 'enchanted_golden_apple' && crowd >= BIG_FIGHT && tick >= this.resistUntil
  }

  // Counting down to a duel: what to eat so that we don't start it hurt, if anything.
  topUp () {
    if (this.eating) return this.eating
    if (this.bot.tick() < this.nextMeal || this.health >= 20) return null
    const apple = this.health < HURT_START && !this.has('regen') && this.inventory.best(n => n === 'golden_apple' ? 1 : 0)
    return apple || (this.hunger < 20 && this.inventory.food(this.hunger, 20)) || null
  }

  eat (tick, urgent = false, what = null) {
    const { bot, inventory } = this
    if (!this.eating) {
      const food = what || (urgent ? inventory.healingFood() : inventory.food(this.hunger, this.health))
      if (!food) { this.nextMeal = tick + 100n; return null }
      if (!inventory.holdFood(food)) return {}
      this.eating = { until: tick + EAT_TICKS, began: tick, name: food.name, hunger: this.hunger, slot: food.slot, urgent, count: inventory.heldItem().count }
      bot.log(`Eating ${food.name} (health ${Math.ceil(this.health)}, hunger ${Math.ceil(this.hunger)})`)
      this.useItem()
      return { using: true }
    }
    const item = inventory.items[this.eating.slot]
    const done = this.hunger > this.eating.hunger || item.count < this.eating.count || (/^potion/.test(this.eating.name) && inventory.nameOf(item) !== 'potion')
    if (!done && tick < this.eating.until) return {} // stand still and chew
    if (!done) bot.log(`Eating ${this.eating.name} didn't work`)
    else bot.log(`Ate ${this.eating.name} (hunger now ${Math.ceil(this.hunger)})`)
    this.nextMeal = tick + (done ? 5n : 100n)
    if (done) this.count(this.eating.name)
    if (this.eating.urgent) this.nextRescue = tick + (done ? 60n : 20n)
    if (this.duel) this.nextRescue = tick + 5n
    if (done && this.eating.name === 'enchanted_golden_apple') this.resistUntil = tick + 5400n
    this.eating = null
    if (this.duel) this.holdReady()
    else inventory.holdWeapon()
    return {}
  }

  useItem () {
    this.bot.client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_use',
        actions: [],
        transaction_data: {
          action_type: 'click_air',
          trigger_type: 'player_input',
          block_position: { x: 0, y: 0, z: 0 },
          face: 255,
          hotbar_slot: this.inventory.held,
          hand: 'main_hand',
          held_item: this.inventory.heldItem(),
          player_pos: this.bot.position(),
          click_pos: { x: 0, y: 0, z: 0 },
          block_runtime_id: 0,
          client_prediction: 'success',
          client_cooldown_state: 'off'
        }
      }
    })
  }
}

module.exports = { Survival, TACTICS }
