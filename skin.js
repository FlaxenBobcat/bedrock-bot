// A bot's own skin. The console checks an uploaded PNG and keeps only its pixels,
// in skin.json in that bot's folder; bot.js reads that when it logs in.
// Further down: the pictures of armour and items, for the console's page.

const crypto = require('crypto')
const fs = require('fs')
const path = require('path')
const zlib = require('zlib')

const MAX_FILE = 256 * 1024 // a real one is under 20 kB
const SIZE = 64
const BYTES = SIZE * SIZE * 4
const ARMS = ['wide', 'slim']

class BadSkin extends Error {}
const bad = (text) => { throw new BadSkin(text) }
const BROKEN = 'That picture is damaged. Save it again as a PNG and retry.'

// ---- Reading a PNG ----
const CHANNELS = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 } // grey, colour, palette, grey + alpha, colour + alpha
const DEPTHS = { 0: [1, 2, 4, 8, 16], 2: [8, 16], 3: [1, 2, 4, 8], 4: [8, 16], 6: [8, 16] }

// "any": not only the size of a skin.
function readPng (file, any) {
  if (!Buffer.isBuffer(file) || !file.length) bad('Choose a PNG picture.')
  if (file.length > MAX_FILE) bad('That file is too big for a skin. A skin is a PNG of 64 by 64 pixels.')
  if (file.length < 8 || file.toString('latin1', 0, 8) !== '\x89PNG\r\n\x1a\n') bad("That isn't a PNG picture. A skin is a PNG of 64 by 64 pixels.")
  let head, palette, clear, ended
  const parts = []
  for (let at = 8; !ended;) {
    if (at + 12 > file.length) bad(BROKEN)
    const size = file.readUInt32BE(at)
    if (at + 12 + size > file.length) bad(BROKEN)
    const type = file.toString('latin1', at + 4, at + 8)
    const data = file.subarray(at + 8, at + 8 + size)
    if (zlib.crc32 && zlib.crc32(file.subarray(at + 4, at + 8 + size)) !== file.readUInt32BE(at + 8 + size)) bad(BROKEN)
    if (!head && (type !== 'IHDR' || size !== 13)) bad(BROKEN)
    if (type === 'IHDR') {
      if (head) bad(BROKEN)
      head = { width: data.readUInt32BE(0), height: data.readUInt32BE(4), depth: data[8], color: data[9], interlaced: data[12] }
      // Before unpacking anything, so a small file can't claim a huge picture.
      if (any ? !(head.width >= 1 && head.width <= 512 && head.height >= 1 && head.height <= 8192) : head.width !== SIZE || (head.height !== SIZE && head.height !== SIZE / 2)) bad(`That picture is ${head.width} by ${head.height} pixels. A skin has to be 64 by 64, or 64 by 32 for an old one.`)
      if (!DEPTHS[head.color]?.includes(head.depth) || data[10] || data[11]) bad(BROKEN)
      if (head.interlaced) bad('That PNG is saved as "interlaced". Save it without that option and retry.')
    } else if (type === 'PLTE') palette = data
    else if (type === 'tRNS') clear = data
    else if (type === 'IDAT') parts.push(data)
    else if (type === 'IEND') ended = true
    at += 12 + size
  }
  const { width, height, depth, color } = head
  if (color === 3 && !palette) bad(BROKEN)
  const step = Math.max(1, CHANNELS[color] * depth / 8)
  const line = Math.ceil(width * CHANNELS[color] * depth / 8)
  let raw
  try { raw = zlib.inflateSync(Buffer.concat(parts), { maxOutputLength: (line + 1) * height + 1024 }) } catch { bad(BROKEN) }
  if (raw.length < (line + 1) * height) bad(BROKEN)

  const out = Buffer.alloc(width * height * 4)
  let above = Buffer.alloc(line)
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (line + 1)]
    const row = raw.subarray(y * (line + 1) + 1, (y + 1) * (line + 1))
    if (filter > 4) bad(BROKEN)
    for (let i = 0; i < line; i++) {
      const a = i >= step ? row[i - step] : 0
      const b = above[i]
      const c = i >= step ? above[i - step] : 0
      if (filter === 1) row[i] += a
      else if (filter === 2) row[i] += b
      else if (filter === 3) row[i] += (a + b) >> 1
      else if (filter === 4) {
        const pa = Math.abs(b - c); const pb = Math.abs(a - c); const pc = Math.abs(a + b - 2 * c)
        row[i] += pa <= pb && pa <= pc ? a : pb <= pc ? b : c
      }
    }
    above = row
    // One value: whole, for comparing with the see-through colour.
    const value = (n) => depth === 16 ? row.readUInt16BE(n * 2) : depth === 8 ? row[n] : (row[n * depth >> 3] >> (8 - depth - n * depth % 8)) & ((1 << depth) - 1)
    const byte = (v) => depth === 16 ? v >> 8 : depth === 8 ? v : Math.round(v * 255 / ((1 << depth) - 1))
    for (let x = 0; x < width; x++) {
      const n = x * CHANNELS[color]
      let r, g, b, alpha = 255
      if (color === 3) {
        const i = value(n)
        if (i * 3 + 2 >= palette.length) bad(BROKEN)
        ;[r, g, b] = palette.subarray(i * 3, i * 3 + 3)
        alpha = clear?.[i] ?? 255
      } else {
        const v = Array.from({ length: CHANNELS[color] }, (_, i) => value(n + i))
        const grey = color === 0 || color === 4
        ;[r, g, b] = grey ? [v[0], v[0], v[0]].map(byte) : v.slice(0, 3).map(byte)
        if (color === 4 || color === 6) alpha = byte(v.at(-1))
        else if (clear && clear.length >= v.length * 2 && v.every((x, i) => x === clear.readUInt16BE(i * 2))) alpha = 0
      }
      out.set([r, g, b, alpha], (y * width + x) * 4)
    }
  }
  return { width, height, rgba: out }
}

// ---- Skins ----
// Copy a limb's picture, mirrored: old skins have one arm and one leg for both sides.
function mirror (p, fromX, fromY, toX, toY) {
  // [x, y, width, height, where it goes]; the outer and inner side change places.
  for (const [x, y, w, h, to] of [[4, 0, 4, 4, 4], [8, 0, 4, 4, 8], [0, 4, 4, 12, 8], [4, 4, 4, 12, 4], [8, 4, 4, 12, 0], [12, 4, 4, 12, 12]]) {
    for (let j = 0; j < h; j++) {
      for (let i = 0; i < w; i++) {
        const s = ((fromY + y + j) * SIZE + fromX + x + i) * 4
        p.copy(p, ((toY + y + j) * SIZE + toX + to + w - 1 - i) * 4, s, s + 4)
      }
    }
  }
}

const every = (p, x, y, w, h, test) => {
  for (let j = y; j < y + h; j++) for (let i = x; i < x + w; i++) if (!test(p[(j * SIZE + i) * 4 + 3])) return false
  return true
}

// A PNG file to { arms, rgba }. Arms are guessed unless it's said which.
function fromPng (file, arms) {
  const { height, rgba } = readPng(file)
  const p = Buffer.alloc(BYTES)
  rgba.copy(p)
  if (height === SIZE / 2) {
    // The layer over the head used to be solid when it wasn't used.
    if (every(p, 32, 0, 32, 16, a => a === 255)) for (let y = 0; y < 16; y++) p.fill(0, (y * SIZE + 32) * 4, (y + 1) * SIZE * 4)
    mirror(p, 0, 16, 16, 48)
    mirror(p, 40, 16, 32, 48)
    arms = 'wide' // the only kind there was
  }
  if (every(p, 8, 8, 8, 8, a => a === 0) && every(p, 20, 20, 8, 12, a => a === 0)) bad("That picture has no face or body where a skin has them, so it isn't a skin.")
  // Slim arms are 3 wide, which leaves this strip empty.
  arms ??= every(p, 54, 20, 2, 12, a => a === 0) ? 'slim' : 'wide'
  return checked({ arms, rgba: p })
}

function checked (skin) {
  if (!skin || !ARMS.includes(skin.arms) || !Buffer.isBuffer(skin.rgba) || skin.rgba.length !== BYTES) bad('The saved skin is damaged.')
  return skin
}

function save (file, skin) {
  checked(skin)
  fs.writeFileSync(file + '.new', JSON.stringify({ arms: skin.arms, rgba: skin.rgba.toString('base64') }))
  fs.renameSync(file + '.new', file)
}

// The saved skin, or null when there is none.
function read (file) {
  let text
  try { text = fs.readFileSync(file, 'utf8') } catch (e) { if (e.code === 'ENOENT') return null; throw e }
  let d
  try { d = JSON.parse(text) } catch { bad('The saved skin is damaged.') }
  return checked({ arms: d?.arms, rgba: Buffer.from(String(d?.rgba ?? ''), 'base64') })
}

// The skin that a bot without one of its own joins with, for showing it. It's made
// in the game's character creator: a list of boxes, each with its own place on a
// bigger picture. This copies them to where an ordinary skin has them.
// Null if the game's data has something else some day.
const BOXES = { // where each is on a skin, then its width, height and depth
  head: [0, 0, 8, 8, 8], hat: [32, 0, 8, 8, 8], body: [16, 16, 8, 12, 4], jacket: [16, 32, 8, 12, 4],
  rightarm: [40, 16, 4, 12, 4], rightsleeve: [40, 32, 4, 12, 4], leftarm: [32, 48, 4, 12, 4], leftsleeve: [48, 48, 4, 12, 4],
  rightleg: [0, 16, 4, 12, 4], rightpants: [0, 32, 4, 12, 4], leftleg: [16, 48, 4, 12, 4], leftpants: [0, 48, 4, 12, 4]
}
let standard
function defaultSkin (data) {
  if (standard === undefined) try { standard = flatten(data) } catch { standard = null }
  return standard
}

function flatten (data) {
  const out = Buffer.alloc(BYTES)
  const found = new Set()
  const face = data.AnimatedImageData[0]
  const pictures = [ // the body's, and the face's (its first frame)
    { p: Buffer.from(data.SkinData, 'base64'), w: data.SkinImageWidth, h: data.SkinImageHeight },
    { p: Buffer.from(face.Image, 'base64'), w: face.ImageWidth, h: face.ImageHeight }
  ]
  const shapes = JSON.parse(Buffer.from(data.SkinGeometryData, 'base64').toString())['minecraft:geometry']
  for (const shape of shapes) {
    const { p, w: wide, h: high } = pictures[/animated_face/.test(shape.description.identifier) ? 1 : 0]
    for (const { name, poly_mesh: mesh } of shape.bones) {
      if (!mesh || !BOXES[name]) continue
      const [left, top, w, h, d] = BOXES[name]
      const low = [0, 1, 2].map(i => Math.min(...mesh.positions.map(v => v[i])))
      const size = [0, 1, 2].map(i => Math.max(...mesh.positions.map(v => v[i])) - low[i])
      // Each side: the way it faces, its place and size, and where a point s across and t down is in the box. The front is at z = 0.
      for (const [way, x, y, sw, sh, at] of [
        ['0,1,0', d, 0, w, d, (s, t) => [s, 1, 1 - t]], ['0,-1,0', d + w, 0, w, d, (s, t) => [s, 0, 1 - t]],
        ['-1,0,0', 0, d, d, h, (s, t) => [0, 1 - t, 1 - s]], ['0,0,-1', d, d, w, h, (s, t) => [s, 1 - t, 0]],
        ['1,0,0', d + w, d, d, h, (s, t) => [1, 1 - t, s]], ['0,0,1', 2 * d + w, d, w, h, (s, t) => [1 - s, 1 - t, 1]]
      ]) {
        const corners = mesh.polys.find(c => String(mesh.normals[c[0][1]]) === way)
        const [a, b, , c] = corners.map(k => mesh.positions[k[0]])
        const [ua, ub, , uc] = corners.map(k => mesh.uvs[k[2]])
        for (let j = 0; j < sh; j++) {
          for (let i = 0; i < sw; i++) {
            const spot = at((i + 0.5) / sw, (j + 0.5) / sh).map((v, n) => low[n] + v * size[n])
            // How far from corner a towards b and c.
            const along = (to) => { let dot = 0; let all = 0; for (let n = 0; n < 3; n++) { dot += (spot[n] - a[n]) * (to[n] - a[n]); all += (to[n] - a[n]) ** 2 } return dot / all }
            const f = along(b); const g = along(c)
            const u = ua[0] + f * (ub[0] - ua[0]) + g * (uc[0] - ua[0])
            const v = ua[1] + f * (ub[1] - ua[1]) + g * (uc[1] - ua[1])
            const from = (Math.floor((1 - v) * high) * wide + Math.floor(u * wide)) * 4
            p.copy(out, ((top + y + j) * SIZE + left + x + i) * 4, from, from + 4)
          }
        }
      }
      found.add(name)
    }
  }
  for (const name of ['head', 'body', 'rightarm', 'leftarm', 'rightleg', 'leftleg']) if (!found.has(name)) return null
  return checked({ arms: data.ArmSize === 'slim' ? 'slim' : 'wide', rgba: out })
}

// ---- Mojang's pictures ----
// What items and armour look like. A server doesn't have the pictures, as each
// player's own game does, so they come from the samples that Mojang keeps up to date
// on GitHub. They are Mojang's, under the Minecraft licence: each console downloads
// its own copy, and they never go into this repository or the Windows program.
const SAMPLES = 'https://raw.githubusercontent.com/Mojang/bedrock-samples/main/'
const TEXTURES = 'resource_pack/textures/'
const DAY = 24 * 3600 * 1000
const PAUSE = 10 * 60 * 1000 // after something went wrong

async function download (name) { // null: there's no such file
  const r = await fetch(SAMPLES + name, { redirect: 'error', signal: AbortSignal.timeout(10000) })
  if (r.status === 404) return null
  if (!r.ok) throw new Error(`GitHub answered ${r.status}`)
  return Buffer.from(await r.arrayBuffer())
}

// Keeps the files in a folder. read(name, parse) gives what parse makes of a file, or
// null, and never throws. Mojang's version is looked up once a day; after a new one,
// each file is fetched again when it's next used, without making anybody wait.
function samples (folder, log, get = download) {
  const known = new Map() // name -> { value, at }
  const missing = new Map() // name -> when we found that out
  const busy = new Map()
  const waiting = []
  let running = 0
  let looked = 0
  let looking = null
  let failed = 0
  let since = 0 // what's older than this is from an earlier version

  const place = (name) => path.join(folder, ...name.split('/'))
  const store = (name, data) => {
    const file = place(name)
    try {
      fs.mkdirSync(path.dirname(file), { recursive: true })
      fs.writeFileSync(file + '.new', data)
      fs.renameSync(file + '.new', file)
    } catch (e) { log(`Could not keep a picture: ${e.message}`) }
  }
  const version = (data) => { const v = JSON.parse(data.toString()).latest.version; if (typeof v !== 'string') bad(BROKEN); return v }
  try { version(fs.readFileSync(place('version.json'))); since = fs.statSync(place('version.json')).mtimeMs } catch {}

  const trouble = (e) => {
    if (Date.now() - failed > PAUSE) log(`Could not get pictures from Mojang's samples: ${e.message}`)
    failed = Date.now()
  }
  async function look () {
    try {
      const now = await get('version.json')
      if (!now) throw new Error('no version there')
      let had = null
      try { had = version(fs.readFileSync(place('version.json'))) } catch {}
      if (version(now) === had) return
      since = Date.now()
      missing.clear()
      store('version.json', now)
    } catch (e) { trouble(e); looked = Date.now() - DAY + PAUSE }
  }

  async function load (name, parse) {
    if (running >= 8) await new Promise(resolve => waiting.push(resolve))
    running++
    try {
      if (Date.now() - failed < PAUSE) return null
      let data
      try { data = await get(name) } catch (e) { trouble(e); return null }
      let value = null
      try { if (data) value = parse(data) } catch (e) { log(`Can't use ${name}: ${e.message}`) }
      if (value === null) { missing.set(name, Date.now()); return null }
      store(name, data)
      known.set(name, { value, at: Date.now() })
      return value
    } finally {
      running--
      waiting.shift()?.()
    }
  }

  return async function read (name, parse) {
    if (!/^\w[\w-]*(\/\w[\w-]*)*\.(png|tga|json)$/.test(name)) return null // the names come from Mojang's lists
    if (Date.now() - looked > DAY) { looked = Date.now(); looking = look() }
    if (!since) await looking
    if (!known.has(name)) {
      try {
        const at = fs.statSync(place(name)).mtimeMs
        known.set(name, { value: parse(fs.readFileSync(place(name))), at })
      } catch {} // not yet, or damaged
    }
    const have = known.get(name)
    if (have && have.at >= since) return have.value
    if (Date.now() - missing.get(name) < DAY) return have?.value ?? null
    if (!busy.has(name)) busy.set(name, load(name, parse).finally(() => busy.delete(name)))
    return have ? have.value : busy.get(name)
  }
}

// A TGA of 32 bits, plain or packed.
function readTga (file) {
  const [skip, , type] = file
  const width = file.readUInt16LE(12)
  const height = file.readUInt16LE(14)
  if ((type !== 2 && type !== 10) || file[1] || file[16] !== 32 || !width || !height || width > 512 || height > 8192) bad(BROKEN)
  const rgba = Buffer.alloc(width * height * 4)
  let at = 18 + skip
  let left = 0 // how many more this run has
  let same = false
  for (let n = 0; n < width * height; n++) {
    if (type === 10 && !left) { left = (file[at] & 127) + 1; same = file[at++] > 127 } else if (same) at -= 4
    if (at + 4 > file.length) bad(BROKEN)
    left--
    const row = Math.floor(n / width)
    const to = ((file[17] & 32 ? row : height - 1 - row) * width + n % width) * 4 // usually from the bottom up
    rgba.set([file[at + 2], file[at + 1], file[at], file[at + 3]], to)
    at += 4
  }
  return { width, height, rgba }
}

// The grey parts of leather take the dye, and without one they're brown.
function undyed (picture) {
  const p = picture.rgba
  for (let i = 0; i < p.length; i += 4) {
    if (p[i + 3] === 255) p.set([p[i] * 160 / 255, p[i + 1] * 101 / 255, p[i + 2] * 64 / 255], i)
    else if (p[i + 3]) p[i + 3] = 255
  }
  return picture
}

const ART = { leather: 'leather', chain: 'chainmail', iron: 'iron', gold: 'golden', diamond: 'diamond', netherite: 'netherite', copper: 'copper', turtle: 'turtle' }

// Material -> its two pictures of 64 by 32, the second for leggings.
function armourArt (read) {
  const parse = (type) => (file) => {
    const { width, height, rgba } = type === 'tga' ? undyed(readTga(file)) : readPng(file)
    if (width !== SIZE || height !== SIZE / 2) bad(BROKEN)
    return rgba
  }
  return async () => {
    const out = {}
    await Promise.all(Object.entries(ART).map(async ([what, name]) => {
      const type = what === 'leather' ? 'tga' : 'png'
      const both = await Promise.all([1, 2].map(n => what === 'turtle' && n === 2 ? null : read(`${TEXTURES}models/armor/${what}_${n}.${type}`, parse(type))))
      if (both.some(Boolean)) out[name] = both
    }))
    return out
  }
}

// ---- Items ----
// Mojang's list has older names for some things.
const OLD_NAMES = {
  golden_apple: 'apple_golden', enchanted_golden_apple: 'apple_golden', golden_carrot: 'carrot_golden', baked_potato: 'potato_baked', poisonous_potato: 'potato_poisonous',
  beef: 'beef_raw', cooked_beef: 'beef_cooked', porkchop: 'porkchop_raw', cooked_porkchop: 'porkchop_cooked', chicken: 'chicken_raw', cooked_chicken: 'chicken_cooked',
  mutton: 'mutton_raw', cooked_mutton: 'mutton_cooked', cooked_rabbit: 'rabbit_cooked', cod: 'fish', cooked_cod: 'cooked_fish', tropical_fish: 'clownfish',
  melon_slice: 'melon', glistering_melon_slice: 'melon_speckled', wheat_seeds: 'seeds_wheat', pumpkin_seeds: 'seeds_pumpkin', melon_seeds: 'seeds_melon', beetroot_seeds: 'seeds_beetroot',
  sugar_cane: 'reeds', popped_chorus_fruit: 'chorus_fruit_popped', fermented_spider_eye: 'spider_eye_fermented', slime_ball: 'slimeball', redstone: 'redstone_dust', fire_charge: 'fireball',
  bow: 'bow_standby', crossbow: 'crossbow_standby', compass: 'compass_item', lodestone_compass: 'lodestonecompass_item', clock: 'clock_item', iron_chain: 'chain',
  book: 'book_normal', enchanted_book: 'book_enchanted', writable_book: 'book_writable', written_book: 'book_written', empty_map: 'map_empty', filled_map: 'map_filled',
  firework_rocket: 'fireworks', firework_star: 'fireworks_charge', potion: 'potion_bottle_drinkable', splash_potion: 'potion_bottle_splash', lingering_potion: 'potion_bottle_lingering', glass_bottle: 'potion_bottle_empty',
  totem_of_undying: 'totem', turtle_scute: 'turtle_shell_piece', minecart: 'minecart_normal', chest_minecart: 'minecart_chest', tnt_minecart: 'minecart_tnt', hopper_minecart: 'minecart_hopper', command_block_minecart: 'minecart_command_block',
  oak_sign: 'sign', dark_oak_sign: 'sign_darkoak', crimson_sign: 'crimson_sign_item', warped_sign: 'warped_sign_item', tropical_fish_spawn_egg: 'spawn_egg_tropicalfish', zombie_pigman_spawn_egg: 'spawn_egg_zombified_piglin'
}
// And pictures that are only in the folder.
const DYES = { black: 'black_new', brown: 'brown_new', blue: 'blue_new', white: 'white_new', light_gray: 'silver' }
const POWDERS = { bone_meal: 'white', ink_sac: 'black', glow_ink_sac: 'glow', lapis_lazuli: 'blue', cocoa_beans: 'brown' }
function fileNames (id) {
  let m
  if ((m = /^(\w+)_dye$/.exec(id))) return [`dye_powder_${DYES[m[1]] || m[1]}`]
  if (Object.hasOwn(POWDERS, id)) return [`dye_powder_${POWDERS[id]}`]
  if ((m = /^(\w+)_bucket$/.exec(id))) return [`bucket_${m[1] === 'tropical_fish' ? 'tropical' : m[1]}`]
  if ((m = /^(oak|birch|jungle|spruce|acacia|dark_oak)_boat$/.exec(id))) return [`boat_${m[1].replace('_', '')}`]
  return [id.replace(/^golden_/, 'gold_').replace(/^wooden_/, 'wood_')]
}
function listNames (id) {
  const turned = /^(\w+)_(spawn_egg|bundle|harness|sign)$/.exec(id)
  return [OLD_NAMES[id], id, turned && `${turned[2]}_${turned[1]}`, id.replace(/^music_disc_/, 'record_'), id.replace(/^golden_/, 'gold_').replace(/^wooden_/, 'wood_')]
}

// Blocks whose boxes, for bumping into, aren't what they look like in a bag.
const OLD_BLOCKS = { grass_block: 'grass', sea_lantern: 'seaLantern' }
const NO_PICTURE = /(_head|skull|banner|shield|golem_statue|decorated_pot|conduit)$/ // these are models
const SHAPES = [
  [/_fence$/, [[0.375, 0, 0, 0.625, 1, 0.25], [0.375, 0, 0.75, 0.625, 1, 1], [0.4375, 0.75, 0.25, 0.5625, 0.9375, 0.75], [0.4375, 0.375, 0.25, 0.5625, 0.5625, 0.75]]],
  [/_wall$/, [[0.25, 0, 0.25, 0.75, 1, 0.75], [0.3125, 0, 0, 0.6875, 0.8125, 1]]],
  [/_button$/, [[0.3125, 0.375, 0.375, 0.6875, 0.625, 0.625]]],
  [/_pressure_plate$/, [[0.0625, 0, 0.0625, 0.9375, 0.0625, 0.9375]]],
  [/^snow_layer$/, [[0, 0, 0, 1, 0.125, 1]]]
]
const thin = ([x0, , z0, x1, , z1]) => Math.min(x1 - x0, z1 - z0) < 0.2 || Math.max(x1 - x0, z1 - z0) < 0.4

// An item's id -> { flat } or, for a block, { shape, sides }; null if there's no picture.
// A picture is { size, rgba }. shapeOf(id): the block's boxes in the game's data.
function itemArt (read, shapeOf) {
  const list = (file) => JSON.parse(file.toString().replace(/^\s*\/\/.*$/mg, ''))
  // Where an entry of a list points: a name, one with more to it, or several of those.
  const first = (entry) => { const t = [entry?.textures].flat()[0]; return t?.path ?? t }

  // The first square of it: moving pictures have the others below.
  async function picture (name) {
    if (typeof name !== 'string') return null
    const parse = (tga) => (file) => {
      const { width, height, rgba } = tga ? readTga(file) : readPng(file, true)
      if (width > 64 || height < width) bad('not a picture for an item')
      const p = { width, rgba: Buffer.from(rgba.subarray(0, width * width * 4)) }
      if (/\/leather_(helmet|chestplate|leggings|boots)$/.test(name)) undyed(p)
      return { size: width, rgba: p.rgba.toString('base64') }
    }
    const file = `resource_pack/${name}`
    return await read(`${file}.png`, parse(false)) || read(`${file}.tga`, parse(true))
  }

  return async (id) => {
    if (NO_PICTURE.test(id)) return null
    const [items, blocks, terrain] = await Promise.all(['textures/item_texture', 'blocks', 'textures/terrain_texture'].map(f => read(`resource_pack/${f}.json`, list)))
    const known = items?.texture_data || {}
    const name = listNames(id).find(n => n && Object.hasOwn(known, n))
    if (name) {
      const flat = await picture(first(known[name]))
      if (flat) return { flat }
    }
    const inFolder = async () => {
      for (const n of fileNames(id)) { const flat = await picture(`textures/items/${n}`); if (flat) return { flat } }
      return null
    }
    const block = blocks?.[OLD_BLOCKS[id] || id]
    const textures = block?.carried_textures ?? block?.textures // "carried": already in the colour of grass
    if (!textures) return inFolder()
    const side = async (...names) => {
      const key = typeof textures === 'string' ? textures : names.map(n => textures[n]).find(Boolean)
      const at = first(terrain?.texture_data?.[key])
      return picture(at === 'textures/blocks/grass_side' ? 'textures/blocks/grass_side_carried' : at)
    }
    const ours = SHAPES.find(([what]) => what.test(id))?.[1]
    const shape = ours || shapeOf(id) || [[0, 0, 0, 1, 1, 1]]
    if (!ours && shape.every(thin)) { // (also without any boxes)
      const flat = await inFolder()
      if (flat) return flat
      const own = await side('side', 'south', 'up')
      return own && { flat: own }
    }
    const [top, front, left] = await Promise.all([side('up'), side('south', 'side'), side('east', 'side')])
    return top && front && left ? { shape, sides: { top, front, left } } : null
  }
}

// The skin's part of the login, in place of the default one.
function forLogin (skin) {
  const { arms } = checked(skin)
  const p = Buffer.from(skin.rgba)
  // The body itself can't be see-through, or a bot could be invisible. The layer over it can.
  const arm = arms === 'slim' ? 14 : 16
  for (const [x, y, w, h] of [[8, 0, 16, 8], [0, 8, 32, 8], [4, 16, 8, 4], [0, 20, 16, 12], [20, 16, 16, 4], [16, 20, 24, 12], [44, 16, arm - 8, 4], [40, 20, arm, 12], [20, 48, 8, 4], [16, 52, 16, 12], [36, 48, arm - 8, 4], [32, 52, arm, 12]]) {
    for (let j = y; j < y + h; j++) for (let i = x; i < x + w; i++) p[(j * SIZE + i) * 4 + 3] = 255
  }
  const b64 = (t) => Buffer.from(t).toString('base64')
  return {
    SkinId: `custom.${crypto.createHash('sha256').update(arms).update(p).digest('hex').slice(0, 32)}`,
    SkinData: p.toString('base64'),
    SkinImageWidth: SIZE,
    SkinImageHeight: SIZE,
    ArmSize: arms,
    // The game has both of these body shapes built in.
    SkinResourcePatch: b64(JSON.stringify({ geometry: { default: `geometry.humanoid.custom${arms === 'slim' ? 'Slim' : ''}` } })),
    SkinGeometryData: '',
    SkinGeometryDataEngineVersion: b64('0.0.0'),
    SkinAnimationData: '',
    SkinColor: '#0',
    AnimatedImageData: [],
    PersonaSkin: false,
    PersonaPieces: [],
    PieceTintColors: [],
    PremiumSkin: false,
    CapeId: '',
    CapeData: '',
    CapeImageWidth: 0,
    CapeImageHeight: 0,
    CapeOnClassicSkin: false
  }
}

// For bot.js: what to add to the login. Nothing at all, so the default skin, if
// there's no skin, it's bad, or the server turned this one down before. Never throws.
let refused = null
let last = null
function loginSkin (file, log) {
  last = null
  if (!file) return {}
  try {
    const skin = read(file)
    if (!skin) return {}
    const fields = forLogin(skin)
    if (fields.SkinId === refused) return {}
    last = fields.SkinId
    log(`Wearing its own skin (${skin.arms} arms).`)
    return fields
  } catch (e) {
    log(`Can't use the skin, so it has the default one: ${e.message}`)
    return {}
  }
}

// After a kick: was it about the skin? Then do without it next time.
function skinRefused (message, reason, log) {
  if (!last || !/skin/i.test(`${message} ${reason}`)) return
  refused = last
  log('The server does not accept this skin. Trying again with the default one.')
}

module.exports = { fromPng, defaultSkin, samples, armourArt, itemArt, read, save, forLogin, loginSkin, skinRefused, BadSkin, MAX_FILE, ARMS }
