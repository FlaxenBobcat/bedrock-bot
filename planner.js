// Works out how to obtain items: which blocks to mine, what to craft and smelt,
// which animals to hunt, and in what order. It only thinks; worker.js acts.
//
// A "token" is an item name, or a group (GROUPS) when any of several will do.

const { NATURAL } = require('./blocks')

// What counts as an ingredient, for recipes that accept several things.
const GROUPS = {
  __proto__: null, // so that a player's "constructor" isn't found in here
  log: /^(?!stripped).*_(log|stem)$/,
  planks: /_planks$/,
  rock: /^(cobblestone|cobbled_deepslate|blackstone)$/, // "stone" is the smelted block
  fuel: /^(coal|charcoal)$/,
  wool: /_wool$/,
  wooden_slab: /^(oak|spruce|birch|jungle|acacia|dark_oak|mangrove|cherry|bamboo|pale_oak|crimson|warped|poplar)_slab$/,
  egg: /^(blue_|brown_)?egg$/,
  raw_meat: /^(beef|porkchop|mutton|chicken|rabbit)$/,
  cooked_meat: /^cooked_(beef|porkchop|mutton|chicken|rabbit)$/
}
const TAGS = {
  planks: 'planks',
  stone_crafting_materials: 'rock',
  stone_tool_materials: 'rock',
  coals: 'fuel',
  logs: 'log',
  logs_that_burn: 'log',
  wool: 'wool',
  wooden_slabs: 'wooden_slab',
  egg: 'egg'
}

// Words people use for things.
const ALIASES = {
  __proto__: null,
  tree: 'log', oak: 'oak_log', birch: 'birch_log', spruce: 'spruce_log', jungle: 'jungle_log', acacia: 'acacia_log', dark_oak: 'dark_oak_log', cherry: 'cherry_log',
  food: 'cooked_meat', cow: 'cooked_beef', pig: 'cooked_porkchop', sheep: 'wool', chicken_meat: 'cooked_chicken', cooked_pork: 'cooked_porkchop', cooked_steak: 'cooked_beef',
  pickaxe: 'stone_pickaxe', axe: 'stone_axe', shovel: 'stone_shovel', sword: 'stone_sword', hoe: 'stone_hoe', emeralds: 'emerald',
  wood: 'log', logs: 'log', cobble: 'cobblestone', iron: 'iron_ingot', gold: 'gold_ingot', copper: 'copper_ingot',
  diamonds: 'diamond', lapis: 'lapis_lazuli', meat: 'cooked_meat', steak: 'cooked_beef', table: 'crafting_table', workbench: 'crafting_table',
  seeds: 'wheat_seeds', potatoes: 'potato', carrots: 'carrot', bed: 'bed', boat: 'oak_boat', door: 'wooden_door', oak_door: 'wooden_door',
  furnaces: 'furnace', torches: 'torch', planks: 'planks', sticks: 'stick', melon: 'melon_slice', sugarcane: 'sugar_cane', sapling: 'oak_sapling',
  pork: 'cooked_porkchop', lead: 'lead', steel: 'iron_ingot', obsidians: 'obsidian', flower: 'dandelion', terracotta: 'hardened_clay', fence: 'oak_fence', egg: 'egg', sign: 'oak_sign'
}

const PICKS = { wooden: 1, golden: 1, stone: 2, copper: 2, iron: 3, diamond: 4, netherite: 5 }
const PICK_FOR = { 1: 'wooden_pickaxe', 2: 'stone_pickaxe', 3: 'iron_pickaxe', 4: 'diamond_pickaxe' }

// Average drops for each kill, with a weapon that has no enchantments.
const MOBS = {
  cow: { beef: 2, leather: 1 },
  mooshroom: { beef: 2, leather: 1 },
  pig: { porkchop: 2 },
  sheep: { mutton: 1.5, '*_wool': 1 },
  chicken: { chicken: 1, feather: 1 },
  rabbit: { rabbit: 0.5, rabbit_hide: 0.5 },
  cod: { cod: 1 },
  salmon: { salmon: 1 },
  squid: { ink_sac: 2 },
  glow_squid: { glow_ink_sac: 2 },
  spider: { string: 1, spider_eye: 0.3 },
  cave_spider: { string: 1, spider_eye: 0.3 },
  zombie: { rotten_flesh: 1 },
  husk: { rotten_flesh: 1 },
  zombie_villager_v2: { rotten_flesh: 1 },
  skeleton: { bone: 1, arrow: 1 },
  stray: { bone: 1, arrow: 1 },
  creeper: { gunpowder: 1 },
  enderman: { ender_pearl: 0.5 },
  slime: { slime_ball: 1 }
}
// Peaceful animals: hunted only while enough are left to breed.
const ANIMALS = new Set(['cow', 'mooshroom', 'pig', 'sheep', 'chicken', 'rabbit', 'cod', 'salmon', 'squid', 'glow_squid'])
const KEEP_ANIMALS = 2

// Crops: the block, what it yields when ripe, and what to plant again.
const CROPS = {
  wheat: { seed: 'wheat_seeds', yields: 'wheat' },
  carrots: { seed: 'carrot', yields: 'carrot' },
  potatoes: { seed: 'potato', yields: 'potato' },
  beetroot: { seed: 'beetroot_seeds', yields: 'beetroot' }
}
const RIPE = 7

// Plants and the like that grow wild and may be taken (on top of blocks.js's
// natural blocks, which are also dug through).
const WILD = new RegExp('^(' + [
  'reeds', 'cactus', 'pumpkin', 'melon_block', 'brown_mushroom', 'red_mushroom', 'sweet_berry_bush', 'bamboo', 'kelp', 'waterlily', 'cocoa',
  'dandelion', 'poppy', 'blue_orchid', 'allium', 'azure_bluet', '\\w+_tulip', 'oxeye_daisy', 'cornflower', 'lily_of_the_valley', 'torchflower', 'pitcher_plant',
  'sunflower', 'lilac', 'rose_bush', 'peony', 'wildflowers', 'pink_petals', 'leaf_litter', 'short_grass', 'tall_grass', 'fern', 'large_fern', 'deadbush',
  'obsidian', 'glowstone', 'azalea', 'flowering_azalea', 'big_dripleaf', 'spore_blossom', 'amethyst_cluster', 'magma', 'cactus_flower'
].join('|') + ')$')

// Blocks whose drops are a matter of luck: how many it takes on average.
const LUCK = {
  gravel: { flint: 10 },
  short_grass: { wheat_seeds: 8 },
  tall_grass: { wheat_seeds: 8 },
  fern: { wheat_seeds: 8 },
  large_fern: { wheat_seeds: 8 },
  oak_leaves: { oak_sapling: 20, apple: 200 }
}
for (const t of ['spruce', 'birch', 'acacia', 'cherry']) LUCK[t + '_leaves'] = { [t + '_sapling']: 20 }
LUCK.dark_oak_leaves = { dark_oak_sapling: 20, apple: 200 }
LUCK.jungle_leaves = { jungle_sapling: 40 }
// More than one from each.
const PLENTY = {
  redstone_ore: 4.5, deepslate_redstone_ore: 4.5, lit_redstone_ore: 4.5, lit_deepslate_redstone_ore: 4.5, lapis_ore: 6.5, deepslate_lapis_ore: 6.5,
  copper_ore: 3.5, deepslate_copper_ore: 3.5, clay: 4, melon_block: 5, amethyst_cluster: 4, sweet_berry_bush: 2, cocoa: 2.5, snow: 4
}
// Drops the block data leaves out, or gets wrong.
const EXTRA_DROPS = { snow_layer: [], vine: [], wheat: [], carrots: [], potatoes: [], beetroot: [], waterlily: ['waterlily'], cave_vines_head_with_berries: ['glow_berries'], cave_vines_body_with_berries: ['glow_berries'] }

// Why some things can't be had. First match wins.
const REASONS = [
  [/^(blaze_|nether|quartz|glowstone|magma_cream|ghast_tear|soul_|crimson_|warped_|shroomlight|ancient_debris|wither_|crying_obsidian|polished_blackstone|blackstone|basalt|gilded|respawn_anchor|lodestone|potion|brewing_stand|piglin|weeping|twisting|netherite)/, 'it only comes from the Nether, and I stay in the Overworld'],
  [/^(elytra|shulker|chorus|popped|purpur|end_|dragon)/, 'it only comes from the End'],
  [/^(ice|packed_ice|blue_ice|grass_block|mycelium|podzol|\w+_ore|bee_nest|sculk\w*|\w*coral\w*|glass_pane_silk|turtle_egg)$/, 'it needs a silk touch tool'],
  [/^(vine|\w+_leaves|seagrass|glow_lichen|hanging_roots|shears_only)$/, 'it has to be cut with shears, which I do not use'],
  [/^(water|lava|milk|powder_snow)_bucket$/, 'I cannot fill buckets yet'],
  [/^cake$/, 'it takes milk, and I cannot fill buckets yet'],
  [/^(trident|totem|heart_of_the_sea|nautilus|music_disc|name_tag|saddle|enchanted|horn|goat|heavy_core|mace|breeze|trial|ominous|disc_|\w*armor_trim|\w*pottery_sherd|sponge|chainmail|\w+_horse_armor|tipped|sniffer|echo_shard|experience_bottle|recovery)/, 'it is only found as treasure or dropped by rare mobs'],
  [/^(egg|milk|honey|honeycomb|\w*froglight|scute|turtle_scute|armadillo_scute|dragon_breath)/, 'it has to be collected from a living animal, which I cannot do yet'],
  [/(command|barrier|bedrock|structure|spawn_egg|jigsaw|light_block|deny|allow|end_portal|mob_spawner|reinforced)/, 'nobody can get it in survival'],
  [/^(cod|salmon|pufferfish|tropical_fish|prismarine|sponge)/, 'it comes from the water, and I cannot dive or fish yet']
]

// Groups, in words.
const WORDS = { rock: 'cobblestone', log: 'logs', fuel: 'coal', raw_meat: 'raw meat', cooked_meat: 'cooked meat' }
const SMELT_TICKS = 200
const TICKS_PER_BLOCK = 8 // of distance, with some digging and detours
const UNSEEN = 6000 // exploring for something takes about this long

class Planner {
  // data: minecraft-data; names: item id -> name
  constructor (data) {
    this.data = data
    this.crafts = new Map() // token made -> [{ kind: 'craft', recipe, needs, count }]
    this.usable = [] // all recipes, for working out costs
    this.findSources()
  }

  // Which wild blocks give each item.
  findSources () {
    this.sources = new Map() // item -> [{ block, each, pick }]
    const add = (item, source) => {
      if (!this.sources.has(item)) this.sources.set(item, [])
      this.sources.get(item).push(source)
    }
    for (const b of this.data.blocksArray) {
      if (b.hardness == null || b.hardness < 0 || /^stripped_/.test(b.name) || !(NATURAL.test(b.name) || WILD.test(b.name) || EXTRA_DROPS[b.name])) continue
      const drops = EXTRA_DROPS[b.name] || (b.drops || []).map(i => this.data.items[i.drop ?? i]?.name).filter(Boolean)
      let pick = 0
      if (b.harvestTools) {
        const levels = Object.keys(b.harvestTools).map(id => /^(\w+)_pickaxe$/.exec(this.data.items[id]?.name || '')?.[1]).filter(Boolean).map(m => PICKS[m])
        if (levels.length) pick = Math.min(...levels)
        else continue // needs shears, a sword or a shovel
      }
      for (const item of new Set(drops)) {
        const luck = LUCK[b.name]
        const each = luck ? (luck[item] ? 1 / luck[item] : item === b.name ? 0.9 : 0) : PLENTY[b.name] || 1
        if (each) add(item, { block: b.name, each, pick, hardness: b.hardness })
      }
    }
    // Snow comes off the ground with a shovel only.
    for (const [crop, c] of Object.entries(CROPS)) {
      add(c.yields, { block: crop, each: c.yields === c.seed ? 2.5 : 1, pick: 0, hardness: 0, crop: true })
      if (c.seed !== c.yields) add(c.seed, { block: crop, each: 1.5, pick: 0, hardness: 0, crop: true })
    }
    this.mobs = new Map() // item -> [{ mob, each }]
    for (const [mob, drops] of Object.entries(MOBS)) {
      for (const [item, each] of Object.entries(drops)) {
        const names = item === '*_wool' ? ['wool', 'white_wool'] : [item]
        for (const n of names) this.mobs.set(n, [...(this.mobs.get(n) || []), { mob, each }])
      }
    }
    // Group tokens draw on every member.
    for (const [g, re] of Object.entries(GROUPS)) {
      const blocks = new Map()
      for (const [item, list] of this.sources) if (re.test(item)) for (const s of list) blocks.set(s.block, s)
      if (blocks.size) this.sources.set(g, [...blocks.values()])
      const mobs = new Map()
      for (const [item, list] of this.mobs) if (re.test(item)) for (const m of list) if (!mobs.has(m.mob) || mobs.get(m.mob).each < m.each) mobs.set(m.mob, m)
      if (mobs.size) this.mobs.set(g, [...mobs.values()])
    }
  }

  ingredientOf (i) {
    if (i.type !== 'valid') return null
    if (i.descriptor_type === 'item_tag') return TAGS[i.tag.replace('minecraft:', '')] || null
    if (i.descriptor_type === 'name') return i.name.replace('minecraft:', '').replace(/:\d+$/, '')
    return null
  }

  // Ingredient totals for a recipe, or null if it uses something we don't handle.
  needsOf (recipe) {
    const total = {}
    for (const i of recipe.input) {
      if (i.type !== 'valid' || !i.count) continue
      const what = this.ingredientOf(i)
      if (!what) return null
      total[what] = (total[what] || 0) + i.count
    }
    return total
  }

  // Take in the server's crafting_data.
  learn (packet, names) {
    this.crafts.clear()
    this.usable = []
    const add = (token, option) => {
      option.token = token
      if (!this.crafts.has(token)) this.crafts.set(token, [])
      this.crafts.get(token).push(option)
      this.usable.push(option)
    }
    const take = (r, size) => {
      const out = names.get(r.output[0]?.network_id)
      if (!out) return
      const needs = this.needsOf(r)
      if (!needs || !Object.keys(needs).length || needs[out]) return
      if (r.block === 'furnace') {
        const input = Object.keys(needs)[0]
        // Don't melt down gear, or smelt ore blocks nobody can pick up.
        if (/_(sword|pickaxe|axe|shovel|hoe|helmet|chestplate|leggings|boots|spear|armor|ore)$/.test(input)) return
        add(out, { kind: 'smelt', needs: { [input]: 1 }, count: 1 })
      } else if (r.block === 'crafting_table' && r.output.length === 1) {
        // Dyeing one thing into another is never the way to get it in the first place.
        add(out, { kind: 'craft', recipe: { ...r, size }, needs, count: r.output[0].count, size })
      }
    }
    for (const r of packet.shaped_recipes) take(r, Math.max(r.width, r.height))
    for (const r of packet.shapeless_recipes) take(r, r.input.length > 4 ? 3 : 2)
    // Any kind will do: the worker picks whichever it has most of.
    add('planks', { kind: 'craft', group: true, needs: { log: 1 }, count: 4, size: 2 })
    add('cooked_meat', { kind: 'smelt', needs: { raw_meat: 1 }, count: 1 })
    // A group with nothing of its own is made by making any one of its members.
    for (const [g, re] of Object.entries(GROUPS)) {
      if (this.crafts.has(g)) continue
      const all = [...this.crafts].filter(([item]) => re.test(item)).flatMap(([, list]) => list)
      if (!all.length) continue
      this.crafts.set(g, all.map(o => ({ ...o, makes: o.token })))
      for (const o of all) this.usable.push({ ...o, token: g })
    }
  }

  knows (token) { return this.sources.has(token) || this.mobs.has(token) || this.crafts.has(token) }

  // Turn what someone typed into a token, or null.
  tokenFor (text) {
    const name = text.toLowerCase().trim().replace(/^minecraft:/, '').replace(/[\s-]+/g, '_')
    for (const n of [name, name.replace(/s$/, ''), name.replace(/es$/, ''), name.replace(/ves$/, 'f')]) {
      const ore = /^(?:deepslate_)?(\w+)_ore$/.exec(n)?.[1] // an ore means what it gives
      if (ore) for (const t of ['raw_' + ore, ore === 'lapis' ? 'lapis_lazuli' : ore]) if (this.data.itemsByName[t]) return t
      if (ALIASES[n] && n !== ALIASES[n]) return ALIASES[n]
      if (GROUPS[n] || this.knows(n) || Object.hasOwn(this.data.itemsByName, n) || Object.hasOwn(this.data.blocksByName, n)) return n
    }
    return null
  }

  // ---- Costs ----
  // Roughly how many ticks one of each token takes, from scratch. `sight` says
  // how far the nearest of a block or mob is, or undefined when none is in view.
  costs (sight, blocked) {
    const cost = new Map()
    const from = new Map()
    const lower = (token, c, option) => { if (c < (cost.get(token) ?? Infinity)) { cost.set(token, c); from.set(token, option); return true } return false }
    const wildMobs = (m) => ANIMALS.has(m)
    for (const [token, list] of this.sources) {
      if (blocked?.has('gather ' + token)) continue
      for (const s of list) {
        const d = sight(s.block)
        if (d === undefined && (s.crop || this.rare(s.block))) continue
        const trip = d === undefined ? UNSEEN : d * TICKS_PER_BLOCK
        const dig = 8 + s.hardness * (s.pick ? 10 : 25)
        // A trip brings back several, so each bears a share of it.
        lower(token, trip / 6 + dig / s.each + [0, 10, 25, 150, 900][s.pick], { kind: 'gather', token, pick: s.pick })
      }
    }
    for (const [token, list] of this.mobs) {
      if (blocked?.has('hunt ' + token)) continue
      for (const m of list) {
        const d = sight('mob ' + m.mob)
        const trip = d === undefined ? UNSEEN * (wildMobs(m.mob) ? 1 : 2) : d * 6
        // Monsters hit back: only when there's no other way.
        lower(token, trip / 4 + 120 / m.each + (wildMobs(m.mob) ? 0 : 600), { kind: 'hunt', token })
      }
    }
    for (let round = 0; round < 12; round++) {
      let changed = false
      for (const o of this.usable) {
        let c = o.kind === 'smelt' ? 80 : 4
        for (const w in o.needs) {
          const each = cost.get(w)
          if (each === undefined) { c = Infinity; break }
          c += each * o.needs[w]
        }
        if (c < Infinity && lower(o.token, c / o.count, o)) changed = true
      }
      if (!changed) break
    }
    return { cost, from }
  }

  // Not worth wandering off in search of: they're found by luck, in odd places,
  // or not in this world at all.
  rare (block) {
    return /^(glowstone|netherrack|soul_|blackstone|basalt|end_stone|nether_|quartz_ore|ancient|crimson|warped|magma|mangrove|raw_\w+_block|obsidian|amethyst|budding|torchflower|pitcher|bee_nest|web|spore|cave_vines)/.test(block)
  }

  // ---- Planning ----
  // targets: { token: count held in the end }. have: Map of item name -> count.
  // Returns { steps, ticks } in the order to do them, or { missing, why }.
  plan (targets, { have, sight, pick = 0, table = false, furnaces = 0, blocked, smelting = new Map() }) {
    const { cost } = this.costs(sight, blocked)
    const bag = new Map(have)
    for (const [k, n] of smelting) bag.set(k, (bag.get(k) || 0) + n) // on its way
    const steps = []
    const byKey = new Map()
    const busy = new Set()
    let level = pick
    let hasTable = table
    let missing = null
    let effort = 0 // trying every way of making everything could take for ever
    const matches = (token) => GROUPS[token] ? (n) => n === token || GROUPS[token].test(n) : (n) => n === token

    const take = (token, n) => {
      const is = matches(token)
      let got = 0
      for (const [name, c] of bag) {
        if (got >= n) break
        if (c <= 0 || !is(name)) continue
        const t = Math.min(c, n - got)
        bag.set(name, c - t)
        got += t
      }
      return got
    }
    const held = (token) => { const is = matches(token); let t = 0; for (const [n, c] of bag) if (is(n)) t += c; return t }
    const step = (key, make, n) => {
      let s = byKey.get(key)
      if (!s) { s = { ...make, count: 0 }; byKey.set(key, s); steps.push(s) }
      s.count += n
      return s
    }

    // Make n of a token available in the bag, whatever it takes.
    const produce = (token, n) => {
      if (busy.has(token) || busy.size > 14 || ++effort > 6000) return false
      const options = []
      const g = this.sources.get(token)
      if (g && !blocked?.has('gather ' + token)) {
        const seen = g.filter(s => sight(s.block) !== undefined)
        const use = seen.length ? seen : g.filter(s => !s.crop && !this.rare(s.block))
        if (use.length) {
          const near = Math.min(...use.map(s => (sight(s.block) ?? UNSEEN / TICKS_PER_BLOCK) + (s.pick > level ? [0, 5, 10, 60, 400][s.pick] : 0)))
          const best = use.reduce((a, b) => b.each > a.each ? b : a)
          const pickNeeded = Math.min(...use.map(s => s.pick))
          options.push({ kind: 'gather', cost: near * TICKS_PER_BLOCK + n * (8 + best.hardness * (best.pick ? 10 : 25)) / best.each, pick: pickNeeded, blocks: use.map(s => s.block) })
        }
      }
      const m = this.mobs.get(token)
      if (m && !blocked?.has('hunt ' + token)) {
        const near = Math.min(...m.map(x => sight('mob ' + x.mob) ?? (ANIMALS.has(x.mob) ? UNSEEN : UNSEEN * 2) / TICKS_PER_BLOCK))
        const each = Math.max(...m.map(x => x.each))
        options.push({ kind: 'hunt', cost: near * 6 + 120 * n / each + (m.every(x => !ANIMALS.has(x.mob)) ? 600 * n : 0), mobs: m.map(x => x.mob) })
      }
      for (const o of this.crafts.get(token) || []) {
        // Dyeing the wool we have doesn't make it more wool.
        if (GROUPS[token] && Object.keys(o.needs).some(w => w === token || GROUPS[token].test(w))) continue
        const times = Math.ceil(n / o.count)
        let c = o.kind === 'smelt' ? 300 + times * 40 : 4
        for (const w in o.needs) {
          const want = o.needs[w] * times
          const short = Math.max(0, want - held(w))
          if (short && (!cost.has(w) || busy.has(w))) { c = Infinity; break }
          c += short ? short * cost.get(w) : want * 0.2
        }
        // The plain recipe rather than one for a special wood.
        if (o.recipe?.recipe_id.includes('_from_')) c += 1
        if (c < Infinity) options.push({ ...o, cost: c, times })
      }
      options.sort((a, b) => a.cost - b.cost)
      busy.add(token)
      // If the cheapest turns out not to work, undo it and try the next.
      const width = effort > 1500 ? 1 : busy.size < 4 ? 4 : 2
      for (const o of options.filter((o, i) => i < width || o.kind === 'gather' || o.kind === 'hunt')) {
        const saved = [new Map(bag), steps.length, steps.map(s => s.count), new Map(byKey), level, hasTable]
        if (use(token, n, o)) { busy.delete(token); return true }
        bag.clear()
        for (const [k, v] of saved[0]) bag.set(k, v)
        steps.length = saved[1]
        steps.forEach((s, i) => { s.count = saved[2][i] })
        byKey.clear()
        for (const [k, v] of saved[3]) byKey.set(k, v)
        level = saved[4]
        hasTable = saved[5]
      }
      busy.delete(token)
      if (!options.length || !missing) missing ??= token
      return false
    }

    const use = (token, n, o) => {
      if (o.kind === 'gather') {
        if (o.pick > level && !tool(o.pick)) return false
        step('gather ' + token, { kind: 'gather', token, pick: o.pick, blocks: o.blocks }, n)
      } else if (o.kind === 'hunt') {
        step('hunt ' + token, { kind: 'hunt', token, mobs: o.mobs }, n)
      } else {
        if (o.kind === 'craft' && o.size > 2 && !hasTable) {
          if (!need('crafting_table', 1)) return false
          hasTable = true
        }
        for (const w in o.needs) if (!need(w, o.needs[w] * o.times)) return false
        if (o.kind === 'smelt') {
          const made = o.makes || token
          step('smelt ' + made + JSON.stringify(o.needs), { kind: 'smelt', token: made, needs: o.needs }, n)
        } else {
          const made = o.makes || token
          step('craft ' + made + (o.recipe?.recipe_id || ''), { kind: 'craft', token: made, recipe: o.recipe, needs: o.needs, each: o.count, size: o.size }, n)
          bag.set(made, (bag.get(made) || 0) + o.times * o.count - n)
          if (PICKS[/^(\w+)_pickaxe$/.exec(made)?.[1]] > level) level = PICKS[/^(\w+)_pickaxe$/.exec(made)[1]]
        }
      }
      return true
    }

    // Have n of a token set aside: from the bag first, then by producing them.
    const need = (token, n) => {
      const short = n - take(token, n)
      return short <= 0 || produce(token, short)
    }
    const tool = (want) => {
      if (level >= want) return true
      // Stone and copper ones are made with the pickaxe below; wood needs nothing.
      for (let l = level + 1; l <= want; l++) {
        if (l > 3 && want < 4) break
        if (!need(PICK_FOR[l], 1)) return false
        level = Math.max(level, l)
      }
      return true
    }

    for (const [token, n] of Object.entries(targets)) {
      missing = null
      effort = 0
      if (!need(token, n)) return { missing: missing || token, why: this.why(token, missing || token, sight, blocked) }
    }
    // Something to burn. Planks will do for a few; coal is better for many.
    const smelts = steps.filter(s => s.kind === 'smelt')
    const total = smelts.reduce((t, s) => t + s.count, 0)
    if (total) {
      const at = steps.indexOf(smelts[0])
      const before = steps.length
      missing = null
      // Each furnace needs its own share, rounded up.
      const wanted = furnacesFor(total)
      const shares = Array.from({ length: wanted }, (_, i) => Math.ceil((total - i) / wanted))
      const burn = (each) => shares.reduce((t, n) => t + Math.ceil(n / each), 0) + smelts.length - 1
      const coal = burn(8)
      const wood = burn(1.5)
      const spare = held('fuel')
      let ok = true
      let fuel = 'fuel'
      if (spare < coal) {
        const woodCost = Math.max(0, wood - held('planks')) * (cost.get('planks') ?? Infinity)
        const coalCost = (coal - spare) * (cost.get('fuel') ?? Infinity) * 2 + (level < 1 ? 200 : 0)
        if (woodCost <= coalCost) fuel = 'planks'
      }
      ok = need(fuel, fuel === 'fuel' ? coal : wood)
      const standing = held('furnace') + furnaces
      if (ok && standing < wanted) ok = need('furnace', wanted - furnaces)
      if (!ok) return { missing: missing || 'fuel', why: `smelting takes ${WORDS[missing] || missing || 'fuel'}, and ${this.why(missing || 'planks', missing, sight, blocked)}` }
      for (const s of smelts) { s.fuel = fuel; s.furnaces = wanted }
      // These come before the first smelting.
      const extra = steps.splice(before)
      steps.splice(at, 0, ...extra)
    }
    return { steps, ticks: steps.reduce((t, s) => t + s.count * (cost.get(s.token) || 20), 0) }
  }

  // Say why something can't be had, naming the part that's the trouble.
  why (token, part, sight, blocked) {
    // Prefer to name what we could have got in principle.
    const hopeless = (list) => list.some(w => REASONS.some(([re]) => re.test(w))) ? 1 : 0
    // Follow the recipe down to whatever nothing leads to.
    let at = token
    const seen = new Set()
    const { cost } = this.costs(sight, blocked)
    while (!seen.has(at)) {
      seen.add(at)
      if (blocked?.has('gather ' + at) || blocked?.has('hunt ' + at)) break
      if (REASONS.some(([re]) => re.test(at)) || this.sources.has(at)) break
      const made = (this.crafts.get(at) || []).filter(o => !Object.keys(o.needs).every(w => seen.has(w)))
      if (!made.length) break
      const worst = made.map(o => Object.keys(o.needs).filter(w => !cost.has(w) && !seen.has(w))).sort((a, b) => hopeless(a) - hopeless(b) || a.length - b.length).find(l => l.length)
      if (!worst) break
      at = worst[0]
    }
    const thing = (t) => WORDS[t] || t.replace(/_/g, ' ')
    const reason = blocked?.has('gather ' + at) || blocked?.has('hunt ' + at)
      ? `I looked and could not get any ${thing(at)}`
      : REASONS.find(([re]) => re.test(at))?.[1] ||
        (CROPS[at] || this.sources.get(at)?.every(s => s.crop) ? 'it has to be grown, and I see no ripe crops around here' : this.sources.has(at) ? 'there is none in sight and it is too rare to go looking for' : 'I know no way to get it')
    return at === token ? reason : `it takes ${thing(at)}, and ${reason}`
  }

  // In words, for the log and chat.
  describe (steps) {
    const thing = (t) => WORDS[t] || t.replace(/_/g, ' ')
    const group = (kind, verb) => {
      const list = steps.filter(s => s.kind === kind).map(s => `${s.count} ${thing(s.token)}`)
      return list.length ? `${verb} ${list.join(', ')}` : ''
    }
    return [group('gather', 'gather'), group('hunt', 'hunt for'), group('smelt', 'smelt'), group('craft', 'craft')].filter(Boolean).join('; ') || 'nothing to do'
  }
}

// How many furnaces make the quickest job of it: each takes about seven seconds
// to dig for, make, place and pick up again, and ten to smelt an item.
function furnacesFor (count) { return Math.min(8, Math.max(1, Math.round(Math.sqrt(count * SMELT_TICKS / 140)))) }

// What worker.js and jobs.js both need.
class Failure extends Error {} // a job can't go on, for a reason worth telling
const EYE_HEIGHT = 1.62
const REACH = 4.5
const PLACE_SLOT = 5

module.exports = { Failure, EYE_HEIGHT, REACH, PLACE_SLOT, Planner, GROUPS, ALIASES, MOBS, ANIMALS, KEEP_ANIMALS, CROPS, RIPE, PICKS, LUCK, WILD, furnacesFor }
