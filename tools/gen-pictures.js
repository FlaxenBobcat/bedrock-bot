// Works out which of Mojang's pictures shows which item, and packs that into assets/data/pictures.json.gz. The pictures themselves
// are Mojang's and stay out of here: the program gets those it needs from the same place, see src/pictures.rs.
// It also works out the colour each block has on the console's map, as the average of the picture on top of it, and packs those into
// assets/data/colours.json.gz.
// It needs a package, so first: npm install --prefix tools
// It reads assets/data/game.json.gz, so make that first: node tools/gen-data.js && node tools/gen-pictures.js
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')
const { PNG } = require('pngjs')

const VERSION = 'v1.26.70.3'
const REPO = 'Mojang/bedrock-samples'
const RAW = `https://raw.githubusercontent.com/${REPO}/${VERSION}/resource_pack/`
const DATA = path.join(__dirname, '..', 'assets', 'data')

const get = async (url) => { const r = await fetch(url, { headers: { 'user-agent': 'gen-pictures' } }); if (!r.ok) throw new Error(`${url}: ${r.status}`); return r.text() }
// Theirs has comments, and commas too many.
const loose = (text) => JSON.parse(text.replace(/^\s*\/\/.*$/gm, '').replace(/,(\s*[}\]])/g, '$1'))

const COLOURS = ['black', 'blue', 'brown', 'cyan', 'gray', 'green', 'light_blue', 'light_gray', 'lime', 'magenta', 'orange', 'pink', 'purple', 'red', 'white', 'yellow']
// Items whose picture goes by an older name.
const OLD = {
  grass_block: null, sugar_cane: 'reeds', redstone: 'redstone_dust', slime_ball: 'slimeball', bow: 'bow_standby', crossbow: 'crossbow_standby', totem_of_undying: 'totem',
  turtle_scute: 'turtle_shell_piece', clock: 'clock_item', compass: 'compass_item', recovery_compass: 'recovery_compass_item', lodestone_compass: 'lodestonecompass_item',
  fishing_rod: 'fishing_rod_uncast', golden_apple: 'apple_golden', enchanted_golden_apple: 'apple_golden', golden_carrot: 'carrot_golden', melon_slice: 'melon',
  glistering_melon_slice: 'melon_speckled', baked_potato: 'potato_baked', poisonous_potato: 'potato_poisonous', popped_chorus_fruit: 'chorus_fruit_popped',
  fermented_spider_eye: 'spider_eye_fermented', cod: 'fish_raw', cooked_cod: 'fish_cooked', salmon: 'fish_salmon_raw', cooked_salmon: 'fish_salmon_cooked',
  tropical_fish: 'fish_clownfish_raw', pufferfish: 'fish_pufferfish_raw', hoglin_meat: 'hoglin_meat_raw', book: 'book_normal', writable_book: 'book_writable',
  written_book: 'book_written', enchanted_book: 'book_enchanted', empty_map: 'map_empty', filled_map: 'map_filled', bucket: 'bucket_empty', tropical_fish_bucket: 'bucket_tropical',
  bone_meal: 'dye_powder_white', ink_sac: 'dye_powder_black', glow_ink_sac: 'dye_powder_glow', cocoa_beans: 'dye_powder_brown', lapis_lazuli: 'dye_powder_blue',
  white_dye: 'dye_powder_white_new', black_dye: 'dye_powder_black_new', brown_dye: 'dye_powder_brown_new', blue_dye: 'dye_powder_blue_new', light_gray_dye: 'dye_powder_silver', dye: 'dye_powder_white_new',
  potion: 'potion_bottle_drinkable', splash_potion: 'potion_bottle_splash', lingering_potion: 'potion_bottle_lingering', glass_bottle: 'potion_bottle_empty', dragon_breath: 'dragons_breath',
  firework_rocket: 'fireworks', firework_star: 'fireworks_charge', fire_charge: 'fireball', wooden_door: 'door_wood', oak_sign: 'sign', dark_oak_sign: 'sign_darkoak',
  dark_oak_boat: 'boat_darkoak', command_block_minecart: 'minecart_command_block', heart_of_the_sea: 'heartofthesea_closed', bed: 'bed_red', wheat_seeds: 'seeds_wheat', iron_chain: 'chain',
  tropical_fish_spawn_egg: 'spawn_eggs/spawn_egg_tropicalfish', zombie_pigman_spawn_egg: 'spawn_eggs/spawn_egg_zombified_piglin', evocation_illager_spawn_egg: 'spawn_eggs/spawn_egg_evoker',
  sulfur_cube_spawn_egg: 'spawn_eggs/spawn_egg_sulfur_cube', sulfur_cube_bucket: 'bucket_sulfur_cube', golden_nautilus_armor: 'nautilus_armor/gold_nautilus_armor', bell: 'villagebell', frame: 'item_frame',
  glow_frame: 'glow_item_frame', wolf_armor: 'wolf_armor', minecart: 'minecart_normal'
}

// The shape of things that only take shape beside others.
const post = (x, z) => [x, 0, z, x + 4, 16, z + 4]
const FENCE = [post(6, 0), [7, 12, 0, 9, 15, 16], [7, 6, 0, 9, 9, 16], post(6, 12)]
const GATE = [[7, 5, 0, 9, 16, 2], [7, 12, 2, 9, 15, 14], [7, 6, 2, 9, 9, 14], [7, 9, 6, 9, 12, 10], [7, 5, 14, 9, 16, 16]]
const WALL = [[5, 0, 0, 11, 13, 16], [4, 0, 4, 12, 16, 12]]
const BUTTON = [[6, 6, 5, 10, 10, 11]]
const STAIRS = [[0, 0, 0, 16, 8, 16], [0, 8, 0, 8, 16, 16]]
const ANVIL = [[2, 0, 2, 14, 4, 14], [4, 4, 3, 12, 5, 13], [6, 5, 4, 10, 10, 12], [3, 10, 0, 13, 16, 16]]
const flatBox = (height) => [[0, 0, 0, 16, height, 16]]
const SHAPES = [[/anvil$/, ANVIL], [/^snow_layer$/, flatBox(2)], [/carpet$/, flatBox(1)], [/_fence$|^fence$/, FENCE], [/fence_gate$/, GATE], [/_wall$/, WALL], [/_button$/, BUTTON], [/_stairs$/, STAIRS], [/pressure_plate$/, [[1, 0, 1, 15, 1, 15]]], [/^(trapped_|ender_)?chest$|copper_chest$/, [[1, 0, 1, 15, 14, 15]]]]
// Heads show their face, which is part of a creature's skin.
const FACES = {
  skeleton_skull: ['entity/skulls/skeleton', '8,8,8,8'], wither_skeleton_skull: ['entity/skulls/wither_skeleton', '8,8,8,8'], zombie_head: ['entity/skulls/zombie', '8,8,8,8'],
  creeper_head: ['entity/skulls/creeper', '8,8,8,8'], player_head: ['entity/steve', '8,8,8,8'], piglin_head: ['entity/piglin/piglin', '8,8,10,8'], shield: ['entity/shield', '1,1,12,22']
}
// Blocks drawn as a flat picture although they fill some room.
const FLAT = /pane$|_bars$|^ladder$|rail$|^web$|vine|sapling|coral|_fan|roots$|sprouts|lichen|torch$|lantern$|chain$|flower|tulip|orchid|allium|bluet|daisy|poppy|dandelion|lilac|rose|peony|fern|bush|grass$|mushroom$|fungus$|propagule|dripleaf|spore_blossom|cobweb|lever|tripwire|trip_wire|waterlily|candle$|cluster$|_bud$|rod$|kelp|seagrass|pickle|egg$|bamboo$|scaffolding|sculk_vein|frame$|campfire|petals|pointed_dripstone|eyeblossom|leaf_litter|wildflowers|hanging_moss|dry_grass|spawn$|structure_void|barrier|light_block/

// What Mojang colours in by where it grows, and has no coloured picture of: as on the plains.
const GREEN = [[/^waterlily$/, [32, 128, 48]], [/vine$/, [119, 171, 47]], [/^(water|flowing_water)$/, [63, 118, 228]]]

/** The average colour of a TGA picture's pixels, or of a PNG's. Pixels that don't show don't count. */
function average (file, isTga) {
  let pixels
  if (isTga) {
    const bytes = file[16] / 8
    const at = 18 + file[0]
    if (file[2] !== 2 && file[2] !== 10) return null
    pixels = []
    const add = (i) => pixels.push(file[i + 2], file[i + 1], file[i], bytes === 4 ? file[i + 3] : 255)
    const all = file.readUInt16LE(12) * file.readUInt16LE(14) * 4
    for (let i = at; pixels.length < all;) {
      if (file[2] === 2) { add(i); i += bytes; continue }
      const n = (file[i] & 127) + 1
      const isRun = file[i++] & 128
      for (let k = 0; k < n; k++) { add(i); if (!isRun) i += bytes }
      if (isRun) i += bytes
    }
  } else pixels = PNG.sync.read(file).data
  const sum = [0, 0, 0, 0]
  for (let i = 0; i < pixels.length; i += 4) {
    const a = pixels[i + 3]
    for (let c = 0; c < 3; c++) sum[c] += pixels[i + c] * a
    sum[3] += a
  }
  return sum[3] ? sum.slice(0, 3).map(s => s / sum[3]) : null
}

;(async () => {
  const [blocks, items, terrain] = (await Promise.all(['blocks.json', 'textures/item_texture.json', 'textures/terrain_texture.json'].map(f => get(RAW + f)))).map(loose)
  const tree = JSON.parse(await get(`https://api.github.com/repos/${REPO}/git/trees/${VERSION}?recursive=1`))
  if (tree.truncated) throw new Error('GitHub left out some of the files')
  const files = new Map() // their paths without the folder and the ending, and the ending
  for (const { path } of tree.tree) {
    const m = path.match(/^resource_pack\/textures\/(.*)\.(png|tga)$/)
    if (m && files.get(m[1]) !== 'png') files.set(m[1], m[2])
  }
  const game = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(DATA, 'game.json.gz'))))
  const shapeOf = new Map(game.blocks.map(b => [b.name, game.shapes[game.states[b.state][2]]]))

  const used = new Set()
  const use = (name) => { if (!files.has(name)) return null; used.add(name); return files.get(name) === 'tga' ? `${name}.tga` : name }
  /** The first picture of an entry of their lists. */
  const first = (entry) => {
    let t = entry?.textures
    if (Array.isArray(t)) t = t[0]
    if (t?.variations) t = t.variations[0]
    const p = (t?.path ?? t)?.replace(/^textures\//, '')
    return t?.overlay_color && files.has(`${p}_carried`) ? `${p}_carried` : p // already green
  }

  const olderName = (name) => {
    if (name in OLD) return OLD[name]
    let m
    if ((m = name.match(/^(wooden|golden)_(\w+)$/))) return m[2] === 'spear' ? `spear/${m[1] === 'wooden' ? 'wood' : 'gold'}_spear` : `${m[1] === 'wooden' ? 'wood' : 'gold'}_${m[2]}`
    if (name.endsWith('_spear')) return `spear/${name}`
    if (name.endsWith('_nautilus_armor')) return `nautilus_armor/${name}`
    if ((m = name.match(/^(\w+)_spawn_egg$/))) return `spawn_eggs/spawn_egg_${m[1]}`
    if ((m = name.match(/^music_disc_(\w+)$/))) return `record_${m[1]}`
    if ((m = name.match(/^cooked_(\w+)$/))) return `${m[1]}_cooked`
    if ((m = name.match(/^(beef|porkchop|chicken|mutton|rabbit)$/))) return `${m[1]}_raw`
    if ((m = name.match(/^(\w+)_(boat|sign|door|bucket|minecart|seeds|harness|bundle|dye)$/))) {
      const at = { seeds: 'seeds_', harness: 'harness/harness_', dye: 'dye_powder_' }[m[2]] ?? `${m[2]}_`
      return at + m[1]
    }
    if (/candle$/.test(name)) return `candles/${name}`
    return null
  }

  const flat = (name) => {
    if (FACES[name]) return use(FACES[name][0]) && `${use(FACES[name][0])}#${FACES[name][1]}`
    for (const n of [olderName(name), name]) if (n && files.has(`items/${n}`)) return use(`items/${n}`)
    const p = first(items.texture_data[name])
    return p ? use(p) : null
  }

  const block = (name) => {
    const b = blocks[{ grass_block: 'grass', sea_lantern: 'seaLantern' }[name] ?? name]
    if (!b) return null
    const sides = b.carried_textures ?? b.textures
    const at = (...names) => { for (const n of names) { const key = typeof sides === 'string' ? sides : sides?.[n]; const p = key && first(terrain.texture_data[key]); if (p && files.has(p)) return use(p) } return null }
    const faces = [at('up', 'side'), at('south', 'side', 'up'), at('east', 'side', 'up')]
    if (faces.some(f => !f)) return null
    const special = SHAPES.find(([test]) => test.test(name))?.[1]
    const boxes = special ?? (shapeOf.get(name) || []).map(s => s.map(n => Math.min(16, Math.max(0, Math.round(n * 16)))))
    if (!special && (FLAT.test(name) || !boxes.length)) return at('side', 'south', 'up')
    if (faces[0] === faces[1] && faces[1] === faces[2]) faces.length = 1
    const whole = boxes.length === 1 && boxes[0].join() === '0,0,0,16,16,16'
    return whole ? [faces] : [faces, boxes]
  }

  const shown = {}
  const none = []
  for (const [name] of game.items) {
    const it = flat(name) ?? block(name)
    if (it) shown[name] = it; else none.push(name)
  }
  // What the figure is drawn with.
  const others = ['entity/steve', 'entity/alex', ...['leather', 'chain', 'iron', 'gold', 'diamond', 'netherite', 'copper', 'turtle'].flatMap(m => [`models/armor/${m}_1`, `models/armor/${m}_2`]), 'models/armor/elytra',
    ...['helmet', 'chestplate', 'leggings', 'boots', 'shield'].map(s => `items/empty_armor_slot_${s}`)]
  const extra = others.map(use).filter(Boolean)

  const file = path.join(DATA, 'pictures.json.gz')
  fs.writeFileSync(file, zlib.gzipSync(JSON.stringify({ from: RAW + 'textures/', items: shown, others: extra }), { level: 9 }))
  console.log(`${Object.keys(shown).length} items, ${used.size} pictures: ${fs.statSync(file).size} bytes. Without: ${none.length}`)
  if (process.argv.includes('-v')) console.log(none.join(' '))

  // The colours for the map.
  const tops = new Map() // the picture on top of each block
  for (const { name } of game.blocks) {
    const b = blocks[{ grass_block: 'grass', sea_lantern: 'seaLantern' }[name] ?? name]
    const sides = b?.carried_textures ?? b?.textures
    const key = typeof sides === 'string' ? sides : sides?.up ?? sides?.side
    const p = key && first(terrain.texture_data[key])
    if (p && files.has(p)) tops.set(name, p)
  }
  const colours = new Map()
  const left = [...new Set(tops.values())]
  await Promise.all(Array.from({ length: 16 }, async () => {
    for (let p; (p = left.pop());) {
      const r = await fetch(`${RAW}textures/${p}.${files.get(p)}`, { headers: { 'user-agent': 'gen-pictures' } })
      if (!r.ok) throw new Error(`${p}: ${r.status}`)
      colours.set(p, average(Buffer.from(await r.arrayBuffer()), files.get(p) === 'tga'))
    }
  }))
  const palette = {}
  for (const [name, p] of tops) {
    let c = colours.get(p)
    if (!c) continue
    const green = GREEN.find(([test]) => test.test(name))?.[1]
    if (green) c = /water$/.test(name) ? green : c.map((v, i) => v * green[i] / 255)
    palette[name] = c.map(v => Math.round(v).toString(16).padStart(2, '0')).join('')
  }
  const packed = path.join(DATA, 'colours.json.gz')
  fs.writeFileSync(packed, zlib.gzipSync(JSON.stringify(palette), { level: 9 }))
  console.log(`${Object.keys(palette).length} colours: ${fs.statSync(packed).size} bytes. Without: ${game.blocks.length - Object.keys(palette).length}`)
})()
