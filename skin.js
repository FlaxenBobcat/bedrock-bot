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

module.exports = { fromPng, read, save, forLogin, loginSkin, skinRefused, BadSkin, MAX_FILE, ARMS }
