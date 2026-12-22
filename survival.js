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
// duels (node dev.js spar), not by guessing.
const TACTICS = {
  // Technique (combat.js), all off here; combat-settings.json has them on for one against one to the death (when.oneDeath).
  pearl: 0, pearlHurt: 10, pearlLife: 11, pearlFlee: 0, pearlSave: 0, offTotem: 0, gear: 0, crystal: 0, crystalMin: 20, crystalOwn: 0.7, crystalNear: 2.6, crystalFar: 4, cart: 0, cartMin: 18, cartHit: 0, cartBehind: 0, cartNear: 3, cartFar: 4.2, cartDraw: 8, press: 0, pressLife: 6, punishEat: 0, save: 0, tidy: 0, stall: 0, stallFor: 25, stallPress: 0, bail: 0, bailLife: 6, mix: 0, refill: 0,
  // Mace (combat.js), the same.
  smash: 0, smashMin: 3, smashMax: 14, smashUp: 3, smashLife: 0, smashRest: 8, smashAt: 2.5, smashLead: 14, dodge: '', dodgeUp: 3, dropGuard: 0, landsLate: 4, engage: 9, meetMin: 5.78, meetMax: 3.47, wait: 1, inLead: 6, near: 1.82, mid: 1.45, far: 5.53, fear: 4, orbit: 0, sprintAt: 0.57,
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
  // With several on us: any apple once health and absorption are down to bravePlain; harming at the most hurt in range, two at once if we can.
  bravePlain: 0, harmPick: 0,
  // Potions against several (all off): prep: keep away until speed, strength and the enchanted apple are down, for at most so many ticks.
  // outrun: keep away until their regeneration (outrunAll: strength too) has run out, for at most so many ticks.
  // prepGap: only drink with the nearest this far off. harmAt: harming only at the one we're after, once this little is left of him.
  // curseFirst: weakness before harming.
  // noFlee: that many of them with a drawn bow and none with anything to wait out: stop running, our back is an easy target.
  // coverRun: while running, the shield up against an arrow that's due.
  noFlee: 0, coverRun: 0,
  prep: 0, outrun: 0, outrunAll: 0, prepGap: 8, harmAt: 0, curseFirst: 0,
  // lineUp: several foes: sidestep so that the second stands behind the first (0: no, 1: as fast as going forward).
  // punish: who has just swung has the shield down for a moment: hit them within this many ticks (0: never).
  lineUp: 0, punish: 0, punishSafe: 0,
  // steady: keep up the shield fighting against someone we've knocked back, and when low on health.
  // hitBlock, hitHurt: strike back for so many ticks after a block, after being hurt.
  steady: 0, hitBlock: 5, hitHurt: 4,
  // rhythm: only swing when whoever could hit us has swung in the last so many ticks (they'd hit us while our shield is down).
  // dash: the block has pushed him out of our reach: after him, for so many ticks. volleyCover: shield up when anyone's arrow is due.
  rhythm: 0, dash: 0, volleyCover: 0, volleyMax: 2,
  // hop: jump behind the raised shield while they're this near, so our blows land on the way down (half as much again); hopWait: ticks a blow may wait for that.
  hop2: 0, hopWait: 0,
  // dare: the greatest chance of being hit back at which we still swing (0: off, don't ask); dareFall: so many times that for a falling blow.
  dare: 0, dareFall: 1.5,
  // span: behind the shield, turn so far that the next foe (his arrows too) is within this many degrees of where we look (0: off).
  span: 0,
  // owe: any opening met on the way up (they missed, we were hurt) is kept for the way down, at most so many ticks.
  owe: 0,
  // hunt: several who have all shot at us this many times are archers: run one of them down instead of waiting for them behind the shield.
  hunt: 0,
  // dance: one to one, circle a raised shield from this far off with ours down (0: no), until they come out from behind it.
  // danceTurn: how fast round them. tap: hit a raised shield once it has been up this long (0: never), to draw their swing.
  dance: 0, danceTurn: 0.7, tap: 0,
  // Outnumbered: stand where few can reach us (spot: how far we'll go for it), swing at everyone in reach this
  // many ticks apart, behind the shield between (turtle), open for so long after a block, keep this far from the nearest.
  many: 1, spot: 0, swingGap: 2, turtle: 1, openFor: 5, openHurt: 4, waitOut: 1000000, burst: 1, openMost: 5, hold: 3.2, stringOut: 0, jumpHit: 0,
  // An arrow while the nearest is further off than this (0: never), letting it go when they're closer than volleyKeep; at the furthest of them?
  volley: 0, volleyKeep: 5, volleyFar: 0,
  // A foe's swing is seen up to a tick before its blow lands: keep the shield up for so many ticks after it, or until we've felt it.
  letLand: 0,
  // backOff: the shield is no use for 11 ticks after a swing and takes 6 to rise: give ground at full speed for so many ticks first (backRun: turned round, sprinting).
  // backFrom: only while the nearest who may swing is closer than this.
  backOff: 0, backRun: 0, backFrom: 4.5,
  // Stay behind the shield below this health, until we're back up to that, or for so long without healing.
  hideAt: 0, showAt: 16, hideFor: 200,
  // In a group ourselves: spread round the target instead of queueing up.
  // flank: with a friend on the same target, whoever is further from it goes round until the two of us are this many degrees
  // apart (0: never), at flankAt; one shield can't face both. front: alone against two, back off when they're more than this apart.
  hazard: 0, hazardRest: 30, wallAt: 8, finishAt: 10, // lava and fire (in the walled arena only)
  // Free-for-all only (guards/ffa-versions.json turns these on). On by default they took 1v2 from 15 of 16 to 1 of 16.
  crowd: 2, // foes still standing, at most, for us to step in first
  stepIn: 0, // ticks of standing off before we step in and swing
  manyAt: 48, // foes this near count as several at once
  pickBusy: 0, // blocks of distance a foe facing someone else is worth
  backstab: 0, // several foes: hit whoever is facing someone else, shield or not
  bait: 40, baitFor: 9, // both swinging at once are both blocked: hold ours up to so many ticks (a random share) and strike once theirs is out; how long that opening lasts
  axe: 0, axePress: 1, // hit a raised shield with an axe (it's down for 5 s after), then press while it is
  flank: 0, flankAt: 4, front: 0,
  surround: 0, fallHit: 0, lunge: 0, riposte: 3, brave: 12, skipShield: 1,
  // Someone who keeps away and shoots: run them down, the shield up only from this many ticks into their draw, for at most so long.
  // lead: aim this many ticks ahead of them. sidestep: while they draw, run at a point this share of the distance to one side of them (0: straight at them). back: shoot back after this long without getting closer.
  // airCover: go into cover with a sprint jump (the shield works in the air and the speed stays), not by crawling.
  // hound: whoever turns their back or draws is run down and hit at once, instead of waiting behind the shield.
  chase: 1, airCover: 5, hound: 1, upAt: 14, upMax: 20, lead: 8, hop: 1, sidestep: 0, back: 25, swerve: 9, coverFrom: 0 }
// The tuned settings (guards/tune.js keeps what wins) go over the defaults above.
try { Object.assign(TACTICS, JSON.parse(require('fs').readFileSync(require('path').join(__dirname, 'combat-settings.json'), 'utf8'))) } catch {}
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
// Which of the learned weights applies to someone: how long ago they swung, how near they are, shield up or not.
const RISK = (() => { try { return require('./swing-risk.json') } catch { return null } })()
const riskBin = (d, ago, up) => `${[2n, 5n, 8n, 11n, 14n, 19n, 29n].filter(x => ago > x).length}${[2.7, 3.2, 3.6, 4.6].filter(x => d > x).length}${up ? 1 : 0}`

const RANGED = new Set(['skeleton', 'stray', 'bogged', 'parched', 'pillager', 'witch', 'blaze'])

const EYE_HEIGHT = 1.62
const HAZARD_BOX = { x0: 96, x1: 156, z0: 352, z1: 412 } // the walled terrain arena: lava and fire only in here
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
    this.crystalBad = new Map() // places a crystal wouldn't go -> until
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
      else if (p.event_id === 'consume_totem') look(p.runtime_entity_id, { popAt: this.bot.tick() })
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
        if (m.key === 'flags' && key(id) === key(client.entityId)) this.burning = !!m.value.onfire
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
      if (p.action_id === 'swing_arm') look(p.runtime_entity_id, { swungAt: this.bot.tick() })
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
            this.noteHurt(this.absorption - a.current)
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
      this.noteHurt(this.health - value)
      if (process.env.BOT_DEBUG && this.duel) this.bot.log(`took ${(this.health - value).toFixed(1)}`)
    }
    this.health = value
  }

  // In a duel: what we were doing when we were hurt, and whether they had us from two sides.
  noteHurt (much) {
    if (!this.duel) return
    const near = this.foes().filter(f => f.d < 4.5)
    const me = this.bot.position()
    const [a, b] = near.map(f => Math.atan2(f.e.pos.z - me.z, f.e.pos.x - me.x))
    const wide = near.length > 1 && Math.abs(((a - b) * 180 / Math.PI + 540) % 360 - 180) > 90
    const doing = !near.length ? 'nobody near' : this.eating ? (this.eating.name.startsWith('potion') ? 'drinking' : 'eating') : this.throwing ? 'throwing' : this.running ? 'running' : 'fighting'
    const h = this.stats.hurt ??= {}
    const add = k => { h[k] = +((h[k] || 0) + much).toFixed(1) }
    add(doing)
    if (wide) add('(two sides)')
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
      if (this.duel) this.readManner()
      return this.spanned(this.fight(mob, tick), tick)
    }
    const seek = this.duel?.toDeath && this.duel.metPos && this.seekLost(this.duel, tick)
    if (seek) return seek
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
  // Ways of fighting that take special gear. With tactic `gear` all are on, and each looks for its own things in the bag at every
  // step: crystals first, then carts, then the mace; whatever is missing or runs out falls through to sword, shield and bow.
  plans (what) { return !!(this.tactics[what] || this.tactics.gear) }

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
  shoot (e, d, tick, back = false) { // back: they're running from us, so from closer by too
    const { bot, inventory } = this
    const s = this.tactics
    const drawing = this.draw?.id === e.id ? this.draw : null
    const min = this.duel ? back ? SKILLED_REACH + 0.2 : (drawing ? s.bowKeep : s.bowFrom) : drawing ? 4 : 6.5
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
    if (!this.duel) {
      if (this.tactics === this.picked) this.tactics = this.plain
      return null
    }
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
      // (A totem of undying takes them through nothing left for a moment: only who stays down is beaten.)
      const life = p && this.others.get(String(p.id))
      if (!(life?.health <= 0)) { if (life) life.downAt = undefined; return true }
      return this.bot.tick() - (life.downAt ??= this.bot.tick()) < 4n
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
        // One busy with someone else (back to us) is the cheap one to go for.
        - (this.tactics.pickBusy && o.yaw != null && Math.abs(((o.yaw - Math.atan2(-(me.x - o.pos.x), me.z - o.pos.z) * 180 / Math.PI) % 360 + 540) % 360 - 180) > 100 ? this.tactics.pickBusy : 0)
      if (cost < least) { least = cost; p = { ...o, name } }
    }
    // Out of sight in a fight to the death: give them thirty seconds to turn up again.
    if (!p) { if (!duel.toDeath || this.bot.tick() - (duel.metAt ?? this.bot.tick()) > 600n) this.endDuel('time is up'); return null }
    duel.metAt = this.bot.tick()
    duel.metPos = { x: p.pos.x, y: p.pos.y - EYE_HEIGHT, z: p.pos.z }
    if (p.name !== duel.name) { duel.name = p.name; duel.entity = null; this.draw = null }
    const e = duel.entity ??= { id: BigInt(p.id), type: 'player', name: p.name }
    // Work out how they're moving, to aim where they'll be.
    const pos = { x: p.pos.x, y: p.pos.y - EYE_HEIGHT, z: p.pos.z }
    e.pos = pos
    const d = this.distanceTo(e)
    return d < (duel.toDeath ? 160 : 48) ? { e, d } : null
  }

  // They leapt or ran out of view: over to where we last saw them, rather than standing about until time is up.
  seekLost (duel, tick) {
    if (tick - duel.metAt < 5n) return null
    const { bot } = this
    const at = bot.position()
    const pos = duel.metPos
    if (Math.hypot(pos.x - at.x, pos.z - at.z) < 3) return null
    return this.charge({ pos }, bot.face({ x: pos.x, y: pos.y + 1, z: pos.z }), true)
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

  // What to fight like depends on the fight: how many are after us, and whether we have potions. tactics.when has a set for each kind.
  // One against one to the death, tactics.when.oneDeath comes on top: crystals, carts, mace, pearls and the technique in combat.js.
  pickTactics () {
    if (this.tactics !== this.picked) this.plain = this.tactics
    const strong = this.inventory.items.some(i => /potion|enchanted_golden/.test(this.inventory.nameOf(i) || ''))
    this.kind = (this.duel.names?.length > 1 ? 'many' : 'one') + (strong ? 'Pots' : '')
    const when = this.plain.when
    const special = this.duel.toDeath && !(this.duel.names?.length > 1) && when?.oneDeath
    this.tactics = this.picked = { ...this.plain, ...(when?.[this.kind + (this.duel.manner || '')] || when?.[this.kind]), ...special }
  }

  // How they fight shows within seconds, from how much of the time their shields are up near us: never (rushers, 'Open'),
  // nearly always ('Shut'), or in between. tactics.when may have a set for that too (manyOpen, manyShut).
  readManner () {
    const { duel } = this
    if (!this.plain?.when) return
    const seen = duel.seen ??= { near: 0, up: 0 }
    for (const f of this.foes()) if (f.d < 5) { seen.near++; if (f.life?.blocking) seen.up++ }
    if (seen.near > 400) { seen.near /= 2; seen.up /= 2 }
    const up = seen.up / (seen.near || 1), was = duel.manner || ''
    const now = seen.near >= 30 && up < (was === 'Open' ? 0.2 : 0.1) ? 'Open' : seen.near >= 120 && up > (was === 'Shut' ? 0.58 : 0.66) ? 'Shut' : seen.near < 30 ? was : ''
    if (now !== was) { duel.manner = now; this.pickTactics() }
  }

  fight ({ e, d }, tick) {
    const { bot, inventory } = this
    if (this.fighting?.id !== e.id) {
      bot.log(`Fighting a ${e.type.replace(/_/g, ' ')} ${d.toFixed(1)} blocks away`)
      this.fighting = { id: e.id, type: e.type }
      this.contact = null
      this.errand = null
    }
    // A new duel starts afresh: how long we'd waited or hidden in the last one says nothing now.
    if (this.duel && this.duel !== this.lastDuel) {
      this.lastDuel = this.duel
      this.waiting = this.hideSince = this.archer = this.chasing = this.draw = null
      this.volleys = 0
      for (const o of this.others.values()) o.shots = 0
      this.leaping = this.air = this.maceFoe = this.casting = this.blows = this.why = null
      this.cartAim = this.cartSince = this.cartOff = null
      this.burstUntil = -1n
      this.tapped = undefined
      this.hiding = 0
      this.pickTactics()
    }
    this.trackMotion(e, tick)
    // A shield or a piece of armour has worn out: the spare one on, without stopping.
    if (!inventory.request && !this.throwing && !this.eating && !this.readyOffhand()) inventory.wearBest()
    this.pressing = false
    if (this.duel?.toDeath) {
      const own = this.technique(e, d, tick)
      if (own) return own
      if (!this.leaping && this.plans('crystal')) {
        const step = this.crystalFight(e, d, tick)
        if (step) return step
      }
      if (!this.leaping && this.plans('cart')) {
        const step = this.cartFight(e, d, tick)
        if (step) return step
      }
      if (this.plans('smash') || this.tactics.dodge) {
        const step = this.maceFight(e, d, tick)
        if (step) return step
      }
      if (this.duel.names?.length > 1 && this.tactics.many) {
        // What matters for eating and throwing is the nearest, not who we were after.
        const n = this.foes()[0]
        if (n) { e = n.e; d = n.d }
        const ready = this.prepare(tick)
        if (ready) return ready
        // Against several the apple comes before anything to drink.
        const bite = !this.throwing && this.duelMeal(e, d, tick)
        if (bite) return bite
      }
      const fire = this.tactics.hazard && this.hazard(e, d, tick)
      if (fire) return fire
      const potion = !this.pressing && this.potions(e, d, tick)
      if (potion) return potion
      const bite = !this.pressing && this.duelMeal(e, d, tick)
      if (bite) return bite
    }
    const arrow = this.tactics.volleyCover && d > 4.6 && this.incoming(tick)
    if (arrow) {
      this.draw = null
      this.holdReady()
      const look = bot.face({ x: arrow.e.pos.x, y: arrow.e.pos.y + 1, z: arrow.e.pos.z })
      const step = this.charge(e, look)
      return { look, move: step?.move, jump: step?.jump, sneak: true, slow: SNEAK_SLOW }
    }
    // Only who is near enough to join in makes it several; one near and the rest far off is a duel.
    const group = this.duel && this.tactics.many && this.foes().filter(f => f.d <= this.tactics.manyAt)
    const prey = group && group.length > 1 && this.archers(group)
    if (prey) ({ e, d } = prey)
    else if (group && group.length > 1) return this.outnumbered(group, tick)
    this.eating = null
    const s0 = this.tactics
    const run = this.duel && s0.chase && !this.pressing && this.closeIn(e, d, tick)
    if (run) return run
    const cover = this.duel && !s0.chase && !this.pressing && this.behindShield(e, d, tick)
    if (cover) return cover
    const shot = this.pressing || (this.duel && this.tactics.rush && this.shielded()) ? null : this.shoot(e, d, tick)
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
    if (this.skilled && e.type !== 'creeper' && close.length < SURROUNDED && (this.health > 6 || (this.duel && this.tactics.steady)) && !RANGED.has(e.type)) {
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

  // All of them keep their distance and shoot: the one to run down (we stay after the same one), or null.
  archers (group) {
    const n = this.tactics.hunt
    if (!n || !group.every(f => (f.life?.shots ?? 0) >= n) || group.filter(f => f.d < 3.5).length > 1) return null
    const one = group.find(f => f.e.id === this.quarry && f.d < group[0].d + 5) || group[0]
    this.quarry = one.e.id
    return one
  }

  // On the way up: a moment later the same blow does half as much again.
  climbing (tick) {
    const n = BigInt(this.tactics.hopWait)
    return n > 0n && !this.bot.onGround() && !this.bot.falling() && tick - (this.blockedAt ?? -1000n) <= n
  }

  // A shield covers all of the half we face: turn away from the nearest just so far that the next one is in it too.
  // Whoever has his bow out goes before someone who only stands there.
  spanned (step, tick) {
    const span = this.tactics.span
    if (!span || !this.duel || !step?.sneak || !step.look || this.lastAttack === tick) return step
    const list = this.foes()
    if (list.length < 2) return step
    const me = this.bot.position(), turn = a => ((a % 360) + 540) % 360 - 180
    const to = f => Math.atan2(-(f.e.pos.x - me.x), f.e.pos.z - me.z) * 180 / Math.PI
    const armed = f => f.life?.held === 'bow' || tick <= (f.life?.lands ?? -1n)
    const [first, ...rest] = list, from = to(first)
    const next = rest.filter(f => f.d < 24 && Math.abs(turn(to(f) - from)) < 2 * span).sort((a, b) => armed(b) - armed(a) || a.d - b.d)[0]
    if (!next) return step
    const off = turn(to(next) - from), yaw = Math.abs(off) > span ? from + Math.sign(off) * (Math.abs(off) - span) : null
    return yaw === null ? step : { ...step, look: { ...step.look, yaw: turn(yaw) } }
  }

  // The chance of being hit while our shield is down after a swing now: learned from simulated fights (guards/fit-risk.js),
  // by when each of them last swung, how far off they are and whether their shield is up.
  risk (list, tick) {
    if (!RISK || tick - this.lastHurt <= 4n) return 0
    let sum = RISK.base
    for (const f of list) if (f.d < 6) sum += RISK.w[riskBin(f.d, tick - (this.others.get(String(f.e.id))?.swungAt ?? -1000n), f.life?.blocking)] || 0
    return 1 / (1 + Math.exp(-sum))
  }

  tooRisky (list, tick) {
    const s = this.tactics
    if (!s.dare) return false
    const falling = !this.bot.onGround() && this.bot.falling()
    return this.risk(list, tick) > s.dare * (falling ? s.dareFall : 1)
  }

  // An opening: taken at once, or kept until we're coming down. Says whether to swing now.
  worth (open, tick) {
    const n = BigInt(this.tactics.owe)
    if (!n) return open
    if (this.owedTo !== undefined && tick > this.owedTo) this.owedTo = undefined
    const up = !this.bot.onGround() && !this.bot.falling()
    if (open && up && this.owedTo === undefined) this.owedTo = tick + n
    if (this.owedTo === undefined) return open
    if (up && tick < this.owedTo) return false
    return true
  }

  // Would someone's next blow find our shield still down? Swinging is safe when everybody near has just swung, or isn't swinging at all.
  exposed (list, tick) {
    const n = BigInt(this.tactics.rhythm)
    return n > 0n && list.some(f => {
      if (f.d > 4.6) return false
      const ago = tick - (this.others.get(String(f.e.id))?.swungAt ?? -1000n)
      return ago > n && ago < 40n
    })
  }

  // Has someone in reach swung, and his blow neither been blocked nor hurt us yet?
  landing (tick) {
    const n = BigInt(this.tactics.letLand)
    return n > 0n && this.foes().some(f => {
      const at = this.others.get(String(f.e.id))?.swungAt
      return f.d < 4.6 && at !== undefined && tick - at < n && (this.blockedAt ?? -1n) < at && this.lastHurt < at
    })
  }

  // Someone's arrow is about to be here: when they let go, or have nearly drawn, until it has flown.
  incoming (tick) {
    const from = BigInt(this.tactics.volleyCover)
    if (!from || !this.duel || !this.shielded()) return null
    let worst = null
    const all = this.foes()
    // One who keeps shooting is an archer: every crouch gives them room, so run them down instead.
    const hunting = all.length > 1 && this.archers(all)
    if (all.length === 1 && this.volleys >= this.tactics.volleyMax) return null
    for (const f of all) {
      if (f.d < 5) continue
      const bow = f.life?.held === 'bow'
      if (bow && f.life.using) { f.life.drew = f.life.since; if (tick - f.life.since >= from) worst ??= f }
      else if (f.life?.drew) { if (tick - f.life.drew >= 8n) this.volleys++, f.life.shots = (f.life.shots || 0) + 1, f.life.lands = tick + BigInt(Math.ceil(f.d / ARROW_SPEED) + 3); f.life.drew = null }
      if (tick <= (f.life?.lands ?? -1n)) worst ??= f
    }
    return hunting ? null : worst
  }

  // Behind the shield: let them hit it, then strike before they can swing again.
  // (A swing lowers it for 6 ticks, and they need 10.)
  counter (e, d, target, look, tick) {
    const s = this.tactics
    if (!this.shielded() || d > s.counterGap) { this.waiting = null; return null }
    // (off doing something else in between: the wait starts again)
    if (this.countered !== undefined && tick - this.countered > 20n) this.waiting = null
    this.countered = tick
    this.waiting ??= tick
    const ready = target && tick - (target.e.hit ?? -1000n) >= ATTACK_TICKS && this.canSee(target.e)
    const open = tick - (this.blockedAt ?? -1000n) <= BigInt(s.hitBlock) || tick - this.lastHurt <= BigInt(s.hitHurt) || (s.punish > 0 && tick - (this.others.get(String(target?.e.id))?.swungAt ?? -1000n) <= BigInt(s.punish)) || (ready && s.axe && (this.canBreak(target.e) || (s.axePress && this.isBroken(target.e))))
    const swing = this.worth((open || (ready && this.spentSwing(target.e, tick))) && ready, tick) && !!target && !this.bait(target.e, d, tick)
    const up = this.others.get(String(e.id))?.blocking
    if (!up || this.tapped === undefined) this.tapped = tick
    const tap = s.tap > 0 && ready && up && tick - this.tapped >= BigInt(s.tap) && !this.bait(target.e, d, tick)
    if (tap) this.tapped = tick
    if (!open && !tap && tick - this.waiting > BigInt(s.patience)) return null
    const risky = this.landing(tick) || (s.rhythm > 0 && this.exposed(target ? [{ e, d }] : [], tick)) || this.climbing(tick) || (s.dare > 0 && this.tooRisky(this.foes(), tick))
    if (((swing && ready) || tap) && !risky) {
      this.owedTo = undefined
      this.waiting = tick
      this.lastAttack = tick
      target.e.hit = tick
      this.attack(target.e)
    }
    const me = this.bot.position()
    if (s.dash && d > SKILLED_REACH && d < SKILLED_REACH + 1.3 && !up && tick - (e.hit ?? -1000n) >= ATTACK_TICKS && tick - this.lastAttack > 8n &&
      tick - (this.others.get(String(e.id))?.swungAt ?? -1000n) <= BigInt(s.dash)) {
      const go = { x: e.pos.x - me.x, y: 0, z: e.pos.z - me.z }
      if (this.bot.safeStep(go)) return { look, sprint: true, move: go }
    }
    const round = s.flank && this.flankStep(e, d)
    if (round) return { look, ...round }
    if (s.dance && up && !open && d > s.dance - 1.2) {
      const tx = (e.pos.x - me.x) / (d || 1), tz = (e.pos.z - me.z) / (d || 1), go = Math.max(-1, Math.min(1, d - s.dance))
      if (tick % 31n === 0n && Math.random() < 0.5) this.side = -this.side
      for (const side of [this.side, -this.side]) {
        const dir = { x: tx * go - tz * s.danceTurn * side, y: 0, z: tz * go + tx * s.danceTurn * side }
        if (!this.bot.safeStep(dir)) continue
        this.side = side
        return { look, move: dir }
      }
    }
    const push = Math.max(-1, Math.min(1, (d - s.near) * 1.5))
    const dir = { x: (e.pos.x - me.x) / (d || 1) * push, y: 0, z: (e.pos.z - me.z) / (d || 1) * push }
    return { look, sneak: true, jump: d < s.hop2 && this.bot.onGround() && !this.bot.lowCeiling?.(), slow: SNEAK_SLOW, move: this.bot.safeStep(dir) ? dir : undefined }
  }

  // Friends fighting the same one: the nearest to it holds the front, the other goes round behind it.
  flankStep (e, d) {
    const s = this.tactics
    const me = this.bot.position()
    const mates = (this.bot.friends?.() || this.bot.players()).filter(p => !this.isFoe(p))
      .map(p => ({ p, d: Math.hypot(p.x - e.pos.x, p.z - e.pos.z) })).filter(m => m.d < 7 && m.d > 0.1 && m.d <= d).sort((a, b) => a.d - b.d)
    const m = mates[0]
    if (!m || d < 0.1) return null
    const ax = (m.p.x - e.pos.x) / m.d; const az = (m.p.z - e.pos.z) / m.d
    const bx = (me.x - e.pos.x) / d; const bz = (me.z - e.pos.z) / d
    if (ax * bx + az * bz < Math.cos(s.flank * Math.PI / 180)) return null // far enough round
    const side = ax * bz - az * bx >= 0 ? 1 : -1
    const r = Math.max(-1, Math.min(1, (d - s.flankAt) * 1.5))
    for (const turn of [side, -side]) {
      const dir = { x: -bz * turn - bx * r, y: 0, z: bx * turn - bz * r }
      if (this.bot.safeStep(dir)) return d < 4.2 && this.shielded() ? { sneak: true, slow: SNEAK_SLOW, move: dir } : { sprint: true, move: dir }
    }
    return null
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
      // Facing away from us (at someone else): his shield covers nothing on our side.
      const me = this.bot.position(), to = Math.atan2(-(me.x - o.pos.x), me.z - o.pos.z) * 180 / Math.PI
      const back = o.yaw != null && Math.abs(((o.yaw - to) % 360 + 540) % 360 - 180) > 100
      if (d < (this.duel?.toDeath ? 160 : 48)) list.push({ e, d, life, back, left: (life?.health ?? 20) + (life?.absorption ?? 0) })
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
    // A better idea from whoever knows the ground (high ground, pillars, bridges): bot.vantage(list) -> a step or null.
    const plan = bot.vantage?.(list)
    if (plan) { this.draw = null; return plan }
    // Nobody near yet: an arrow for one of them. It hurts, or he slows down behind his shield and they don't arrive together.
    if (s.volley && list[0].d > (this.draw ? s.volleyKeep : s.volley)) {
      const open = list.filter(f => !f.life?.blocking)
      const t = list.find(f => f.e.id === this.draw?.id) || (s.volleyFar ? open[open.length - 1] : open[0]) || list[0]
      if (this.motion?.id !== t.e.id) this.trackMotion(t.e, tick)
      const shot = this.shoot(t.e, t.d, tick)
      if (shot) return shot
    }
    this.draw = null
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
    // Nobody swinging at anyone for a while (all shielded at the edge of reach): we start it.
    // Several still standing: let them wear each other down; we don't open the fighting.
    const crowd = this.foes().length
    const stale = s.stepIn && crowd <= s.crowd && !hiding && this.waiting != null && tick - this.waiting > BigInt(s.stepIn) && tick - this.lastAttack > BigInt(s.stepIn) && tick - this.lastHurt > BigInt(s.stepIn)
    let swung = false
    // Being hurt throws us up in the air: hitting on the way down does half as much again, and nobody can hurt us yet.
    const rising = this.climbing(tick) || s.fallHit && hurt <= BigInt(s.fallHit) && !bot.onGround() && !bot.falling()
    // (not while another one who hasn't just swung could hit us in the meantime: punishSafe, how long ago he may have swung)
    const swungIn = (f, n) => tick - (this.others.get(String(f.e.id))?.swungAt ?? -1000n) <= BigInt(n)
    const spent = f => s.punish > 0 && swungIn(f, s.punish) && (!s.punishSafe || hurt <= 8n || !list.some(g => g !== f && g.d < 4 && !swungIn(g, s.punishSafe)))
    const backs = close.some(f => spent(f) && tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS) || s.backstab && close.some(f => f.back && tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS)
    const axe = s.axe && !hiding && close.length <= s.openMost && close.some(f => tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS && (this.canBreak(f.e) || (s.axePress && this.isBroken(f.e))))
    if (!rising && !this.landing(tick) && !this.tooRisky(list, tick) && this.worth(close.length > 0 && (open || late || backs || stale || axe), tick) && !(close.length === 1 && this.bait(close[0].e, close[0].d, tick)) && !(s.rhythm > 0 && this.exposed(list, tick)) && tick - this.lastAttack >= BigInt(s.swingGap)) {
      const ready = close.filter(f => tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS && this.canSee(f.e))
        .filter(f => !s.skipShield || !f.life?.blocking || spent(f) || (s.backstab && f.back) || stale || (s.axe && (this.canBreak(f.e) || this.isBroken(f.e))) || (f === near && after <= BigInt(s.riposte))) // who has just swung can't block yet
        .sort((a, b) => (s.backstab && a.back ? -50 : 0) + (a.life?.blocking ? 100 : 0) + a.left - (s.backstab && b.back ? -50 : 0) - (b.life?.blocking ? 100 : 0) - b.left)
      const t = ready[0]
      if (t) {
        this.lastAttack = tick
        t.e.hit = tick
        swung = true
        this.owedTo = undefined
        look = bot.face({ x: t.e.pos.x, y: t.e.pos.y + 1, z: t.e.pos.z })
        this.attack(t.e)
      }
    }
    if (process.env.BOT_DEBUG) console.log(`MANY ${tick} block ${after < 99n ? after : '-'} hurt ${hurt < 99n ? hurt : '-'} ${list.map(f => `${f.d.toFixed(1)}${f.life?.blocking ? 'b' : ''}/${tick - (f.e.hit ?? -1000n) < 99n ? tick - f.e.hit : '-'}`).join(' ')}${swung ? ' SWUNG' : ''}`)
    if (!swung) this.holdReady()
    if (s.backOff && !hiding && tick - this.lastAttack < BigInt(s.backOff) && near.d < s.backFrom && hurt > 3n) {
      const flee = { x: -x, y: 0, z: -z }
      if (bot.safeStep(flee)) return { move: flee, look: s.backRun && !swung ? bot.face({ x: me.x - x, y: me.y, z: me.z - z }) : look, sprint: !!(s.backRun && !swung) }
    }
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
    // The same after a blow of his, as long as nobody else can hit us meanwhile.
    const gone = s.dash && !swung && !hiding && tick - this.lastAttack > 8n && !this.exposed(list, tick) && list.find(f => f.d > SKILLED_REACH && f.d < SKILLED_REACH + 1.3 && !f.life?.blocking && swungIn(f, s.dash) && tick - (f.e.hit ?? -1000n) >= ATTACK_TICKS)
    if (gone) {
      const go = { x: gone.e.pos.x - me.x, y: 0, z: gone.e.pos.z - me.z }
      if (bot.safeStep(go)) return { look: bot.face({ x: gone.e.pos.x, y: gone.e.pos.y + 1, z: gone.e.pos.z }), sprint: true, move: go }
    }
    // They're coming from two sides: back off so both are in front of us again.
    const pair = s.front && list.length > 1 && list[1].d < 6 && list.slice(0, 2).map(f => ({ x: (f.e.pos.x - me.x) / (f.d || 1), z: (f.e.pos.z - me.z) / (f.d || 1) }))
    if (pair && pair[0].x * pair[1].x + pair[0].z * pair[1].z < Math.cos(s.front * Math.PI / 180)) {
      const bx = -(pair[0].x + pair[1].x); const bz = -(pair[0].z + pair[1].z); const l = Math.hypot(bx, bz) || 1
      const dir = { x: bx / l, y: 0, z: bz / l }
      if (bot.safeStep(dir)) return { look, sneak: shield, slow: shield ? SNEAK_SLOW : 1, move: dir }
    }
    // One facing someone else is open from here: go and hit him. And if all just stand off at the edge of reach, step in.
    // (but not while another one has us in front of him: going in shows him our back)
    const prey = s.backstab && !hiding ? list.find(f => f.back && f.d < 7 && !list.some(g => g !== f && !g.back && g.d < 6)) : null
    const goal = prey || near, keep = prey || stale ? 2.4 : s.hold
    const push = Math.max(-1, Math.min(1, goal.d - keep))
    const len = Math.hypot(goal.e.pos.x - me.x, goal.e.pos.z - me.z) || 1
    const dir = { x: (goal.e.pos.x - me.x) / len * push, y: 0, z: (goal.e.pos.z - me.z) / len * push }
    const next = s.lineUp && !prey && list.find(f => f !== near && f.d < 9)
    if (next) {
      // Round the nearest, away from the side the next one is on, until they're in line.
      const ux = (near.e.pos.x - me.x) / len, uz = (near.e.pos.z - me.z) / len
      const side = ux * (next.e.pos.z - me.z) - uz * (next.e.pos.x - me.x), off = Math.max(-1, Math.min(1, side)) * s.lineUp
      const to = { x: dir.x + uz * off, y: 0, z: dir.z - ux * off }
      if (bot.safeStep(to)) { dir.x = to.x; dir.z = to.z }
    }
    const jump = (s.jumpHit && bot.onGround() && near.d < 3.6 && !shield) || (shield && near.d < s.hop2 && bot.onGround() && !bot.lowCeiling?.())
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
  // One mace smash can take all our health, whatever we're doing with the hand: against or with a mace a totem goes
  // in the off hand, a new one as soon as it's used; else the shield.
  readyOffhand () {
    const { inventory } = this
    if (!inventory.offhand) return false
    const off = inventory.nameOf(inventory.offhand[0])
    const find = what => inventory.items.findLastIndex(i => inventory.nameOf(i) === what)
    const totem = find('totem_of_undying')
    if (this.plans('offTotem') && this.duel?.toDeath && (this.maceFoe || find('mace') >= 0 || (this.plans('crystal') && find('end_crystal') >= 0) || (this.plans('cart') && find('tnt_minecart') >= 0)) && (totem >= 0 || off === 'totem_of_undying')) {
      return off !== 'totem_of_undying' && inventory.move({ slot: totem }, { offhand: true, slot: 0 }, 'totem in the off hand')
    }
    const shield = find('shield')
    if (off === 'totem_of_undying' && shield >= 0) return inventory.move({ slot: shield }, { offhand: true, slot: 0 }, 'shield in the off hand')
    return inventory.readyShield?.()
  }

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
  // Lava and fire (tactic hazard, off by default), to finish someone off or to wall off a chaser, plus the
  // counters: water under us, a fire-resistance drink, stepping out of fire. Only inside the walled terrain
  // arena, never on or next to glass, and never near a player who isn't a foe.
  hazard (e, d, tick) {
    const s = this.tactics
    const { bot, inventory } = this
    const world = bot.world()
    const me = bot.position()
    const feetY = me.y - EYE_HEIGHT
    const block = (x, y, z) => world.getBlock(Math.floor(x), Math.floor(y), Math.floor(z))
    const inArena = (p) => p.x >= HAZARD_BOX.x0 && p.x <= HAZARD_BOX.x1 && p.z >= HAZARD_BOX.z0 && p.z <= HAZARD_BOX.z1
    if (!world || !inArena(me)) return null
    const slotOf = (name) => inventory.items.findIndex((i, n) => n < 36 && inventory.nameOf(i) === name)
    // Put a block of something (lava, water, fire) on top of the solid block at p.
    const place = (name, p, why) => {
      const slot = slotOf(name)
      if (slot < 0 || !this.hold(slot)) return null
      const under = { x: Math.floor(p.x), y: Math.floor(p.y) - 1, z: Math.floor(p.z) }
      const b = world.getBlock(under.x, under.y, under.z)
      bot.client.queue('inventory_transaction', { transaction: { legacy: { legacy_request_id: 0 }, transaction_type: 'item_use', actions: [], transaction_data: {
        action_type: 'click_block', trigger_type: 'player_input', block_position: under, face: 1, hotbar_slot: inventory.held, hand: 'main_hand',
        held_item: inventory.heldItem(), player_pos: me, click_pos: { x: 0.5, y: 1, z: 0.5 }, block_runtime_id: world.runtimeIdOf(b), client_prediction: 'success', client_cooldown_state: 'off' } } })
      this.stats[why] = (this.stats[why] || 0) + 1
      this.hazardAt = tick
      if (name !== 'flint_and_steel') this.spilt.push({ ...under, y: under.y + 1, name, at: tick })
      return { look: bot.face({ x: under.x + 0.5, y: under.y + 1, z: under.z + 0.5 }) }
    }
    // Somewhere it's safe to put lava or fire: solid ground, no glass round it, no friend near.
    const safe = (p) => {
      const x = Math.floor(p.x), y = Math.floor(p.y), z = Math.floor(p.z)
      if (!inArena(p) || world.getBlock(x, y - 1, z)?.boundingBox !== 'block') return false
      const here = world.getBlock(x, y, z)?.name || ''
      if (here !== 'air' && !/grass$|fern|flower/.test(here)) return false
      for (let dx = -2; dx <= 2; dx++) for (let dz = -2; dz <= 2; dz++) for (let dy = -2; dy <= 1; dy++) if (/glass/.test(world.getBlock(x + dx, y + dy, z + dz)?.name || '')) return false
      return !bot.players().some(o => !this.isFoe(o) && Math.hypot(o.x - p.x, o.z - p.z) < 8)
    }
    this.spilt ??= []
    // Counters first. Burning or standing in fire: water under us, or a drink, or step out.
    const here = block(me.x, feetY + 0.2, me.z)?.name || ''
    const burning = /lava|fire/.test(here) || this.burning
    if (burning) {
      if (/lava/.test(here) || (this.burning && !this.has('fire'))) {
        if (!this.has('fire')) { const slot = this.potion('fire', false); if (slot >= 0 && d > 3) return this.drink(slot, e, d, tick) }
        if (tick - (this.hazardAt ?? -99n) > 10n && safe({ x: me.x, y: feetY + 0.2, z: me.z }) !== false) { const w = place('water_bucket', { x: me.x, y: feetY + 0.2, z: me.z }, 'doused'); if (w) return w }
      }
      if (/lava|fire/.test(here)) {
        // Out the way we came in, away from them.
        const ax = me.x - e.pos.x, az = me.z - e.pos.z, l = Math.hypot(ax, az) || 1
        return { move: { x: ax / l, y: 0, z: az / l }, sprint: true, jump: bot.onGround() }
      }
    }
    // A foe holding lava or a lighter close by: drink fire resistance while there's room.
    const foe = this.others.get(String(e.id))
    if (/lava_bucket|flint_and_steel/.test(foe?.held || '') && d > 4 && d < 10 && !this.has('fire')) {
      const slot = this.potion('fire', false)
      if (slot >= 0) return this.drink(slot, e, d, tick)
    }
    // Take back what we spilt once it's done its work.
    const old = this.spilt.find(p => tick - p.at > 40n && Math.hypot(p.x + 0.5 - me.x, p.z + 0.5 - me.z) < 4.5)
    if (old) {
      const slot = slotOf('bucket')
      this.spilt = this.spilt.filter(p => p !== old)
      if (slot >= 0 && this.hold(slot)) {
        const b = world.getBlock(old.x, old.y, old.z)
        bot.client.queue('inventory_transaction', { transaction: { legacy: { legacy_request_id: 0 }, transaction_type: 'item_use', actions: [], transaction_data: {
          action_type: 'click_block', trigger_type: 'player_input', block_position: { x: old.x, y: old.y - 1, z: old.z }, face: 1, hotbar_slot: inventory.held, hand: 'main_hand',
          held_item: inventory.heldItem(), player_pos: me, click_pos: { x: 0.5, y: 1, z: 0.5 }, block_runtime_id: world.runtimeIdOf(b), client_prediction: 'success', client_cooldown_state: 'off' } } })
        return { look: bot.face({ x: old.x + 0.5, y: old.y + 0.5, z: old.z + 0.5 }) }
      }
    }
    if (tick - (this.hazardAt ?? -99n) < BigInt(s.hazardRest)) return null
    const fireproof = foe && this.has('fire', foe)
    // Escape: hurt and being run down, lava between us.
    if (this.health <= s.wallAt && d < 5 && d > 1.8 && !fireproof) {
      const gx = (e.pos.x - me.x) / d, gz = (e.pos.z - me.z) / d
      const spot = { x: me.x + gx * 1.5, y: feetY + 0.2, z: me.z + gz * 1.5 }
      if (safe(spot)) { const r = place(slotOf('lava_bucket') >= 0 ? 'lava_bucket' : 'flint_and_steel', spot, 'walls'); if (r) return { ...r, move: { x: -gx, y: 0, z: -gz }, sprint: true } }
    }
    // Finisher: at reach, them low or on the ground, under their feet.
    const theirs = foe ? foe.health + foe.absorption : 20
    if (d < 4.2 && d > 1.5 && !fireproof && (theirs <= s.finishAt || s.finishAt >= 20) && !foe?.blocking) {
      const spot = { x: e.pos.x, y: e.pos.y + 0.2, z: e.pos.z }
      if (safe(spot)) return place(slotOf('lava_bucket') >= 0 ? 'lava_bucket' : 'flint_and_steel', spot, 'finishers')
    }
    return null
  }

  // Before we let several of them get at us: keep away, drinking whenever there's room, until we're ready (prep) or theirs has run out (outrun).
  prepare (tick) {
    const s = this.tactics
    this.running = false
    if (!(s.prep || s.outrun) || this.duel.prepared) return null
    const list = this.foes()
    const near = list[0]
    if (!near) return null
    const began = this.duel.began ??= tick
    const apple = this.absorption <= 0 && this.inventory.items.some(i => this.inventory.nameOf(i) === 'enchanted_golden_apple')
    const want = ['speed', 'strength'].filter(k => !this.has(k) && this.potion(k, false) >= 0)
    const theirs = list.some(f => this.has('regen', f.life) || (s.outrunAll && this.has('strength', f.life)))
    let waiting = s.outrun && tick - began < BigInt(s.outrun) && (theirs || tick - began < 200n)
    const drinking = s.prep && tick - began < BigInt(s.prep) && (want.length || apple)
    // Speed at once; the rest only when the running is over, so that it lasts through the fight.
    const next = waiting && !drinking ? want.filter(k => k === 'speed') : want
    if (this.eating) {
      const e = near.e
      if (this.eating.name.startsWith('potion')) { if (tick <= this.eating.until + 5n) return this.drinkOn(e, tick) } else return this.duelMeal(e, near.d, tick)
    }
    if (waiting && !drinking && s.noFlee && !theirs && list.filter(f => f.life?.held === 'bow' && f.life.using).length >= s.noFlee) waiting = false
    if (!waiting && !drinking) { this.duel.prepared = true; this.stats.prepared = Number(tick - began); return null }
    if (near.d >= s.prepGap) {
      if (next.length) return this.drink(this.potion(next[0], false), near.e, near.d, tick)
      if (apple && !waiting) { const bite = this.duelMeal(near.e, 99, tick); if (bite) return bite }
    }
    if (s.coverRun && this.shielded() && near.d > 4.6) {
      const arrow = this.incoming(tick)
      if (arrow) {
        this.draw = null
        this.holdReady()
        return { look: this.bot.face({ x: arrow.e.pos.x, y: arrow.e.pos.y + 1, z: arrow.e.pos.z }), sneak: true, slow: SNEAK_SLOW }
      }
    }
    const dir = this.wayOut(list)
    if (!dir) return null
    this.running = true
    this.draw = null
    const me = this.bot.position()
    return { look: this.bot.face({ x: me.x + dir.x * 4, y: me.y + 1.6, z: me.z + dir.z * 4 }), move: dir, sprint: true, jump: false }
  }

  // The direction that keeps us furthest from all of them without running into a wall or a corner.
  wayOut (list) {
    const world = this.bot.world()
    const me = this.bot.position()
    const y = Math.floor(me.y + 0.01)
    const solid = (x, z) => [y, y + 1].some(h => world?.getBlock(Math.floor(x), h, Math.floor(z))?.boundingBox === 'block')
    let best = null
    for (let i = 0; i < 24; i++) {
      const a = i * Math.PI / 12
      const dir = { x: Math.cos(a), y: 0, z: Math.sin(a) }
      if (!this.bot.safeStep(dir)) continue
      let room = 0
      while (room < 12 && !solid(me.x + dir.x * (room + 1), me.z + dir.z * (room + 1))) room++
      if (room < 2) continue
      // How near they'd get to us along the way, them coming straight at us just as fast.
      let gap = 99
      for (let t = 1; t <= Math.min(room, 8); t++) for (const f of list) gap = Math.min(gap, Math.hypot(me.x + dir.x * t - f.e.pos.x, me.z + dir.z * t - f.e.pos.z) - t * 0.6)
      const keep = this.lastOut ? (dir.x * this.lastOut.x + dir.z * this.lastOut.z) : 0
      const score = Math.min(gap, 10) + room * 0.5 + keep
      if (!best || score > best.score) best = { score, dir }
    }
    this.lastOut = best?.dir
    return best?.dir || null
  }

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
    const several = this.duel?.names?.length > 1
    if (s.harmPick && several && d <= s.harmMax + 4 && this.potion('harm', true) >= 0) {
      const all = this.foes()
      const near = (a, b) => Math.hypot(a.e.pos.x - b.e.pos.x, a.e.pos.z - b.e.pos.z) < 2
      const worth = f => f.left - (all.some(o => o !== f && near(o, f)) ? 8 : 0)
      const best = all.filter(f => f.d >= 3.5 && f.d <= s.harmMax && this.canSee(f.e) && this.clearSplash(f.e.pos) && this.clearShot(f.e)).sort((a, b) => worth(a) - worth(b))[0]
      if (best) { e = best.e; d = best.d }
    }
    // Both for the one we're after, and only when they can finish him: whatever is done to someone with apples left, he heals.
    let hold = false
    if (s.harmAt && several) {
      const all = this.foes()
      let mark = all.find(f => String(f.e.id) === this.duel.mark)
      if (!mark || (mark.left > s.harmAt && all.some(f => f.left < mark.left - 4))) mark = all.slice().sort((a, b) => a.left - b.left)[0]
      this.duel.mark = mark && String(mark.e.id)
      hold = !mark || mark.left > s.harmAt
      if (!hold && mark.d <= s.harmMax) { e = mark.e; d = mark.d }
    }
    // Throw at them: not so close that we'd get a good part of it ourselves.
    if (d >= 3.5 && d <= Math.max(s.harmMax, s.curseMax) && this.canSee(e) && this.clearSplash(e.pos) && this.clearShot(e)) {
      let slot = -1
      const curse = s.curseFirst && d <= s.curseMax && !this.has('weakness', this.others.get(String(e.id))) && this.potion('weakness', true) >= 0
      if (!hold && !curse && d <= s.harmMax && tick - (this.lastHarm ?? -1000n) >= 12n) {
        slot = this.potion('harm', true)
        if (slot >= 0 && slot < 9) this.lastHarm = tick
      }
      if (slot < 0 && d <= s.curseMax) {
        for (const kind of ['slowness', 'weakness', 'poison']) {
          if (slot >= 0 || this.has(kind, this.others.get(String(e.id))) || tick - (this['last ' + kind] ?? -1000n) < 40n) continue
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

  // Carry on drinking what we've started.
  drinkOn (e, tick) {
    const step = this.eat(tick, true)
    return step && { ...step, slow: USE_SLOW, look: this.bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z }) }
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
    const at = bot.position()
    const pace = c.at ? Math.hypot(at.x - c.at.x, at.z - c.at.z) : 0
    c.at = { x: at.x, z: at.z }
    if (d < c.best - 1) { c.best = d; c.since = tick }
    const stuck = tick - c.since > BigInt(s.back)
    // Running from us, or busy with their bow: no reason to wait behind the shield.
    const mine = bot.position()
    const going = this.motion?.id === e.id ? (this.motion.x * (e.pos.x - mine.x) + this.motion.z * (e.pos.z - mine.z)) / (d || 1) : 0
    // Only someone who shoots: backing off with a sword is how two of them draw us in (1v2 for real: 1 of 5 with this for everyone, 4 of 6 without).
    if (bow && foe.using) this.archer = { id: e.id, at: tick }
    const hound = s.hound && this.archer?.id === e.id && tick - this.archer.at < 200n
    // (steady: someone swinging at us is no runaway: it's our own hit or shield that throws him back)
    const fights = s.steady && !bow && (tick - (foe?.swungAt ?? -1000n) <= 30n || tick - (e.hit ?? -1000n) <= 15n || tick - (this.blockedAt ?? -1000n) <= 15n)
    const prey = hound && !fights && !foe?.blocking && (going > 0.12 || (bow && foe.using))
    // Just out of reach and not getting closer: an arrow in the back.
    const back = stuck && s.back < 1000 && going > 0.12 && d > SKILLED_REACH + 0.2
    if (prey && d < 4.5 && !back) {
      const look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
      this.draw = null
      this.holdReady()
      if (d <= SKILLED_REACH && tick - (e.hit ?? -1000n) >= ATTACK_TICKS && tick - this.lastAttack >= SWING_TICKS && this.canSee(e)) {
        this.lastAttack = tick
        e.hit = tick
        this.attack(e)
      }
      const at = { x: e.pos.x + this.motion.x * 3, y: e.pos.y, z: e.pos.z + this.motion.z * 3 }
      const step = this.charge({ ...e, pos: at }, look, true)
      if (step) return { ...step, jump: step.jump || (d > 3 && bot.onGround() && !bot.lowCeiling?.()) }
    }
    const coming = hound && tick <= (c.lands ?? -1n) // they may have put the bow away, but the arrow is on its way
    if ((d < 4.5 && !back) || (!bow && !stuck && !prey && !coming)) { if (d < 4.5) this.chasing = null; c.drawn = null; this.draw = null; return null }
    // When their arrow can be here: from nearly drawn until it has had time to fly.
    if (bow && foe.using) c.drawn = c.began = foe.since
    else if (c.drawn) { if (tick - c.drawn >= 8n) c.lands = tick + this.flight(d) + (hound ? 3n : 2n); c.drawn = null }
    const drawn = c.drawn ? Number(tick - c.drawn) : -1
    // An arrow takes its time to fly: the further off, the later we need the shield.
    const from = s.upAt + (s.airCover ? Math.floor(d / ARROW_SPEED) : 0)
    if (this.blockedAt > (c.began ?? tick)) c.lands = -1n // that was it
    const due = (drawn >= from && drawn <= from + s.upMax) || tick <= (c.lands ?? -1n)
    const look = bot.face({ x: e.pos.x, y: e.pos.y + 1, z: e.pos.z })
    // Their arrow would be here before ours is away and the shield up again: let ours go.
    if (hound && this.draw && drawn >= 0 && 20 - Number(tick - this.draw.at) + 8 > 20 - drawn + d / ARROW_SPEED) this.draw = null
    const late = hound && !this.draw && drawn >= 0
    if (due && d >= s.coverFrom && this.shielded() && !this.draw) {
      this.stats.covers = (this.stats.covers || 0) + 1
      this.holdReady()
      const step = this.charge(e, look)
      // Leap into it: sneaking costs hardly any speed in the air, and the shield is up before we land.
      if (s.airCover && !c.leapt && d > s.airCover && bot.onGround() && !bot.lowCeiling?.() && step) { c.leapt = true; return { ...step, look, sprint: true, jump: true } }
      c.leapt = true
      return { look, move: step?.move, jump: step?.jump, sneak: true, slow: SNEAK_SLOW }
    }
    c.leapt = false
    // We don't get any closer: an arrow in the back then.
    if (stuck && !late && s.back < 1000) {
      const shots = this.stats.shots
      const shot = this.shoot(e, d, tick, back)
      if (this.stats.shots !== shots) { c.since = tick; c.best = d }
      if (shot) return shot
    }
    this.draw = null
    this.holdReady()
    const m = this.motion?.id === e.id ? this.motion : { x: 0, z: 0 }
    const ahead = Math.min(s.lead, d)
    let to = { x: e.pos.x + m.x * ahead, y: e.pos.y, z: e.pos.z + m.z * ahead }
    if (s.sidestep && (drawn >= 0 || due)) {
      const me = bot.position()
      const side = (tick / BigInt(s.swerve)) % 2n ? s.sidestep : -s.sidestep
      to = { x: to.x - (to.z - me.z) * side, y: to.y, z: to.z + (to.x - me.x) * side }
    }
    const step = (this.canSee(e) && this.charge({ ...e, pos: to }, look, true)) || this.travel(`mob ${e.id}`, e.pos, tick)
    if (!step) return null
    return { ...step, look, sprint: true, jump: step.jump || (!!s.hop && bot.onGround() && d > 5 && !bot.lowCeiling?.() && (!hound || (pace > 0.2 && (drawn < 0 || from - drawn > 11)))) }
  }

  // Ticks until an arrow let go this far off is here. On the real server later than its speed says, more so from far (landsLate).
  flight (d) {
    const late = this.tactics.landsLate || 0
    return BigInt(Math.ceil(d / ARROW_SPEED * (late ? 1.5 : 1)) + late)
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
    if (!this.coverFrom || tick - this.coverFrom > BigInt(s.coverFor) || (this.loosed !== undefined && tick - this.loosed > this.flight(d))) return null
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
    const plain = s.bravePlain && this.duel?.names?.length > 1 && this.health + this.absorption <= s.bravePlain
    if (!this.eating && !((this.health <= s.eatAt && d >= s.eatGap) || first || brave || plain)) return null
    if (tick < this.nextRescue || (!this.eating && !this.inventory.healingFood())) return null
    if (this.eating && !s.brave && !(s.bail && this.health + this.absorption <= s.bailLife) && d < 3.2 && tick - this.eating.began < 22n) { this.eating = null; this.nextRescue = tick + 40n; return null } // caught: fight on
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
    const s = this.mixed(tick)
    const back = this.duel && s.counter && !this.pressing && this.counter(e, d, target, look, tick)
    if (back) return back
    // Don't swing at a raised shield, unless they hide behind it for long.
    if (this.duel && s.respect && this.others.get(String(e.id))?.blocking) this.hiding = (this.hiding || 0) + 1
    else this.hiding = 0
    // One more hit finishes them: no more holding back.
    const foe = this.duel && this.others.get(String(e.id))
    const finish = this.pressing || foe && foe.health + foe.absorption <= s.finish
    const wall = !finish && this.hiding > 0 && this.hiding < s.respect
    const air = !bot.onGround()
    const since = tick - this.lastHurt // they can hurt us again ten ticks after a hit
    const lull = target && ready >= ATTACK_TICKS && this.bait(target.e, d, tick)
    const gap = target && this.duel && this.spentSwing(target.e, tick)
    if (lull) {
      this.holdReady()
      const me = bot.position(), far = Math.max(-1, Math.min(1, (d - s.near) * 1.5)), to = { x: (e.pos.x - me.x) / (d || 1) * far, y: 0, z: (e.pos.z - me.z) / (d || 1) * far }
      return { look, sneak: true, slow: SNEAK_SLOW, move: bot.safeStep(to) ? to : undefined }
    }
    if (target && (!wall || gap) && ready >= ATTACK_TICKS && tick - this.lastAttack >= SWING_TICKS && this.canSee(target.e) &&
      // On the way down it's a critical. On the way up, wait a moment at most.
      (!air || gap || bot.falling() || Number(tick - this.jumpedAt) >= 7 - s.wait)) {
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

  // An axe (in the hotbar) for a shield that's up and that we haven't just broken.
  axeSlot () { return this.inventory.items.findIndex((i, n) => n > 0 && n < 9 && /_axe$/.test(this.inventory.nameOf(i) || '')) }
  canBreak (e) {
    if (!this.tactics.axe || !this.duel || !this.others.get(String(e.id))?.blocking || this.isBroken(e)) return false
    return this.axeSlot() > 0
  }

  isBroken (e) { this.broken ??= new Map(); return this.bot.tick() - (this.broken.get(String(e.id)) ?? -1000n) < 90n }

  attack (e) {
    this.stats.hits++
    if (process.env.BOT_DEBUG && this.duel) this.bot.log(`swing at ${e.type}, ${this.distanceTo(e).toFixed(2)} away, ${this.bot.onGround() ? "on the ground" : this.bot.falling() ? "falling" : "rising"}`)
    this.lastTarget = String(e.id)
    const { client } = this.bot
    if (this.canBreak(e)) {
      this.inventory.hold(this.axeSlot())
      this.broken.set(String(e.id), this.bot.tick())
      e.hit = this.bot.tick() - ATTACK_TICKS + 4n // a blocked hit leaves no time they can't be hurt: the sword follows at once
      this.count('axe')
    } else this.inventory.holdWeapon()
    this.hitWith(e)
    this.holdReady()
  }

  // Their shield is up and so is ours: let them swing first. Never the same wait twice, so two who wait don't fall into step.
  bait (e, d, tick) {
    const n = this.tactics.bait
    if (!n || !this.duel || !this.shielded()) return false
    const o = this.others.get(String(e.id))
    if (!o?.blocking || this.canBreak(e) || this.isBroken(e) || this.spentSwing(e, tick)) { this.baited = null; return false }
    const b = this.baited
    if (b?.id !== e.id || tick - b.seen > 12n || this.lastAttack > b.seen) this.baited = { id: e.id, till: tick + BigInt(Math.floor(Math.random() * (n + 1))), seen: tick }
    this.baited.seen = tick
    return tick < this.baited.till
  }

  // They have just swung, so their shield is down for a moment.
  spentSwing (e, tick) {
    const ago = tick - (this.others.get(String(e.id))?.swungAt ?? -1000n)
    return this.tactics.bait > 0 && ago >= 0n && ago <= BigInt(this.tactics.baitFor)
  }

  // The blow itself, with whatever is in hand.
  hitWith (e) {
    const { client } = this.bot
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
    if (bot.busy() || tick < this.leaveItems || !bot.pathfinder()) { this.errand = null; return null }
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

// The fighting parts kept in combat.js. A name used twice would quietly replace the other one, so that stops us here.
for (const part of require('./combat')) {
  for (const name of Object.keys(part)) if (name in Survival.prototype) throw new Error(`${name} is in Survival twice`)
  Object.assign(Survival.prototype, part)
}
module.exports = { Survival, TACTICS }
