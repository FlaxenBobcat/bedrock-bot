// Knows what the bot is carrying and moves things around: wears the best armour,
// keeps the best weapon in hand, and switches to food when told to.
//
// Slots 0-8 are the hotbar, 9-35 the rest of the inventory.
// Armour slots: 0 helmet, 1 chestplate, 2 leggings, 3 boots.

const EMPTY = { network_id: 0, count: 0, metadata: 0, has_stack_id: false, block_runtime_id: 0, extra: { has_nbt: 'false', can_place_on: [], can_destroy: [] } }
const WEAPON_SLOT = 0
const FOOD_SLOT = 1
const BOW_SLOT = 6

// Protection points by material: helmet, chestplate, leggings, boots.
// Ties between materials are broken by toughness, added as a fraction.
const ARMOUR = {
  leather: [1, 3, 2, 1],
  golden: [2, 5, 3, 1],
  copper: [2, 4, 3, 1],
  chainmail: [2, 5, 4, 1],
  iron: [2, 6, 5, 2],
  turtle: [2, 0, 0, 0],
  diamond: [3.2, 8.2, 6.2, 3.2],
  netherite: [3.3, 8.3, 6.3, 3.3]
}
const PIECES = ['helmet', 'chestplate', 'leggings', 'boots']

const MATERIAL = { wooden: 1, golden: 1, stone: 2, copper: 2, iron: 3, diamond: 4, netherite: 5 }
const WEAPON = { sword: 4, axe: 3 } // plus the material

// Hunger points restored. Raw meat is fine; things that can make you ill are
// only eaten when starving, and poisonous things never.
const FOOD = {
  cooked_beef: 8, cooked_porkchop: 8, rabbit_stew: 10, cooked_mutton: 6, cooked_chicken: 6, cooked_salmon: 6,
  mushroom_stew: 6, beetroot_soup: 6, baked_potato: 5, cooked_rabbit: 5, cooked_cod: 5, bread: 5, apple: 4,
  carrot: 3, beef: 3, porkchop: 3, rabbit: 3, mutton: 2, cod: 2, salmon: 2, melon_slice: 2, cookie: 2,
  golden_carrot: 9, pumpkin_pie: 8, sweet_berries: 2, glow_berries: 2, beetroot: 1, potato: 1, dried_kelp: 1, tropical_fish: 1
}
const RAW = /^(beef|porkchop|rabbit|mutton|cod|salmon|potato)$/
const RISKY_FOOD = { rotten_flesh: 4, chicken: 2 }
const HEALING_FOOD = { enchanted_golden_apple: 9, golden_apple: 8 }

function armourOf (name) {
  const m = /^(\w+?)_(helmet|chestplate|leggings|boots)$/.exec(name)
  if (!m || !ARMOUR[m[1]]) return null
  const slot = PIECES.indexOf(m[2])
  return { slot, score: ARMOUR[m[1]][slot] }
}

function weaponScore (name) {
  if (name === 'trident') return 8
  if (name === 'mace') return 7
  const m = /^(\w+?)_(sword|axe)$/.exec(name)
  return m && MATERIAL[m[1]] ? WEAPON[m[2]] + MATERIAL[m[1]] : 0
}

// Whether something lying on the ground is worth walking over to.
function isUseful (name) {
  return !!(name === 'bow' || name === 'arrow' || armourOf(name) || weaponScore(name) || FOOD[name] || HEALING_FOOD[name])
}

class Inventory {
  constructor (client, log) {
    this.client = client
    this.log = log
    try { this.data = require('minecraft-data')('bedrock_' + client.options.version) } catch { this.data = null }
    this.names = new Map() // item id -> name
    this.items = new Array(36).fill(EMPTY)
    this.armour = new Array(4).fill(EMPTY)
    this.offhand = [EMPTY] // a shield, if we have one
    this.held = 0
    this.ready = false
    this.refreshed = 0
    this.refreshTimer = null
    client.on('close', () => clearTimeout(this.refreshTimer))
    this.screen = null // our inventory screen, while it's open
    this.container = [] // what's in an open furnace
    this.afterOpen = null
    this.request = null // the one move waiting for the server's answer
    this.nextId = -1 // request ids are negative and odd
    this.failed = new Map() // move -> time it was refused, so it isn't retried at once

    client.on('item_registry', (p) => {
      for (const s of p.itemstates) this.names.set(s.runtime_id, s.name.replace(/^minecraft:/, ''))
    })
    client.on('inventory_content', (p) => {
      if (this.screen && p.window_id === this.screen.window_id) { this.container = p.input.slice(); return }
      const list = this.list(p.window_id)
      if (!list) return
      for (let i = 0; i < list.length; i++) list[i] = p.input[i] || EMPTY
      if (p.window_id === 'inventory') this.ready = true
    })
    client.on('inventory_slot', (p) => {
      if (this.screen && p.window_id === this.screen.window_id) { this.container[p.slot] = p.item; return }
      const list = this.list(p.window_id)
      if (list && p.slot < list.length) list[p.slot] = p.item || EMPTY
    })
    // The server changed an item itself (enchanted it, say). It gets a new
    // stack id, which this message leaves out, so ask for the whole list.
    client.on('inventory_transaction', (p) => {
      if (p.transaction.transaction_type === 'normal') this.refresh()
    })
    client.on('player_hotbar', (p) => { if (p.select_slot) this.held = p.selected_slot })
    client.on('container_open', (p) => {
      this.container = []
      this.screen = { window_id: p.window_id, window_type: p.window_type }
      const next = this.afterOpen
      this.afterOpen = null
      if (next) next()
    })
    client.on('container_close', () => { this.screen = null })
    client.on('item_stack_response', (p) => { for (const r of p.responses) this.onResponse(r) })
  }

  list (windowId) {
    return windowId === 'inventory' ? this.items : windowId === 'armor' ? this.armour : windowId === 'offhand' ? this.offhand : null
  }

  nameOf (item) { return item?.network_id ? this.names.get(item.network_id) || `item ${item.network_id}` : '' }

  // Have the server send our whole inventory again (at most once a second).
  refresh () {
    const wait = this.refreshed + 1000 - Date.now()
    if (wait > 0) { // too soon: do it once the second is up
      this.refreshTimer ??= setTimeout(() => { this.refreshTimer = null; this.refresh() }, wait)
      return
    }
    this.refreshed = Date.now()
    this.client.queue('inventory_transaction', {
      transaction: { legacy: { legacy_request_id: 0 }, transaction_type: 'inventory_mismatch', actions: [] }
    })
  }

  // ---- Moving items ----
  listOf (ref) { return ref.armour ? this.armour : ref.offhand ? this.offhand : this.items }

  slotInfo (ref) {
    const list = this.listOf(ref)
    return {
      slot_type: { container_id: ref.armour ? 'armor' : ref.offhand ? 'offhand' : ref.slot < 9 ? 'hotbar' : 'inventory' },
      slot: ref.offhand ? 1 : ref.slot, // (requests call the one off hand slot 1)
      stack_id: list[ref.slot].stack_id || 0
    }
  }

  // Move a stack to another slot, swapping if something is already there.
  move (from, to, what) {
    const src = this.listOf(from)[from.slot]
    const dst = this.listOf(to)[to.slot]
    // A refused move is worth trying again once either item has changed.
    const id = JSON.stringify([from, to, src.stack_id, dst.stack_id])
    if (this.request || Date.now() - (this.failed.get(id) || 0) < 30000) return false
    if (!src.network_id) return false
    const source = this.slotInfo(from)
    const destination = this.slotInfo(to)
    if (!from.armour && !to.armour && !from.offhand && !to.offhand) { // the open screen has one name for all our slots
      source.slot_type = destination.slot_type = { container_id: 'hotbar_and_inventory' }
    }
    const action = dst.network_id
      ? { type_id: 'swap', legacy_type_id: 2, source, destination }
      : { type_id: 'place', legacy_type_id: 1, count: src.count, source, destination }
    const request = { id: this.nextId, from, to, what, key: id, src, dst }
    this.nextId -= 2
    this.request = request
    const send = () => this.client.queue('item_stack_request', {
      requests: [{ request_id: request.id, actions: [action], custom_names: [], cause: 'chat_public' }]
    })
    // Moves are only reliable with the inventory screen open, as for a player.
    this.withScreen(send)
    request.timer = setTimeout(() => {
      if (this.request !== request) return
      this.log(`Inventory: no answer about ${what}`)
      this.failed.set(id, Date.now())
      this.request = null
      this.afterOpen = null
      this.closeScreen()
    }, 3000)
    return true
  }

  // Send any inventory request; done(ok) is called with the answer.
  send (actions, what, done, made) {
    const request = { id: this.nextId, what, done }
    this.nextId -= 2
    this.request = request
    // Remember what each slot should hold afterwards, for items that are new to it.
    request.made = made?.network_id
    request.madeExtra = made
    const taken = actions.find(a => a.source?.slot_type.container_id === 'furnace_output')
    if (taken) { request.made = this.container[2].network_id; request.madeExtra = this.container[2] }
    this.client.queue('item_stack_request', { requests: [{ request_id: request.id, actions, custom_names: [], cause: 'chat_public' }] })
    request.timer = setTimeout(() => {
      if (this.request !== request) return
      this.log(`Inventory: no answer about ${what}`)
      this.request = null
      this.refresh()
      done(false)
    }, 3000)
  }

  withScreen (send) {
    if (this.screen !== null) return send()
    this.afterOpen = send
    this.client.queue('interact', { action_id: 'open_inventory', target_entity_id: this.client.entityId, has_position: false })
  }

  closeScreen () {
    if (this.screen === null) return
    this.client.queue('container_close', { window_id: this.screen.window_id, window_type: this.screen.window_type, server: false })
    this.screen = null
  }

  onResponse (r) {
    const q = this.request
    if (!q || r.request_id !== q.id) return
    clearTimeout(q.timer)
    this.request = null
    if (q.done) return this.finish(q, r)
    this.closeScreen()
    if (r.status !== 'ok') {
      this.log(`Inventory: the server refused ${q.what} (${r.status})`)
      this.failed.set(q.key, Date.now())
      this.refresh()
      return
    }
    const a = this.listOf(q.from)
    const b = this.listOf(q.to)
    // Use the items as they were when we asked: the server may already have
    // sent updates for some of these slots.
    a[q.from.slot] = q.dst
    b[q.to.slot] = q.src
    // The server may hand out new stack ids; later moves must quote them.
    for (const c of r.containers || []) {
      const off = c.slot_type.container_id === 'offhand'
      const list = c.slot_type.container_id === 'armor' ? this.armour : off ? this.offhand : this.items
      for (const s of c.slots) {
        const slot = off ? 0 : s.slot
        const item = list[slot]
        if (!item) continue
        list[slot] = s.count ? { ...item, count: s.count, has_stack_id: true, stack_id: s.item_stack_id ?? item.stack_id } : EMPTY
      }
    }
    this.log(`Inventory: ${q.what}`)
    if (this.isHeldSlot(q.from) || this.isHeldSlot(q.to)) this.hold(this.held)
  }

  // The answer to send(): the server lists every slot that changed.
  finish (q, r) {
    const ok = r.status === 'ok'
    if (!ok) {
      this.log(`Inventory: the server refused: ${q.what} (${r.status})`)
      this.refresh()
    }
    for (const c of (ok && r.containers) || []) {
      const kind = c.slot_type.container_id
      const list = kind === 'armor' ? this.armour : /^(hotbar|inventory|hotbar_and_inventory)$/.test(kind) ? this.items : /^(furnace|container$|barrel$)/.test(kind) ? this.container : null
      if (!list) continue
      for (const s of c.slots) {
        const old = list[s.slot]
        if (!s.count) list[s.slot] = EMPTY
        else if (old?.network_id) list[s.slot] = { ...old, count: s.count, has_stack_id: true, stack_id: s.item_stack_id ?? old.stack_id }
        else if (q.made) list[s.slot] = { ...EMPTY, network_id: q.made, count: s.count, metadata: q.madeExtra.metadata || 0, has_stack_id: true, stack_id: s.item_stack_id, block_runtime_id: q.madeExtra.block_runtime_id || 0, extra: EMPTY.extra }
      }
    }
    if (ok) this.log(`Inventory: ${q.what}`)
    q.done(ok)
  }

  isHeldSlot (ref) { return !ref.armour && !ref.offhand && ref.slot === this.held }

  hold (slot) {
    this.held = slot
    this.client.queue('mob_equipment', {
      runtime_entity_id: this.client.entityId,
      item: this.items[slot],
      slot,
      selected_slot: slot,
      window_id: 'inventory'
    })
  }

  has (name) { return this.items.findIndex(i => this.nameOf(i) === name) }

  // Get the bow into the hand. Returns true once it's held.
  holdBow () {
    const slot = this.has('bow')
    if (slot < 0) return false
    if (slot >= 9) {
      this.move({ slot }, { slot: BOW_SLOT }, 'bow ready to use')
      return false
    }
    if (this.held !== slot) this.hold(slot)
    return true
  }

  heldItem () { return this.items[this.held] }

  // ---- Choices ----
  best (score) {
    let found = null
    this.items.forEach((item, slot) => {
      const name = this.nameOf(item)
      const s = name ? score(name) : 0
      if (s > 0 && (!found || s > found.score)) found = { slot, score: s, name }
    })
    return found
  }

  // Put on anything better than what's worn. Returns true if it started a move.
  wearBest () {
    for (let i = 0; i < 4; i++) {
      const wornName = this.nameOf(this.armour[i])
      const worn = armourOf(wornName)
      if (wornName && !worn) continue // an elytra or pumpkin: leave it on
      const better = this.best(n => { const a = armourOf(n); return a?.slot === i ? a.score : 0 })
      if (better && better.score > (worn?.score || 0) &&
        this.move({ slot: better.slot }, { armour: true, slot: i }, `put on ${better.name}`)) return true
    }
    return false
  }

  hasShield () { return this.nameOf(this.offhand[0]) === 'shield' }

  // Put a shield in the off hand. Returns true if it started a move.
  readyShield () {
    const slot = this.hasShield() ? -1 : this.has('shield')
    return slot >= 0 && !this.offhand[0].network_id && this.move({ slot }, { offhand: true, slot: 0 }, 'shield in the off hand')
  }

  // Keep the best weapon in the first hotbar slot. Returns true if it started a move.
  readyWeapon () {
    const weapon = this.best(weaponScore)
    if (!weapon) return false
    if (weapon.slot !== WEAPON_SLOT && weapon.score > weaponScore(this.nameOf(this.items[WEAPON_SLOT]))) {
      return this.move({ slot: weapon.slot }, { slot: WEAPON_SLOT }, `${weapon.name} ready to use`)
    }
    return false
  }

  // Whether something on the ground would be an improvement. Leaves the rest
  // for others.
  wants (name) {
    const a = armourOf(name)
    if (a) return a.score > Math.max(armourOf(this.nameOf(this.armour[a.slot]))?.score || 0, this.best(n => { const b = armourOf(n); return b?.slot === a.slot ? b.score : 0 })?.score || 0)
    if (weaponScore(name)) return weaponScore(name) > (this.best(weaponScore)?.score || 0)
    return isUseful(name)
  }

  holdWeapon () { if (this.held !== WEAPON_SLOT) this.hold(WEAPON_SLOT) }

  healingFood () { return this.best(n => HEALING_FOOD[n] || 0) }

  // The best thing to eat now, or null.
  food (hunger, health) {
    if (health <= 8) {
      const healing = this.healingFood()
      if (healing) return healing
    }
    // Raw meat is worth far more cooked, and may be what we're out collecting.
    // So may anything we've been ordered to bring.
    return this.best(n => RAW.test(n) || this.ordered?.(n) ? 0 : FOOD[n] || 0) ||
      (hunger <= 6 ? this.best(n => FOOD[n] || 0) : null) || this.best(n => HEALING_FOOD[n] || 0) ||
      (hunger <= 6 ? this.best(n => RISKY_FOOD[n] || 0) : null)
  }

  // Get food into the hand. Returns true once it's held.
  holdFood (food) {
    if (food.slot >= 9) {
      this.move({ slot: food.slot }, { slot: FOOD_SLOT }, `${food.name} ready to eat`)
      return false
    }
    if (this.held !== food.slot) this.hold(food.slot)
    return true
  }

  // For the control panel: display name, count and wear.
  describeItem (item) {
    if (!item?.network_id) return null
    const id = this.nameOf(item)
    const info = this.data?.itemsByName[id]
    return {
      name: info?.displayName || id.replace(/_/g, ' '),
      count: item.count,
      max: info?.maxDurability || 0,
      damage: item.extra?.nbt?.nbt?.value?.Damage?.value || 0
    }
  }

  describe (full) {
    const worn = this.armour.map(i => this.nameOf(i)).filter(Boolean)
    const bag = this.items.map(i => this.nameOf(i) && `${this.nameOf(i)}${i.count > 1 ? ' x' + i.count : ''}`).filter(Boolean)
    return `Wearing: ${worn.join(', ') || 'nothing'}. Holding: ${this.nameOf(this.heldItem()) || 'nothing'}.${full ? ` Carrying: ${bag.join(', ') || 'nothing'}.` : ''}`
  }
}

module.exports = { Inventory, isUseful, armourOf, weaponScore, FOOD, RAW }
