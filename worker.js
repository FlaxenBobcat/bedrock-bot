// Gathers resources and makes gear: finds blocks, digs to them, picks up what
// drops, and crafts and smelts its way up from bare hands.
//
// Jobs are generators. Each tick the bot asks for the next step, so a job reads
// top to bottom and simply pauses while the bot fights or eats.

const fs = require('fs')
const path = require('path')
const { Tunneller, isWater, STEP: WALK } = require('./router')
const { NATURAL, FILLER } = require('./world')
const { Failure, EYE_HEIGHT, REACH, PLACE_SLOT, Planner, GROUPS, PICKS, ALIASES: NAMES } = require('./planner')

const TOOL_SLOTS = { pickaxe: 2, axe: 3, shovel: 4 }

// What !mine digs for (the raw material), and the words people use.
const SOURCES = Object.fromEntries(['log', 'rock', 'fuel', 'raw_iron', 'raw_gold', 'raw_copper', 'diamond', 'redstone', 'lapis_lazuli', 'emerald', 'sand', 'dirt'].map(n => [n, true]))
const ALIASES = { wood: 'log', logs: 'log', cobble: 'rock', cobblestone: 'rock', stone: 'rock', coal: 'fuel', iron: 'raw_iron', gold: 'raw_gold', diamonds: 'diamond', lapis: 'lapis_lazuli', copper: 'raw_copper' }

const STAND_BACK = 'Stand back, I am'

function giveOrder (args, known) {
  const name = (n) => args.slice(0, n).join('_').toLowerCase()
  let words = args.length
  while (words > 1 && !known(name(words))) words--
  const [count, ...to] = args.slice(words)
  return { what: name(words) || 'gear', count: Math.floor(Number(count)) || 64, to: to.join(' ') || null }
}

// Blocks that a click opens or uses.
const OPENS = /crafting_table|furnace|smoker|chest|barrel|door|gate|anvil|_table$|hopper|dispenser|dropper|bed$|lever|button|stonecutter|loom|shulker/

class Worker {
  // bot: { client, log, say, data, world, survival, position(), feet(), walkTo(), face(), onGround(), tick() }
  constructor (bot) {
    this.bot = bot
    this.inv = bot.survival.inventory
    this.planner = new Planner(bot.data)
    this.young = new Set() // baby animals, by unique id
    this.shorn = new Set() // sheep without their wool, by runtime id
    this.trouble = new Map() // what we're after -> trips that came to nothing
    this.job = null
    this.status = ''
    this.skip = new Map() // blocks that couldn't be reached -> tick to try again
    // Servers either time digs themselves, or leave it to the player to say when
    // a block is broken. They tell us which when we join.
    this.serverTimed = true
    bot.client.on('start_game', (p) => { this.serverTimed = p.server_authoritative_block_breaking !== false })
    this.tunneller = new Tunneller(bot.world, (b) => this.digTicks(b, this.bestTool(b)))
    if (process.env.BOT_DEBUG) {
      bot.client.on('update_block', (p) => {
        if (this.digging && p.layer === 0 && ['x', 'y', 'z'].every(a => p.position[a] === this.digging[a])) bot.log(`server says ${p.position.x},${p.position.y},${p.position.z} is now ${bot.world.nameOfRuntime(p.block_runtime_id)}, ${bot.tick() - this.digging.tick} ticks after we started`)
      })
      bot.client.on('level_event', (p) => { if (/break|crack/.test(String(p.event))) bot.log(`event ${p.event} data ${p.data}`) })
    }
    const wool = (id, p) => {
      const flags = p.metadata?.find(m => m.key === 'flags')?.value
      if (flags) this.shorn[flags.sheared ? 'add' : 'delete'](String(id))
    }
    bot.client.on('add_entity', (p) => wool(p.runtime_id, p))
    bot.client.on('set_entity_data', (p) => wool(p.runtime_entity_id, p))
    // Animals that belong to someone: tamed, named, on a lead or saddled.
    this.owned = new Set()
    const owner = (id, p) => {
      const flags = p.metadata?.find(m => m.key === 'flags')?.value
      const name = p.metadata?.find(m => m.key === 'nametag')?.value
      if (name || flags?.tamed || flags?.leashed || flags?.saddled) this.owned.add(String(id))
    }
    bot.client.on('add_entity', (p) => owner(p.runtime_id, p))
    bot.client.on('set_entity_data', (p) => owner(p.runtime_entity_id, p))
    bot.client.on('crafting_data', (p) => this.planner.learn(p, this.inv.names))
    bot.client.on('set_time', (p) => { this.time = ((p.time % 24000) + 24000) % 24000; this.timeAt = Date.now() })
    bot.client.on('start_game', (p) => { if (p.day_cycle_stop_time > 0) { this.time = p.day_cycle_stop_time % 24000; this.timeAt = Date.now() } })
    bot.client.on('add_entity', (p) => {
      if (p.metadata?.some(m => m.key === 'flags' && m.value?.baby)) this.young.add(String(p.unique_id))
    })
  }

  // ---- Running jobs ----
  get active () { return !!this.job }

  // quiet: a small errand. Only its failure is worth announcing.
  start (label, make, quiet = false) {
    this.closeJob()
    this.quiet = quiet
    this.label = label
    this.again = make
    this.began = Date.now()
    this.skip.clear()
    this.job = make()
  }

  stop () {
    this.closeJob()
    this.status = ''
    this.inv.closeScreen()
  }

  closeJob () {
    const job = this.job
    this.job = null
    this.farmed = null
    job?.return()
  }

  // After dying everything has changed: begin the job again from the top.
  died (where) {
    if (!this.job) return
    const carrying = this.inv.items.some(i => i.network_id)
    const lost = carrying ? { x: Math.floor(where.x), y: Math.floor(where.y - EYE_HEIGHT), z: Math.floor(where.z) } : null
    this.table = null
    this.closeJob()
    this.job = (function * () {
      yield * this.until(() => this.bot.survival.health > 0, 200)
      yield * this.wait(20)
      // With "keep inventory" on there's nothing to go back for.
      if (lost && !this.inv.items.some(i => i.network_id)) yield * this.recover(lost)
      yield * this.again()
    }.bind(this))()
  }

  // Fetch what we dropped when we died. It vanishes after five minutes.
  * recover (p) {
    this.say(`Going back for my things at ${p.x}, ${p.y}, ${p.z}`)
    const near = (x, y, z) => Math.hypot(x - p.x, z - p.z) <= 3 && Math.abs(y - p.y) <= 4
    if (yield * this.travel(near, this.estimateTo(p), 3)) yield * this.collect(null, 9)
  }

  step () {
    if (!this.job) this.idle()
    if (!this.job) return null
    try {
      const r = this.job.next()
      if (!r.done) return r.value || {}
      const s = Math.round((Date.now() - this.began) / 1000)
      if (!this.quiet) this.bot.say(`Done: ${this.label} (${s >= 60 ? `${Math.floor(s / 60)}m ` : ''}${s % 60}s).`)
    } catch (e) {
      if (!(e instanceof Failure)) this.bot.log(`Job error: ${e.stack}`)
      this.bot.say(`I had to give up on ${this.label}: ${e.message}`)
    }
    this.stop()
    return {}
  }

  say (status) {
    if (status === this.status) return
    this.status = status
    this.bot.log(`Job: ${status}`)
  }

  * wait (ticks) { for (let i = 0; i < ticks; i++) yield {} }

  // Wait for something to become true. Returns whether it did.
  * until (test, ticks) {
    for (let i = 0; i < ticks; i++) {
      if (test()) return true
      yield {}
    }
    return !!test()
  }

  // ---- What we have ----
  matcher (what) {
    if (what === null) return () => true // anything at all
    if (typeof what === 'function') return what
    const re = GROUPS[what]
    return re ? (n) => re.test(n) : (n) => n === what
  }

  count (what) {
    const is = this.matcher(what)
    return this.inv.items.reduce((t, i) => t + (i.network_id && is(this.inv.nameOf(i)) ? i.count : 0), 0)
  }

  slotOf (what) {
    const is = this.matcher(what)
    return this.inv.items.findIndex(i => i.network_id && is(this.inv.nameOf(i)))
  }

  pickLevel () {
    return Math.max(0, ...this.inv.items.map(i => PICKS[/^(\w+)_pickaxe$/.exec(this.inv.nameOf(i))?.[1]] || 0))
  }

  owns (name) { return this.count(name) > 0 || this.inv.armour.some(i => this.inv.nameOf(i) === name) }

  // ---- Digging ----
  // Ticks to break a block with an item (or a bare hand).
  digTicks (block, item) {
    const info = this.bot.data.blocksByName[block.name]
    if (!info || info.hardness == null || info.hardness < 0) return Infinity
    if (info.hardness === 0) return 1
    const id = item ? this.bot.data.itemsByName[this.inv.nameOf(item)]?.id : undefined
    const speed = this.bot.data.materials[info.material]?.[id] || 1
    const harvest = !info.harvestTools || info.harvestTools[id]
    return Math.ceil(info.hardness * (harvest ? 30 : 100) / speed)
  }

  bestTool (block) {
    let best = null
    let ticks = this.digTicks(block, null)
    for (const item of this.inv.items) {
      if (!item.network_id || !/_(pickaxe|axe|shovel)$/.test(this.inv.nameOf(item))) continue
      const t = this.digTicks(block, item)
      if (t < ticks) { best = item; ticks = t }
    }
    return best
  }

  // Put an item in the hand, moving it into the hotbar first if needed. Our
  // record can be out of date, so check, and ask the server again if it was.
  * hold (slot, hotbar) {
    const name = this.inv.nameOf(this.inv.items[slot])
    for (let i = 0; i < 4; i++) {
      if (slot >= 0 && slot < 9) {
        if (this.inv.held !== slot) { this.inv.hold(slot); yield {} }
        return true
      }
      const is = (item) => this.inv.nameOf(item) === name
      if (slot >= 9) {
        // With the inventory open, as a player would: moves are often refused otherwise.
        let opened = false
        this.inv.withScreen(() => { opened = true })
        yield * this.until(() => opened, 30)
        const there = this.inv.items[hotbar]
        const source = this.slotInfo({ slot })
        const destination = this.slotInfo({ slot: hotbar })
        const a = this.inv.items[slot]
        if (yield * this.ask([there.network_id
          ? { type_id: 'swap', legacy_type_id: 2, source, destination }
          : { type_id: 'place', legacy_type_id: 1, count: a.count, source, destination }], `${name} to the hotbar`, a)) {
          // The answer gives counts and ids; we know which item went where.
          const ids = [this.inv.items[hotbar].stack_id, this.inv.items[slot].stack_id]
          this.inv.items[hotbar] = { ...a, has_stack_id: true, stack_id: ids[0] }
          this.inv.items[slot] = there.network_id ? { ...there, has_stack_id: true, stack_id: ids[1] } : there
        }
        this.inv.closeScreen()
      }
      if (is(this.inv.items[hotbar])) { slot = hotbar; continue }
      this.inv.refresh()
      yield * this.wait(22)
      slot = this.inv.items.findIndex(is)
    }
    return false
  }

  distance (p) {
    const me = this.bot.position()
    return Math.hypot(p.x + 0.5 - me.x, p.y + 0.5 - me.y, p.z + 0.5 - me.z)
  }

  isSolid (p) {
    const b = this.bot.world.getBlock(p.x, p.y, p.z)
    return !!b && b.boundingBox === 'block'
  }

  // Break one block. Returns whether it's gone.
  * dig (p) {
    let kind = null
    const gone = () => { const b = this.bot.world.getBlock(p.x, p.y, p.z); return !b || b.name !== kind }
    for (let attempt = 0; attempt < 4; attempt++) {
      const block = this.bot.world.getBlock(p.x, p.y, p.z)
      kind ??= block?.name
      if (!block || block.name === 'air' || block.name !== kind) return true
      if (this.distance(p) > REACH + 1.2) return false
      const tool = this.bestTool(block)
      if (tool) {
        const kind = /_(pickaxe|axe|shovel)$/.exec(this.inv.nameOf(tool))[1]
        yield * this.hold(this.inv.items.indexOf(tool), TOOL_SLOTS[kind])
      }
      yield * this.until(() => this.bot.onGround(), 15)
      let ticks = this.digTicks(block, tool ? this.inv.heldItem() : null)
      if (ticks === Infinity) return false
      const me = this.bot.position()
      if (isWater(this.bot.world.getBlock(Math.floor(me.x), Math.floor(me.y), Math.floor(me.z)))) ticks *= 5
      if (!this.bot.onGround()) ticks *= 5
      ticks += attempt * 4 // the server counts a little differently now and then
      const face = this.faceOf(p)
      const look = this.bot.face({ x: p.x + 0.5, y: p.y + 0.5, z: p.z + 0.5 })
      const act = (action) => ({ action, position: { x: p.x, y: p.y, z: p.z }, face })
      this.digging = { ...p, tick: this.bot.tick() }
      ticks += Number(process.env.DIG_SLACK || 0)
      yield { look, actions: [act('start_break')] }
      for (let i = 1; i < ticks; i++) yield { look, actions: this.serverTimed ? [act('continue_break')] : undefined }
      if (this.serverTimed) yield { look, actions: [act('predict_break')] }
      else {
        this.breakBlock(p, face, block)
        // Carry on as if it's gone; the server puts it back if it disagrees.
        // Straight away, or this could wipe out gravel that has just fallen in.
        this.bot.world.setAir(p.x, p.y, p.z)
        yield { look, actions: [act('stop_break')] }
      }
      if (this.serverTimed) this.bot.world.setAir(p.x, p.y, p.z)
      this.dug = (this.dug || 0) + 1
      for (let i = 0; i < (attempt ? 8 : 1); i++) yield { look }
      if (process.env.BOT_DEBUG) this.bot.log(`dig ${block.name} ${p.x},${p.y},${p.z} with ${this.inv.nameOf(this.inv.heldItem()) || 'hand'}: ${ticks} ticks, try ${attempt + 1}, ${gone() ? 'ok' : 'REFUSED'}`)
      if (gone()) return true
    }
    return gone()
  }

  // Which side of a block faces us: 0 bottom, 1 top, 2 -z, 3 +z, 4 -x, 5 +x.
  faceOf (p) {
    const me = this.bot.position()
    const d = [me.x - p.x - 0.5, me.y - p.y - 0.5, me.z - p.z - 0.5]
    const axis = d.map(Math.abs).indexOf(Math.max(...d.map(Math.abs)))
    return [[4, 5], [0, 1], [2, 3]][axis][d[axis] > 0 ? 1 : 0]
  }

  // ---- Getting around ----
  // Go to wherever isGoal accepts, digging and building if that's quicker.
  // The planning and walking are in router.js and mover.js.
  // maxMs: how long to think about each route; little for small errands.
  * travel (isGoal, estimate, tries = 4, maxMs) {
    const mover = this.bot.mover()
    for (let i = 0; i < tries; i++) {
      mover.stop()
      mover.go(isGoal, estimate, { placePenalty: 20, ...(maxMs && { maxMs }) })
      while (mover.state === 'going') yield mover.step() || {}
      if (mover.state === 'arrived') return true
      // In a tree there may be no way on until we're down.
      if (!(yield * this.climbDown())) return false
    }
    return false
  }

  // For mover.js: what we can build with, taking it in hand and putting it down.
  builder () {
    const { inv, bot } = this
    const is = (i) => i.network_id && FILLER.test(inv.nameOf(i))
    return {
      blocks: () => inv.items.reduce((n, i) => n + (is(i) ? i.count : 0), 0),
      holdBlock: function * () {
        if (is(inv.items[inv.held])) return true
        const slot = inv.items.findIndex(is)
        return slot >= 0 && (yield * this.hold(slot, PLACE_SLOT))
      }.bind(this),
      use: ([x, y, z]) => {
        const me = bot.position()
        const side = Math.abs(me.x - x - 0.5) > Math.abs(me.z - z - 0.5) ? (me.x > x + 0.5 ? 5 : 4) : (me.z > z + 0.5 ? 3 : 2)
        if (process.env.BOT_TRACE) console.log(`USE ${bot.tick()} ${x},${y},${z} side ${side}`)
        this.useItem('click_block', { x, y, z }, side, inv.heldItem(), bot.world.getBlock(x, y, z), { x: 0.5, y: 0.5, z: 0.5 })
      },
      put: ([x, y, z], side) => {
        if (process.env.BOT_TRACE) console.log(`PUT ${bot.tick()} on ${x},${y},${z} side ${side} held ${inv.held} ${inv.nameOf(inv.heldItem())}x${inv.heldItem()?.count} is ${bot.world.getBlock(x, y, z)?.name}`)
        this.useItem('click_block', { x, y, z }, side, inv.heldItem(), bot.world.getBlock(x, y, z),
        { x: side === 4 ? 0 : side === 5 ? 1 : 0.5, y: side === 1 ? 1 : 0.5, z: side === 2 ? 0 : side === 3 ? 1 : 0.5 })
      }
    }
  }

  // Up in a tree the planner sees nowhere to go: it won't stand on leaves. Take
  // out the block under us and drop. Returns whether we got lower.
  * climbDown () {
    const f = this.bot.feet()
    const { world } = this.bot
    const under = world.info(f.x, f.y - 1, f.z)
    if (!under || !/leaves|_log$/.test(under.name)) return false
    let y = f.y - 2
    while (y > f.y - 12 && world.info(f.x, y, f.z)?.boundingBox === 'empty' && !isWater(world.info(f.x, y, f.z))) y--
    if (f.y - 2 - y > 2 + this.bot.survival.health / 3 || /lava|fire|cactus|magma/.test(world.info(f.x, y, f.z)?.name || 'lava')) return false
    // Over its middle, or we'd catch on the blocks beside it.
    for (let i = 0; i < 15 && Math.hypot(f.x + 0.5 - this.bot.position().x, f.z + 0.5 - this.bot.position().z) > 0.15; i++) yield this.bot.walkTo(f, f)
    if (!(yield * this.dig({ x: f.x, y: f.y - 1, z: f.z }))) return false
    yield * this.until(() => this.bot.onGround() && this.bot.feet().y < f.y, 40)
    return this.bot.feet().y < f.y
  }

  // Dig towards someone until we're close, aiming again as they move.
  * catchUp (where) {
    let misses = 0
    for (let i = 0; i < 40; i++) {
      const w = where()
      if (!w) return
      const p = { x: Math.floor(w.x), y: Math.floor(w.y - EYE_HEIGHT + 0.05), z: Math.floor(w.z) }
      const f = this.bot.feet()
      if (Math.hypot(f.x - p.x, f.z - p.z) <= 4 && Math.abs(f.y - p.y) <= 2) return
      this.say('Digging a way through')
      if (!(yield * this.travel((x, y, z) => Math.hypot(x - p.x, z - p.z) <= 3 && Math.abs(y - p.y) <= 1, this.estimateTo(p), 2))) {
        // A slip on the way isn't the end of it: look again from here.
        if (++misses > 6) return
        yield * this.wait(20)
      }
    }
  }

  estimateTo (p) {
    return (x, y, z) => {
      const dx = Math.abs(x - p.x)
      const dz = Math.abs(z - p.z)
      return (Math.max(dx, dz) + 0.4 * Math.min(dx, dz) + Math.abs(y - p.y)) * WALK
    }
  }

  // Walk over nearby drops of one kind.
  * collect (what, range = 7) {
    const is = this.matcher(what)
    const t = this.bot.tick()
    const lost = this.lost ??= new Map() // drops we couldn't get to -> tick to try again
    const missed = { has: (k) => (lost.get(k) ?? -1n) > t, add: (k) => lost.set(k, t + 400n) }
    for (let i = 0; i < 12; i++) {
      const me = this.bot.position()
      let best = null
      for (const [k, e] of this.bot.survival.entities) {
        if (e.type !== 'item' || missed.has(k) || !is(this.inv.nameOf(e.item))) continue
        const d = Math.hypot(e.pos.x - me.x, e.pos.y - me.y + EYE_HEIGHT, e.pos.z - me.z)
        if (d <= range && (!best || d < best.d)) best = { k, e, d }
      }
      if (!best) return
      const p = { x: Math.floor(best.e.pos.x), y: Math.floor(best.e.pos.y + 0.1), z: Math.floor(best.e.pos.z) }
      // Things lie about for half a second before they can be picked up, and only
      // from within a block or so: step right onto them if that's not enough.
      const gone = () => !this.bot.survival.entities.has(best.k)
      const close = (x, y, z) => Math.abs(x - p.x) + Math.abs(z - p.z) <= 1 && Math.abs(y - p.y) <= 1
      const f = this.bot.feet()
      if (!close(f.x, f.y, f.z) && !(yield * this.travel(close, this.estimateTo(p), 1, 250))) {
        // Up on the leaves, as logs often are: take those away and it falls.
        const under = { ...p, y: p.y - 1 }
        const name = this.bot.world.info(under.x, under.y, under.z)?.name || ''
        if (/leaves/.test(name) && this.distance(under) <= REACH && (yield * this.dig(under))) yield * this.wait(10)
        else missed.add(best.k)
        continue
      }
      if (yield * this.until(gone, 14)) continue
      yield * this.travel((x, y, z) => x === p.x && z === p.z && Math.abs(y - p.y) <= 1, this.estimateTo(p), 1, 250)
      if (!(yield * this.until(gone, 14))) missed.add(best.k)
    }
  }

  // Dig for a raw material until we hold enough of it.
  * mine (what, count) { yield * this.obtain(what, count) }

  // Make room by throwing away the biggest pile of something common. Never what
  // we're after, nor anything that took work to get.
  * dropJunk (wanted = new Set()) {
    const tests = [...wanted].map(w => this.matcher(w))
    const name = (i) => this.inv.nameOf(i)
    const find = (re) => {
      let best = -1
      this.inv.items.forEach((i, slot) => { if (i.network_id && re.test(name(i)) && !tests.some(is => is(name(i))) && (best < 0 || i.count > this.inv.items[best].count)) best = slot })
      return best
    }
    let slot = find(/^(dirt|gravel|diorite|andesite|granite|tuff|sandstone|red_sandstone|calcite|netherrack|leaf_litter|\w+_sapling|\w+_terracotta|hardened_clay|rotten_flesh|flint|poisonous_potato|snowball|clay_ball|\w+_leaves|azalea)$/)
    if (slot < 0) slot = find(/^(sand|red_sand|cobbled_deepslate|wheat_seeds|beetroot_seeds|spider_eye|dandelion|poppy)$/)
    if (slot < 0) { // stone is useful, but one stack is plenty
      const stones = this.inv.items.flatMap((i, n) => /^(cobblestone|cobbled_deepslate)$/.test(name(i)) ? [n] : [])
      if (stones.length > 1 && !tests.some(is => is('cobblestone'))) slot = stones[1]
    }
    if (slot < 0) {
      if (this.freeSlots()) return
      throw Object.assign(new Failure('my inventory is full'), { full: true })
    }
    const item = this.inv.items[slot]
    let opened = !!this.inv.screen
    if (!opened) { this.inv.withScreen(() => { opened = true }); yield * this.until(() => opened, 30) }
    yield * this.ask([{ type_id: 'drop', legacy_type_id: 3, count: item.count, source: this.slotInfo({ slot }), randomly: false }], `dropped ${name(item)}`)
    this.inv.closeScreen()
  }

  // Slots holding gear we don't need: any armour in the bag, and weapons and
  // pickaxes (iron or better) that aren't our best.
  spareGear () {
    const slots = []
    for (const kind of ['sword', 'pickaxe']) {
      const all = this.inv.items.map((i, slot) => ({ slot, level: PICKS[new RegExp(`^(\\w+)_${kind}$`).exec(this.inv.nameOf(i))?.[1]] || 0 }))
        .filter(i => i.level).sort((a, b) => b.level - a.level)
      slots.push(...all.slice(1).filter(i => i.level >= 3).map(i => i.slot))
    }
    this.inv.items.forEach((i, slot) => { if (/_(helmet|chestplate|leggings|boots)$/.test(this.inv.nameOf(i))) slots.push(slot) })
    return slots
  }

  // Throw things to a player.
  * give (what, count, where) {
    if (what !== 'gear') what = this.count(what) ? what : this.planner.tokenFor(what) || what
    const is = this.matcher(what)
    const slots = what === 'gear' ? this.spareGear() : this.inv.items.flatMap((i, slot) => i.network_id && is(this.inv.nameOf(i)) ? [slot] : [])
    if (!slots.length) return this.bot.say(what === 'gear' ? 'I have no spare gear.' : `I have no ${what.replace(/_/g, ' ')}.`)
    if (!where()) return this.bot.say("I can't find you.")
    yield * this.catchUp(where) // they may be a long way off, and moving
    const at = where()
    if (!at || this.distance(at) > 10) return this.bot.say("I couldn't get to you.")
    const p = { x: Math.floor(at.x), y: Math.floor(at.y - EYE_HEIGHT + 0.05), z: Math.floor(at.z) }
    yield * this.travel((x, y, z) => { const d = Math.hypot(x - p.x, z - p.z); return d >= 1.4 && d <= 3 && Math.abs(y - p.y) <= 1 }, this.estimateTo(p), 2)
    // Other bots hear this and make room, or they'd catch it instead.
    this.bot.announce(`${STAND_BACK} ${this.label}`)
    yield * this.wait(50)
    const given = []
    for (const slot of slots) {
      const item = this.inv.items[slot]
      const name = this.inv.nameOf(item).replace(/_/g, ' ')
      const n = what === 'gear' ? item.count : Math.min(item.count, count)
      if (n <= 0) break
      // Face them for a moment first: things fly the way we look.
      for (let i = 0; i < 4; i++) yield { look: this.bot.face(where() || at) }
      let opened = !!this.inv.screen
      if (!opened) { this.inv.withScreen(() => { opened = true }); yield * this.until(() => opened, 30) }
      this.bot.survival.leaveItems = this.bot.tick() + 400n
      if (yield * this.ask([{ type_id: 'drop', legacy_type_id: 3, count: n, source: this.slotInfo({ slot }), randomly: false }], `gave ${name}`)) {
        given.push(n > 1 ? `${n} ${name}` : name)
        count -= n
      }
    }
    this.inv.closeScreen()
    this.bot.say(given.length ? `Here you go: ${given.join(', ')}.` : "I couldn't throw it to you.")
    if (given.length) yield * this.standBack(where, 160)
  }

  // Put everything except our armour and best sword into the chest nearest to
  // a player (or to us).
  * deposit (where) {
    const from = where?.() || this.bot.position()
    const chest = this.findChest(from)
    if (!chest) throw new Failure("I can't see a chest near you")
    const type = yield * this.goToChest(chest)
    const sword = this.inv.best(n => /_sword$/.test(n) ? PICKS[n.split('_')[0]] || 0 : 0)?.slot
    const { stored, left } = yield * this.store(type, (slot) => slot === sword)
    this.inv.closeScreen()
    this.bot.say(left ? `I put ${stored} stacks in the chest, but ${left} didn't fit.` : stored ? 'All in the chest.' : 'I had nothing to put away.')
  }

  // Keep away from someone for a while, so we don't pick up what's theirs.
  * standBack (where, ticks) {
    const end = this.bot.tick() + BigInt(ticks)
    this.bot.survival.leaveItems = end
    const p = where()
    const far = (x, z) => Math.hypot(x + 0.5 - p.x, z + 0.5 - p.z)
    if (p) yield * this.travel((x, y, z) => far(x, z) >= 6, (x, y, z) => Math.max(6 - far(x, z), 0) * WALK, 1)
    while (this.bot.tick() < end) yield {}
  }

  // ---- Inventory requests ----
  // made: the item this creates, so the inventory knows what's in its new slot.
  * ask (actions, what, made) {
    yield * this.until(() => !this.inv.request, 80)
    const result = { done: false, ok: false }
    this.inv.send(actions, what, (ok) => { result.done = true; result.ok = ok }, made)
    yield * this.until(() => result.done, 80)
    return result.ok
  }

  // With a crafting or furnace screen open, the server has one name for all our slots.
  slotInfo (ref) {
    return { ...this.inv.slotInfo(ref), slot_type: { container_id: 'hotbar_and_inventory' } }
  }

  // ---- Placing and using blocks ----
  click (p, face, item) {
    this.useItem('click_block', p, face, item, this.bot.world.getBlock(p.x, p.y, p.z), { x: 0.5, y: face === 1 ? 1 : 0.5, z: 0.5 })
  }

  breakBlock (p, face, block) {
    this.useItem('break_block', p, face, this.inv.heldItem(), block, { x: 0, y: 0, z: 0 })
  }

  useItem (action, p, face, item, block, at) {
    this.bot.client.queue('inventory_transaction', {
      transaction: {
        legacy: { legacy_request_id: 0 },
        transaction_type: 'item_use',
        actions: [],
        transaction_data: {
          action_type: action,
          trigger_type: 'player_input',
          block_position: { x: p.x, y: p.y, z: p.z },
          face,
          hotbar_slot: this.inv.held,
          hand: 'main_hand',
          held_item: item,
          player_pos: this.bot.position(),
          click_pos: at,
          block_runtime_id: this.bot.world.runtimeIdOf(block),
          client_prediction: 'success',
          client_cooldown_state: 'off'
        }
      }
    })
  }

  // Put a block down next to us. Returns where. In a tunnel there's no room, so
  // it then cuts a niche in the wall.
  * place (name) {
    if (this.slotOf(name) < 0) throw new Failure(`I have no ${name} to place`)
    const { world } = this.bot
    const sides = [[1, 0], [-1, 0], [0, 1], [0, -1]]
    const corners = [[1, 1], [1, -1], [-1, 1], [-1, -1]]
    const why = []
    for (let round = 0; round < 3; round++) {
      for (const cut of [false, true]) {
        for (const [dx, dz] of cut ? sides : [...sides, ...corners]) {
          for (const dy of [0, 1, -1]) {
            const f = this.bot.feet()
            const p = { x: f.x + dx, y: f.y + dy, z: f.z + dz }
            const below = { ...p, y: p.y - 1 }
            const here = world.getBlock(p.x, p.y, p.z)
            const no = (reason) => { why.push(`${dx},${dy},${dz} ${here?.name}: ${reason}`) }
            if (!here || isWater(here) || /lava|fire/.test(here.name)) { no('wet or unknown'); continue }
            // Clicking on one of these would open it, not build on it.
            if (!this.isSolid(below) || OPENS.test(world.getBlock(below.x, below.y, below.z).name)) { no('nothing to stand on'); continue }
            if (here.boundingBox !== 'empty') {
              if (!cut) continue
              if (OPENS.test(here.name) || this.tunneller.clear(p.x, p.y, p.z) === Infinity) { no('not to be dug'); continue }
              if (!(yield * this.dig(p))) { no("wouldn't break"); continue }
              yield * this.wait(2)
            } else if (cut) continue
            if (!(yield * this.hold(this.slotOf(name), PLACE_SLOT))) throw new Failure(`I couldn't get the ${name.replace(/_/g, ' ')} into my hand`)
            yield { look: this.bot.face({ x: p.x + 0.5, y: p.y, z: p.z + 0.5 }) }
            this.click(below, 1, this.inv.heldItem())
            if (yield * this.until(() => world.getBlock(p.x, p.y, p.z)?.name === name, 12)) {
              this.inv.refresh() // the stack we placed from has changed
              return p
            }
            no(`refused, now ${world.getBlock(p.x, p.y, p.z)?.name}, holding ${this.inv.nameOf(this.inv.heldItem())}`)
          }
        }
      }
      if (process.env.BOT_DEBUG) this.bot.log(`no spot for ${name}, round ${round}: ${why.splice(0).join('; ')}`)
      this.inv.closeScreen()
      this.inv.refresh()
      yield * this.wait(20)
      // Somewhere else may do: a few steps off, digging if need be.
      const f = this.bot.feet()
      const off = (x, z) => Math.abs(x - f.x) + Math.abs(z - f.z)
      if (round < 2) yield * this.travel((x, y, z) => off(x, z) >= 3, (x, y, z) => Math.max(3 - off(x, z), 0) * WALK, 1, 250)
    }
    throw new Failure(`I couldn't find a spot for the ${name.replace(/_/g, ' ')}`)
  }

  * open (p, type) {
    for (let i = 0; i < 3; i++) {
      this.inv.closeScreen()
      yield { look: this.bot.face({ x: p.x + 0.5, y: p.y + 0.5, z: p.z + 0.5 }) }
      this.click(p, this.faceOf(p), this.inv.heldItem())
      if (yield * this.until(() => this.inv.screen?.window_type === type, 20)) return true
    }
    throw new Failure(`the ${type} wouldn't open`)
  }

  nearby (name) {
    return this.bot.world.find(new RegExp(`^${name}$`), this.bot.position(), 4).find(p => this.distance(p) <= REACH)
  }

  // Take our crafting table along before leaving.
  * packUp () {
    const p = this.table
    this.table = null
    if (!p || this.distance(p) > REACH || this.bot.world.getBlock(p.x, p.y, p.z)?.name !== 'crafting_table') return
    yield * this.dig(p)
    yield * this.wait(6)
    yield * this.collect('crafting_table')
  }

  // A crafting table close enough to walk back to.
  nearTable () {
    return this.bot.world.find(/^crafting_table$/, this.bot.position(), 4).find(p => p.d <= 12 && !this.forbidden(p.x, p.z) && !((this.skip.get(`${p.x},${p.y},${p.z}`) ?? -1n) > this.bot.tick()))
  }

  // Use a block we carry, putting it down if there isn't one in reach.
  * withBlock (name, use) {
    let p = this.nearby(name)
    if (!p && name === 'crafting_table') {
      const t = this.nearTable()
      if (t && (!this.count(name) || t.d < 6)) {
        if (yield * this.travel((x, y, z) => Math.hypot(x - t.x, y + EYE_HEIGHT - t.y - 0.5, z - t.z) <= 3.5, this.estimateTo(t), 2)) p = t
        else this.skip.set(`${t.x},${t.y},${t.z}`, this.bot.tick() + 2400n)
      }
    }
    if (!p) {
      if (!this.count(name)) throw new Failure(`I have no ${name.replace(/_/g, ' ')}`)
      p = yield * this.place(name)
      this.table = p // left standing until we move on
    }
    const result = yield * use(p)
    this.inv.closeScreen()
    yield {}
    return result
  }

  // ---- Crafting ----
  // The recipe for something that needs the least we don't have.
  recipeFor (name) {
    const options = (this.planner.crafts.get(name) || []).filter(o => o.recipe)
    const missing = (o) => Object.entries(o.needs).filter(([w, n]) => this.count(w) < n).length
    return options.sort((a, b) => missing(a) - missing(b))[0] || null
  }

  // Craft `times` of a recipe whose ingredients we hold.
  * craft (recipe, times) {
    const out = recipe.output[0]
    const name = this.inv.names.get(out.network_id)
    const run = function * () {
      const maxStack = this.stackSize(name)
      // Where a recipe takes "any planks", the server wants to know which, for
      // each square. Fill the squares from whatever we have the most of.
      const squares = recipe.input.filter(i => i.type === 'valid' && i.count)
      const allot = (batch) => {
        const left = this.inv.items.map(i => i.count || 0)
        const taken = new Map()
        const kinds = []
        for (const i of squares) {
          const is = this.matcher(this.planner.ingredientOf(i))
          const totals = {}
          this.inv.items.forEach((item, slot) => { const n = this.inv.nameOf(item); if (n && left[slot] && is(n)) totals[n] = (totals[n] || 0) + left[slot] })
          const [kind, have] = Object.entries(totals).sort((x, y) => y[1] - x[1])[0] || []
          let want = i.count * batch
          if (!kind || have < want) return null
          kinds.push(kind)
          this.inv.items.forEach((item, slot) => {
            if (!want || !left[slot] || this.inv.nameOf(item) !== kind) return
            const n = Math.min(want, left[slot])
            left[slot] -= n
            want -= n
            taken.set(slot, (taken.get(slot) || 0) + n)
          })
        }
        return { left, taken, kinds }
      }
      let batch = Math.min(times, Math.max(1, Math.floor(maxStack / out.count)))
      let plan = null
      while (!(plan = allot(batch)) && batch > 1) batch--
      if (!plan) return false
      const { left, kinds } = plan
      const consume = [...plan.taken].map(([slot, count]) => ({ type_id: 'consume', legacy_type_id: 5, count, source: this.slotInfo({ slot }) }))
      const ingredients = squares.map((i, n) => ({ type: 'name', legacy_type: 1, name: 'minecraft:' + kinds[n], metadata: 0, count: i.count }))
      const total = out.count * batch
      let to = this.inv.items.findIndex((i, slot) => i.network_id === out.network_id && i.count + total <= maxStack && left[slot] === i.count)
      if (to < 0) to = this.inv.items.findIndex(i => !i.network_id)
      if (to < 0) { yield * this.dropJunk(); to = this.inv.items.findIndex(i => !i.network_id) }
      const ok = yield * this.ask([
        {
          type_id: 'craft_recipe_auto',
          legacy_type_id: 13,
          recipe_network_id: recipe.network_id,
          times_crafted: batch,
          ingredients
        },
        ...consume,
        {
          type_id: 'place',
          legacy_type_id: 1,
          count: total,
          source: { slot_type: { container_id: 'creative_output' }, slot: 50, stack_id: this.inv.nextId },
          destination: this.slotInfo({ slot: to })
        }
      ], `crafted ${name}${total > 1 ? ` x${total}` : ''}`, out)
      if (!ok) return false
      times -= batch
      return true
    }.bind(this)

    while (times > 0) {
      let ok
      if (recipe.size <= 2) {
        let opened = !!this.inv.screen
        if (!opened) { this.inv.withScreen(() => { opened = true }); yield * this.until(() => opened, 30) }
        ok = yield * run()
      } else {
        ok = yield * this.withBlock('crafting_table', function * (p) {
          yield * this.open(p, 'workbench')
          let fine
          do { fine = yield * run() } while (fine && times > 0)
          return fine
        }.bind(this))
      }
      if (!ok) throw new Failure(`crafting ${name.replace(/_/g, ' ')} didn't work`)
    }
    this.inv.closeScreen()
  }

  // Make some of something, on top of what we have.
  * make (name, count = 1) { yield * this.obtain(name, this.count(name) + count) }

  // Make sure we hold `count` of something, by whatever it takes.
  * get (what, count) { yield * this.obtain(what, count) }

  // Digs left in our pickaxes of at least this level.
  pickUses (level) {
    return this.inv.items.reduce((t, i) => {
      const m = /^(\w+)_pickaxe$/.exec(this.inv.nameOf(i))
      if (!m || PICKS[m[1]] < level) return t
      const { max, damage } = this.inv.describeItem(i)
      return t + max - damage
    }, 0)
  }

  * pickaxe (level) {
    if (this.pickLevel() < level) yield * this.obtain({ 1: 'wooden_pickaxe', 2: 'stone_pickaxe', 3: 'iron_pickaxe', 4: 'diamond_pickaxe' }[level], 1)
  }

  // ---- Whole jobs ----
  // Dig a staircase up to open sky, one that a player can walk up behind us.
  * surface () {
    const world = this.bot.world
    const tops = new Map()
    // Height of the ground in a column, or null where it's under water.
    const top = (x, z) => {
      const k = x + ',' + z
      if (tops.has(k)) return tops.get(k)
      let y = 200
      let b = null
      while (y > -60 && (!(b = world.info(x, y, z)) || ((b.boundingBox === 'empty' || /leaves|_log$/.test(b.name)) && !isWater(b) && !/lava/.test(b.name)))) y--
      const t = !b || isWater(b) || /lava/.test(b.name) ? null : y
      tops.set(k, t)
      return t
    }
    const out = (x, y, z) => top(x, z) !== null && y > top(x, z)
    this.say('Digging a way up to the surface')
    if (!(yield * this.travel(out, (x, y, z) => Math.max((top(x, z) ?? 90) + 1 - y, 0) * WALK * 1.5, 3))) throw new Failure('I could not find a safe way up from here')
    const f = this.bot.feet()
    this.bot.say(`The way up is open: it comes out at ${f.x}, ${f.y}, ${f.z}.`)
  }

  // Tools, sword and armour of a material, skipping what we already have.
  * gear (tier) {
    // A sword and stone tools first: the rest is no use if a zombie gets us.
    const basics = {}
    if (this.pickLevel() < 2) basics.stone_pickaxe = 1
    if (!this.inv.best(n => /^(stone|iron|diamond|netherite)_sword$/.test(n) ? 1 : 0)) basics.stone_sword = 1
    if (!this.slotNames().some(n => /_axe$/.test(n))) basics.stone_axe = 1
    if (Object.keys(basics).length) yield * this.obtainAll(basics)
    const pieces = [['pickaxe', 3], ['sword', 2], ['chestplate', 8], ['leggings', 7], ['helmet', 5], ['boots', 4]]
    const run = function * (material, ingot) {
      const todo = pieces.filter(([k]) => !this.hasAtLeast(material, k) &&
        // No iron pickaxe needed if the diamonds for a better one are in hand.
        !(material === 'iron' && k === 'pickaxe' && tier === 'diamond' && this.count('diamond') >= 3))
      const need = todo.reduce((t, [, n]) => t + n, 0)
      if (!need) return
      // Everything in one go, so it's one trip for the ore.
      yield * this.obtainAll(Object.fromEntries(todo.map(([kind]) => [`${material}_${kind}`, 1])))
      for (let i = 0; i < 4; i++) {
        this.inv.wearBest()
        yield * this.until(() => !this.inv.request, 60)
      }
    }.bind(this)
    yield * run('iron', 'iron_ingot')
    if (tier === 'diamond') yield * run('diamond', 'diamond')
    this.inv.readyWeapon()
    yield * this.until(() => !this.inv.request, 60)
  }

  hasAtLeast (material, kind) {
    const level = PICKS[material]
    return [...this.inv.items, ...this.inv.armour].some(i => {
      const m = /^(\w+?)_(pickaxe|sword|chestplate|leggings|helmet|boots)$/.exec(this.inv.nameOf(i))
      return m && m[2] === kind && (PICKS[m[1]] || 0) >= level
    })
  }
}

const jobs = require('./jobs')
for (const name of Object.keys(jobs)) if (name in Worker.prototype) throw new Error(`${name} is in Worker twice`)
Object.assign(Worker.prototype, jobs)

// ---- Benchmark ----
// Benchmark: how long it takes to get each of a fixed list of items, starting
// from the same place with an empty bag. Run it with `bench <version> <x> <z>
// all` (or names instead of `all`) in the CMD file. Each result is added to bench-results.jsonl;
// `node dev.js bench` prints the table.
const BENCH_FILE = process.env.BOT_BENCH || path.join(__dirname, 'bench-results.jsonl')
const LIMIT_MINUTES = 8 // give up on an item after this long

// Each takes the worker and returns a job. `get` is the planner; before it was
// written there were only `make` and `mine`, kept here for the first row.
const any = (w, name, count, old) => w.obtain ? w.obtain(name, count) : old ? old() : w.make(name, count)
const farm = (label, token, n) => ({ label: `Farm ${label}`, run: (w, s) => w.farm(token, null, n, s.farm), check: (w) => w.count(token) >= n })
const FARM = {
  f_cobblestone: farm('16 cobblestone', 'cobblestone', 16),
  f_iron: farm('3 iron', 'iron_ingot', 3),
  f_coal: farm('5 coal', 'coal', 5),
  f_diamond: farm('1 diamond', 'diamond', 1),
  f_oak_log: farm('16 oak logs', 'oak_log', 16),
  f_sand: farm('16 sand', 'sand', 16),
  f_wool: farm('3 wool', 'wool', 3),
  f_cooked_beef: farm('2 cooked beef', 'cooked_beef', 2)
}
// From an empty bag, starting after dark.
const atNight = (f) => ({ ...f, label: f.label + ' at night', night: true })
const ITEMS = {
  n_oak_log: atNight(FARM.f_oak_log),
  n_iron: atNight(FARM.f_iron),
  ...FARM,
  planks: { label: '16 oak planks', run: (w) => any(w, 'oak_planks', 16, () => w.get('planks', 16)), check: (w) => w.count('planks') >= 16 },
  stone_tools: {
    label: 'Stone tools (4)',
    run: (w) => w.obtainAll
      ? w.obtainAll({ stone_pickaxe: 1, stone_axe: 1, stone_shovel: 1, stone_sword: 1 })
      : (function * () { for (const t of ['pickaxe', 'axe', 'shovel', 'sword']) yield * w.make('stone_' + t) })(),
    check: (w) => ['pickaxe', 'axe', 'shovel', 'sword'].every(t => w.count('stone_' + t))
  },
  torches: { label: '8 torches', run: (w) => any(w, 'torch', 8), check: (w) => w.count('torch') >= 8 },
  meat: {
    label: '10 cooked meat',
    run: (w) => any(w, 'cooked_meat', 10, () => w.make('cooked_beef', 10)),
    check: (w) => w.inv.items.reduce((t, i) => t + (/^cooked_(beef|porkchop|mutton|chicken|rabbit)$/.test(w.inv.nameOf(i)) ? i.count : 0), 0) >= 10
  },
  bucket: { label: 'Bucket', run: (w) => any(w, 'bucket', 1), check: (w) => w.count('bucket') },
  shield: { label: 'Shield', run: (w) => any(w, 'shield', 1), check: (w) => w.owns('shield') },
  iron_gear: { label: 'Iron gear (6 pieces)', run: (w) => w.gear('iron'), check: (w) => ['pickaxe', 'sword', 'helmet', 'chestplate', 'leggings', 'boots'].every(k => w.hasAtLeast('iron', k)) }
}

function * walk (w, p, range) {
  // Out in the open, not in a tunnel underneath.
  const open = (x, y, z) => { for (let h = y + 2; h < y + 40; h++) if (w.isSolid({ x, y: h, z }) && !/leaves|log/.test(w.bot.world.info(x, h, z).name)) return false; return y > 60 }
  return yield * w.travel((x, y, z) => Math.hypot(x - p.x, z - p.z) <= range && open(x, y, z), w.estimateTo({ ...p, y: 68 }), 12)
}

// Throw away everything, armour included.
function * empty (w) {
  const { inv } = w
  {
    inv.refresh() // or it's refused: the ids of things just crafted have changed
    yield * w.wait(25)
    let opened = !!inv.screen
    if (!opened) { inv.withScreen(() => { opened = true }); yield * w.until(() => opened, 30) }
    for (const list of [inv.items, inv.armour]) {
      for (let slot = 0; slot < list.length; slot++) {
        if (!list[slot].network_id) continue
        const armour = list === inv.armour
        const source = armour ? inv.slotInfo({ slot, armour }) : w.slotInfo({ slot })
        yield * w.ask([{ type_id: 'drop', legacy_type_id: 3, count: list[slot].count, source, randomly: false }], `dropped ${inv.nameOf(list[slot])}`)
      }
    }
    inv.closeScreen()
    inv.refresh()
  }
}

// state: which item we're on, since dying starts the job again from the top.
function * bench (w, names, start, version, state) {
  for (; state.index < names.length; state.index++, state.began = null) {
    const name = names[state.index]
    const item = ITEMS[name]
    let error = ''
    if (!state.began) {
      // Drop things well away from the start, or they'd be picked up again.
      // and what they leave lying is picked up again if we hang about.
      const { inv } = w
      if (item.night && !w.isNight()) yield * walk(w, start, 8) // be there when it gets dark
      while (item.night ? !w.isNight() : w.isNight?.()) yield {} // only days are worth comparing, and it would start with nothing in hand
      // The way there isn't part of the test: go armed.
      if (w.beforeDark && Math.hypot(w.bot.feet().x - start.x, w.bot.feet().z - start.z) > 60 && !['wooden_sword', 'stone_sword', 'iron_sword'].some(s => w.count(s))) {
        try { yield * w.obtain('wooden_sword', 1) } catch (e) { w.bot.log(`No sword for the way: ${e.message}`) }
      }
      for (let round = 0; round < 4; round++) {
        error = ''
        yield * walk(w, { x: start.x - 30, z: start.z + round * 8 }, 4)
        // Throw them away from where we go next, or we'd walk into them.
        const at = w.bot.feet()
        for (let i = 0; i < 12; i++) yield { look: w.bot.face({ x: at.x - 10, y: at.y + 1.5, z: at.z }) }
        yield * empty(w)
        if (!(yield * walk(w, start, 4))) error = "couldn't get to the start"
        inv.refresh()
        yield * w.wait(25)
        if (!error && ![...inv.items, ...inv.armour].some(i => i.network_id && !/_sapling|leaf_litter|^stick$|apple/.test(inv.nameOf(i)))) break
        error ||= "couldn't empty the bag"
      }
      w.table = null
      w.skip.clear()
      state.began = Date.now()
      state.deaths = 0
      state.farm = {}
      state.night = !!w.isNight?.()
    } else state.deaths++
    const { began, deaths } = state
    const job = item.run(w, state)
    try {
      while (!error) {
        const r = job.next()
        if (r.done) break
        if (Date.now() - began > LIMIT_MINUTES * 60000) { error = `over ${LIMIT_MINUTES} minutes`; break }
        yield r.value || {}
      }
    } catch (e) { error = e.message; if (!e.constructor.name.includes('Failure')) w.bot.log(e.stack) } finally { job.return() }
    yield * w.until(() => item.check(w), 20)
    const ok = !error && !!item.check(w)
    const result = { version, item: name, ok, seconds: Math.round((Date.now() - began) / 1000), error: ok ? '' : error || 'finished without it', at: new Date().toISOString(), deaths, night: state.night }
    fs.appendFileSync(BENCH_FILE, JSON.stringify(result) + '\n')
    w.bot.log(`BENCH ${JSON.stringify(result)}`)
  }
}

function benchTable () {
  const rows = fs.existsSync(BENCH_FILE) ? fs.readFileSync(BENCH_FILE, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse) : []
  const versions = [...new Set(rows.map(r => r.version))]
  const cell = (v, item) => {
    const runs = rows.filter(r => r.version === v && r.item === item)
    if (!runs.length) return '-'
    const good = runs.filter(r => r.ok).map(r => r.seconds).sort((a, b) => a - b)
    const median = good.length ? `${good[(good.length - 1) >> 1]} s` : 'failed'
    return runs.length > 1 || good.length < runs.length ? `${median} (${good.length} of ${runs.length} worked)` : median
  }
  return [`| Item | ${versions.join(' | ')} |`, `|---${'|---'.repeat(versions.length)}|`,
    ...Object.entries(ITEMS).map(([k, i]) => `| ${i.label} | ${versions.map(v => cell(v, k)).join(' | ')} |`)].join('\n')
}

module.exports = { Worker, SOURCES, ALIASES, NAMES, STAND_BACK, giveOrder, bench, benchTable, ITEMS }
