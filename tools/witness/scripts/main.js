// Runs inside the test server and answers what is really true there, whatever the bots say about it.
// tools/trial.js asks with "scriptevent witness:ask <number> <piece> <pieces> [{what, args}, ...]"; the answer comes back in the server's console.

import { world, system } from '@minecraft/server'

const PIECE = 1500 // the console cuts off long lines
const short = (id) => id.replace('minecraft:', '')
const whole = (p) => ({ x: Math.round(p.x * 100) / 100, y: Math.round(p.y * 100) / 100, z: Math.round(p.z * 100) / 100 })
const dimension = (name = 'overworld') => world.getDimension(name)
const attempt = (f, other) => { try { return f() } catch { return other } }

// ---- What each player has really done, counted from the start ----

const tallies = new Map()
const tally = (name) => {
  if (!tallies.has(name)) tallies.set(name, { broke: {}, placed: {}, killed: {}, used: {}, hurtBy: {}, damage: 0, deaths: [], rode: {}, slept: 0, dimensions: {}, walked: 0, turned: 0, jerks: 0, mostTurn: 0, fell: 0, crouched: 0, jumped: 0, emotes: [], chat: [] })
  return tallies.get(name)
}
const add = (counts, key, n = 1) => { counts[key] = (counts[key] || 0) + n }
const isPlayer = (e) => attempt(() => e?.typeId === 'minecraft:player', false)

world.afterEvents.playerBreakBlock.subscribe(({ player, brokenBlockPermutation }) => add(tally(player.name).broke, short(brokenBlockPermutation.type.id)))
world.afterEvents.playerPlaceBlock.subscribe(({ player, block }) => add(tally(player.name).placed, short(block.typeId)))
world.afterEvents.itemCompleteUse.subscribe(({ source, itemStack }) => add(tally(source.name).used, short(itemStack.typeId)))
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
  if (!isPlayer(hurtEntity)) return
  const t = tally(hurtEntity.name)
  t.damage += damage
  const by = attempt(() => damageSource.damagingEntity && (isPlayer(damageSource.damagingEntity) ? damageSource.damagingEntity.name : short(damageSource.damagingEntity.typeId)))
  add(t.hurtBy, by || damageSource.cause, damage)
})
world.afterEvents.entityDie.subscribe(({ deadEntity, damageSource }) => {
  const by = attempt(() => damageSource.damagingEntity)
  const kind = attempt(() => short(deadEntity.typeId), 'gone')
  if (isPlayer(by)) add(tally(by.name).killed, kind === 'player' ? deadEntity.name : kind)
  if (isPlayer(deadEntity)) tally(deadEntity.name).deaths.push({ cause: damageSource.cause, by: by && attempt(() => by.name || short(by.typeId)), tick: system.currentTick, at: whole(deadEntity.location) })
})

attempt(() => world.afterEvents.playerEmote.subscribe(({ player, personaPieceId }) => tally(player.name).emotes.push(personaPieceId)))

const last = new Map()
system.runInterval(() => {
  for (const p of world.getAllPlayers()) {
    const t = tally(p.name)
    const at = p.location
    const dim = short(p.dimension.id)
    const old = last.get(p.name)
    if (old?.dim === dim) {
      const step = Math.hypot(at.x - old.at.x, at.z - old.at.z)
      const seat = attempt(() => p.getComponent('minecraft:riding')?.entityRidingOn)
      if (step < 12) { if (seat) add(t.rode, short(seat.typeId), step); else t.walked += step }
    }
    if (p.isSleeping) t.slept += 5
    add(t.dimensions, dim, 5)
    t.fell = Math.max(t.fell, attempt(() => p.fallDistance, 0) || 0)
    last.set(p.name, { at, dim })
  }
}, 5)

// How the head turns, from one tick to the next. Nobody turns by more than 60 degrees in a twentieth of a second.
const heads = new Map()
const jumping = new Set()
system.runInterval(() => {
  for (const p of world.getAllPlayers()) {
    const now = p.getRotation()
    const old = heads.get(p.name)
    heads.set(p.name, now)
    if (!old) continue
    const by = Math.hypot(((now.y - old.y + 540) % 360) - 180, now.x - old.x)
    const t = tally(p.name)
    if (p.isSneaking) t.crouched++
    if (p.isJumping && !jumping.has(p.name)) t.jumped++
    if (p.isJumping) jumping.add(p.name); else jumping.delete(p.name)
    t.turned += by
    t.mostTurn = Math.max(t.mostTurn, by)
    if (by > 60) t.jerks++
  }
}, 1)

// ---- What there is ----

function thing (item) {
  if (!item) return null
  const wear = attempt(() => item.getComponent('minecraft:durability'))
  const enchanted = attempt(() => item.getComponent('minecraft:enchantable')?.getEnchantments().map(e => `${e.type.id} ${e.level}`), [])
  const kind = attempt(() => item.getComponent('minecraft:potion')?.potionEffectType?.id)
  return { id: short(item.typeId), n: item.amount, ...(item.nameTag && { name: item.nameTag }), ...(wear?.damage && { worn: wear.damage, of: wear.maxDurability }), ...(enchanted?.length && { enchanted }), ...(kind && { kind }) }
}

function* cells ([x1, y1, z1], [x2, y2, z2]) {
  for (let y = Math.min(y1, y2); y <= Math.max(y1, y2); y++) for (let x = Math.min(x1, x2); x <= Math.max(x1, x2); x++) for (let z = Math.min(z1, z2); z <= Math.max(z1, z2); z++) yield { x, y, z }
}

function describe (e) {
  const has = (name) => attempt(() => e.getComponent(`minecraft:${name}`))
  // (Whose it is, it doesn't tell once it's tame.)
  const wild = ['tameable', 'tamemount'].map(has).find(Boolean)
  const tame = !!has('is_tamed') || !!attempt(() => wild.isTamed || wild.isTamedToPlayer)
  return {
    type: short(e.typeId), at: whole(e.location), ...(e.nameTag && { name: e.nameTag }),
    health: attempt(() => e.getComponent('minecraft:health').currentValue),
    ...((tame || wild) && { tame }),

    ...(has('is_baby') && { baby: true }), ...(has('is_saddled') && { saddled: true }), ...(has('is_sheared') && { sheared: true }),
    ...(attempt(() => e.getComponent('minecraft:item')) && { item: thing(e.getComponent('minecraft:item').itemStack) })
  }
}

const answers = {
  // How fast the server really runs: compare two answers.
  clock: () => ({ tick: system.currentTick, day: world.getTimeOfDay(), players: world.getAllPlayers().map(p => p.name) }),

  player (name) {
    const p = world.getAllPlayers().find(p => p.name === name)
    if (!p) return null
    const bag = p.getComponent('minecraft:inventory').container
    const worn = p.getComponent('minecraft:equippable')
    const food = attempt(() => p.getComponent('minecraft:player.hunger').currentValue)
    return {
      at: whole(p.location), dimension: short(p.dimension.id), health: p.getComponent('minecraft:health').currentValue, food,
      level: p.level, xp: p.getTotalXp(), held: p.selectedSlotIndex, sleeping: p.isSleeping, swimming: p.isSwimming, onGround: p.isOnGround, inWater: p.isInWater,
      riding: attempt(() => short(p.getComponent('minecraft:riding').entityRidingOn.typeId)),
      effects: p.getEffects().map(e => `${short(e.typeId)} ${e.amplifier + 1}`),
      bag: Array.from({ length: bag.size }, (_, i) => thing(bag.getItem(i))).map((t, slot) => t && { slot, ...t }).filter(Boolean),
      worn: Object.fromEntries(['Head', 'Chest', 'Legs', 'Feet', 'Offhand'].map(s => [s.toLowerCase(), thing(worn.getEquipment(s))]).filter(([, t]) => t))
    }
  },

  tally: (name) => tally(name),
  forget: (name) => tallies.delete(name),

  block (x, y, z, dim) {
    const b = dimension(dim).getBlock({ x, y, z })
    return b ? { id: short(b.typeId), states: b.permutation.getAllStates() } : null // null: not loaded
  },

  // How many of each block between two corners, without changing anything. `air` is left out.
  count (a, b, dim) {
    const d = dimension(dim)
    const counts = {}
    let unloaded = 0
    for (const at of cells(a, b)) {
      const block = attempt(() => d.getBlock(at))
      if (!block) unloaded++
      else if (!block.isAir) add(counts, short(block.typeId))
    }
    return { counts, unloaded }
  },

  // Everything between two corners as one word per block, to compare before and after. For small places.
  blocks (a, b, dim) {
    const d = dimension(dim)
    return [...cells(a, b)].map(at => { const block = attempt(() => d.getBlock(at)); return block ? short(block.typeId) : '?' })
  },

  // What's in every chest, barrel, furnace and so on between two corners.
  chests (a, b, dim) {
    const d = dimension(dim)
    const found = []
    for (const at of cells(a, b)) {
      const block = attempt(() => d.getBlock(at))
      const box = attempt(() => block?.getComponent('minecraft:inventory')?.container)
      if (box) found.push({ id: short(block.typeId), at: [at.x, at.y, at.z], size: box.size, items: Array.from({ length: box.size }, (_, i) => thing(box.getItem(i))).filter(Boolean) })
    }
    return found
  },

  // Spots on solid ground where a monster could stand and no block gives light.
  dark (a, b, dim) {
    const d = dimension(dim)
    const spots = []
    for (const at of cells(a, b)) {
      const block = attempt(() => d.getBlock(at))
      if (!block?.isAir || !attempt(() => block.above()?.isAir) || attempt(() => block.below()?.isAir || block.below()?.isLiquid || /leaves|glass/.test(block.below().typeId), true)) continue
      if (d.getLightLevel ? attempt(() => d.getLightLevel(at), 15) === 0 : false) spots.push([at.x, at.y, at.z])
    }
    return { canTell: !!d.getLightLevel, spots: spots.length, some: spots.slice(0, 10) }
  },

  near (x, y, z, r, type, dim) {
    return dimension(dim).getEntities({ location: { x, y, z }, maxDistance: r, ...(type && { type }) }).filter(e => !isPlayer(e)).map(describe)
  },

  // The highest block at a place, and whether that is something to stand on.
  ground (x, z, dim) {
    return attempt(() => { const b = dimension(dim).getTopmostBlock({ x, z }); return b ? { y: b.location.y + 1, id: short(b.typeId) } : null }, null)
  },

  // Orders for the server, many at once: the console itself takes only about one a tick.
  run: (lines, dim) => lines.map(line => { try { return dimension(dim).runCommand(line).successCount } catch (e) { return String(e.message || e) } })
}

const asked = new Map() // orders longer than one line come in pieces
system.afterEvents.scriptEventReceive.subscribe(({ id, message }) => {
  if (id !== 'witness:ask') return
  const [number, piece, pieces] = message.split(' ', 3)
  const text = message.slice(number.length + piece.length + pieces.length + 3)
  const parts = asked.get(number) || []
  parts[Number(piece)] = text
  asked.set(number, parts)
  if (parts.filter(p => p !== undefined).length < Number(pieces)) return
  asked.delete(number)
  const answer = JSON.parse(parts.join('')).map(({ what, args }) => { try { return { ok: answers[what](...args) ?? null } } catch (e) { return { error: String(e.message || e) } } })
  const out = JSON.stringify(answer).replace(/[^\x20-\x7e]/g, c => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0'))
  const count = Math.ceil(out.length / PIECE)
  for (let i = 0; i < count; i++) console.warn(`WITNESS ${number} ${i} ${count} ${out.slice(i * PIECE, (i + 1) * PIECE)}<<`)
}, { namespaces: ['witness'] })

system.run(() => console.warn('WITNESS ready'))
