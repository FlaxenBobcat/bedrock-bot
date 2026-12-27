// Tries the bot on a real Bedrock server: node tools/live-test.js --server <folder> [--bot <program>] [--keep]
// See docs/live-test.md. Not part of "cargo test", because it needs the server's program.
//
// The server folder is only read. The run uses a copy with a new world and its own ports.

const { parseArgs } = require('node:util')
const fs = require('node:fs')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const zlib = require('node:zlib')
const { EXE, PROGRAM, HOME, sleep, say, until, claimPorts, copyServer, startServer, stopServer, startBot } = require('./test-server')

const { values: opt } = parseArgs({
  options: {
    server: { type: 'string', default: process.env.BDS },
    bot: { type: 'string', default: PROGRAM },
    home: { type: 'string', default: HOME },
    seed: { type: 'string', default: '1' },
    food: { type: 'string' }, // only watch how much food an idle bot lays in, for this many seconds
    gather: { type: 'boolean', default: false }, // only tell a bot to gather food, whatever it finds
    smoker: { type: 'boolean', default: false }, // only cook food in a smoker, its own and one that stands there
    pens: { type: 'boolean', default: false }, // only look after a pen of animals
    villagers: { type: 'boolean', default: false }, // only trade with villagers
    tame: { type: 'boolean', default: false }, // only tame animals
    trees: { type: 'boolean', default: false }, // only cut trees, and see that they're planted again
    rides: { type: 'boolean', default: false }, // only ride a boat, a horse and a minecart
    light: { type: 'boolean', default: false }, // only light a dark hall, and see whether monsters stay away
    nether: { type: 'boolean', default: false }, // only build a portal, go to the Nether and come back
    duels: { type: 'string' }, // only fight, in these styles: crystals,mace,carts,pearls
    rounds: { type: 'string', default: '1' }, // how often every pair fights
    pairs: { type: 'string', default: '4' }, // how many pairs fight at the same time, the styles shared out among them
    chests: { type: 'boolean', default: false }, // only what's in the chests at home
    build: { type: 'boolean', default: false }, // only dig out and build a cellar with a full bag
    enchant: { type: 'boolean', default: false }, // only an enchanting table
    repair: { type: 'boolean', default: false }, // only an anvil
    brew: { type: 'boolean', default: false }, // only a brewing stand
    chores: { type: 'boolean', default: false }, // only what a bot does about home by itself
    raid: { type: 'boolean', default: false }, // only fight off a raid on a village, two bots together
    wither: { type: 'boolean', default: false }, // only make a wither and kill it, two bots together
    dragon: { type: 'boolean', default: false }, // only go to the End and kill the dragon, two bots together
    aid: { type: 'boolean', default: false }, // only a bot in diamond that helps one with nothing, and the walls that one puts up
    warn: { type: 'boolean', default: false }, // only whether one of the bots warns a player about what's behind them
    guard: { type: 'boolean', default: false }, // only two bots that guard a place, from mobs and from a player who attacks
    restart: { type: 'boolean', default: false }, // only the restart of the server
    keep: { type: 'boolean', default: false } // leave the server and the bots running until Ctrl+C
  }
})

const RUN_LIMIT = (opt.repair ? 200000 : 0) + (opt.light || opt.enchant || opt.brew || opt.rides || opt.aid || opt.repair || opt.warn || opt.guard ? 180000 : 0) + (opt.duels ? 240000 + 500000 * opt.rounds : 240000) + (Number(opt.food) || 0) * 1000 + (opt.pens || opt.nether || opt.raid ? 360000 : 0) + (opt.gather ? 900000 : 0) + (opt.smoker ? 240000 : 0) + (opt.build || opt.tame || opt.chores || opt.trees || opt.wither ? 600000 : 0) + (opt.dragon ? 1200000 : 0)
const NAMES = ['TestBotWalk', 'TestBotMine', 'TestBotFood', 'TestBotDie'] // names the bot knows as its own kind
const RETRY = [10, 1, 10, 1] // seconds before rejoining: 10 is the usual, those with 1 go through the gate
const results = []

// One check. A failure is noted and the rest goes on.
async function check (name, run) {
  const start = Date.now()
  let error = null
  let note = ''
  try { note = await run() || '' } catch (e) { error = e }
  results.push({ name, ok: !error })
  say(`${error ? 'FAIL' : 'pass'}  ${name} (${((Date.now() - start) / 1000).toFixed(1)} s)${error ? `: ${error.message}` : note && `: ${note}`}`)
  return !error
}

// ---- The door ----

// A server takes connections a while before it has finished starting. This door in front of it opens at that very moment,
// so that the bots behind it always come too early.
function gate (port, to) {
  const g = { waiting: [], open: true }
  g.pass = (c) => { const s = net.connect(to, '127.0.0.1'); for (const [a, b] of [[c, s], [s, c]]) a.on('error', () => b.destroy()).pipe(b) }
  g.server = net.createServer((c) => { c.on('error', () => {}); if (g.open) g.pass(c); else g.waiting.push(c) }).listen(port, '127.0.0.1')
  g.unlock = () => { g.open = true; for (const c of g.waiting.splice(0)) g.pass(c) }
  return g
}

// Somebody who only joins and types, for trying out orders in chat: one of our bots that nobody gives orders.
async function joinPlayer (name, folder, port) {
  const b = startBot(opt.bot, name, folder, port, false, { reconnectSeconds: 0, survival: false })
  await until(`${name} joining`, 30, () => { if (b.exit !== undefined) throw new Error(`${name} ended: ${b.log.slice(-300)}`); return b.spawns() > 0 })
  return { name, type: (message) => b.ask(`say ${message}`, /Command from console: .*/), log: () => b.log, leave: b.leave }
}

// ---- What is tried ----

const apart = (a, b) => Math.hypot(a.x - b.x, a.z - b.z)

// The bot and the server have to agree on where it is.
async function agree (server, bot, within = 1.5) {
  let gap
  await until('the bot and the server agreeing on the place', 10, async () => {
    const [there, { position }] = await Promise.all([server.where(bot.name), bot.state()])
    gap = Math.max(apart(there, { x: position.x + 0.5, z: position.z + 0.5 }), Math.abs(there.y - position.y))
    return gap <= within
  }).catch((e) => { throw new Error(`${e.message} (${gap?.toFixed(1)} blocks apart)`) })
}

async function seesGround (bot) {
  const reply = await bot.ask('map', /Mapped \d+ chunks.*/)
  return !/Mapped 0 |unknown/.test(reply) && reply
}

async function walking (server, bot) {
  await check('reads the map', async () => {
    const reply = await until('the map', 20, () => seesGround(bot))
    await agree(server, bot)
    return reply
  })
  await check('walks to a place', async () => {
    const from = await server.where(bot.name)
    const to = { x: Math.floor(from.x) + 12, z: Math.floor(from.z) + 6 }
    await bot.order('goto', String(to.x), String(to.z))
    await until('arriving, as the server sees it', 45, async () => apart(await server.where(bot.name), { x: to.x + 0.5, z: to.z + 0.5 }) < 2)
    await agree(server, bot)
    return `${apart(from, to).toFixed(0)} blocks`
  })
}

async function mining (server, bot) {
  await check('mines wood', async () => {
    await bot.order('mine', 'wood', '3')
    await until('3 logs in its bag', 75, async () => await bot.has(/_(log|stem)$/) >= 3)
  })
  await check('crafts a pickaxe', async () => {
    const reply = await bot.order('get', 'wooden_pickaxe')
    await until(`a pickaxe (it said: ${reply})`, 60, () => bot.has(/^wooden_pickaxe$/))
    await server.ask(`testfor @a[name=${bot.name},hasitem={item=wooden_pickaxe}]`, /Found/)
  })
}

async function eating (server, bot) {
  await check('eats when hungry', async () => {
    await server.ask(`give ${bot.name} cooked_beef 8`, /Gave|given/i)
    await until('the food in its bag', 10, () => bot.has(/^cooked_beef$/))
    server.tell(`effect ${bot.name} hunger 20 255 true`)
    const low = await until('getting hungry', 30, async () => { const { hunger } = await bot.state(); return hunger < 15 && { hunger } })
    server.tell(`effect ${bot.name} clear`)
    await until('a meal', 30, async () => await bot.has(/^cooked_beef$/) < 8 && (await bot.state()).hunger > low.hunger)
  })
}

async function dying (server, bot) {
  await check('respawns after dying', async () => {
    await server.ask(`kill ${bot.name}`, /Killed/)
    await until('noticing its death', 10, () => /Died \(/.test(bot.log))
    await until('being alive again', 20, async () => { const s = await bot.state(); return s.health > 0 && !/^Dead/.test(s.task) })
    await agree(server, bot)
    const from = await server.where(bot.name)
    await bot.order('goto', '~3', '~0')
    await until('walking after the respawn, as the server sees it', 20, async () => apart(await server.where(bot.name), from) > 1.5)
  })
  await check('goes to the Nether and back', async () => {
    for (const [name, id] of [['nether', 1], ['overworld', 0]]) {
      await server.ask(`execute in ${name} run tp ${bot.name} 0 ${id ? 129 : 200} 0`, /Teleported/)
      await until(`being in the ${name}`, 20, async () => (await server.where(bot.name)).dimension === id)
      if (id) await until('the map there', 20, () => seesGround(bot))
      await agree(server, bot)
    }
  })
}

// Bots have to keep to the list of who may give orders in chat.
async function chatting (food, folder, port) {
  let people = []
  await check('takes orders in chat', async () => {
    people = await Promise.all(['TestPlayer', 'TestStranger'].map(n => joinPlayer(n, folder, port)))
    const [player, other] = people
    const obeys = async (from) => {
      const start = food.log.length
      await from.type('!pos')
      await until(`hearing ${from.name}`, 10, () => food.log.includes(`<${from.name}> !pos`, start))
      await sleep(1000)
      return food.log.includes(`Command from ${from.name}`, start)
    }
    const listed = await obeys(player)
    const stranger = await obeys(other)
    if (!listed) throw new Error('ignored a player on its list')
    if (stranger) throw new Error('obeyed a player who is not on its list')
    food.configure({ listenTo: ['TestStranger'] })
    await sleep(2500)
    if (!await obeys(other)) throw new Error('ignored a player added while it was playing')
    if (await obeys(player)) throw new Error('obeyed a player taken off while it was playing')
    return 'only from players on its list, also after changing the list'
  })
  for (const p of people) p.leave()
}

// Different animals and ripe carrots around a bot that's told to get food, and not which. It has to use more than one of
// them, end by itself with cooked food, and leave a pair of each animal it hunted.
async function gathering (server, bot) {
  await check('gathers whatever food there is', async () => {
    const at = await server.where(bot.name)
    const [x, y, z] = [Math.floor(at.x), Math.floor(at.y), Math.floor(at.z)]
    for (const [animal, n] of [['cow', 5], ['pig', 5], ['sheep', 4], ['chicken', 4]]) {
      for (let i = 0; i < n; i++) server.tell(`execute as ${bot.name} at @s run summon ${animal} ~${8 + i * 2} ~2 ~${animal.length * 3 - 14}`)
    }
    server.tell(`fill ${x - 9} ${y - 1} ${z - 2} ${x - 6} ${y - 1} ${z + 2} farmland`)
    server.tell(`fill ${x - 9} ${y} ${z - 2} ${x - 6} ${y} ${z + 2} carrots ["growth"=7]`)
    await sleep(3000)
    const start = bot.log.length
    const began = Date.now()
    say(`  It said: ${await bot.order('food')}`)
    const said = await until('it being done', 840, () => /(?:I have about|I had to give up)[^\r\n]*/.exec(bot.log.slice(start))?.[0])
    const items = (await bot.state()).items.filter(Boolean)
    const food = items.filter(i => /^(cooked_|carrot$|bread$|baked_potato$)/.test(i.id)).map(i => `${i.count} ${i.id}`)
    const raw = items.filter(i => /^(beef|porkchop|mutton|chicken|rabbit)$/.test(i.id))
    if (/give up/.test(said)) throw new Error(said)
    if (food.length < 2) throw new Error(`only ${food.join(', ') || 'nothing'} (${said})`)
    if (raw.length) throw new Error(`left ${raw.map(i => i.id).join(', ')} raw`)
    return `${food.join(', ')} in ${Math.round((Date.now() - began) / 1000)} s. ${said}`
  })
}

// Food goes in a smoker: one the bot makes, and one that's standing a short walk away. Ore goes in a furnace, or in a blast furnace
// that's standing there.
async function smoking (server, bot) {
  const give = (items) => { for (const [item, n] of Object.entries(items)) server.tell(`give ${bot.name} ${item} ${n}`) }
  // Has it get these, and gives the time that took and what it said about cooking.
  const cook = async (wanted, count, seconds) => {
    const [from, began] = [bot.log.length, Date.now()]
    await bot.order('get', wanted, String(count))
    await until(`${count} ${wanted}`, seconds, async () => await bot.has(new RegExp(`^${wanted}$`)) >= count)
    await until('it being done', 40, async () => !(await bot.state()).job)
    return { took: Math.round((Date.now() - began) / 1000), log: bot.log.slice(from) }
  }
  await check('makes a smoker and cooks in it', async () => {
    give({ stone_pickaxe: 1, crafting_table: 1, cobblestone: 16, oak_log: 6, coal: 8, beef: 12 })
    await until('its things', 10, () => bot.has(/^beef$/))
    const { took, log } = await cook('cooked_beef', 12, 150)
    if (!/in a smoker/.test(log)) throw new Error('it never said it used a smoker')
    await until('the smoker back in its bag', 20, () => bot.has(/^smoker$/))
    await server.ask(`testfor @a[name=${bot.name},hasitem={item=cooked_beef,quantity=12..}]`, /Found/)
    return `12 steaks in ${took} s, everything included`
  })
  await check('walks to a smoker that stands there', async () => {
    const at = await server.where(bot.name)
    const [x, y, z] = [Math.floor(at.x) + 16, Math.floor(at.y), Math.floor(at.z)]
    server.tell(`clear ${bot.name}`)
    server.tell(`fill ${x - 2} ${y} ${z - 2} ${x + 2} ${y + 3} ${z + 2} air`)
    server.tell(`fill ${x - 2} ${y - 1} ${z - 2} ${x + 2} ${y - 1} ${z + 2} stone`)
    server.tell(`setblock ${x} ${y} ${z} smoker`)
    give({ stone_pickaxe: 1, furnace: 1, coal: 8, chicken: 8 })
    await until('its things', 10, () => bot.has(/^chicken$/))
    const { took, log } = await cook('cooked_chicken', 8, 120)
    if (!/in a smoker/.test(log)) throw new Error('it never said it used a smoker')
    await server.ask(`testforblock ${x} ${y} ${z} smoker`, /Successfully found/)
    return `8 chickens in ${took} s`
  })
  await check('smelts iron in its furnace, beside the smoker', async () => {
    give({ raw_iron: 3 })
    await until('its iron', 10, () => bot.has(/^raw_iron$/))
    const { took, log } = await cook('iron_ingot', 3, 120)
    if (!/in a furnace/.test(log)) throw new Error('it never said it used a furnace')
    return `3 ingots in ${took} s`
  })
  await check('smelts iron in a blast furnace that stands there', async () => {
    const at = await server.where(bot.name)
    const [x, y, z] = [Math.floor(at.x) + 5, Math.floor(at.y), Math.floor(at.z)]
    server.tell(`fill ${x - 1} ${y} ${z - 1} ${x + 1} ${y + 2} ${z + 1} air`)
    server.tell(`setblock ${x} ${y} ${z} blast_furnace`)
    give({ raw_iron: 8, coal: 2 })
    await until('its iron', 10, () => bot.has(/^raw_iron$/))
    const { took, log } = await cook('iron_ingot', 8, 120)
    if (!/in a blast furnace/.test(log)) throw new Error('it never said it used a blast furnace')
    await server.ask(`testforblock ${x} ${y} ${z} blast_furnace`, /Successfully found/)
    return `8 ingots in ${took} s`
  })
}

// How much food a bot with nothing to do lays in, with animals around it.
async function stocking (server, bot) {
  await check('lays in food', async () => {
    const at = await server.where(bot.name)
    for (const [animal, n] of [['cow', 8], ['sheep', 6], ['pig', 6], ['chicken', 6]]) {
      for (let i = 0; i < n; i++) server.tell(`execute as ${bot.name} at @s run summon ${animal} ~${8 + i % 4 * 2} ~2 ~${(i >> 2) * 3 - 4}`)
    }
    say(`Animals put down near ${Math.round(at.x)}, ${Math.round(at.z)}; watching for ${opt.food} s`)
    const { FOOD, RAW } = { FOOD: { cooked_beef: 8, cooked_porkchop: 8, cooked_mutton: 6, cooked_chicken: 6, cooked_rabbit: 5, bread: 5, apple: 4, baked_potato: 5, carrot: 3 }, RAW: /^(beef|porkchop|mutton|chicken|rabbit)$/ }
    let points = 0
    let raw = 0
    for (const end = Date.now() + opt.food * 1000; Date.now() < end; await sleep(30000)) {
      const s = await bot.state()
      const items = s.items.filter(Boolean)
      points = items.reduce((n, i) => n + (FOOD[i.id] || 0) * i.count, 0)
      raw = items.filter(i => RAW.test(i.id)).reduce((n, i) => n + i.count, 0)
      say(`  ${points} food points ready to eat, ${raw} raw meat, hunger ${s.hunger}, health ${s.health}, ${s.task}`)
    }
    if (!points) throw new Error('nothing to eat in its bag at the end')
    return `${points} food points, ${(points / 20).toFixed(1)} full hunger bars`
  })
}

// Lights a dark hall high up in the air, and counts the monsters that come up in it before and after.
async function lighting (server, bot) {
  const [x, y, z, half, seconds] = [1000, 150, 1000, 22, 45]
  const inside = `x=${x - half},y=${y},z=${z - half},dx=${half * 2},dy=3,dz=${half * 2}`
  const monsters = async () => {
    server.tell('gamerule domobspawning false')
    server.tell('kill @e[type=!player]')
    await sleep(1000)
    server.tell('gamerule domobspawning true')
    const seen = new Set()
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(1000)) {
      const from = server.log.length
      server.tell(`tag @e[family=monster,${inside},tag=!seen] add seen`)
      await sleep(300)
      for (const m of server.log.slice(from).matchAll(/Added tag 'seen' to (?:(\d+) entities|\S+)/g)) for (let i = 0; i < (Number(m[1]) || 1); i++) seen.add(seen.size)
    }
    server.tell('gamerule domobspawning false')
    server.tell('kill @e[type=!player]')
    return seen.size
  }
  let before
  const ready = await check('monsters come up in a dark hall', async () => {
    server.tell(`effect ${bot.name} resistance 1000 255 true`)
    await until('the hall', 60, async () => {
      server.tell(`tp ${bot.name} ${x} ${y} ${z}`)
      await sleep(1500)
      const from = server.log.length
      server.tell(`fill ${x - half - 1} ${y - 1} ${z - half - 1} ${x + half + 1} ${y + 4} ${z + half + 1} stone`)
      server.tell(`fill ${x - half} ${y} ${z - half} ${x + half} ${y + 3} ${z + half} air`)
      await server.ask('time query gametime', /game ?time/i, 30)
      return (server.log.slice(from).match(/[1-9]\d* blocks filled/g) || []).length === 2
    })
    for (const dx of [-11, 0, 11]) for (const dz of [-11, 11]) server.tell(`fill ${x + dx} ${y} ${z + dz} ${x + dx} ${y + 3} ${z + dz} stone`)
    server.tell(`tp ${bot.name} ${x - half + 1} ${y} ${z - half + 1}`)
    await until('standing in it', 15, async () => (await bot.state()).position?.y === y)
    before = await monsters()
    if (!before) throw new Error(`none in ${seconds} s, so this says nothing`)
    return `${before} in ${seconds} s`
  })
  if (!ready) return
  await check('lights it', async () => {
    await server.ask(`give ${bot.name} torch 64`, /Gave|given/i)
    await until('the torches in its bag', 10, () => bot.has(/^torch$/))
    const from = bot.log.length
    await bot.order('light', String(half), 'at', String(x), String(y), String(z))
    const [said] = await until('its report', 150, () => /(Done: I put down|I put no torches|I had to give up).*/.exec(bot.log.slice(from)))
    if (!/No dark spot is left/.test(said)) throw new Error(said)
    return said
  })
  await check('monsters stay away', async () => {
    const after = await monsters()
    if (after) throw new Error(`${after} came up in ${seconds} s, and ${before} before`)
    return `none in ${seconds} s, and ${before} before`
  })
}

// A storeroom in the air: the bot looks in the chests by itself, puts things away, and brings them again.
async function storing (server, bot, folder, port) {
  const [x, y, z] = [1000, 150, 1000]
  const at = (dx, dz, dy = 0) => `${x + dx} ${y + dy} ${z + dz}`
  // The chests, by what goes in them to begin with. The two in the middle are one double chest, and nobody can get to the last.
  const chests = [
    { at: at(-6, -8), block: 'chest ["minecraft:cardinal_direction"="south"]', items: { cobblestone: 64 } },
    { at: at(0, -8), block: 'chest ["minecraft:cardinal_direction"="south"]', items: { iron_ingot: 40 } },
    { at: at(1, -8), block: 'chest ["minecraft:cardinal_direction"="south"]', items: {} },
    { at: at(6, -8), block: 'barrel', items: { bread: 5 } },
    { at: at(8, 3), block: 'chest ["minecraft:cardinal_direction"="north"]', items: { diamond: 9 } }
  ]
  const player = await joinPlayer('TestPlayer', folder, port)
  const ready = await check('a storeroom', async () => {
    server.tell('effect @a resistance 1000 255 true') // or they fall to their death before there's a floor
    server.tell(`tickingarea add ${at(-16, -16)} ${at(16, 16)} store true`)
    await until('the floor', 60, async () => {
      server.tell(`tp ${bot.name} ${at(0, 0, 1)}`)
      server.tell(`tp ${player.name} ${at(3, 3, 1)}`)
      await sleep(1500)
      const from = server.log.length
      server.tell(`fill ${at(-14, -14, -1)} ${at(14, 14, -1)} stone`)
      await server.ask('time query gametime', /game ?time/i, 30)
      return /[1-9]\d* blocks filled/.test(server.log.slice(from))
    })
    for (const c of chests) {
      await server.ask(`setblock ${c.at} ${c.block}`, /Block placed/i)
      let slot = 0
      for (const [item, n] of Object.entries(c.items)) await server.ask(`replaceitem block ${c.at} slot.container ${slot++} ${item} ${n}`, /Replaced/i)
    }
    server.tell(`fill ${at(7, 2)} ${at(9, 4, 2)} glass keep`)
    await until('both standing on the floor', 30, async () => {
      server.tell(`tp ${bot.name} ${at(0, 0)}`)
      server.tell(`tp ${player.name} ${at(3, 3)}`)
      await sleep(2000)
      return (await bot.state()).position?.y === y && Math.abs((await server.where(player.name)).y - y) < 0.5 && seesGround(bot)
    })
  })
  if (!ready) return player.leave()

  await check('looks in the chests by itself', async () => {
    await until('seeing the chest', 20, async () => /I'll use/.test(await bot.order('home', String(x), String(y), String(z - 8)).catch(() => '')))
    const all = await until('knowing what is in them', 60, async () => { const r = await bot.order('tell', 'what is in the chests?'); return /the 3 chests/.test(r) && r })
    for (const w of ['64 cobblestone', '40 iron ingot', '5 bread']) if (!all.includes(w)) throw new Error(`it said: ${all}`)
    if (/diamond/.test(all)) throw new Error('it got into the chest behind glass')
    return all
  })
  await check('puts its loot away by itself', async () => {
    // One stack at a time, so that the bag fills up. Two of the kinds have a chest already.
    for (const [item, n] of [['cobblestone', 10], ['raw_iron', 6], ['bone', 6], ['oak_log', 6]]) for (let i = 0; i < n; i++) server.tell(`give ${bot.name} ${item} 64`)
    server.tell(`give ${bot.name} iron_sword 1`)
    await until('the things in its bag', 20, async () => await bot.has(/^raw_iron$/) === 384 && await bot.has(/^iron_sword$/) === 1)
    await until('an empty bag', 60, async () => await bot.has(/^(raw_iron|bone)$/) === 0 && await bot.has(/^cobblestone$/) <= 64)
    if (!await bot.has(/^iron_sword$/)) throw new Error('it gave up its sword')
    // It counts what's in the chest once it has closed it.
    const reply = await until('the cobblestone counted', 10, async () => { const r = await bot.order('stock', 'cobblestone'); return /640 cobblestone|576 cobblestone/.test(r) && r })
    if (!reply.includes(chests[0].at.replaceAll(' ', ', '))) throw new Error(`it said: ${reply}`)
    return reply
  })
  await check('brings something from the chests', async () => {
    await player.type(`!bring iron 25 ${player.name}`)
    await until('25 iron in the bag of the player, as the server sees it', 60, async () => {
      const from = server.log.length
      server.tell(`testfor @a[name=${player.name},hasitem={item=iron_ingot,quantity=25}]`)
      await sleep(500)
      return /Found/.test(server.log.slice(from))
    })
    const reply = await until('15 left', 10, async () => { const r = await bot.order('stock', 'iron'); return /\b15 iron/.test(r) && r })
    return reply
  })
  await check('fetches from the chests when asked in a sentence', async () => {
    await player.type(`${bot.name}, get me 5 bread`)
    await until('5 bread in the bag of the player, as the server sees it', 60, async () => {
      const from = server.log.length
      server.tell(`testfor @a[name=${player.name},hasitem={item=bread,quantity=5}]`)
      await sleep(500)
      return /Found/.test(server.log.slice(from))
    })
  })
  await check('notices a chest that has changed or gone', async () => {
    server.tell(`setblock ${chests[3].at} air`)
    server.tell(`replaceitem block ${chests[0].at} slot.container 26 emerald 7`)
    await sleep(1000)
    await bot.order('chests')
    await until('hearing of the chest behind glass', 60, () => /I couldn't get into 1\./.test(bot.log))
    const reply = await until('the emeralds', 60, async () => { const r = await bot.order('tell', 'how many emeralds do we have?'); return /\b7 emerald/.test(r) && r })
    if (!/the 2 chests/.test(await bot.order('stock', 'elytra'))) throw new Error('it still knows the barrel')
    return reply
  })
  player.leave()
}

// A plan in the format of WorldEdit: one closed room of cobblestone.
function cellarPlan (wide, high) {
  const word = (n) => { const b = Buffer.alloc(2); b.writeUInt16BE(n); return b }
  const int = (n) => { const b = Buffer.alloc(4); b.writeInt32BE(n); return b }
  const tag = (type, name, ...rest) => Buffer.concat([Buffer.from([type]), word(name.length), Buffer.from(name), ...rest])
  const number = (name, n) => tag(3, name, int(n))
  const isEdge = (n, long) => n === 0 || n === long - 1
  const isWall = (i) => isEdge(i % wide, wide) || isEdge(Math.floor(i / wide) % wide, wide) || isEdge(Math.floor(i / wide / wide), high)
  const cells = Buffer.from(Array.from({ length: wide * wide * high }, (_, i) => isWall(i) ? 1 : 0))
  return zlib.gzipSync(Buffer.concat([
    tag(10, 'Schematic'), number('Version', 2), number('DataVersion', 3465),
    ...['Width', 'Length'].map(n => tag(2, n, word(wide))), tag(2, 'Height', word(high)),
    tag(10, 'Palette'), number('minecraft:air', 0), number('minecraft:cobblestone', 1), Buffer.from([0]),
    tag(7, 'BlockData', int(cells.length), cells), Buffer.from([0])
  ]))
}

// A hill in the air, in which the bot digs out a cellar with no room in its bag. It has to finish, and what it
// digs has to end up in chests outside, one kind of thing in each.
async function cellar (server, bot, folder) {
  const [x, y, z, wide, high] = [1000, 150, 1000, 9, 6]
  const [low, far] = [y - high, 24]
  fs.mkdirSync(path.join(folder, bot.name, 'plans'), { recursive: true })
  fs.writeFileSync(path.join(folder, bot.name, 'plans', 'cellar.schem'), cellarPlan(wide, high))
  const ready = await check('a hill to dig in', async () => {
    server.tell(`effect ${bot.name} resistance 1000 255 true`)
    server.tell(`tickingarea add ${x - far} ${y} ${z - far} ${x + far} ${y} ${z + far} hill true`)
    // The land comes into reach bit by bit, so the layers may not all be filled the first time. Each counts only once.
    const from = server.log.length
    await until('the hill', 60, async () => {
      server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`)
      await sleep(1500)
      server.tell(`fill ${x - far} ${low - 2} ${z - far} ${x + far} ${y - 4} ${z + far} stone`)
      server.tell(`fill ${x - far} ${y - 3} ${z - far} ${x + far} ${y - 2} ${z + far} dirt`)
      server.tell(`fill ${x - far} ${y - 1} ${z - far} ${x + far} ${y - 1} ${z + far} grass_block`)
      await server.ask('time query gametime', /game ?time/i, 30)
      return (server.log.slice(from).match(/[1-9]\d* blocks filled/g) || []).length === 3
    })
    server.tell(`fill ${x - 4} ${low + 1} ${z - 4} ${x + 3} ${low + 1} ${z - 1} iron_ore`)
    for (let i = 0; i < 12; i++) server.tell(`fill ${x - 22 + i * 4} ${y} ${z - 21} ${x - 22 + i * 4} ${y + 3} ${z - 21} oak_log`)
    server.tell(`give ${bot.name} diamond_pickaxe 1`)
    server.tell(`give ${bot.name} diamond_shovel 1`)
    server.tell(`give ${bot.name} cooked_beef 64`)
    // Nothing that a bot throws away.
    const odd = ['bone', 'string', 'gunpowder', 'leather', 'feather', 'redstone', 'lapis_lazuli', 'gold_ingot', 'emerald', 'quartz', 'ink_sac', 'slime_ball', 'blaze_rod', 'paper', 'book', 'sugar', 'brick', 'glass', 'white_wool', 'red_wool', 'blue_wool', 'glowstone', 'sea_lantern', 'prismarine_shard', 'honeycomb', 'amethyst_shard', 'copper_ingot', 'nautilus_shell', 'magma_cream', 'clock', 'compass', 'name_tag', 'saddle']
    for (const item of odd) server.tell(`give ${bot.name} ${item} 64`)
    await until('its bag', 20, async () => (await bot.state()).items.filter(Boolean).length === 36)
    server.tell(`tp ${bot.name} ${x} ${y} ${z - 12}`)
  })
  if (!ready) return
  let said
  await check('digs out and builds a cellar with a full bag', async () => {
    const from = bot.log.length
    await bot.ask(`build cellar at ${x - wide / 2} ${low} ${z - wide / 2}`, /Reading the plan.*/)
    ;[said] = await until('its report', 540, () => /(Done: \d+ of|I had to give up|I can't).*/.exec(bot.log.slice(from)))
    if (!/Done: (\d{2,}) of \1 blocks/.test(said)) throw new Error(said)
    // The cellar has no door, so it has to open a wall to get out, and close it again.
    const open = /I had to open a wall to get out, and couldn't.*/.exec(bot.log.slice(from))
    if (open) throw new Error(open[0])
    const { x: bx, y: by, z: bz } = (await bot.state()).position
    if (Math.abs(bx - x) < wide / 2 && Math.abs(bz - z) < wide / 2 && by >= low && by < y) throw new Error('it shut itself in')
    return said
  })
  await check('puts what it dug into chests, sorted', async () => {
    const file = path.join(folder, bot.name, 'bots', 'chests.json')
    const chests = fs.existsSync(file) ? Object.values(JSON.parse(fs.readFileSync(file, 'utf8'))).flat() : []
    const all = chests.map(c => `${c.at.join(' ')}: ${Object.entries(c.items).map(([n, p]) => `${p.count} ${n}`).join(', ')}`)
    const total = (name) => chests.reduce((n, c) => n + (c.items[name]?.count || 0), 0)
    if (total('dirt') < 64 || total('bone') < 64 || total('raw_iron') < 24) throw new Error(`too little: ${all.join('; ')}`)
    const mixed = chests.filter(c => ['dirt', 'glass', 'raw_iron', 'bone'].filter(n => c.items[n]).length > 1)
    if (mixed.length) throw new Error(`mixed up: ${all.join('; ')}`)
    // What's written down has to be what the server has.
    const c = chests.find(c => c.items.raw_iron)
    await server.ask(`testforblock ${c.at.join(' ')} chest`, /Successfully found|found the block/i)
    return all.join('; ')
  })
}

// A room in the air to work in, with a floor of 29 by 29.
async function room (server, bot, [x, y, z]) {
  server.tell(`effect ${bot.name} resistance 1000 255 true`)
  await until('the floor', 60, async () => {
    server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`)
    await sleep(1500)
    const from = server.log.length
    server.tell(`fill ${x - 14} ${y - 1} ${z - 14} ${x + 14} ${y - 1} ${z + 14} stone`)
    await server.ask('time query gametime', /game ?time/i, 30)
    return /[1-9]\d* blocks filled/.test(server.log.slice(from))
  })
  await until('standing on it', 30, async () => {
    server.tell(`tp ${bot.name} ${x} ${y} ${z}`)
    await sleep(2000)
    return (await bot.state()).position?.y === y && seesGround(bot)
  })
}

// Gives an order and waits for what the bot says at the end of it.
async function report (bot, seconds, answer, ...order) {
  const from = bot.log.length
  await bot.order(...order)
  const [said] = await until(`what comes of "${order.join(' ')}"`, seconds, () => /(I enchanted|I repaired|I brewed|I had to give up|I have no|I'm |Brew |Enchant ).*/.exec(bot.log.slice(from)))
  if (!answer.test(said)) throw new Error(`it said: ${said}`)
  return said
}

// An enchanting table with 15 bookshelves, and a chest with what it takes. The server says what's enchanted.
async function enchanting (server, bot) {
  const at = [1000, 150, 1000]
  const [x, y, z] = at
  const chest = `${x + 6} ${y} ${z}`
  const has = (item, n) => until(`${n} ${item} in its bag`, 15, async () => await bot.has(new RegExp(`^${item}$`)) === n)
  const give = async (item, n) => { server.tell(`give ${bot.name} ${item} ${n}`); await has(item, n) }
  const ready = await check('a room with an enchanting table', async () => {
    await room(server, bot, at)
    for (const y2 of [y, y + 1]) server.tell(`fill ${x - 2} ${y2} ${z - 7} ${x + 2} ${y2} ${z - 7} bookshelf`)
    server.tell(`fill ${x - 2} ${y} ${z - 6} ${x - 2} ${y} ${z - 4} bookshelf`)
    server.tell(`fill ${x + 2} ${y} ${z - 6} ${x + 2} ${y} ${z - 4} bookshelf`)
    await server.ask(`setblock ${x} ${y} ${z - 5} enchanting_table`, /Block placed/i)
  })
  if (!ready) return
  await check('says no without levels', async () => {
    const said = await bot.order('enchant', 'sword')
    if (!/no experience levels/.test(said)) throw new Error(`it said: ${said}`)
  })
  server.tell(`xp 30L ${bot.name}`)
  await sleep(1000)
  await check('says no without the item', () => report(bot, 20, /I have no iron sword/, 'enchant', 'iron', 'sword'))
  await check('takes the best offer', async () => {
    await give('diamond_pickaxe', 1)
    await give('lapis_lazuli', 10)
    const said = await report(bot, 30, /I enchanted the diamond pickaxe with .*3 levels and 3 lapis lazuli, so I'm at level 27/, 'enchant', 'diamond', 'pickaxe')
    await has('lapis_lazuli', 7)
    await has('diamond_pickaxe', 1)
    return said
  })
  await check('leaves alone what is enchanted already', () => report(bot, 20, /enchanted already/, 'enchant', 'diamond_pickaxe'))
  await check('takes the cheapest offer', async () => {
    await give('book', 5)
    const said = await report(bot, 30, /I enchanted the book with .*1 level and 1 lapis lazuli, so I'm at level 26/, 'enchant', 'book', 'cheap')
    await has('book', 4)
    await has('enchanted_book', 1)
    await has('lapis_lazuli', 6)
    return said
  })
  await check('enchants what it wears', async () => {
    server.tell(`give ${bot.name} iron_chestplate 1`)
    await sleep(3000)
    server.tell(`xp 10L ${bot.name}`)
    await sleep(500)
    const said = await report(bot, 30, /I enchanted the iron chestplate with/, 'enchant', 'your', 'chestplate')
    await sleep(2000)
    const [found] = await server.ask(`testfor @a[name=${bot.name},hasitem={item=iron_chestplate}]`, /Found.*|No targets.*/)
    if (!/Found/.test(found)) throw new Error('the chestplate is gone')
    return said
  })
  await check('takes the item back if nothing suits it', async () => {
    await report(bot, 30, /doesn't offer that/, 'enchant', 'book', 'with', 'swift', 'sneak')
    await has('book', 4)
    await has('lapis_lazuli', 3)
  })
  await check('loses nothing when told to stop', async () => {
    // At any moment of it: the table keeps nothing. So the count has to add up every time, done or not.
    const books = async () => await bot.has(/book$/)
    for (let ms = 50; ms <= 650; ms += 50) {
      const before = await books()
      await bot.order('enchant', 'book', 'with', 'swift', 'sneak')
      await sleep(ms)
      await bot.order('stop')
      await sleep(1800)
      if (await books() !== before) throw new Error(`${before} books before, ${await books()} after stopping at ${ms} ms`)
    }
    await has('lapis_lazuli', 3)
  })
  await check('can have a meal in the middle of it', async () => {
    // Its food is far back in the bag, so it has to move it while the table is open. It eats as soon as it's hurt, which
    // has to be in the half second at the table: so more than one try.
    for (let n = 1; n <= 5; n++) {
      server.tell(`effect ${bot.name} instant_health 1 10 true`)
      await sleep(300)
      server.tell(`effect ${bot.name} clear`)
      server.tell(`clear ${bot.name} cooked_beef`)
      server.tell(`clear ${bot.name} book`)
      server.tell(`replaceitem entity ${bot.name} slot.inventory 15 cooked_beef 20`)
      server.tell(`replaceitem entity ${bot.name} slot.inventory 16 book 5`)
      server.tell(`replaceitem entity ${bot.name} slot.inventory 17 lapis_lazuli 9`)
      server.tell(`effect ${bot.name} hunger 60 255 true`)
      await until('getting hungry', 40, async () => (await bot.state()).hunger <= 17)
      server.tell(`effect ${bot.name} clear`)
      await sleep(500)
      const from = bot.log.length
      await bot.order('enchant', 'book', 'cheap')
      for (const end = Date.now() + 10000; Date.now() < end && !/book on the table/.test(bot.log.slice(from));) await sleep(5)
      server.tell(`damage ${bot.name} 4`)
      await until('a meal and the book enchanted', 20, () => /Ate cooked_beef/.test(bot.log.slice(from)) && /I enchanted the book/.test(bot.log.slice(from)))
      await sleep(1500)
      if (await bot.has(/^book$/) !== 4 || await bot.has(/^lapis_lazuli$/) < 8) throw new Error('it lost something')
      if (/on the table(?:(?!enchanted book)[^])*Eating[^]*on the table[^]*enchanted book/.test(bot.log.slice(from))) return `on try ${n}`
    }
    throw new Error('it was never hurt just when it was at the table, so this says nothing')
  })
  await check('gets what it needs from a chest', async () => {
    server.tell(`clear ${bot.name}`)
    await server.ask(`setblock ${chest} barrel`, /Block placed/i)
    await server.ask(`replaceitem block ${chest} slot.container 0 iron_sword 1`, /Replaced/i)
    await server.ask(`replaceitem block ${chest} slot.container 1 lapis_lazuli 5`, /Replaced/i)
    await until('seeing the barrel', 20, async () => /I'll use/.test(await bot.order('home', ...chest.split(' ')).catch(() => '')))
    const said = await report(bot, 60, /I enchanted the iron sword with/, 'enchant', 'sword')
    const [found] = await server.ask(`testfor @a[name=${bot.name},hasitem={item=iron_sword}]`, /Found.*|No targets.*/)
    if (!/Found/.test(found)) throw new Error('the sword is gone')
    return said
  })
}

// A brewing stand and a pool, and a chest with some of what it takes.
async function brewing (server, bot) {
  const at = [1000, 150, 1000]
  const [x, y, z] = at
  const [stand, chest] = [`${x} ${y} ${z - 5}`, `${x + 6} ${y} ${z}`]
  const fill = async (item) => { await server.ask(`replaceitem block ${chest} slot.container ${item}`, /Replaced/i) }
  // The server's word for how many of a potion it has, by the potion's number.
  const has = (item, number, n) => until(`${n} of ${item} ${number}`, 10, async () => {
    const from = server.log.length
    server.tell(`testfor @a[name=${bot.name},hasitem={item=${item},data=${number},quantity=${n}}]`)
    await sleep(300)
    return /Found/.test(server.log.slice(from))
  })
  const ready = await check('a room with a brewing stand', async () => {
    await room(server, bot, at)
    server.tell(`fill ${x - 7} ${y - 2} ${z - 1} ${x - 5} ${y - 2} ${z + 1} glass`)
    server.tell(`fill ${x - 6} ${y - 1} ${z} ${x - 6} ${y - 1} ${z} water`)
    await server.ask(`setblock ${stand} brewing_stand`, /Block placed/i)
    await server.ask(`setblock ${chest} barrel`, /Block placed/i)
    await until('seeing the barrel', 20, async () => /I'll use/.test(await bot.order('home', ...chest.split(' ')).catch(() => '')))
  })
  if (!ready) return
  await check('says what is missing', async () => {
    await fill('0 nether_wart 5')
    await fill('1 glass_bottle 6')
    await bot.order('chests')
    await until('knowing the chest', 20, () => /I know what's in 1 chest/.test(bot.log))
    return report(bot, 20, /I'm missing 1 sugar\./, 'brew', 'swiftness')
  })
  await check('brews three potions, with a meal in between', async () => {
    await fill('2 sugar 3')
    await fill('3 blaze_powder 2')
    await sleep(1500) // it doesn't look again in the same second
    const start = bot.log.length
    await bot.order('chests')
    await until('knowing the chest', 20, () => /I know what's in 1 chest/.test(bot.log.slice(start)))
    server.tell(`replaceitem entity ${bot.name} slot.inventory 20 cooked_beef 20`)
    server.tell(`effect ${bot.name} clear`)
    const from = bot.log.length
    const done = report(bot, 90, /I brewed 3 potions of swiftness/, 'brew', 'swiftness')
    await until('the first step', 40, () => /Brewing: nether wart/.test(bot.log.slice(from)))
    await sleep(4000)
    server.tell(`effect ${bot.name} hunger 60 255 true`)
    await Promise.race([done, until('a meal', 60, () => /Ate cooked_beef/.test(bot.log.slice(from)))])
    server.tell(`effect ${bot.name} clear`)
    const said = await done
    if (!/Ate cooked_beef/.test(bot.log.slice(from))) throw new Error('it never ate')
    await has('potion', 14, 3)
    return said
  })
  await check('takes its bottles back when told to stop', async () => {
    server.tell(`clear ${bot.name} potion`)
    const from = bot.log.length
    await bot.order('brew', 'swiftness')
    await until('the first step', 40, () => /nether_wart into the brewing stand/.test(bot.log.slice(from)))
    await sleep(3000)
    await bot.order('stop')
    await has('potion', 0, 3)
    await until('its nether wart', 10, async () => await bot.has(/^nether_wart$/) > 0)
  })
  await check('starts from what it carries, for more than one round', async () => {
    server.tell(`clear ${bot.name}`)
    await sleep(1000)
    for (let i = 0; i < 4; i++) server.tell(`give ${bot.name} potion 1 4`)
    server.tell(`give ${bot.name} sugar 2`)
    await until('its things', 15, async () => await bot.has(/^sugar$/) === 2 && await bot.has(/^potion$/) === 4)
    const said = await report(bot, 90, /I brewed 4 potions of swiftness/, 'brew', '4', 'swiftness')
    await has('potion', 14, 4)
    return said
  })
  await check('leaves a stand alone that is in use', async () => {
    server.tell(`clear ${bot.name}`)
    server.tell(`give ${bot.name} potion 1 4`)
    server.tell(`give ${bot.name} sugar 1`)
    await until('its things', 15, async () => await bot.has(/^sugar$/) === 1 && await bot.has(/^potion$/) === 1)
    await server.ask(`replaceitem block ${stand} slot.container 1 potion 1 5`, /Replaced/i)
    const said = await report(bot, 90, /something in the brewing stand/, 'brew', '1', 'swiftness')
    await has('potion', 4, 1)
    await has('potion', 5, 0)
    return said
  })
}

// An anvil and a barrel. The bot's own bag, which the server fills, says how worn things are.
async function repairing (server, bot, bots) {
  const at = [1000, 150, 1000]
  const [x, y, z] = at
  const [anvil, chest] = [`${x} ${y} ${z - 5}`, `${x + 6} ${y} ${z}`]
  const things = async () => { const s = await bot.state(); return [...s.items, ...s.armour, s.offhand].filter(Boolean) }
  let hasAnvil = false
  const find = async (item) => (await things()).filter(i => i.id === item)
  const start = async (...all) => {
    // Any use can be an anvil's last.
    if (hasAnvil) server.tell(`setblock ${anvil} anvil`)
    server.tell(`clear ${bot.name}`)
    await until('an empty bag', 15, async () => !(await things()).length)
    for (const [item, n = 1, damage = 0] of all) server.tell(`give ${bot.name} ${item} ${n} ${damage}`)
    await until('its things', 15, async () => (await things()).length >= all.length)
    await sleep(1500)
  }
  const level = async (n) => { server.tell(`xp -100L ${bot.name}`); if (n) server.tell(`xp ${n}L ${bot.name}`); await sleep(1000) }
  const damageOf = async (item, right) => {
    await sleep(1500)
    const found = await find(item)
    if (found.length !== 1 || !right(found[0].damage)) throw new Error(`there's ${JSON.stringify(found)}`)
    return `${found[0].damage} of ${found[0].max} worn`
  }
  const magic = (item) => new RegExp(`^${item}$`)

  if (!await check('a room', () => room(server, bot, at))) return
  await check('says no without an anvil', async () => {
    await start(['diamond_pickaxe', 1, 1200], ['diamond', 5])
    return report(bot, 20, /no anvil within/, 'repair', 'pickaxe')
  })
  await check('makes one of two without an anvil, for no levels', async () => {
    await start(['iron_axe', 1, 200], ['iron_axe', 1, 190])
    const said = await report(bot, 30, /I repaired the iron axe [^.]*\.$/, 'repair', 'axe')
    return `${said} ${await damageOf('iron_axe', d => d > 100 && d < 140)}`
  })
  await server.ask(`setblock ${anvil} anvil`, /Block placed/i)
  hasAnvil = true
  await sleep(1000)
  await check('says no without levels', async () => {
    await start(['diamond_pickaxe', 1, 1200], ['diamond', 5])
    await level(0)
    return report(bot, 20, /takes level 1, and I'm at level 0/, 'repair', 'pickaxe')
  })
  await check('repairs with the material, and keeps enchantments', async () => {
    await level(10)
    server.tell(`enchant ${bot.name} efficiency 3`)
    await sleep(1500)
    const said = await report(bot, 30, /I repaired the diamond pickaxe .*That took 3 levels, so I'm at level 7 now/, 'repair', 'your', 'diamond', 'pickaxe')
    if (await bot.has(magic('diamond')) !== 2) throw new Error(`${await bot.has(magic('diamond'))} diamonds left`)
    const [found] = await server.ask(`enchant ${bot.name} efficiency 3`, /can't be combined.*|succeeded.*|.*ench.*/i)
    return `${said} ${await damageOf('diamond_pickaxe', d => d < 100)}; enchanting it again: ${found}`
  })
  await check('makes one of two at the anvil', async () => {
    await start(['bow', 1, 300])
    server.tell(`enchant ${bot.name} power 2`)
    await sleep(500)
    server.tell(`give ${bot.name} bow 1 340`)
    await sleep(1500)
    const said = await report(bot, 30, /I repaired the bow .*That took 2 levels, so I'm at level 5 now/, 'repair', 'bow')
    return `${said} ${await damageOf('bow', d => d > 150 && d < 260)}`
  })
  await check('repairs what it wears, and puts it back on', async () => {
    await start(['iron_chestplate', 1, 200], ['iron_helmet', 1, 100], ['iron_ingot', 20])
    await until('wearing it', 15, async () => (await bot.state()).armour.filter(Boolean).length === 2)
    await level(20)
    const said = await report(bot, 60, /I repaired the .* and the /, 'repair', 'your', 'armour')
    await until('wearing it again', 15, async () => (await bot.state()).armour.filter(Boolean).length === 2)
    return `${said} ${await damageOf('iron_chestplate', d => d < 30)}, ${await damageOf('iron_helmet', d => d < 30)}`
  })
  await check('takes the shield out of its other hand for it', async () => {
    await start(['shield', 1, 300], ['oak_planks', 8])
    await until('holding it', 15, async () => (await bot.state()).offhand?.id === 'shield')
    const said = await report(bot, 60, /I repaired the shield/, 'repair', 'shield')
    await until('holding it again', 15, async () => { const { offhand } = await bot.state(); return offhand?.id === 'shield' && offhand.damage < 60 })
    return said
  })
  await check('loses nothing when told to stop', async () => {
    for (let ms = 0; ms <= 800; ms += 80) {
      await start(['iron_sword', 1, 200], ['iron_ingot', 5])
      server.tell(`xp 5L ${bot.name}`)
      await bot.order('repair', 'sword')
      await sleep(1100 + ms)
      await bot.order('stop')
      await sleep(1500)
      const [sword] = await find('iron_sword')
      const ingots = await bot.has(magic('iron_ingot'))
      const isWhole = sword && (sword.damage === 200 && ingots === 5 || sword.damage < 200 && ingots === 2)
      if (!isWhole) throw new Error(`${JSON.stringify(sword)} and ${ingots} ingots after stopping at ${1100 + ms} ms`)
    }
  })
  await check('several bots share one anvil', async () => {
    server.tell(`setblock ${anvil} anvil`)
    for (const b of bots) {
      server.tell(`clear ${b.name}`)
      server.tell(`tp ${b.name} ${x + bots.indexOf(b)} ${y} ${z + 2}`)
      server.tell(`xp 20L ${b.name}`)
      server.tell(`give ${b.name} iron_sword 1 200`)
      server.tell(`give ${b.name} iron_ingot 5`)
    }
    await sleep(3000)
    return (await Promise.all(bots.map(async b => {
      const said = await report(b, 60, /I repaired the iron sword/, 'repair', 'sword')
      await sleep(1500)
      const sword = (await b.state()).items.find(i => i?.id === 'iron_sword')
      if (!(sword?.damage < 60) || await b.has(magic('iron_ingot')) !== 2) throw new Error(`${b.name}: ${JSON.stringify(sword)}; ${said}`)
      return sword.damage
    }))).join(', ')
  })
  await check('gets the material from a chest', async () => {
    await start(['diamond_sword', 1, 1500])
    await server.ask(`setblock ${chest} barrel`, /Block placed/i)
    await server.ask(`replaceitem block ${chest} slot.container 0 diamond 10`, /Replaced/i)
    await until('seeing the barrel', 20, async () => /I'll use/.test(await bot.order('home', ...chest.split(' ')).catch(() => '')))
    await level(20)
    const said = await report(bot, 60, /I repaired the diamond sword .*4 levels/, 'repair')
    return `${said} ${await damageOf('diamond_sword', d => d < 50)}`
  })
  await check('sees to its gear by itself with nothing to do', async () => {
    await start(['iron_chestplate', 1, 200], ['iron_ingot', 10], ['cooked_beef', 20])
    const from = bot.log.length
    await bot.order('goto', String(x), String(y), String(z))
    await until('repairing', 240, () => /Repaired the iron chestplate/.test(bot.log.slice(from)))
    return damageOf('iron_chestplate', d => d < 30)
  })
  await check('puts an enchanted tool by before it breaks', async () => {
    await start(['iron_pickaxe', 1, 225])
    server.tell(`enchant ${bot.name} efficiency 1`)
    await sleep(500)
    server.tell(`give ${bot.name} oak_log 6`)
    // Deep enough not to fall through.
    server.tell(`fill ${x - 14} ${y - 4} ${z - 14} ${x + 14} ${y - 4} ${z + 14} bedrock`)
    server.tell(`fill ${x - 14} ${y - 3} ${z - 14} ${x + 14} ${y - 2} ${z + 14} stone`)
    server.tell(`fill ${x - 8} ${y} ${z + 4} ${x - 3} ${y + 2} ${z + 8} stone`)
    await bot.order('get', 'cobblestone', '40')
    await until('40 cobblestone', 150, async () => await bot.has(magic('cobblestone')) >= 40)
    await bot.order('stop')
    const worn = await damageOf('iron_pickaxe', d => d > 230 && d < 250)
    if (!await bot.has(/^(wooden|stone)_pickaxe$/)) throw new Error('it has no other pickaxe')
    return worn
  })
}

// A home in the air with a field, a dark garden, a hut and a wood farther off. The bot isn't told to do anything.
async function choring (server, bot) {
  const [x, y, z] = [1000, 150, 1000]
  const at = (dx, dz, dy = 0) => `${x + dx} ${y + dy} ${z + dz}`
  const blocks = async (place, block) => /Successfully/.test((await server.ask(`testforblock ${place} ${block}`, /Successfully found.*|The block at.*|Cannot test.*/))[0])
  const ripe = Array.from({ length: 24 }, (_, i) => [4 + i % 8, 5 + (i / 8 | 0)])
  // A hut of planks, cobblestone and logs, and trunks by the house: all of it has to be there afterwards.
  const built = [...Array.from({ length: 5 }, (_, i) => [[-9 + i, -10, 'oak_planks'], [-9 + i, -6, 'cobblestone'], [-10, -10 + i, 'oak_log']]).flat(), [-3, 9, 'oak_log'], [-4, 9, 'cobblestone']]
  const intact = async () => { for (const [dx, dz, block] of built) if (!await blocks(at(dx, dz), block)) throw new Error(`the ${block} at ${at(dx, dz)} is gone`) }
  const doing = async (e) => { const s = await bot.state(); throw new Error(`${e.message} (${s.job}; ${s.task}; ${JSON.stringify(s.position)})`) }

  const ready = await check('a home', async () => {
    server.tell(`effect ${bot.name} resistance 1000 255 true`)
    server.tell(`tickingarea add ${at(-24, -24)} ${at(72, 24)} home true`)
    await until('the ground', 60, async () => {
      server.tell(`tp ${bot.name} ${at(0, 0, 1)}`)
      await sleep(1500)
      server.tell(`fill ${at(-20, -20, -2)} ${at(70, 20, -2)} stone`)
      server.tell(`fill ${at(-20, -20, -1)} ${at(70, 20, -1)} grass_block`)
      return await blocks(at(-20, -20, -1), 'grass_block') && blocks(at(70, 20, -1), 'grass_block')
    })
    server.tell(`fill ${at(4, 4, -1)} ${at(11, 4, -1)} water`)
    server.tell(`fill ${at(4, 5, -1)} ${at(11, 7, -1)} farmland`)
    server.tell(`fill ${at(4, 5)} ${at(11, 7)} wheat ["growth"=7]`)
    for (const [dx, dz, block] of built) server.tell(`setblock ${at(dx, dz)} ${block}`)
    for (const dx of [52, 56, 60, 64]) for (const dz of [-6, 0, 6]) server.tell(`fill ${at(dx, dz)} ${at(dx, dz, 4)} oak_log`)
    await server.ask(`setblock ${at(0, -3)} chest`, /Block placed/i)
    for (const [slot, item, n] of [[0, 'torch', 64], [1, 'cobblestone', 64], [2, 'oak_log', 10]]) await server.ask(`replaceitem block ${at(0, -3)} slot.container ${slot} ${item} ${n}`, /Replaced/i)
    server.tell(`give ${bot.name} cooked_beef 20`)
    server.tell(`tp ${bot.name} ${at(0, 0, 1)}`)
    await until('standing there', 20, async () => (await bot.state()).position?.y === y && seesGround(bot))
    if (!await blocks(at(4, 5), 'wheat ["growth"=7]')) throw new Error('the wheat is gone')
  })
  if (!ready) return
  await until('seeing the chest', 20, async () => /I'll use/.test(await bot.order('home', ...at(0, -3).split(' ')).catch(() => '')))
  await check('harvests the field by itself and plants it again', async () => {
    const began = Date.now()
    await until('starting', 200, async () => /harvesting/.test((await bot.state()).job || '')).catch(doing)
    const waited = (Date.now() - began) / 1000
    await until('finishing', 120, () => /Harvested \d+ at home/.test(bot.log)).catch(doing)
    let planted = 0
    for (const [dx, dz] of ripe) {
      if (await blocks(at(dx, dz), 'wheat ["growth"=7]')) throw new Error(`the wheat at ${at(dx, dz)} still stands`)
      if (!await blocks(at(dx, dz), 'air')) planted++
    }
    if (planted < ripe.length * 0.8) throw new Error(`only ${planted} of ${ripe.length} planted again`)
    const stock = await until('the wheat in the chest', 30, async () => { const r = await bot.order('stock', 'wheat'); return /\d+ wheat/.test(r) && r }).catch(doing)
    return `after ${waited.toFixed(0)} s; ${planted} of ${ripe.length} planted again; ${stock}`
  })
  await check('puts torches in the dark garden', async () => {
    const [said] = await until('the torches', 180, () => /Put \d+ torches in dark spots at home/.exec(bot.log)).catch(doing)
    return said
  })
  await check('drops a chore for an order', async () => {
    await until('going for wood', 120, async () => /more log/.test((await bot.state()).job || '')).catch(doing)
    await bot.order('goto', String(x), String(y), String(z + 2))
    await sleep(500)
    const { job } = await bot.state()
    if (job) throw new Error(`still ${job}`)
    await until('being there', 60, async () => { const { position: p } = await bot.state(); return Math.hypot(p.x - x, p.z - z - 2) < 3 })
  })
  await check('fetches wood from farther off for the chest', async () => {
    const stock = await until('42 logs in the chest', 400, async () => {
      await sleep(1000)
      const r = await bot.order('stock', 'oak_log')
      return Number(/(\d+) oak log/.exec(r)?.[1]) >= 42 && r
    }).catch(doing)
    return stock
  })
  await check('leaves alone what is built', intact)
}

// A pen in the air, where there's nothing else to eat: the bot has to breed what's in it, take what's to spare, and leave
// two grown ones of each kind. The server counts.
async function keeping (server, bot) {
  const [x, y, z] = [500, 150, 500] // the middle of the pen, which is 7 by 7 with a gate to the south
  // Up to the fence: the middle of a chicken that leans on it is in the block of the fence.
  const inside = `x=${x - 4},y=${y - 1},z=${z - 4},dx=8,dy=3,dz=8`
  const chest = `${x - 4} ${y} ${z + 10}`
  const count = async (which) => {
    const [text] = await server.ask(`testfor @e[type=${which}]`, /Found .*|No targets matched.*/)
    return text.startsWith('Found') ? text.replace(/^Found /, '').split(',').length : 0
  }
  // Cows and chickens, in the pen and all around it: "3 3 of 3 3".
  const herd = async () => {
    const n = []
    for (const where of [inside, `x=${x},y=${y},z=${z},r=80`]) for (const kind of ['cow', 'chicken']) n.push(await count(`${kind},${where}`))
    return `${n[0]} ${n[1]} of ${n[2]} ${n[3]}`
  }
  // On any side: it may have fed them over the fence.
  const isOut = async () => { const p = await server.where(bot.name); return [p.x - x, p.z - z].some(d => d < -4 || d > 5) }
  const shut = async () => {
    const [text] = await server.ask(`testforblock ${x} ${y} ${z + 4} fence_gate ["open_bit"=false]`, /Successfully found.*|The block at.*|.*[Ee]rror.*/)
    if (!/Successfully/.test(text)) throw new Error(`the gate is open: ${text}`)
  }
  const doing = async (e) => { const s = await bot.state(); throw new Error(`${e.message} (${await herd()}; ${s.task}; ${JSON.stringify(s.position)})`) }
  const summon = (kind, n) => { for (let i = 0; i < n; i++) server.tell(`summon ${kind} ${x - 2 + i % 3 * 2} ${y} ${z - 2 + (i / 3 | 0) * 2} 0 0 minecraft:ageable_grow_up`) }

  const ready = await check('builds the pen', async () => {
    server.tell(`give ${bot.name} cooked_beef 20`) // or it sets out to look for food
    await until('its food', 10, () => bot.has(/^cooked_beef$/))
    await bot.order('stop')
    server.tell(`tickingarea add ${x - 25} ${y} ${z - 25} ${x + 25} ${y} ${z + 25} pen true`)
    await until('the ground', 60, async () => {
      const from = server.log.length
      server.tell(`fill ${x - 25} ${y - 1} ${z - 25} ${x + 25} ${y - 1} ${z + 25} grass_block`)
      await sleep(1500)
      return /blocks filled/.test(server.log.slice(from))
    })
    server.tell(`fill ${x - 4} ${y} ${z - 4} ${x + 4} ${y} ${z + 4} oak_fence`)
    server.tell(`fill ${x - 3} ${y} ${z - 3} ${x + 3} ${y} ${z + 3} air`)
    server.tell(`setblock ${x} ${y} ${z + 4} fence_gate`)
    server.tell(`setblock ${x + 2} ${y} ${z + 8} crafting_table`)
    server.tell(`fill ${x + 3} ${y} ${z + 8} ${x + 7} ${y} ${z + 8} furnace`)
    server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`) // from above, or it may sink into the floor and dig itself out
    await until('the bot in the pen', 20, async () => (await bot.state()).position?.y === y)
    summon('cow', 2)
    summon('chicken', 2)
    await until('the animals', 20, async () => await herd() === '2 2 of 2 2')
  })
  if (!ready) return

  await check('leaves the animals alone until it is told', async () => {
    await sleep(8000)
    if (await herd() !== '2 2 of 2 2') throw new Error(await herd())
  })
  await check('breeds them by itself, with feed from a chest', async () => {
    await server.ask(`setblock ${chest} barrel`, /Block placed/i)
    await server.ask(`replaceitem block ${chest} slot.container 0 wheat 6`, /Replaced/i)
    await server.ask(`replaceitem block ${chest} slot.container 1 wheat_seeds 6`, /Replaced/i)
    await until('seeing the barrel', 20, async () => /I'll use/.test(await bot.order('home', ...chest.split(' ')).catch(() => '')))
    const reply = await bot.order('pen')
    if (!/look after/.test(reply)) throw new Error(reply)
    await until('a calf and a chick', 120, async () => await herd() === '3 3 of 3 3').catch(doing)
    return reply
  })
  await check('goes out and shuts the gate, with all of them in', async () => {
    await until('being out', 60, isOut).catch(doing)
    await sleep(3000)
    if (await herd() !== '3 3 of 3 3') throw new Error(await herd())
    await shut()
  })
  await check('breeds a pair when told to', async () => {
    summon('cow', 4)
    summon('chicken', 3)
    await until('more animals', 10, async () => await herd() === '7 6 of 7 6').catch(doing)
    await bot.order('breed', 'chicken', '1')
    await until('another chick, and it being out', 90, async () => await herd() === '7 7 of 7 7' && await isOut()).catch(doing)
    await until('saying so', 10, () => /I fed a pair of chickens/.test(bot.log))
  })
  await check('still knows its pen after rejoining', async () => {
    const before = bot.spawns()
    server.tell(`clear ${bot.name}`)
    server.tell(`setblock ${chest} air`) // no more breeding, or the numbers change
    server.tell(`kick ${bot.name}`)
    await until('joining again', 40, () => bot.spawns() > before)
  })
  await check('eats from it, but leaves two grown ones of each', async () => {
    server.tell(`give ${bot.name} iron_sword 1`)
    server.tell(`give ${bot.name} coal 8`)
    // Starving, which is when it takes any animal in the wild.
    server.tell(`effect ${bot.name} hunger 60 255 true`)
    await until('starving', 60, async () => (await bot.state()).hunger <= 6)
    server.tell(`effect ${bot.name} clear`)
    let last = ''
    let since = Date.now()
    // The young ones stay as well. Nothing else happens for half a minute.
    await until('being done', 200, async () => {
      const now = await herd()
      if (now !== last) [last, since] = [now, Date.now()]
      const [cows, chickens] = now.split(' ').map(Number)
      if (cows < 3 || chickens < 4) throw new Error('it took too many')
      return cows === 3 && chickens === 4 && Date.now() - since > 30000
    }).catch(doing)
    if (await herd() !== '3 4 of 3 4') throw new Error(`some got out: ${await herd()}`)
    await shut()
    return `${await bot.has(/beef$|chicken$/)} pieces of meat in its bag`
  })
}

// A market in the air: two farmers, four librarians, and a chest with the emeralds. The bot reads what they sell, buys and sells.
async function trading (server, bot) {
  const [x, y, z] = [1000, 150, 1000]
  const at = (dx, dz, dy = 0) => `${x + dx} ${y + dy} ${z + dz}`
  // How many of an item the server says the bot has.
  const holds = async (item, n) => {
    const from = server.log.length
    server.tell(`testfor @a[name=${bot.name},hasitem={item=${item},quantity=${n}}]`)
    await server.ask('time query gametime', /game ?time/i, 10)
    return /Found/.test(server.log.slice(from))
  }
  const ends = (from, seconds = 60) => until('the end of the trade', seconds, () => /\[says\] (?!Buying|Selling).*|\] (I (?:bought|sold) .*|.*(?:short|wouldn't|no villager|villagers with work|I need|couldn't).*)/.exec(bot.log.slice(from)))
  const trade = async (order, ...args) => {
    const from = bot.log.length
    await bot.order(order, ...args)
    const said = (await ends(from))[0].replace(/^.*?\] /, '')
    await sleep(1500)
    return said
  }
  const ready = await check('a market', async () => {
    server.tell('effect @a resistance 1000 255 true')
    server.tell(`tickingarea add ${at(-16, -16)} ${at(16, 16)} market true`)
    await until('the floor', 60, async () => {
      server.tell(`tp ${bot.name} ${at(0, 0, 1)}`)
      await sleep(1500)
      const from = server.log.length
      server.tell(`fill ${at(-14, -14, -1)} ${at(14, 14, -1)} stone`)
      await server.ask('time query gametime', /game ?time/i, 30)
      return /[1-9]\d* blocks filled/.test(server.log.slice(from))
    })
    server.tell(`fill ${at(-14, -14)} ${at(14, 14, 1)} glass outline`)
    server.tell(`fill ${at(-13, -13)} ${at(13, 13, 1)} air`)
    await server.ask(`setblock ${at(0, -8)} chest ["minecraft:cardinal_direction"="south"]`, /Block placed/i)
    await server.ask(`replaceitem block ${at(0, -8)} slot.container 0 emerald 64`, /Replaced/i)
    await server.ask(`replaceitem block ${at(0, -8)} slot.container 1 book 5`, /Replaced/i)
    // Each in a pen of its own with its workplace, with a side open to the bot.
    for (const [dx, block, job] of [[-9, 'composter', 'farmer'], [-3, 'composter', 'farmer'], [3, 'lectern', 'librarian'], [6, 'lectern', 'librarian'], [9, 'lectern', 'librarian'], [12, 'lectern', 'librarian']]) {
      server.tell(`setblock ${at(dx, 8)} ${block}`)
      await server.ask(`summon villager ${at(dx, 6)} 0 0 minecraft:become_${job}`, /Object successfully summoned/i)
      server.tell(`effect @e[type=villager_v2] slowness 1000 255 true`)
    }
    server.tell(`tp ${bot.name} ${at(0, 0)}`)
    await until('standing on the floor', 30, async () => (await bot.state()).position?.y === y && seesGround(bot))
    await until('knowing its chest', 20, async () => /I'll use/.test(await bot.order('home', String(x), String(y), String(z - 8)).catch(() => '')))
  })
  if (!ready) return
  await check('looks at what the villagers sell', async () => {
    const from = bot.log.length
    await bot.order('villagers')
    const [said] = await until('its report', 60, () => /I know what \d+ villagers?.*|none of the villagers.*|I see no villagers.*/.exec(bot.log.slice(from)))
    if (!/what 6 villagers/.test(said)) throw new Error(said)
    return bot.ask('trades', /The (farmer|librarian).*/)
  })
  await check('sells', async () => {
    let n, crop
    for (const c of ['wheat', 'potato', 'carrot', 'beetroot']) [, n, crop] = /buys (\d+) ([a-z]+) for 1 emerald/.exec(await bot.ask(`trades ${c}`, /The farmer.*|No villager.*/)) || [0, n, crop]
    if (!n) throw new Error('the farmers buy no crop')
    await server.ask(`give ${bot.name} ${crop} ${n * 4}`, /Gave|given/i)
    await until('the crop in its bag', 10, async () => await bot.has(new RegExp(`^${crop}$`)) === n * 4)
    const said = await trade('sell', crop)
    if (await bot.has(new RegExp(`^${crop}$`)) || !await holds('emerald', 4) || !await holds(crop, 0)) throw new Error(said)
    return said
  })
  await check('buys, and gets the rest of the emeralds from the chest', async () => {
    const said = await trade('buy', 'bread', '24')
    const has = await bot.has(/^bread$/)
    if (has < 24 || !await holds('bread', has) || !await holds('emerald', await bot.has(/^emerald$/))) throw new Error(`${said} It has ${has}`)
    return `${said} ${await bot.has(/^emerald$/)} emeralds in its bag`
  })
  await check('buys an enchanted book, for emeralds and a book', async () => {
    const all = await bot.ask('trades enchanted_book', /The librarian.*|No villager.*/)
    if (/No villager/.test(all)) return 'none of the librarians happens to sell one this time'
    const said = await trade('buy', 'enchanted_book')
    if (!/^I bought/.test(said) || !await holds('enchanted_book', 1)) throw new Error(`${said} They sell: ${all}`)
    return said
  })
  await check('says so when nobody sells it', async () => {
    const said = await trade('buy', 'diamond')
    if (!/no villager I know sells diamond/i.test(said)) throw new Error(said)
    return said
  })
}

// Builds a portal on a floor in the air, goes through it and comes back, and walks past lava on the other side.
async function portals (server, bot) {
  const [x, y, z] = [500, 150, 500]
  const floor = async (dimension, at, orders) => {
    let filled = 0
    await until(`the floor in the ${dimension}`, 60, async () => {
      server.tell(`execute in ${dimension} run tp ${bot.name} ${at}`)
      await sleep(1500)
      const from = server.log.length
      for (const o of orders) server.tell(`execute as ${bot.name} at @s run ${o}`)
      await server.ask('time query gametime', /game ?time/i, 30)
      filled = (server.log.slice(from).match(/[1-9]\d* blocks filled/g) || []).length
      return filled === orders.length
    })
    server.tell(`execute in ${dimension} run tp ${bot.name} ${at}`)
    await until('standing on it', 20, async () => (await bot.state()).position?.y === Number(at.split(' ')[1]) && seesGround(bot))
  }
  const said = async (seconds, order, pattern) => {
    const from = bot.log.length
    await bot.order(...order)
    const [text] = await until(`an answer to ${order.join(' ')}`, seconds, () => new RegExp(`(${pattern}|I had to give up).*`).exec(bot.log.slice(from)))
    if (/give up/.test(text)) throw new Error(text)
    return text
  }
  const ready = await check('a floor to build on', async () => {
    server.tell(`effect ${bot.name} resistance 60 255 true`)
    server.tell(`give ${bot.name} cooked_beef 20`)
    await floor('overworld', `${x} ${y} ${z}`, [`fill ${x - 14} ${y - 2} ${z - 14} ${x + 14} ${y - 1} ${z + 14} stone`])
    for (const [item, n] of [['obsidian', 10], ['flint_and_steel', 1], ['dirt', 32], ['iron_pickaxe', 1], ['golden_helmet', 1], ['iron_helmet', 1]]) await server.ask(`give ${bot.name} ${item} ${n}`, /Gave|given/i)
    await until('the things in its bag', 10, async () => await bot.has(/^obsidian$/) === 10)
  })
  if (!ready) return
  const portal = await check('builds a portal and lights it', async () => {
    const text = await said(120, ['portal'], 'The portal is lit')
    const at = /at (-?\d+), (-?\d+), (-?\d+)/.exec(text).slice(1).join(' ')
    await server.ask(`testforblock ${at} portal`, /Successfully found/)
    return text
  })
  if (!portal) return
  await check('goes through it to the Nether', async () => {
    const text = await said(90, ['nether'], "I'm in the Nether")
    if ((await server.where(bot.name)).dimension !== 1) throw new Error('the server has it somewhere else')
    await agree(server, bot)
    await until('a golden helmet on its head', 10, async () => { await server.ask(`testfor @a[name=${bot.name},hasitem={item=golden_helmet,location=slot.armor.head}]`, /Found/); return true })
    return text
  })
  await check('comes back the same way', async () => {
    const text = await said(120, ['overworld'], "I'm in the Overworld")
    const there = await server.where(bot.name)
    if (there.dimension !== 0 || apart(there, { x, z }) > 30) throw new Error(`the server has it at ${JSON.stringify(there)}`)
    await agree(server, bot)
    return `${text} ${await bot.order('portal', 'list')}`
  })
  await check('keeps away from lava in the Nether', async () => {
    // A hall with a pool of lava from wall to wall, but for a path one block wide in the middle and a broad one at the side.
    const [a, b, c] = [200, 60, 200]
    const box = (x0, y0, z0, x1, y1, z1, what) => `fill ${a + x0} ${b + y0} ${c + z0} ${a + x1} ${b + y1} ${c + z1} ${what}`
    server.tell(`effect ${bot.name} fire_resistance 60 1 true`)
    await floor('nether', `${a} ${b} ${c}`, [
      box(-10, -3, -4, 14, 5, 24, 'bedrock'), box(-9, 0, -3, 13, 4, 23, 'air'), box(-9, -1, 5, 13, -1, 15, 'lava'),
      box(0, -1, 5, 0, -1, 15, 'bedrock'), box(8, -1, 5, 13, -1, 15, 'bedrock')
    ])
    server.tell(`effect ${bot.name} clear`)
    await sleep(1500)
    const start = bot.log.length
    await bot.order('goto', String(a), String(b), String(c + 20))
    let wide = false
    await until('the other side', 60, async () => {
      const p = await server.where(bot.name)
      wide ||= p.x > a + 8 && p.z > c + 5 && p.z < c + 16
      return p.z > c + 19
    })
    const { health } = await bot.state()
    if (health < 20 || /Died/.test(bot.log.slice(start))) throw new Error(`it got burnt: ${health} health`)
    if (!wide) throw new Error('it took the narrow path between the lava')
    return 'by the broad path, unhurt'
  })
}

// A fenced field in the air with wild animals in it. What the server lets a pet do shows whose it is.
async function taming (server, bot) {
  const [x, y, z, half] = [800, 150, 800, 14]
  const near = async (kind, r) => {
    const [text] = await server.ask(`execute as ${bot.name} at @s run testfor @e[type=${kind},r=${r}]`, /Found .*|No targets matched.*/)
    return text.startsWith('Found') ? text.replace(/^Found /, '').split(',').length : 0
  }
  const doing = async (e) => { const s = await bot.state(); throw new Error(`${e.message} (${s.task}; ${JSON.stringify(s.position)}; ${bot.log.slice(-600)})`) }
  const back = async () => {
    server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`)
    await until('the bot in the field', 20, async () => (await bot.state()).position?.y === y)
  }
  const ready = await check('fences a field', async () => {
    server.tell(`effect ${bot.name} resistance 1000 255 true`)
    server.tell(`tickingarea add ${x - 25} ${y} ${z - 25} ${x + 25} ${y} ${z + 25} field true`)
    await until('the ground', 60, async () => {
      const from = server.log.length
      server.tell(`fill ${x - 25} ${y - 3} ${z - 25} ${x + 25} ${y - 1} ${z + 25} grass_block`)
      await sleep(1500)
      return /blocks filled/.test(server.log.slice(from))
    })
    server.tell(`fill ${x - half} ${y} ${z - half} ${x + half} ${y} ${z + half} oak_fence`)
    server.tell(`fill ${x - half + 1} ${y} ${z - half + 1} ${x + half - 1} ${y} ${z + half - 1} air`)
    await back()
  })
  if (!ready) return

  // Tames so many, and says how long it took.
  const tame = async (kind, n, food) => {
    await back()
    server.tell('kill @e[type=!player]')
    server.tell(`clear ${bot.name}`)
    if (food) {
      server.tell(`give ${bot.name} ${food} 40`)
      await until('its food', 10, () => bot.has(new RegExp(`^${food}$`)))
    }
    for (let i = 0; i < n; i++) server.tell(`summon ${kind} ${x + 9} ${y} ${z - 4 + i * 4} 0 0 ${food ? 'minecraft:entity_spawned' : 'minecraft:ageable_grow_up'}`)
    await until('the animals', 10, async () => await near(kind, 40) === n)
    const from = bot.log.length
    await bot.order('tame', kind, String(n))
    const [said] = await until('its report', 200, () => /(I tamed|I had to give up).*/.exec(bot.log.slice(from))).catch(doing)
    if (!said.startsWith(`I tamed ${n === 1 ? 'a' : n} `)) throw new Error(said)
    // Whoever is seated too low on an animal takes itself for buried, and digs through the floor.
    await until('standing in the field afterwards', 10, async () => (await bot.state()).position?.y === y).catch(doing)
    if (/digging myself out/.test(bot.log.slice(from))) throw new Error('it dug itself out of the ground')
    return food ? `${said} ${40 - await bot.has(new RegExp(`^${food}$`))} ${food} used` : said
  }
  // Only its owner can have a pet sit down. A tame one that's up comes along, also over a fence.
  const minds = async (kind) => {
    server.tell(`tp ${bot.name} ${x + 22} ${y + 1} ${z + 22}`)
    await until('it coming along', 30, async () => await near(kind, 12) === 1 && (await bot.state()).position?.x > x + 18).catch(doing)
    const reply = bot.log.length
    await bot.order('pets', 'stay')
    await until('sitting down', 40, () => /1 of my pets will stay/.test(bot.log.slice(reply))).catch(doing)
    await back()
    await sleep(6000)
    if (await near(kind, 12)) throw new Error('it came along after it was told to stay')
  }
  for (const [kind, food] of [['wolf', 'bone'], ['cat', 'cod'], ['parrot', 'wheat_seeds']]) {
    if (await check(`tames a ${kind}`, () => tame(kind, 1, food))) await check(`the ${kind} comes along, and stays when told to`, () => minds(kind))
  }
  // It gets on a shoulder a few seconds after it's tamed, and then no click reaches it.
  await check('gets a parrot off its shoulder to have it stay', async () => {
    await tame('parrot', 1, 'wheat_seeds')
    const perches = async () => {
      const [text] = await server.ask(`execute as ${bot.name} at @s positioned ~ ~1.5 ~ run testfor @e[type=parrot,r=0.9]`, /Found .*|No targets matched.*/)
      return text.startsWith('Found')
    }
    await until('it on a shoulder', 60, async () => await perches() && (await sleep(1500), await perches()))
    await back()
    server.tell(`give ${bot.name} dirt 2`) // it digs none this close to a fence
    await until('its dirt', 10, () => bot.has(/^dirt$/))
    await until('it on a shoulder there', 60, perches)
    const from = bot.log.length
    await bot.order('pets', 'stay')
    await until('sitting down', 60, () => /1 of my pets will stay/.test(bot.log.slice(from))).catch(doing)
    if (!/off my shoulder/.test(bot.log.slice(from))) throw new Error('it was not on a shoulder')
  })
  await check('tames two horses', () => tame('horse', 2))
  await check('is off the horse again, where the server has it', async () => {
    const from = await server.where(bot.name)
    await bot.order('goto', String(x), String(z))
    await until('walking away', 30, async () => apart(await server.where(bot.name), { x: x + 0.5, z: z + 0.5 }) < 2)
    await agree(server, bot)
    return `${apart(from, { x, z }).toFixed(0)} blocks`
  })
  for (const kind of ['donkey', 'llama']) await check(`tames a ${kind}`, () => tame(kind, 1))
  await check('leaves a tame one alone', async () => {
    if (/I'll tame/.test(await bot.order('tame'))) throw new Error('it wants to tame it again')
  })
}

// Trees on a lawn in the air. The bot is sent for wood, and has to plant what it cut, and nothing on land it clears.
async function planting (server, bot) {
  const [x, y, z] = [700, 150, 700]
  const isSapling = async (kind, dx, dz) => /Successfully/.test((await server.ask(`testforblock ${x + dx} ${y} ${z + dz} ${kind}_sapling`, /Successfully found.*|The block at.*|.*[Ee]rror.*/))[0])
  // The crown hangs low enough to reach, with about 140 leaves: the odds are 1 in 1,000 that no sapling is in it.
  const grow = (kind, dx, dz, thick = 0) => {
    const [a, b] = [x + dx, z + dz]
    server.tell(`fill ${a - 3} ${y + 3} ${b - 3} ${a + 3 + thick} ${y + 5} ${b + 3 + thick} ${kind}_leaves ["persistent_bit"=false,"update_bit"=false]`)
    server.tell(`fill ${a} ${y} ${b} ${a + thick} ${y + 4} ${b + thick} ${kind}_log`)
  }
  const doing = async (e) => { const s = await bot.state(); throw new Error(`${e.message} (${s.task}; ${JSON.stringify(s.position)})`) }
  const ready = await check('trees on a lawn', async () => {
    server.tell(`give ${bot.name} cooked_beef 20`)
    server.tell(`give ${bot.name} iron_axe 1`)
    server.tell(`give ${bot.name} iron_sword 1`)
    server.tell(`tickingarea add ${x - 30} ${y} ${z - 30} ${x + 30} ${y} ${z + 30} trees true`)
    await until('the lawn', 60, async () => {
      const from = server.log.length
      server.tell(`fill ${x - 30} ${y - 2} ${z - 30} ${x + 30} ${y - 1} ${z + 30} grass_block`)
      await sleep(1500)
      return /blocks filled/.test(server.log.slice(from))
    })
    grow('oak', 10, 0)
    grow('birch', 10, 12)
    server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`)
    await until('the bot on it', 20, async () => (await bot.state()).position?.y === y)
  })
  if (!ready) return
  await check('plants trees again when it has nothing to do', async () => {
    await bot.order('mine', 'wood', '10')
    await until('ten logs', 90, async () => await bot.has(/_log$/) >= 10).catch(doing)
    await until('an oak and a birch sapling where they stood', 180, async () => await isSapling('oak', 10, 0) && await isSapling('birch', 10, 12)).catch(doing)
  })
  await check('plants the four saplings of a dark oak on marked land', async () => {
    grow('dark_oak', -14, -14, 1)
    await sleep(1000)
    const from = bot.log.length
    await bot.order('area', 'chop', ...[x - 20, z - 20, x - 6, z - 6].map(String))
    const [said] = await until('its report', 240, () => /I chopped \d+ logs.*|I had to give up.*/.exec(bot.log.slice(from))).catch(doing)
    for (const [dx, dz] of [[-14, -14], [-13, -14], [-14, -13], [-13, -13]]) if (!await isSapling('dark_oak', dx, dz)) throw new Error(`none at ${dx}, ${dz}; it said: ${said}`)
    return said
  })
  await check('plants nothing on land it cleared', async () => {
    grow('oak', -14, 14)
    await sleep(1000)
    const from = bot.log.length
    await bot.order('area', 'clear', ...[x - 18, z + 10, x - 10, z + 18, y, y + 5].map(String))
    const [said] = await until('its report', 240, () => /It's clear.*|I had to give up.*/.exec(bot.log.slice(from))).catch(doing)
    await sleep(15000)
    if (await isSapling('oak', -14, 14)) throw new Error('it planted a tree there')
    return said
  })
}

// Three tracks high up in the air: a lake with an island in the middle, a field with a wall, lava and a step up,
// and a railway with corners. The bot has to get to the other end of each, by riding.
// The server only builds near a player, so the bot stands in the middle while it does.
async function riding (server, bot) {
  const [y, z] = [150, 1000]
  const track = { boat: 1000, horse: 1100, minecart: 1200 } // the middle of each, which is 40 wide and 80 long
  const lay = async (x, orders) => {
    await until('the ground', 60, async () => {
      server.tell(`tp ${bot.name} ${x} ${y + 1} ${z + 35}`)
      await sleep(1500)
      const from = server.log.length
      server.tell(`fill ${x - 20} ${y - 2} ${z - 5} ${x + 20} ${y - 1} ${z + 75} stone`)
      await server.ask('time query gametime', /game ?time/i, 30)
      return /[1-9]\d* blocks filled/.test(server.log.slice(from))
    })
    for (const o of orders) server.tell(o)
    await sleep(500)
    server.tell(`tp ${bot.name} ${x} ${y + 1} ${z}`)
    await until('standing there', 20, async () => (await bot.state()).position?.y === y && seesGround(bot))
    await sleep(1500) // for the changes to reach its map
  }
  // Rides there, and says how far it came that way.
  const ride = async (kind, x, to, seconds) => {
    const from = bot.log.length
    await bot.order('ride', kind, String(to.x), String(to.z))
    const [said] = await until('its report', seconds, () => /(I'm at .* I came|I had to give up).*/.exec(bot.log.slice(from)))
    const [, blocks] = /I came (\d+) blocks by/.exec(said) || []
    if (/give up/.test(said) || blocks < 50) throw new Error(said)
    if (/Buried/.test(bot.log.slice(from))) throw new Error('it got off into the ground')
    const at = await server.where(bot.name)
    if (apart(at, to) > 3) throw new Error(`the server has it at ${at.x}, ${at.y}, ${at.z}`)
    return said
  }

  server.tell(`effect ${bot.name} resistance 1000 255 true`)
  server.tell(`give ${bot.name} cooked_beef 8`)
  await check('crosses water in a boat of its own, and takes it along', async () => {
    const x = track.boat
    await lay(x, [`fill ${x - 19} ${y - 1} ${z + 3} ${x + 19} ${y - 1} ${z + 69} water`, `fill ${x - 8} ${y - 1} ${z + 30} ${x + 8} ${y + 1} ${z + 38} stone`, `give ${bot.name} oak_boat`])
    const said = await ride('boat', x, { x, z: z + 73 }, 90)
    await until('the boat in its bag', 10, () => bot.has(/^oak_boat$/))
    return said
  })
  await check('rides a tame horse', async () => {
    const x = track.horse
    await lay(x, [`fill ${x - 20} ${y} ${z + 20} ${x + 12} ${y + 1} ${z + 21} stone`, `fill ${x - 20} ${y} ${z + 40} ${x + 20} ${y} ${z + 75} stone`, `fill ${x - 20} ${y - 1} ${z + 30} ${x - 4} ${y - 1} ${z + 32} lava`,
      `summon horse ${x} ${y} ${z + 3} 0 0 minecraft:ageable_grow_up`])
    const none = await bot.order('ride', 'horse', String(x), String(z + 70)).then(() => until('its answer', 10, () => /I had to give up on .*tame horse.*/.exec(bot.log)))
    if (!none) throw new Error('it rode a wild one')
    server.tell(`event entity @e[type=horse,x=${x},y=${y},z=${z},r=20] minecraft:on_tame`)
    await server.ask(`give ${bot.name} saddle`, /Gave|given/i)
    await until('the saddle in its bag', 10, () => bot.has(/^saddle$/))
    return ride('horse', x, { x, z: z + 70 }, 90)
  })
  await check('rides a minecart to where the rails go', async () => {
    const x = track.minecart
    await lay(x, [`fill ${x + 2} ${y} ${z} ${x + 2} ${y} ${z + 29} rail ["rail_direction"=0]`, `setblock ${x + 2} ${y} ${z + 30} rail ["rail_direction"=8]`, `fill ${x - 5} ${y} ${z + 30} ${x + 1} ${y} ${z + 30} rail ["rail_direction"=1]`,
      `setblock ${x - 6} ${y} ${z + 30} rail ["rail_direction"=6]`, `fill ${x - 6} ${y} ${z + 31} ${x - 6} ${y} ${z + 70} rail ["rail_direction"=0]`, `give ${bot.name} minecart`])
    const said = await ride('minecart', x, { x: x - 4, z: z + 68 }, 120)
    await until('the minecart in its bag', 10, () => bot.has(/^minecart$/))
    return said
  })
  await check('stays in its seat until it is told to go', async () => {
    const x = track.minecart
    const seat = async () => { const [, id] = await server.ask(`testfor @e[type=boat,x=${x},y=${y},z=${z + 75},r=30]`, /(Found|No targets)/); return id === 'Found' }
    server.tell(`summon boat ${x} ${y} ${z + 72}`)
    await until('the boat', 10, seat)
    await bot.order('ride', 'boat').catch(() => {})
    await until('being in it', 30, () => /I'm in the boat/.test(bot.log))
    const from = await server.where(bot.name)
    await sleep(4000)
    if (apart(await server.where(bot.name), from) > 0.5) throw new Error('it went off')
    await bot.order('goto', String(x), String(z + 62))
    await until('walking off', 20, async () => apart(await server.where(bot.name), { x: x + 0.5, z: z + 62.5 }) < 2)
    await agree(server, bot)
  })
}

// A player who looks south all the time, and four bots in front of them. What comes from the north is behind the player.
async function warning (server, bots, folder, port) {
  const [x, y, z] = [1000, 150, 1000]
  const [player, stranger] = await Promise.all(['TestPlayer', 'TestStranger'].map(n => joinPlayer(n, folder, port)))
  const first = bots[0]
  // Every warning, whichever bot gave it, from what the first one says and hears.
  const said = (from) => [...first.log.slice(from).matchAll(/(?:\[says\]|<\w+>) (Watch out, .*)/g)].map(m => m[1])
  const quiet = (from) => { if (said(from).length) throw new Error(`they said: ${said(from).join(' | ')}`) }
  const summon = (kind, dx, dz) => server.ask(`summon ${kind} ${x + dx} ${y} ${z + dz}`, /Object successfully summoned/i)
  const clear = async () => { for (const kind of ['creeper', 'husk']) server.tell(`kill @e[type=${kind}]`); await sleep(1500) }
  const place = async (who, dx = 0, dz = 0) => { server.tell(`tp ${who} ${x + dx} ${y} ${z + dz} 0 0`); await sleep(100) }
  const one = async (from, pattern) => {
    await until('a warning', 12, () => said(from).length)
    await sleep(2500)
    const all = said(from)
    if (all.length !== 1 || !pattern.test(all[0])) throw new Error(`they said: ${all.join(' | ')}`)
    return all[0]
  }
  const ready = await check('a floor for all of them', async () => {
    server.tell('gamerule mobgriefing false')
    await room(server, first, [x, y, z])
    server.tell('effect @a resistance 1000 255 true')
    for (const [i, b] of bots.entries()) await place(b.name, i * 3 - 4, 11)
    await place(player.name)
    await place(stranger.name, 13, 13)
    await sleep(3000)
  })
  if (!ready) return
  await check('says nothing about what the player can see', async () => {
    const from = first.log.length
    await summon('creeper', 0, 7)
    await sleep(6000)
    await clear()
    quiet(from)
  })
  await check('warns about a creeper behind the player, once', async () => {
    const from = first.log.length
    await place(player.name)
    await summon('creeper', 0, -8)
    const text = await one(from, /^Watch out, TestPlayer: (a creeper behind you|the creeper behind you is about to blow up)!$/)
    await clear()
    return text
  })
  await check('warns a player who backs into lava', async () => {
    const pool = `${x - 2} ${y - 1} ${z - 9} ${x + 2} ${y - 1} ${z - 6}`
    await sleep(9000)
    await place(player.name)
    server.tell(`fill ${pool} lava`)
    await sleep(2000)
    const from = first.log.length
    for (let dz = 0; dz > -4.5; dz -= 0.4) await place(player.name, 0, dz)
    const text = await one(from, /^Watch out, TestPlayer: lava behind you!$/)
    server.tell(`fill ${pool} stone`)
    return text
  })
  await check('leaves alone who is not on the list of players', async () => {
    const from = first.log.length
    await place(player.name, 13, 13)
    await place(stranger.name)
    await sleep(1000)
    await summon('creeper', 0, -8)
    await sleep(6000)
    await clear()
    quiet(from)
    await place(stranger.name, 13, 13)
  })
  await check('warns about husks behind the player, and not again for every new one', async () => {
    // Any warning at all puts off one about the usual mobs for a minute.
    await sleep(45000)
    await place(player.name)
    const from = first.log.length
    await Promise.all([summon('husk', -1, -8), summon('husk', 1, -8)])
    const text = await one(from, /^Watch out, TestPlayer: (a husk|2 mobs) behind you!$/)
    for (let i = 0; i < 4; i++) { await place(player.name); await summon('husk', i - 2, -8); await sleep(4000) }
    await clear()
    if (said(from).length !== 1) throw new Error(`they said: ${said(from).join(' | ')}`)
    return text
  })
  for (const p of [player, stranger]) p.leave()
}

// What the special ways of fighting need, and what has to have happened for one to count as used ("used" in the RESULT line).
// One bot with nothing, and one in diamond. Alone, the first has to hide behind walls and take them down again. With the
// other close by, that one has to come and fight for it. (Husks, because zombies burn by day.)
async function aiding (server, [weak, strong]) {
  const [x, y, z] = [1000, 150, 1000]
  const all = `${x - 14} ${y} ${z - 14} ${x + 14} ${y + 4} ${z + 14}`
  const husks = async () => { const from = server.log.length; server.tell('testfor @e[type=husk]'); await sleep(400); return /Found/.test(server.log.slice(from)) }
  // How many blocks of dirt are left standing. It clears them away as well.
  const dirt = async () => Number((await server.ask(`fill ${all} air replace dirt`, /(\d+) blocks filled|0 blocks|No blocks|out of/i, 10))[1] || 0)
  const alive = (bot, from) => { if (/Died \(/.test(bot.log.slice(from))) throw new Error(`${bot.name} died`) }
  const husk = (dx) => server.ask(`summon husk ${x + dx} ${y} ${z}`, /Object successfully summoned/i)
  const hide = async () => {
    const from = weak.log.length
    server.tell(`damage ${weak.name} 14`)
    await husk(7)
    await until('hiding behind walls', 20, () => { alive(weak, from); return /walling up/.test(weak.log.slice(from)) })
    await until('the walls', 20, async () => { alive(weak, from); return /safe place/.test((await weak.state()).task) })
    return from
  }
  const cleared = async (from) => {
    await until('coming out', 90, () => { alive(weak, from); return /Coming out again/.test(weak.log.slice(from)) })
    await until('the walls gone', 60, () => { alive(weak, from); return /The walls are gone/.test(weak.log.slice(from)) })
    await sleep(500)
    const left = await dirt()
    if (left) throw new Error(`${left} blocks still stand`)
  }
  const ready = await check('a floor for the two', async () => {
    await room(server, weak, [x, y, z])
    server.tell(`effect ${weak.name} clear`)
    server.tell(`give ${weak.name} dirt 24`)
    server.tell(`give ${weak.name} cooked_beef 32`)
    for (const [slot, piece] of [['head', 'helmet'], ['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots']]) server.tell(`replaceitem entity ${strong.name} slot.armor.${slot} 0 diamond_${piece}`)
    server.tell(`give ${strong.name} diamond_sword 1`)
    await until('its dirt', 10, async () => await weak.has(/^dirt$/) === 24)
    await until('its sword', 10, () => strong.has(/^diamond_sword$/))
  })
  if (!ready) return
  await check('takes its walls down again when it was alone', async () => {
    const from = await hide()
    await sleep(3000)
    server.tell('kill @e[type=husk]')
    await cleared(from)
    return `${await weak.has(/^dirt$/)} of 24 dirt back in its bag`
  })
  const come = async (dx) => { server.tell(`tp ${strong.name} ${x + dx} ${y} ${z + 4}`); await sleep(2000) }
  await check('is helped out of its walls', async () => {
    const from = await hide()
    await come(-12)
    await until('the husk dead', 30, async () => { alive(weak, from); return !await husks() })
    await cleared(from)
    if (!strong.log.includes(`Going to help ${weak.name}`)) throw new Error('the other one did not come')
  })
  await check('is helped before it needs walls', async () => {
    await until('being well again', 60, async () => (await weak.state()).health >= 18)
    await come(-12)
    const [from, start] = [weak.log.length, strong.log.length]
    await Promise.all([husk(8), husk(10)])
    await until('both husks dead', 40, async () => { alive(weak, from); return !await husks() })
    if (!strong.log.slice(start).includes(`Going to help ${weak.name}`)) throw new Error('the other one did not come')
    if (/walling up/.test(weak.log.slice(from))) throw new Error('it put up walls all the same')
    return `health ${(await weak.state()).health}`
  })
}

// Dresses a bot for a big fight.
async function arm (server, bot, more) {
  for (const [slot, piece] of [['head', 'helmet'], ['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots']]) server.tell(`replaceitem entity ${bot.name} slot.armor.${slot} 0 diamond_${piece}`)
  for (const [item, n] of Object.entries({ diamond_sword: 1, shield: 1, bow: 1, cooked_beef: 32, golden_apple: 12, ...more })) for (let left = n; left > 0; left -= 64) server.tell(`give ${bot.name} ${item} ${Math.min(left, 64)}`)
  await until(`the things of ${bot.name}`, 20, () => bot.has(new RegExp(`^${Object.keys(more).at(-1) ?? 'golden_apple'}$`)))
}

// Waits until a bot says how its fight went, and gives that with the number of times it died.
async function verdict (bots, start, seconds, won) {
  const reports = await until('the end of the fight', seconds, () => {
    const all = bots.map((b, i) => new RegExp(`(${won}|I had to give up).*`).exec(b.log.slice(start[i]))?.[0])
    return all.every(Boolean) && all
  })
  const note = `${reports.join(' / ')} Deaths: ${bots.map((b, i) => (b.log.slice(start[i]).match(/Died \(/g) || []).length).join(' and ')}`
  if (!reports.every(r => new RegExp(won).test(r))) throw new Error(note)
  return note
}

// The wither, on flat open land.
async function withering (server, bots) {
  const [maker, helper] = bots
  const start = bots.map(b => b.log.length)
  const ready = await check('makes a wither', async () => {
    for (const bot of bots) await arm(server, bot, { arrow: 128 })
    server.tell(`give ${maker.name} soul_sand 4`)
    server.tell(`give ${maker.name} wither_skeleton_skull 3`)
    await until('the skulls', 10, async () => await maker.has(/^wither_skeleton_skull$/) === 3)
    await maker.order('boss', 'wither', 'summon')
    await until('the wither', 40, async () => {
      const no = /I had to give up.*/.exec(maker.log.slice(start[0]))
      if (no) throw new Error(no[0])
      const from = server.log.length
      server.tell('testfor @e[type=wither]')
      await sleep(400)
      return /Found/.test(server.log.slice(from))
    })
    await sleep(1000)
    return await helper.order('boss', 'wither')
  })
  if (ready) await check('kills it', () => verdict(bots, start, 480, 'The wither is dead'))
}

// The End as it always is, by way of a portal that's open already.
async function dragons (server, bots) {
  const start = bots.map(b => b.log.length)
  const at = await server.where(bots[0].name)
  const [x, y, z] = [at.x, at.y, at.z].map(Math.floor)
  const ready = await check('goes through a portal to the End', async () => {
    server.tell('gamerule domobspawning true') // or there are no crystals on the towers
    for (const bot of bots) {
      server.tell(`tp ${bot.name} ${x} ${y} ${z}`)
      await arm(server, bot, { cobblestone: 128, iron_pickaxe: 1, arrow: 256 })
    }
    server.tell(`fill ${x + 7} ${y} ${z - 2} ${x + 11} ${y} ${z + 2} end_portal_frame`)
    server.tell(`fill ${x + 8} ${y} ${z - 1} ${x + 10} ${y} ${z + 1} end_portal`)
    await sleep(3000)
    for (const bot of bots) await bot.order('boss', 'dragon')
    await until('both being in the End', 90, async () => (await Promise.all(bots.map(b => server.where(b.name)))).every(p => p.dimension === 2))
  })
  if (ready) await check('kills the dragon', () => verdict(bots, start, 1100, 'The ender dragon is dead'))
}

// A small village on flat land. One of the bots drinks an ominous bottle, and both have to see the raid through.
async function raiding (server, bots) {
  const alive = async (kind) => { const from = server.log.length; server.tell(`testfor @e[type=${kind}]`); await sleep(400); return (/Found (.*)/.exec(server.log.slice(from))?.[1] ?? '').split(', ').filter(Boolean).length }
  const RAIDERS = ['pillager', 'vindicator', 'ravager', 'witch', 'evocation_illager', 'vex']
  const at = await server.where(bots[0].name)
  const [x, y, z] = [at.x, at.y, at.z].map(Math.floor)
  const ready = await check('a village', async () => {
    server.tell('gamerule domobspawning true') // or no raid comes
    for (let i = 0; i < 8; i++) {
      server.tell(`setblock ${x - 8 + i * 2} ${y} ${z - 6} bed ["direction"=0,"head_piece_bit"=false]`)
      server.tell(`setblock ${x - 8 + i * 2} ${y} ${z - 5} bed ["direction"=0,"head_piece_bit"=true]`)
    }
    await server.ask(`setblock ${x + 3} ${y} ${z + 3} bell`, /Block placed/i)
    for (let i = 0; i < 6; i++) await server.ask(`summon villager ${x - 6 + i * 2} ${y} ${z - 3}`, /Object successfully summoned/i)
    for (const bot of bots) server.tell(`tp ${bot.name} ${x} ${y} ${z}`)
    for (const bot of bots) await arm(server, bot, { arrow: 64 })
    await server.ask(`give ${bots[0].name} ominous_bottle 1`, /Gave|given/i)
    await sleep(6000) // the villagers have to find their beds
    return `${await alive('villager_v2')} villagers`
  })
  if (!ready) return
  const start = bots.map(b => b.log.length)
  const said = (i, pattern) => pattern.exec(bots[i].log.slice(start[i]))?.[0]
  const began = await check('starts a raid with an ominous bottle', async () => {
    await bots[0].order('raid', 'start')
    await bots[1].order('raid')
    await until('the horn', 100, () => said(0, /I hear the horn.*/) || (said(0, /I had to give up.*/) && (() => { throw new Error(said(0, /I had to give up.*/)) })()))
  })
  if (!began) return
  await check('fights it off', async () => {
    const reports = await until('both saying that it is over', 420, () => {
      const all = bots.map((_, i) => said(i, /(The raid is over|I see no more raiders|I had to give up).*/))
      return all.every(Boolean) && all
    })
    const left = (await Promise.all(RAIDERS.map(alive))).reduce((a, b) => a + b, 0)
    const deaths = bots.map((b, i) => (b.log.slice(start[i]).match(/Died \(/g) || []).length)
    const note = `${reports.join(' / ')} Deaths: ${deaths.join(' and ')}. ${await alive('villager_v2')} of 6 villagers left.`
    if (left || !reports.some(r => /The raid is over/.test(r))) throw new Error(`${left} raiders left. ${note}`)
    return note
  })
}

// Two bots guard a floor in the air. They have to walk about it and kill what comes up at its edge, leave a visitor
// alone, and take on a player who attacks one of them. That player is one of our bots too, but the two don't know it.
async function guarding (server, bots, folder, port) {
  const [x, y, z] = [1000, 150, 1000]
  const [guard, mate] = bots
  const husks = async () => { const from = server.log.length; server.tell('testfor @e[type=husk]'); await sleep(400); return /Found/.test(server.log.slice(from)) }
  const well = () => { for (const b of bots) if (/Died \(/.test(b.log)) throw new Error(`${b.name} died`) }
  const accused = (from) => bots.some((b, i) => /says\] (Stop that|.* is attacking us)/.test(b.log.slice(from[i])))
  const ends = () => bots.map(b => b.log.length)
  let visitor
  let raider
  const ready = await check('a floor to guard', async () => {
    await room(server, guard, [x, y, z])
    // It's high up, and this is about guarding, not about who falls off.
    for (const [x1, z1, x2, z2] of [[-14, -14, 14, -14], [-14, 14, 14, 14], [-14, -14, -14, 14], [14, -14, 14, 14]]) {
      await server.ask(`fill ${x + x1} ${y} ${z + z1} ${x + x2} ${y + 2} ${z + z2} stone`, /blocks filled/)
    }
    for (const b of bots) {
      for (const [slot, piece] of [['head', 'helmet'], ['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots']]) server.tell(`replaceitem entity ${b.name} slot.armor.${slot} 0 diamond_${piece}`)
      server.tell(`give ${b.name} diamond_sword 1`)
      server.tell(`give ${b.name} cooked_beef 32`)
      await until('its sword', 10, () => b.has(/^diamond_sword$/))
    }
    server.tell(`tp ${mate.name} ${x + 2} ${y} ${z}`)
    await until('both standing on it', 20, async () => (await mate.state()).position?.y === y)
    server.tell('effect @a clear')
  })
  if (!ready) return
  await check('walks round the place, apart from each other', async () => {
    for (const b of bots) await b.order('guard', 'at', String(x), String(y), String(z), '13')
    const seen = bots.map(() => new Set())
    let far = 0
    for (const end = Date.now() + 40000; Date.now() < end; await sleep(500)) {
      const at = (await Promise.all(bots.map(b => b.state()))).map(s => s.position)
      at.forEach((p, i) => seen[i].add(`${Math.sign(Math.round((p.x - x) / 5))} ${Math.sign(Math.round((p.z - z) / 5))}`))
      far = Math.max(far, apart(at[0], at[1]))
    }
    if (seen.some(s => s.size < 3) || far < 8) throw new Error(`they saw ${seen.map(s => s.size)} sides, and were ${far.toFixed(0)} blocks apart at most`)
    return `${seen.map(s => s.size).join(' and ')} sides, up to ${far.toFixed(0)} blocks apart`
  })
  await check('kills mobs at the edge', async () => {
    for (const [dx, dz] of [[12, 12], [-12, -12], [12, -12]]) await server.ask(`summon husk ${x + dx} ${y} ${z + dz}`, /Object successfully summoned/i)
    await until('three husks dead', 60, async () => { well(); return !await husks() })
  })
  await check('leaves a visitor alone, whatever hurts the guards', async () => {
    visitor = await joinPlayer('TestStranger', folder, port)
    server.tell(`tp ${visitor.name} ${x + 4} ${y} ${z}`)
    const from = ends()
    for (let i = 0; i < 6; i++) { await sleep(1500); server.tell(`damage ${bots[i % 2].name} 1`) }
    await sleep(1500)
    if (accused(from) || bots.some((b, i) => /Taking on/.test(b.log.slice(from[i])))) throw new Error('it was taken for an attacker')
  })
  await check('takes on a player who attacks', async () => {
    raider = startBot(opt.bot, 'Raider', folder, port, port + 4, { reconnectSeconds: 0 })
    await until('the raider joining', 30, () => raider.spawns() > 0)
    server.tell(`tp Raider ${x} ${y} ${z}`)
    for (const [slot, piece] of [['chest', 'chestplate'], ['legs', 'leggings']]) server.tell(`replaceitem entity Raider slot.armor.${slot} 0 iron_${piece}`)
    server.tell('give Raider iron_sword 1')
    await until('its sword', 10, () => raider.has(/^iron_sword$/))
    await until('the raider standing there', 20, async () => (await raider.state()).position?.y === y)
    await sleep(3000)
    const from = ends()
    if (accused(from)) throw new Error('it was accused before it did anything')
    await raider.order('duel', guard.name, 'death')
    await until('the raider dead', 60, () => { well(); return /Died \(/.test(raider.log) })
    const taken = bots.filter((b, i) => /Taking on Raider/.test(b.log.slice(from[i])))
    if (!taken.length) throw new Error('nobody took it on')
    await until('peace', 20, async () => (await Promise.all(bots.map(b => b.state()))).every(s => !s.duel))
    if (/Died \(/.test(visitor.log())) throw new Error('the visitor died as well')
    return `${taken.map(b => b.name).join(' and ')} did, warned first: ${/Stop that, Raider/.test(guard.log.slice(from[0]))}`
  })
  await check('stops when it is told to', async () => {
    for (const b of bots) await b.order('stop')
    await sleep(500)
    const from = await Promise.all(bots.map(b => server.where(b.name)))
    await sleep(6000)
    const to = await Promise.all(bots.map(b => server.where(b.name)))
    if (from.some((p, i) => apart(p, to[i]) > 1.5)) throw new Error('it still walks about')
  })
  visitor?.leave()
  raider?.leave()
}

const STYLES = {
  crystals: { kit: { obsidian: 64, end_crystal: 64 }, used: ['obsidian', 'end_crystal', 'blast'] },
  carts: { kit: { rail: 32, tnt_minecart: 6, arrow: 64 }, flame: true, used: ['rail', 'tnt_minecart', 'cart shot'] },
  mace: { kit: { mace: 1, wind_charge: 64 }, used: ['launch', 'smash'] },
  pearls: { kit: { ender_pearl: 16, bow: 1, arrow: 32 }, used: ['pearl'] }
}

// Many fights at once, two bots each, both with the same things, each pair in a walled place of its own in the air.
// The server's console takes about one order a tick, so whatever goes for everyone is said once.
async function duels (server, bots) {
  const styles = opt.duels.split(',')
  const pairs = bots.filter((b, i) => i % 2 === 0).map((a, n) => ({ both: [a, bots[n * 2 + 1]], style: styles[n % styles.length], x: 1000 + n * 200 }))
  const fights = [] // { style, end, seconds, used }, end as the first of the pair sees it
  const rates = []
  const give = (who, items) => { for (const [item, n] of Object.entries(items)) for (let k = 0; k < (/totem|cart/.test(item) ? n : 1); k++) server.tell(`give ${who} ${item} ${/totem|cart/.test(item) ? 1 : n}`) }
  const clock = async () => { const m = await server.ask('time query gametime', /(?:Gametime|game ?time)\D*(\d+)/i, 20); return { ticks: Number(m[1]), at: Date.now() } }
  const cores = () => os.cpus().reduce(([idle, all], { times }) => [idle + times.idle, all + Object.values(times).reduce((a, b) => a + b)], [0, 0])
  for (const { both, style } of pairs) for (const b of both) server.tell(`tag ${b.name} add ${style}`)

  for (let round = 0; round < Number(opt.rounds); round++) {
    const ready = await check(`round ${round + 1} set up`, async () => {
      // A stone floor in a box of bedrock, or they blow a hole in it, or knock each other off. The first try may be too
      // early: whoever died has to be back, and the place loaded. Three places in turn: what lies about stays behind.
      server.tell('clear @a')
      server.tell('effect @a resistance 1000 255 true')
      let left = pairs
      await until('the floors', 120, async () => {
        for (const p of left) for (const [k, b] of p.both.entries()) server.tell(`tp ${b.name} ${p.x + round % 3 * 60} 151 ${1000 + k * 16}`)
        await server.ask('time query gametime', /game ?time/i, 30)
        await sleep(1500)
        for (const p of left) {
          const [a, b] = [p.x + round % 3 * 60 - 20, p.x + round % 3 * 60 + 20]
          const from = server.log.length
          server.tell(`fill ${a} 145 988 ${b} 158 1028 bedrock`)
          server.tell(`fill ${a + 1} 146 989 ${b - 1} 149 1027 stone`)
          server.tell(`fill ${a + 1} 150 989 ${b - 1} 158 1027 air`)
          await server.ask('time query gametime', /game ?time/i, 30)
          p.floor = (server.log.slice(from).match(/[1-9]\d* blocks filled/g) || []).length === 3
        }
        left = left.filter(p => !p.floor)
        return !left.length
      })
      for (const p of pairs) for (const [k, b] of p.both.entries()) server.tell(`tp ${b.name} ${p.x + round % 3 * 60} 150 ${1000 + k * 16}`)
      // It only enchants what's in the hand.
      for (const style of new Set(pairs.map(p => p.style)).values()) {
        if (!STYLES[style].flame) continue
        server.tell('tag @a remove lit')
        const names = new Set(pairs.filter(p => p.style === style).flatMap(p => p.both.map(b => b.name)))
        const who = `@a[tag=${style},tag=!lit]`
        let tries = 0
        await until('the bows enchanted', 60, async () => {
          if (tries++ % 8 === 0) { server.tell(`clear ${who}`); server.tell(`give ${who} bow 1`) } // (into the first slot, which is the one it holds)
          await sleep(500)
          const from = server.log.length
          server.tell(`enchant ${who} flame 1`)
          await server.ask('time query gametime', /game ?time/i, 30)
          for (const line of server.log.slice(from).split('\n')) if (/Enchanting succeeded/i.test(line)) for (const name of names) if (new RegExp(`\\b${name}\\b`).test(line)) { names.delete(name); server.tell(`tag ${name} add lit`) }
          return !names.size
        })
      }
      for (const [slot, piece] of [['head', 'helmet'], ['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots']]) server.tell(`replaceitem entity @a slot.armor.${slot} 0 diamond_${piece}`)
      give('@a', { diamond_sword: 1, shield: 1, golden_apple: 8, totem_of_undying: 3 })
      for (const style of new Set(pairs.map(p => p.style))) give(`@a[tag=${style}]`, STYLES[style].kit)
      await server.ask('time query gametime', /game ?time/i, 60)
      await Promise.all(pairs.flatMap(({ both, style }) => both.map(async b => {
        for (const item of Object.keys(STYLES[style].kit)) await until(`${item} for ${b.name}`, 20, () => b.has(new RegExp(`^${item}$`)).catch(() => 0))
        await until(`the floor under ${b.name}`, 20, async () => (await b.state()).position?.y === 150)
      })))
      await sleep(3000) // to put on the shield, and to sort the hotbar
      server.tell('effect @a clear')
      await server.ask('time query gametime', /game ?time/i, 30)
    })
    if (!ready) continue
    const [idle, all] = cores()
    const from = await clock()
    await Promise.all(pairs.map(({ both, style }) => check(`fight with ${style}`, async () => {
      const start = Date.now()
      const logs = both.map(b => b.log.length)
      const result = k => /RESULT (\{.*\})/.exec(both[k].log.slice(logs[k]))
      await Promise.all(both.map((b, k) => b.order('duel', both[1 - k].name)))
      await until('the end of the duel', 320, () => result(0) && result(1))
      const [mine, theirs] = [0, 1].map(k => JSON.parse(result(k)[1]))
      const used = {}
      for (const r of [mine, theirs]) for (const [k, n] of Object.entries(r.used || {})) used[k] = (used[k] || 0) + n
      const end = mine.end === theirs.end ? mine.end === 'lost' ? 'both died' : mine.end : mine.end === 'won' || theirs.end === 'lost' ? 'won' : 'lost'
      fights.push({ style, end, seconds: (Date.now() - start) / 1000, used })
      return `${end}, ${JSON.stringify(used)}`
    })))
    const to = await clock()
    const [idle2, all2] = cores()
    rates.push((to.ticks - from.ticks) / (to.at - from.at) * 1000)
    say(`Round ${round + 1}: ${pairs.length} fights at once, ${rates.at(-1).toFixed(1)} of 20 server ticks a second, the PC ${(100 - 100 * (idle2 - idle) / (all2 - all)).toFixed(0)}% busy`)
  }

  for (const style of styles) {
    const mine = fights.filter(f => f.style === style)
    if (!mine.length) continue
    const n = end => mine.filter(f => f.end === end).length
    say(`${style}: ${n('won')} won, ${n('lost')} lost, ${n('both died')} both died, ${n('time is up')} out of time, of ${mine.length}; ${(mine.reduce((a, f) => a + f.seconds, 0) / mine.length).toFixed(0)} s each`)
    await check(`used its ${style}`, async () => {
      const missing = STYLES[style].used.filter(u => !mine.some(f => f.used[u]))
      if (missing.length) throw new Error(`never did: ${missing.join(', ')}`)
    })
  }
}

async function main () {
  if (!opt.server || !fs.existsSync(path.join(opt.server, EXE))) throw new Error(`Say where the server is: --server <folder with ${EXE}>, or set BDS`)
  const odd = (opt.duels || '').split(',').filter(s => s && !STYLES[s])
  if (odd.length || opt.duels === '') throw new Error(`--duels takes one or more of ${Object.keys(STYLES).join(',')}`)
  if (!fs.existsSync(opt.bot)) throw new Error(`${opt.bot} isn't there. Make it first: cargo build --release`)
  const { base, lock } = await claimPorts()
  const folder = await copyServer(opt, base, { 'view-distance': opt.duels ? 5 : 10, ...(opt.raid || opt.wither || opt.dragon ? { 'level-type': 'FLAT' } : {}) })
  const logs = path.join(path.resolve(opt.home), 'logs', `${new Date().toISOString().replace(/[:.]/g, '-')}-${base}`)
  fs.mkdirSync(logs, { recursive: true })
  say(`Bot: ${path.resolve(opt.bot)}`)
  say(`Server: ${folder}, port ${base}. Logs: ${logs}`)

  let server = await startServer(folder, path.join(logs, 'server.log'))
  say(`The server runs (${/Version:? ([\d.]+)/.exec(server.log)?.[1] ?? 'version unknown'})`)
  for (const rule of ['gamerule domobspawning false', 'gamerule dodaylightcycle false', 'gamerule doweathercycle false', 'gamerule keepinventory true', 'gamerule spawnradius 3', 'time set day']) server.tell(rule)

  const door = gate(base + 6, base)
  const bots = opt.duels
    ? Array.from({ length: opt.pairs * 2 }, (_, i) => startBot(opt.bot, `TestBot${(i >> 1) + 1}${'AB'[i % 2]}`, logs, base, 19200 + (base - 19150) * 10 + i, { reconnectSeconds: 10 }))
    : (opt.food || opt.gather || opt.smoker || opt.light || opt.chests || opt.pens || opt.build || opt.villagers || opt.nether || opt.enchant || opt.tame || opt.brew || opt.chores || opt.trees || opt.rides ? NAMES.slice(0, 1) : opt.aid || opt.guard || opt.raid || opt.wither || opt.dragon ? NAMES.slice(0, 2) : NAMES).map((name, i) => startBot(opt.bot, name, logs, RETRY[i] === 10 ? base : base + 6, base + 2 + i, { reconnectSeconds: RETRY[i], listenTo: ['TestPlayer'], autoFood: !!opt.food || opt.pens, autoChores: opt.chores || opt.repair, joinSeconds: 15 }))
  const joined = await check('connects and spawns', async () => {
    await until('all bots spawning', opt.duels ? 180 : 45, () => {
      const lost = bots.find(b => b.exit !== undefined)
      if (lost) throw new Error(`${lost.name} ended (${lost.exit}): ${lost.log.slice(-800)}`)
      return bots.every(b => b.spawns() > 0)
    })
    await until('health and inventory', 15, async () => (await Promise.all(bots.map(b => b.state()))).every(s => s.online && s.health > 0))
    return `${bots.length} bots`
  })

  if (joined && opt.food) await stocking(server, bots[0])
  else if (joined && opt.gather) await gathering(server, bots[0])
  else if (joined && opt.smoker) await smoking(server, bots[0])
  else if (joined && opt.light) await lighting(server, bots[0])
  else if (joined && opt.chests) await storing(server, bots[0], logs, base)
  else if (joined && opt.build) await cellar(server, bots[0], logs)
  else if (joined && opt.nether) await portals(server, bots[0])
  else if (joined && opt.chores) await choring(server, bots[0])
  else if (joined && opt.trees) await planting(server, bots[0])
  else if (joined && opt.pens) await keeping(server, bots[0])
  else if (joined && opt.villagers) await trading(server, bots[0])
  else if (joined && opt.enchant) await enchanting(server, bots[0])
  else if (joined && opt.repair) await repairing(server, bots[0], bots)
  else if (joined && opt.tame) await taming(server, bots[0])
  else if (joined && opt.brew) await brewing(server, bots[0])
  else if (joined && opt.rides) await riding(server, bots[0])
  else if (joined && opt.aid) await aiding(server, bots)
  else if (joined && opt.warn) await warning(server, bots, logs, base)
  else if (joined && opt.raid) await raiding(server, bots)
  else if (joined && opt.wither) await withering(server, bots)
  else if (joined && opt.dragon) await dragons(server, bots)
  else if (joined && opt.guard) await guarding(server, bots, logs, base)
  else if (joined && opt.duels) await duels(server, bots)
  else if (joined) {
    const [walk, mine, food, die] = bots
    if (!opt.restart) await Promise.all([
      walking(server, walk),
      mining(server, mine),
      eating(server, food).then(() => chatting(food, logs, base)),
      dying(server, die)
    ])
    if (opt.keep) {
      say(`Left running. Join 127.0.0.1, port ${base}. Ctrl+C ends it.`)
      clearTimeout(limit)
      await new Promise(() => {})
    }
    const before = bots.map(b => b.spawns())
    door.open = false
    await stopServer(server)
    server = await startServer(folder, path.join(logs, 'server.log'), door.unlock)
    await Promise.all([true, false].map(usual => check(usual ? 'rejoins after a server restart' : 'rejoins if it tried while the server was still starting', async () => {
      const some = bots.filter((b, i) => (RETRY[i] === 10) === usual)
      await until('spawning again', 40, () => some.every(b => b.spawns() > before[bots.indexOf(b)]))
      await Promise.all(some.map(b => agree(server, b)))
      if (!usual) return `${some.filter(b => b.log.includes('did not let me in in time')).length} of ${some.length} got no answer at first`
    })))
  }
  const inside = joined ? (await Promise.all(bots.map(async b => b.exit === undefined && (await b.state()).online && b))).filter(Boolean) : []
  await check('leaves cleanly', async () => {
    for (const b of bots) if (b.exit === undefined) b.leave()
    await until('the bots ending', 15, () => bots.every(b => b.exit !== undefined))
    const bad = bots.filter(b => b.exit !== 0)
    if (bad.length) throw new Error(bad.map(b => `${b.name} ended with ${b.exit}`).join(', '))
    await until('the server seeing them go', 10, () => inside.every(b => new RegExp(`Player disconnected: ${b.name}`).test(server.log)))
  })
  await check('no errors in the logs', async () => {
    const bad = bots.flatMap((b, i) => b.log.split(/\r?\n/).filter(l => /Error|Kicked|Unhandled/.test(l) && !(opt.pens && /Kicked/.test(l)) && !/fetch failed|ECONNREFUSED|host_disconnected/.test(l) && !(RETRY[i] !== 10 && /did not let me in in time/.test(l))).map(l => `${b.name} ${l}`))
    if (bad.length) throw new Error(`${bad.length} lines, such as:\n  ${bad.slice(0, 5).join('\n  ')}`)
  })
  await stopServer(server)
  lock.close()
  door.server.close()
  const failed = results.filter(r => !r.ok)
  say(failed.length ? `${failed.length} of ${results.length} failed: ${failed.map(r => r.name).join(', ')}` : `All ${results.length} passed`)
  process.exitCode = failed.length ? 1 : 0
}

const limit = setTimeout(() => { say(`Not done after ${RUN_LIMIT / 1000} s, giving up`); process.exit(2) }, RUN_LIMIT)
main().then(() => clearTimeout(limit), (e) => { say(e.stack); process.exit(2) })
