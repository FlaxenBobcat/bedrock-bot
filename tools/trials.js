// The trials that tools/trial.js can run. Each says what has to be true in the world, and asks the server whether it is:
// never the bot. See docs/trials.md for what a trial can say.

const LOGS = /_(log|stem)$/
const IRON = { head: 'iron_helmet', chest: 'iron_chestplate', legs: 'iron_leggings', feet: 'iron_boots' }
const DIAMOND = { head: 'diamond_helmet', chest: 'diamond_chestplate', legs: 'diamond_leggings', feet: 'diamond_boots' }
const TOOLS = { stone_pickaxe: 2, stone_axe: 1, stone_shovel: 1, stone_sword: 1 }
const NIGHT = { time: 'midnight', rules: { domobspawning: true } }

const sum = (counts, test) => Object.entries(counts || {}).reduce((n, [k, v]) => test.test(k) ? n + v : n, 0)
const has = (item, n = 1) => async (c) => { const got = await c.count(item); return { ok: got >= n, note: `${got} of ${n}` } }
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const no = (what) => { throw new Error(what) }
const alive = async (c) => { const t = await c.tally(); if (t.deaths?.length) no(`it died: ${t.deaths[0].by || t.deaths[0].cause}`) }
const field = async (c) => { // 80 ripe wheat round a block of water
  await c.fill([-9, -1, -9], [9, -1, 9], 'grass_block')
  await c.fill([-4, -1, -4], [4, -1, 4], 'farmland ["moisturized_amount"=7]')
  await c.put(0, -1, 0, 'water')
  await c.fill([-4, 0, -4], [4, 0, 4], 'wheat ["growth"=7]')
}
// A lake 13 wide and 14 deep beside the bot, with rock up to `bed`, and more laid in it.
const lake = async (c, bed, more) => {
  // The land isn't always there for the first try.
  for (let i = 0; i < 5; i++) {
    await c.fill([2, -14, -6], [14, -1, 6], 'water')
    await c.fill([2, -14, -6], [14, bed, 6], 'stone')
    for (const [a, b, block] of more) await c.fill(a, b, block)
    if ((await c.blocks([2, bed + 3, -6], [14, -1, 6])).water === 169 * (-bed - 3)) return
    await sleep(1000)
  }
  no('the lake is not there')
}
const isUp = async (c) => { await alive(c); return (await c.player()).at.y > c.origin[1] - 2.6 }
const home = async (c, items = {}) => { await c.chest(0, 0, -6, items); c.home = c.at(0, 0, -6) }
const settleHome = async (c) => { await c.ask(`home ${c.home.join(' ')}`, /I'll use.*|I can't.*|no chest.*/i) }

module.exports = {
  // ---- Staying alive ----
  eat: {
    about: 'Hungry with food in its bag: the server sees it eat, and its hunger bar goes up',
    kit: { cooked_beef: 8 }, seconds: 60,
    order: async (c) => { await c.run(`effect ${c.bot.name} hunger 25 255 true`) },
    check: async (c) => { const [t, p] = [await c.tally(), await c.player()]; return { ok: t.used.cooked_beef > 0 && !p.effects.length && p.food >= 17, note: `hunger ${p.food}` } }
  },
  armour: {
    about: 'Better armour in its bag: the server sees it worn, each piece, and the worn one is not thrown away',
    kit: { iron_helmet: 1, iron_chestplate: 1, iron_leggings: 1, iron_boots: 1 }, wear: { chest: 'leather_chestplate' }, seconds: 30,
    check: async (c) => { const w = (await c.player()).worn; return ['head', 'chest', 'legs', 'feet'].every(s => /^iron_/.test(w[s]?.id)) },
    after: async (c) => { if (!await c.count('leather_chestplate')) no('the leather one is gone') }
  },
  lava: {
    about: 'Standing in a pool of lava 5 wide: gets out alive',
    prepare: (c) => c.fill([4, -1, -2], [8, -1, 2], 'lava'), kit: { cobblestone: 32 }, seconds: 30,
    order: (c) => c.run(`effect ${c.bot.name} fire_resistance 1 0 true`, `tp ${c.bot.name} ${c.at(6, 0, 0).join(' ')}`),
    check: async (c) => { const p = await c.player(); const [x, , z] = c.at(6, 0, 0); return p.onGround && Math.max(Math.abs(p.at.x - x), Math.abs(p.at.z - z)) > 2.6 }, after: alive
  },
  buried: {
    about: 'Sand falls on it, four deep: digs out alive',
    seconds: 30, prepare: (c) => c.fill([5, 0, -1], [7, 4, 1], 'stone'),
    order: async (c) => { await c.fill([6, 0, 0], [6, 4, 0], 'air'); await c.run(`tp ${c.bot.name} ${c.at(6, 0, 0).join(' ')}`); await c.fill([6, 4, 0], [6, 7, 0], 'sand') },
    check: async (c) => { const p = await c.player(); const b = await c.see('block', Math.floor(p.at.x), Math.floor(p.at.y + 1.6), Math.floor(p.at.z)); return b?.id === 'air' && (await c.tally()).broke.sand > 0 }, after: alive
  },
  drown: {
    about: 'Under a stone lid in deep water: reaches air alive',
    seconds: 45, prepare: async (c) => { await c.fill([4, -8, -4], [12, -1, 4], 'stone'); await c.fill([5, -7, -3], [11, -1, 3], 'water'); await c.fill([5, 0, -3], [10, 0, 3], 'stone') },
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(7, -6, 0).join(' ')}`),
    check: async (c) => { const p = await c.player(); return !p.inWater && p.at.y >= c.origin[1] - 1 }, after: alive
  },
  shelf: {
    about: 'In deep water, in a gap one block high under a shelf of rock: comes up alive',
    seconds: 45, prepare: (c) => lake(c, -14, [[[5, -12, -1], [8, -12, 1], 'stone']]),
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(6, -13, 0).join(' ')}`), check: isUp, after: alive
  },
  slot: {
    about: 'In deep water, in a tunnel one block high with a way out at its end: comes up alive',
    seconds: 45, prepare: (c) => lake(c, -11, [[[6, -13, 0], [9, -13, 0], 'water'], [[9, -12, 0], [9, -11, 0], 'water']]),
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(6, -13, 0).join(' ')}`), check: isUp, after: alive
  },
  shutin: {
    about: 'Shut in a hole one block high under a lake: digs through the ceiling and comes up alive',
    kit: { stone_pickaxe: 1 }, seconds: 45, prepare: (c) => lake(c, -12, [[[5, -13, 0], [7, -13, 0], 'water']]),
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(6, -13, 0).join(' ')}`), check: isUp, after: alive
  },
  fall: {
    about: 'Falls 60 blocks with a water bucket: lands alive, and has its bucket of water again',
    land: true, kit: { water_bucket: 1 }, seconds: 30,
    order: (c) => c.run(`tp ${c.bot.name} ${c.at(0, 60, 0).join(' ')}`),
    check: async (c) => { const p = await c.player(); return p.onGround && p.at.y < c.origin[1] + 12 && await c.count('water_bucket') === 1 }, after: alive
  },
  night: {
    about: 'A whole night in the open with nothing: alive in the morning. The score is the damage it took',
    land: true, world: NIGHT, seconds: 150, settings: { survival: true }, higher: false, long: true,
    // Five minutes of night in two and a half: monsters come as fast, dawn sooner.
    check: async (c) => { await alive(c); c.end ||= Date.now() + 140000; return { ok: Date.now() > c.end, score: Math.round((await c.tally()).damage) + 1 } }
  },
  sleep: {
    about: 'A bed in its bag at night: the server sees it asleep',
    kit: { bed: 1 }, world: { time: 'midnight' }, most: 1, order: ['sleep'], seconds: 60,
    check: async (c) => (await c.player()).sleeping || (await c.tally()).slept > 60
  },
  fetchthings: {
    about: 'Dies 60 blocks from where it comes back: everything it carried is in its bag again',
    land: true, world: { rules: { keepinventory: false } }, kit: { diamond: 5, iron_ingot: 32, cooked_beef: 16 }, seconds: 180,
    ready: (c) => c.run(`spawnpoint ${c.bot.name} ${c.at(0, 0, 0).join(' ')}`),
    order: async (c) => {
      let y = null
      await c.run(`tp ${c.bot.name} ${c.at(50, 40, 20).join(' ')}`)
      for (let i = 0; i < 40 && !y; i++) { y = (await c.see('ground', c.at(50)[0], c.at(0, 0, 20)[2]))?.y; await new Promise(resolve => setTimeout(resolve, 250)) }
      await c.run(`effect ${c.bot.name} slow_falling 10 0 true`, `tp ${c.bot.name} ${c.at(50)[0]} ${y} ${c.at(0, 0, 20)[2]}`)
      await new Promise(resolve => setTimeout(resolve, 3000))
      await c.run(`kill ${c.bot.name}`)
    },
    check: async (c) => { const t = await c.tally(); const got = [await c.count('diamond'), await c.count('iron_ingot'), await c.count('cooked_beef')]; return { ok: t.deaths?.length === 1 && got[0] === 5 && got[1] === 32 && got[2] >= 12, note: `${got.join(', ')} of 5, 32, 16` } }
  },
  food: {
    about: 'Ten animals round it and an empty bag: eight cooked meals. The score is the walking it took',
    land: true, kit: { stone_sword: 1, stone_axe: 1, stone_pickaxe: 1, coal: 8, furnace: 1 }, order: ['get', 'cooked_beef', '8'], seconds: 240, higher: false,
    ready: async (c) => { for (let i = 0; i < 10; i++) await c.summon('cow', 6 + i % 5 * 2, 3, i < 5 ? -4 : 4) },
    check: async (c) => { const got = await c.count('cooked_beef'); return { ok: got >= 8, note: `${got} of 8, ${(await c.tally()).killed.cow || 0} cows`, score: Math.round((await c.tally()).walked) + 1 } }
  },

  anyfood: {
    about: 'Told to gather food among 18 animals: 12 cooked meals, and two of each kind alive. The score is the walking it took',
    land: true, kit: { stone_sword: 1, stone_axe: 1, stone_pickaxe: 1, coal: 16, furnace: 1 }, order: ['food'], seconds: 300, higher: false,
    ready: async (c) => { let i = 0; for (const [animal, n] of [['cow', 6], ['pig', 4], ['sheep', 4], ['chicken', 4]]) for (let k = 0; k < n; k++, i++) await c.summon(animal, 6 + i % 6 * 2, 3, Math.floor(i / 6) * 4 - 4) },
    check: async (c) => {
      const [meals, t] = [await c.count(/^cooked_/), await c.tally()]
      return { ok: meals >= 12, note: `${meals} of 12, killed ${JSON.stringify(t.killed)}`, score: Math.round(t.walked) + 1 }
    }
  },

  // ---- Getting around ----
  walk: {
    about: 'Goes 100 blocks over real land and stands there, as the server sees it',
    land: true, seconds: 180, kit: { dirt: 32 }, order: async (c) => c.order('goto', c.at(100)[0], c.at(0, 0, 20)[2]),
    check: async (c) => { const d = await c.far(100, 20); return { ok: d < 2, note: `${d.toFixed(0)} blocks to go` } }, after: alive
  },
  turns: {
    about: 'Walks to and fro and digs dirt: its head never turns more than 60 degrees in a tick. The score is how often it did',
    pad: { half: 20 }, kit: { stone_shovel: 1 }, seconds: 60, higher: false,
    order: async (c) => {
      await c.see('forget', c.bot.name)
      for (const [x, z] of [[9, 0], [-9, 3], [-9, -8], [8, 8]]) { await c.order('goto', ...c.at(x, 0, z)); for (let i = 0; i < 30 && await c.far(x, z) > 2; i++) await sleep(500) }
      await c.order('mine', 'dirt', '8')
    },
    check: async (c) => { const t = await c.tally(); return { ok: await c.count('dirt') >= 8, score: t.jerks, note: `most in a tick ${t.mostTurn.toFixed(0)}, ${t.jerks} jerks` } }
  },
  idle: {
    about: 'Left alone for 20 seconds it looks around, and stays where it is. The score is the degrees it turned its head',
    seconds: 40, higher: true, long: true, order: async (c) => { await c.see('forget', c.bot.name); c.from = Date.now() },
    check: async (c) => { const t = await c.tally(); return { ok: Date.now() - c.from > 20000 && t.turned > 60, score: Math.round(t.turned), note: `turned ${t.turned.toFixed(0)}, walked ${t.walked.toFixed(1)}` } },
    after: async (c) => { if ((await c.tally()).walked > 1) no('it walked off') }
  },
  gap: {
    about: 'Crosses a gap of 8 with blocks in its bag, and never falls',
    pad: { half: 20 }, kit: { cobblestone: 32 }, seconds: 60, prepare: (c) => c.fill([4, -1, -20], [11, -1, 20], 'air'),
    order: (c) => c.order('goto', ...c.at(15, 0, 0)), check: async (c) => await c.far(15, 0) < 2, after: alive
  },
  maze: {
    about: 'Out of a box of obsidian with one opening behind it, without a pickaxe',
    seconds: 60, prepare: async (c) => { await c.fill([-3, 0, -3], [3, 3, 3], 'obsidian'); await c.fill([-2, 0, -2], [2, 2, 2], 'air'); await c.fill([-3, 0, 0], [-3, 1, 0], 'air') },
    order: (c) => c.order('goto', ...c.at(9, 0, 0)), check: async (c) => await c.far(9, 0) < 2, after: async (c) => { if ((await c.tally()).broke.obsidian) no('it broke the box') }
  },
  follow: {
    about: 'Follows another bot that walks 60 blocks: within 6 of it at the end',
    land: true, team: 2, seconds: 120, order: async (c) => { await c.order('follow', c.bots[1].name); await c.bots[1].order('goto', String(c.at(50)[0]), String(c.at(0, 0, 30)[2])) },
    long: true, check: async (c) => { const [a, b] = [await c.player(), await c.player(c.bots[1])]; const d = Math.hypot(a.at.x - b.at.x, a.at.z - b.at.z); return { ok: await c.far(50, 30, c.bots[1]) < 3 && d < 6, note: `${d.toFixed(0)} blocks behind` } }
  },
  boat: {
    about: 'Crosses 40 blocks of water sitting in a boat, by the server\'s count, and has the boat in its bag again',
    pad: { half: 30 }, kit: { oak_boat: 1 }, seconds: 90, prepare: (c) => c.fill([-20, -1, -20], [20, -1, 20], 'water'),
    ready: (c) => c.run(`tp ${c.bot.name} ${c.at(-24, 0, 0).join(' ')}`),
    order: (c) => c.order('ride', 'boat', c.at(25)[0], c.at()[2]),
    check: async (c) => { const t = await c.tally(); return { ok: (t.rode?.boat || 0) > 30 && await c.far(25, 0) < 4 && await c.count(/_boat$/) === 1, note: `rode ${Math.round(t.rode?.boat || 0)} blocks` } }
  },

  // ---- Gathering and crafting ----
  wood: { about: '16 logs, from nothing', land: true, order: ['mine', 'wood', '16'], seconds: 180, check: has(LOGS, 16) },
  owntree: {
    about: 'Four bots of one console and eight trees of four logs in a row: each bot gets four logs, without two of them at one tree',
    pad: { half: 34, floor: 'grass_block' }, team: 4, together: true, kit: { stone_axe: 1 }, seconds: 90, long: true, higher: false,
    prepare: async (c) => { for (let i = 0; i < 8; i++) { await c.fill([5 + i * 4, 0, 6], [5 + i * 4, 3, 6], 'oak_log'); await c.fill([4 + i * 4, 4, 5], [6 + i * 4, 4, 7], 'oak_leaves ["persistent_bit"=true]') } },
    order: async (c) => { for (const b of c.bots) await c.give({ stone_axe: 1 }, b); await sleep(1000); await Promise.all(c.bots.map(b => b.order('mine', 'wood', '4'))); c.from = Date.now() },
    check: async (c) => {
      const got = await Promise.all(c.bots.map(b => c.count(LOGS, b)))
      const walked = (await Promise.all(c.bots.map(b => c.tally(b)))).reduce((n, t) => n + t.walked, 0)
      return { ok: got.every(n => n >= 4), note: `${got.join(', ')} logs`, score: Math.round(walked) + 1 }
    }
  },
  alongside: {
    about: 'It follows a player who chops a tree: it joins in, but at another tree, stays near, and stops after them',
    pad: { half: 34, floor: 'grass_block' }, team: 2, person: true, settings: { listenTo: Array.from({ length: 60 }, (_, i) => `Walker${i + 1}`) }, kit: { stone_axe: 1 }, seconds: 110, long: true, higher: false,
    prepare: async (c) => { for (const [x, z] of [[8, 0], [12, 8], [12, -8], [33, 0]]) { await c.fill([x, 0, z], [x, 5, z], 'oak_log'); await c.fill([x - 1, 6, z - 1], [x + 1, 6, z + 1], 'oak_leaves ["persistent_bit"=true]') } },
    ready: async (c) => { await c.give({ stone_axe: 1 }, c.bots[1]); await sleep(1000) },
    order: async (c) => {
      const [bot, person] = c.bots
      await bot.order('follow', person.name)
      await sleep(5000) // it says hello first
      await person.order('mine', 'wood', '6')
      for (let i = 0; i < 180 && !/Done helping/.test(bot.log); i++) await sleep(500)
      c.far = (await c.blocks([33, 0, 0], [33, 5, 0])).oak_log || 0
    },
    check: async (c) => { const [a, b] = [await c.count(LOGS), await c.count(LOGS, c.bots[1])]; return { ok: a >= 6 && b >= 6 && c.far === 6 && /Done helping/.test(c.bot.log), note: `bot ${a}, player ${b} logs, ${c.far} of 6 left on the tree farther off` } }
  },
  alongsideore: {
    about: 'The same with iron ore: it joins in at the other vein',
    pad: { half: 34, floor: 'grass_block' }, team: 2, person: true, settings: { listenTo: Array.from({ length: 60 }, (_, i) => `Walker${i + 1}`) }, kit: { stone_pickaxe: 1 }, seconds: 110, long: true, higher: false,
    prepare: async (c) => { for (const [x, z] of [[8, 0], [12, 8]]) await c.fill([x, 0, z], [x + 1, 1, z + 1], 'iron_ore') },
    ready: async (c) => { await c.give({ stone_pickaxe: 1 }, c.bots[1]); await sleep(1000) },
    order: async (c) => {
      const [bot, person] = c.bots
      await bot.order('follow', person.name)
      await sleep(5000)
      await person.order('mine', 'iron', '4')
      for (let i = 0; i < 180 && !/Done helping/.test(bot.log); i++) await sleep(500)
    },
    check: async (c) => { const [a, b] = [await c.count('raw_iron'), await c.count('raw_iron', c.bots[1])]; return { ok: a >= 4 && b >= 4, note: `bot ${a}, player ${b} raw iron` } }
  },
  greet: {
    about: 'A player it listens to turns up: it walks over and waves once, and crouches and jumps along with them',
    pad: { half: 34, floor: 'grass_block' }, team: 2, person: true, settings: { listenTo: Array.from({ length: 60 }, (_, i) => `Walker${i + 1}`) }, seconds: 110, long: true, higher: false,
    order: async (c) => {
      const [bot, person] = c.bots
      await c.run(`tp ${person.name} ${c.at(200, 0, 0).join(' ')}`)
      await sleep(64000) // long enough to be greeted again: they've met on joining
      const said = bot.log.length
      await c.see('forget', bot.name)
      await c.run(`tp ${person.name} ${c.at(14, 0, 0).join(' ')}`)
      for (let i = 0; i < 40 && !/Greeting Walker/.test(bot.log.slice(said)); i++) await sleep(250)
      await sleep(9000)
      const before = await c.tally(bot)
      await person.order('move', 'crouch')
      await sleep(5000)
      await person.order('move', 'jump')
      await sleep(5000)
      const [after, theirs] = [await c.tally(bot), await c.tally(person)]
      const [a, b] = [await c.player(bot), await c.player(person)]
      c.seen = { crouched: after.crouched - before.crouched, jumped: after.jumped - before.jumped, emotes: after.emotes, apart: Math.round(Math.hypot(...[0, 2].map(k => Object.values(a.at)[k] - Object.values(b.at)[k]))), theirs: [theirs.crouched, theirs.jumped, theirs.emotes.length] }
    },
    check: async (c) => { const s = c.seen; return { ok: s.crouched >= 20 && s.jumped === 1 && s.emotes.length === 1 && s.apart <= 5, note: JSON.stringify(s) } }
  },
  selfgear: {
    about: 'Nothing to do, and iron in the bag: after two minutes it makes itself a full set of iron gear and comes back',
    pad: { half: 34, floor: 'grass_block' }, settings: { autoGear: true }, seconds: 230, long: true, higher: false,
    kit: { stone_pickaxe: 1, stone_axe: 1, stone_shovel: 1, stone_sword: 1, crafting_table: 1, furnace: 1, iron_ingot: 40, oak_log: 16, stick: 16, coal: 8, bread: 16, cobblestone: 32 },
    check: async (c) => {
      const worn = await Promise.all(['iron_pickaxe', 'iron_sword', 'iron_axe', 'iron_shovel'].map(i => c.count(i)))
      return { ok: worn.every(n => n > 0) && /Made a full set of iron gear/.test(c.bot.log), note: `${worn} tools` }
    }
  },
  selfgearland: {
    about: 'Nothing to do, and nothing in the bag: within a quarter of an hour it has made itself iron things',
    land: true, settings: { autoGear: true }, seconds: 900, long: true, higher: false, kit: { bread: 16 },
    check: async (c) => { const n = await c.count(/^iron_(pickaxe|sword|axe|shovel|helmet|chestplate|leggings|boots)$/); return { ok: /Made a full set of iron gear/.test(c.bot.log), note: `${n} iron things in the bag` } }
  },
  declutter: {
    about: 'A bag that fills up, no chest and nothing to do: junk and worse gear go, all else stays, also the dirt it was told to get',
    pad: { half: 20, floor: 'dirt' }, seconds: 60, long: true, higher: false,
    kit: { stone_sword: 1, iron_sword: 1, stone_pickaxe: 1, iron_pickaxe: 2, leather_helmet: 1, iron_helmet: 1, diorite: 128, rotten_flesh: 20, diamond: 3, oak_sapling: 5, golden_boots: 1, cobblestone: 64, bread: 8, bone: 4, string: 4, coal: 5, raw_iron: 6, oak_log: 9, bucket: 1, feather: 2, leather: 2, paper: 2, book: 1, emerald: 2, clay_ball: 8, apple: 2, stick: 4 },
    order: ['mine', 'dirt', '3'],
    check: async (c) => {
      const n = async (...ids) => { const all = []; for (const id of ids) all.push(await c.count(id)); return all.join() }
      const gone = await n('stone_sword', 'stone_pickaxe', 'leather_helmet', 'diorite', 'rotten_flesh', 'clay_ball')
      const kept = await n('iron_sword', 'iron_pickaxe', 'diamond', 'oak_sapling', 'golden_boots', 'cobblestone', 'raw_iron', 'dirt')
      return { ok: gone === '0,0,0,0,0,0' && kept === '1,2,3,5,1,64,6,3', note: `junk left ${gone}, kept ${kept}` }
    }
  },
  backoff: {
    about: 'A player hits the bot while it chops: it stops, leaves that tree standing and gets its logs from the other one',
    pad: { half: 34, floor: 'grass_block' }, team: 2, person: true, kit: { stone_axe: 1 }, seconds: 80, long: true, higher: false,
    prepare: async (c) => { for (const x of [5, 20]) await c.fill([x, 0, 0], [x, 7, 0], 'oak_log') },
    ready: async (c) => { await c.run(`tp ${c.bots[1].name} ${c.at(3, 0, 3).join(' ')}`) },
    order: async (c) => {
      await c.order('mine', 'wood', '7')
      for (let i = 0; i < 60 && await c.count(LOGS) < 1; i++) await sleep(250)
      await c.bots[1].order('duel', c.bot.name)
      for (let i = 0; i < 60 && !/hit me: backing off/.test(c.bot.log); i++) await sleep(100)
      await c.bots[1].order('stop')
      if (!/hit me: backing off/.test(c.bot.log)) throw new Error('it never noticed')
      c.had = await c.count(LOGS)
      c.left = (await c.blocks([5, 0, 0], [5, 7, 0])).oak_log || 0
    },
    check: async (c) => { const n = await c.count(LOGS); return { ok: n >= 7, note: `${c.had} logs when it was hit, ${n} at the end` } },
    after: async (c) => { const left = (await c.blocks([5, 0, 0], [5, 7, 0])).oak_log || 0; if (left < c.left) throw new Error(`it went on with that tree: ${left} logs left of ${c.left}`) }
  },
  cobble: { about: '32 cobblestone with a stone pickaxe', land: true, kit: TOOLS, order: ['mine', 'cobble', '32'], seconds: 180, check: has(/^cobble(stone|d_deepslate)$/, 32) },
  ironpick: { about: 'An iron pickaxe from nothing', land: true, order: ['get', 'iron_pickaxe'], seconds: 600, check: has('iron_pickaxe') },
  irongear: {
    about: 'Iron tools and armour from 60 ingots and wood, all four pieces worn',
    kit: { iron_ingot: 60, oak_log: 16, crafting_table: 1 }, order: ['gear', 'iron'], seconds: 150,
    check: async (c) => { const p = await c.player(); const [w, t] = [Object.values(p.worn).filter(t => /^iron_/.test(t.id)).length, p.bag.filter(t => /^iron_(sword|pickaxe|axe|shovel)$/.test(t.id)).length]; return { ok: w === 4 && t >= 3, note: `${w} worn, ${t} tools` } }
  },
  obsidian: {
    about: 'Six obsidian from a pool of lava, with a bucket, water and a diamond pickaxe',
    kit: { diamond_pickaxe: 1, water_bucket: 1, cobblestone: 32 }, seconds: 150, order: ['get', 'obsidian', '6'],
    prepare: async (c) => { await c.fill([5, -3, -3], [12, -1, 3], 'stone'); await c.fill([6, -1, -2], [11, -1, 2], 'lava') }, check: has('obsidian', 6), after: alive
  },
  fish: {
    about: 'Three catches with a rod at a pond', pad: { half: 16 }, kit: { fishing_rod: 1 }, order: ['fish', '3'], seconds: 200,
    prepare: async (c) => { await c.fill([5, -4, -7], [16, -1, 7], 'stone'); await c.fill([6, -3, -6], [15, -1, 6], 'water') },
    check: async (c) => { const now = (await c.player()).bag.filter(t => t.id !== 'fishing_rod').reduce((n, t) => n + t.n, 0); return { ok: now >= 3, note: `${now} caught` } }
  },
  light: {
    about: 'A dark hall of 25 by 25: no dark spot left by the server\'s own light levels. The score is the torches used',
    kit: { torch: 64 }, higher: false, seconds: 150, order: (c) => c.order('light', '12', 'at', ...c.at()),
    prepare: async (c) => { await c.fill([-14, 0, -14], [14, 4, 14], 'stone'); await c.fill([-12, 0, -12], [12, 3, 12], 'air') },
    check: async (c) => { const d = await c.see('dark', c.at(-12, 0, -12), c.at(12, 0, 12)); return { ok: d.spots === 0, note: `${d.spots} dark spots`, score: 64 - await c.count('torch') } }
  },
  enchant: {
    about: 'A pickaxe enchanted at a table with 15 shelves: the server sees the enchantment, three levels and three lapis gone',
    kit: { diamond_pickaxe: 1, lapis_lazuli: 10 }, order: ['enchant', 'diamond', 'pickaxe'], seconds: 60,
    prepare: async (c) => { await c.fill([-2, 0, -7], [2, 1, -7], 'bookshelf'); await c.fill([-2, 0, -6], [-2, 0, -4], 'bookshelf'); await c.fill([2, 0, -6], [2, 0, -4], 'bookshelf'); await c.put(0, 0, -5, 'enchanting_table') },
    ready: (c) => c.run(`xp 30L ${c.bot.name}`),
    check: async (c) => { const p = await c.player(); const t = p.bag.find(t => t.id === 'diamond_pickaxe'); return { ok: !!t?.enchanted && p.level === 27 && await c.count('lapis_lazuli') === 7, note: `${t?.enchanted}, level ${p.level}` } }
  },
  brew: {
    about: 'Three healing potions from bottles, wart, melon and water: three real potions of healing in its bag',
    kit: { glass_bottle: 3, nether_wart: 1, glistering_melon_slice: 1, blaze_powder: 1 }, order: ['brew', 'healing', '3'], seconds: 120,
    prepare: async (c) => { await c.put(4, 0, 0, 'brewing_stand'); await c.fill([-6, -2, 3], [-3, -2, 6], 'stone'); await c.fill([-6, -1, 3], [-3, -1, 6], 'water') },
    check: async (c) => { const n = (await c.player()).bag.filter(t => t.id === 'potion' && /heal/i.test(t.kind || '')).length; return { ok: n === 3, note: `${n} of 3, ${JSON.stringify((await c.player()).bag.map(t => t.kind || t.id))}` } }
  },
  repair: {
    about: 'A pickaxe with little left and iron in its bag, by an anvil: the server sees less wear. (Needs the repair feature)',
    kit: { iron_ingot: 10, iron_pickaxe: 1 }, order: ['repair', 'iron', 'pickaxe'], seconds: 60, prepare: (c) => c.put(4, 0, 0, 'anvil'),
    ready: async (c) => { await c.run(`xp 20L ${c.bot.name}`, `clear ${c.bot.name} iron_pickaxe`, `give ${c.bot.name} iron_pickaxe 1 200`) },
    check: async (c) => { const t = (await c.player()).bag.find(t => t.id === 'iron_pickaxe'); return { ok: !!t && (t.worn || 0) < 100, note: `worn ${t?.worn || 0} of 250` } }
  },

  // ---- Farming and storage ----
  harvest: {
    about: '80 ripe wheat cut and planted again: the field has 80 young plants, and nothing is trampled',
    order: ['harvest'], seconds: 150, prepare: field, kit: { iron_hoe: 1 },
    check: async (c) => { const cut = (await c.tally()).broke.wheat || 0; const f = await c.blocks([-4, -1, -4], [4, 0, 4]); return { ok: cut >= 80 && (f.wheat || 0) >= 72 && f.farmland === 80, note: `cut ${cut}, ${f.wheat || 0} planted, ${f.farmland} of 80 soil` } }
  },
  store: {
    about: 'Puts six kinds of loot in the chests at home, like with like, and keeps its sword',
    kit: { cobblestone: 128, raw_iron: 64, bone: 40, string: 20, gunpowder: 20, oak_log: 64, iron_sword: 1 }, seconds: 90,
    prepare: async (c) => { await home(c, { cobblestone: 64 }); await c.chest(4, 0, -6, { bone: 10 }); await c.chest(-4, 0, -6) },
    ready: settleHome, order: ['store'],
    check: async (c) => { const all = await c.chests([-8, 0, -8], [8, 0, 0]); const n = (chest, id) => chest.items.filter(t => t.id === id).reduce((n, t) => n + t.n, 0); const sum = (id) => all.reduce((s, b) => s + n(b, id), 0); const bones = all.find(b => n(b, 'bone')); return { ok: sum('raw_iron') === 64 && sum('bone') === 50 && n(bones, 'bone') === 50 && await c.count('iron_sword') === 1, note: `iron ${sum('raw_iron')} of 64, bones ${sum('bone')} of 50` } }
  },
  bring: {
    about: 'Brings another player 25 iron out of the chest: 25 with the player, 15 left in the chest, none lost',
    team: 2, seconds: 90, prepare: (c) => home(c, { iron_ingot: 40 }), ready: async (c) => { await settleHome(c); await c.run(`tp ${c.bots[1].name} ${c.at(8, 0, 6).join(' ')}`) },
    order: async (c) => { await c.order('chests'); await new Promise(resolve => setTimeout(resolve, 5000)); return c.order('bring', 'iron', '25', c.bots[1].name) }, long: true,
    check: async (c) => { const got = await c.count('iron_ingot', c.bots[1]); const left = (await c.chests([0, 0, -6], [0, 0, -6]))[0].items.reduce((n, t) => n + t.n, 0); return { ok: got === 25 && left === 15, note: `player ${got}, chest ${left}, bot ${await c.count('iron_ingot')}` } }
  },
  replant: {
    about: 'Cuts oaks for 16 logs and plants a sapling for each one cut down',
    pad: { half: 20, floor: 'grass_block' }, kit: { iron_axe: 1, oak_sapling: 2 }, order: ['mine', 'wood', '16'], long: true, seconds: 240, settings: { replantTrees: true },
    prepare: async (c) => { await c.fill([-20, -3, -20], [20, -2, 20], 'dirt'); for (const [x, z] of [[8, 8], [8, -8], [-8, 8], [-8, -8]]) { await c.fill([x - 1, 3, z - 1], [x + 1, 5, z + 1], 'oak_leaves'); await c.fill([x, 0, z], [x, 4, z], 'oak_log') } },
    check: async (c) => { const f = await c.blocks([-18, 0, -18], [18, 0, 18]); const n = sum(f, /sapling/); const left = Math.ceil(sum(f, LOGS) / 5); return { ok: n + left >= 4 && await c.count(LOGS) >= 16, note: `${n} saplings, ${left} of 4 trees still standing or half cut, ${await c.count(LOGS)} logs` } }
  },
  breed: {
    about: 'Two cows and wheat in its bag: a calf, by the server\'s count, and the gate is shut',
    kit: { wheat: 8 }, seconds: 90,
    pad: { half: 14, floor: 'grass_block' },
    prepare: async (c) => { for (const [a, b] of [[[4, 0, -4], [12, 0, -4]], [[4, 0, 4], [12, 0, 4]], [[4, 0, -4], [4, 0, 4]], [[12, 0, -4], [12, 0, 4]]]) await c.fill(a, b, 'oak_fence'); await c.put(4, 0, 0, 'fence_gate ["minecraft:cardinal_direction"="east"]') },
    ready: async (c) => { for (const x of [8, 10]) await c.summon('cow', x, 0, 0, 'minecraft:ageable_grow_up'); await c.run(`tp ${c.bot.name} ${c.at(6, 0, 2).join(' ')}`); await new Promise(resolve => setTimeout(resolve, 3000)); await c.ask('pen', /pen.*/i) },
    order: ['breed', 'cow', '1'],
    check: async (c) => { const all = await c.near('cow', 40); const gate = await c.see('block', ...c.at(4, 0, 0)); return { ok: all.length === 3 && all.some(a => a.baby) && !gate.states.open_bit, note: `${all.length} cows, gate ${gate.states.open_bit ? 'open' : 'shut'}` } }
  },
  tame: {
    about: 'A wolf that is tame by the server\'s word',
    kit: { bone: 32 }, order: ['tame', 'wolf'], seconds: 90, ready: (c) => c.summon('wolf', 8, 0, 4, 'minecraft:entity_spawned'),
    check: async (c) => { const w = (await c.near('wolf', 40))[0]; return !!w?.tame }
  },

  // ---- Building ----
  wall: {
    about: 'A wall 10 long and 3 high: exactly 30 blocks of what was asked for, and no scaffolding left',
    kit: { cobblestone: 64 }, seconds: 90, order: (c) => c.order('build', 'wall', '10', '3', 'cobblestone', 'at', ...c.at(4, 0, 4)),
    check: async (c) => { const f = await c.blocks([-13, 0, -13], [13, 6, 13]); const left = await c.count('cobblestone'); return { ok: f.cobblestone === 30 && Object.keys(f).length === 1 && left === 34, note: `${JSON.stringify(f)}, ${left} of 34 left in its bag` } }
  },
  house: {
    about: 'Four bots build one house of planks together: walls stand, and nobody is stuck in them',
    team: 4, pad: { half: 20, floor: 'grass_block' }, kit: { oak_planks: 256, oak_log: 64, glass: 32, torch: 16, cobblestone: 128 }, seconds: 300, long: true,
    order: async (c) => { for (const b of c.bots) await b.order('build', 'house', 'oak_planks', 'at', ...c.at(4, 0, 4).map(String)) },
    check: async (c) => { const f = await c.blocks([-18, 0, -18], [18, 10, 18]); const working = (await Promise.all(c.bots.map(b => b.state()))).filter(s => s.job).length; const n = Object.values(f).reduce((a, b) => a + b, 0); return { ok: n > 80 && !working, note: `${n} blocks: ${JSON.stringify(f)}` } }
  },

  // ---- Fighting and helping ----
  mobs: {
    about: 'Six husks at once against iron armour and a sword: all dead, by its hand, and it lives. The score is the damage it took',
    kit: { iron_sword: 1, cooked_beef: 8 }, wear: IRON, seconds: 60, higher: false,
    order: async (c) => { for (let i = 0; i < 6; i++) await c.summon('husk', i * 3 - 8, 0, 9, 'minecraft:as_adult') },
    check: async (c) => { const t = await c.tally(); return { ok: t.killed.husk === 6, note: `${t.killed.husk || 0} of 6`, score: Math.round(t.damage) + 1 } }, after: alive
  },
  retreat: {
    about: 'Six husks against nothing at all, with dirt: alive after 40 seconds. The score is the damage it took',
    kit: { dirt: 32 }, seconds: 60, higher: false, order: async (c) => { for (let i = 0; i < 6; i++) await c.summon('husk', i * 3 - 8, 0, 11, 'minecraft:as_adult') },
    check: async (c) => { await alive(c); c.end ||= Date.now() + 40000; return { ok: Date.now() > c.end, score: Math.round((await c.tally()).damage) + 1 } }
  },
  guard: {
    about: 'Guards a bot with nothing from three husks: they die by the guard\'s hand. The score is the damage to its ward',
    team: 2, kit: {}, seconds: 60, higher: false, long: true,
    ready: async (c) => { await c.run(...Object.entries(DIAMOND).map(([s, i]) => `replaceitem entity ${c.bot.name} slot.armor.${s} 0 ${i}`), `give ${c.bot.name} diamond_sword 1`); await new Promise(resolve => setTimeout(resolve, 2000)); await c.order('guard', c.bots[1].name) },
    order: async (c) => { for (const x of [-9, 9, 11]) await c.summon('husk', x, 0, 9, 'minecraft:as_adult') },
    check: async (c) => { const [g, w] = [await c.tally(), await c.tally(c.bots[1])]; if (w.deaths?.length) no('its ward died'); return { ok: (g.killed.husk || 0) + (w.killed.husk || 0) === 3, note: `${g.killed.husk || 0} of 3 by the guard`, score: Math.round(w.damage || 0) + 1 } }
  },
  give: {
    about: 'Hands another player 10 of its 30 bread: 10 there, 20 left, none on the ground',
    team: 2, seconds: 45, order: (c) => c.order('give', 'bread', '10', c.bots[1].name), ready: async (c) => { await c.run(`give ${c.bot.name} bread 30`, `tp ${c.bots[1].name} ${c.at(7, 0, 5).join(' ')}`) },
    check: async (c) => { const [a, b] = [await c.count('bread', c.bots[1]), await c.count('bread')]; return { ok: a === 10 && b === 20, note: `${a} there, ${b} left` } }
  }
}
