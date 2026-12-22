// A bot's own skin. The console checks an uploaded PNG and keeps only its pixels,
// in skin.json in that bot's folder; bot.js reads that when it logs in.

const crypto = require('crypto')
const fs = require('fs')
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

function readPng (file) {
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
      if (head.width !== SIZE || (head.height !== SIZE && head.height !== SIZE / 2)) bad(`That picture is ${head.width} by ${head.height} pixels. A skin has to be 64 by 64, or 64 by 32 for an old one.`)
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
  return { height, rgba: out }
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

// ---- Armour ----
// What armour looks like. A server doesn't have the pictures, as each player's own
// game does, so they come from the samples that Mojang keeps up to date on GitHub.
// They are Mojang's, under the Minecraft licence: each console downloads its own
// copy, and they never go into this repository or the Windows program.
const SAMPLES = 'https://raw.githubusercontent.com/Mojang/bedrock-samples/main/resource_pack/textures/models/armor/'
const ART = { leather: 'leather', chain: 'chainmail', iron: 'iron', gold: 'golden', diamond: 'diamond', netherite: 'netherite', copper: 'copper', turtle: 'turtle' }
const ART_FILES = Object.keys(ART).flatMap(what => (what === 'turtle' ? [1] : [1, 2]).map(n => `${what}_${n}.${what === 'leather' ? 'tga' : 'png'}`))
const DAY = 24 * 3600 * 1000

// Leather is a TGA. Its grey parts take the dye, and without one they're brown.
function readTga (file) {
  const from = 18 + file[0]
  if (file[2] !== 2 || file.readUInt16LE(12) !== SIZE || file.readUInt16LE(14) !== SIZE / 2 || file[16] !== 32 || file.length < from + BYTES / 2) bad(BROKEN)
  const out = Buffer.alloc(BYTES / 2)
  for (let i = 0; i < out.length; i += 4) {
    const row = Math.floor(i / (SIZE * 4))
    const at = from + (file[17] & 32 ? i : i + (SIZE / 2 - 1 - 2 * row) * SIZE * 4) // usually from the bottom up
    const [b, g, r, a] = file.subarray(at, at + 4)
    if (a) out.set(a === 255 ? [r * 160 / 255, g * 101 / 255, b * 64 / 255, 255] : [r, g, b, 255], i)
  }
  return out
}

function readArt (name, file) {
  if (name.endsWith('.tga')) return readTga(file)
  const { height, rgba } = readPng(file)
  if (height !== SIZE / 2) bad(BROKEN)
  return rgba
}

async function download (name) {
  const r = await fetch(SAMPLES + name, { redirect: 'error', signal: AbortSignal.timeout(10000) })
  if (!r.ok) throw new Error(`GitHub answered ${r.status}`)
  return Buffer.from(await r.arrayBuffer())
}

// Material -> its two pictures of 64 by 32, the second for leggings. They are kept
// in a file, and once a day a look at the page fetches them again, for when the game
// changes. That happens afterwards: only the first time does anybody wait for it.
// Without internet it's what we have, or nothing. Never throws.
function armourArt (file, log, get = download) {
  let kept = {} // name -> the file, in base64
  let at = 0 // when we got them
  let tried = 0
  let busy = null
  try {
    const d = JSON.parse(fs.readFileSync(file, 'utf8'))
    for (const name of ART_FILES) try { readArt(name, Buffer.from(d.files[name], 'base64')); kept[name] = d.files[name] } catch {}
    at = Number(d.at) || 0
  } catch {} // none yet, or damaged: fetch them

  async function update () {
    const got = await Promise.allSettled(ART_FILES.map(async name => {
      const f = await get(name)
      readArt(name, f) // or it isn't a picture we can use
      return [name, f.toString('base64')]
    }))
    const good = got.filter(g => g.status === 'fulfilled').map(g => g.value)
    const wrong = got.find(g => g.status === 'rejected')?.reason
    if (wrong) log(`Could not get ${ART_FILES.length - good.length} of the ${ART_FILES.length} armour pictures: ${wrong.message}`)
    if (!good.length) return
    kept = { ...kept, ...Object.fromEntries(good) }
    if (!wrong) at = Date.now()
    try {
      fs.writeFileSync(file + '.new', JSON.stringify({ at, files: kept }))
      fs.renameSync(file + '.new', file)
    } catch (e) { log(`Could not save the armour pictures: ${e.message}`) }
  }

  return async () => {
    const now = Date.now()
    if (!busy && now - at > DAY && now - tried > 10 * 60 * 1000) {
      tried = now
      busy = update().finally(() => { busy = null })
    }
    if (busy && !Object.keys(kept).length) await busy
    const out = {}
    for (const name in kept) {
      const [, what, n] = /^(\w+)_(\d)/.exec(name)
      ;(out[ART[what]] ??= [null, null])[n - 1] = readArt(name, Buffer.from(kept[name], 'base64'))
    }
    return out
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

module.exports = { fromPng, defaultSkin, armourArt, read, save, forLogin, loginSkin, skinRefused, BadSkin, MAX_FILE, ARMS }
