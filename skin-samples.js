// Makes skin pictures for the tests, good and bad ones. None of them is anybody's
// real skin: plain colours, with a different one for each part.

const zlib = require('zlib')

function chunk (type, data) {
  const body = Buffer.concat([Buffer.from(type, 'latin1'), data])
  const out = Buffer.alloc(body.length + 8)
  out.writeUInt32BE(data.length, 0)
  body.copy(out, 4)
  out.writeUInt32BE(zlib.crc32(body), body.length + 4)
  return out
}

const COLORS = [[0, 0, 0, 0], [230, 120, 40, 255], [40, 60, 200, 255], [250, 250, 250, 255], [20, 160, 90, 255], [200, 30, 60, 255], [250, 220, 60, 255], [30, 30, 30, 255]]

// Which colour is where.
function pick (x, y, slim) {
  if (y < 16) return x >= 32 || (y < 8 && (x < 8 || x >= 24)) ? 0 : y >= 10 && y < 12 && (x === 10 || x === 13) ? 7 : y === 13 && x > 9 && x < 14 ? 5 : 1
  if (slim && x >= 54 && x < 56 && y < 32) return 0
  if (y < 32) return x < 16 ? 2 : x < 40 ? (y - 20) % 4 < 2 ? 4 : 6 : x < 56 ? (x < 48 ? 5 : x < 52 ? 3 : 1) : 0
  if (y < 48) return 0
  return x >= 16 && x < 32 ? 7 : x >= 32 && x < 48 ? 3 : 0
}

function png ({ height = 64, color = 6, depth = 8, filter = 0, slim, claim, bomb, interlaced, palette = COLORS.length, blank } = {}) {
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[color]
  const line = Math.ceil(64 * channels * depth / 8)
  const step = Math.max(1, channels * depth / 8)
  const rows = []
  for (let y = 0; y < height; y++) {
    const row = Buffer.alloc(line)
    for (let x = 0; x < 64; x++) {
      const i = blank ? 0 : pick(x, y, slim)
      const [r, g, b, a] = COLORS[i]
      const values = color === 3 ? [i] : { 0: [r], 2: [r, g, b], 4: [r, a], 6: [r, g, b, a] }[color].map(v => depth === 16 ? v * 257 : v >> (8 - depth))
      values.forEach((v, n) => {
        const at = x * channels + n
        if (depth === 16) row.writeUInt16BE(v, at * 2)
        else if (depth === 8) row[at] = v
        else row[at * depth >> 3] |= v << (8 - depth - at * depth % 8)
      })
    }
    rows.push(row)
  }
  const packed = rows.map((row, y) => {
    const up = rows[y - 1] || Buffer.alloc(line)
    const out = Buffer.alloc(line + 1)
    out[0] = filter
    for (let i = 0; i < line; i++) {
      const a = i >= step ? row[i - step] : 0; const b = up[i]; const c = i >= step ? up[i - step] : 0
      const p = a + b - c
      const near = [a, b, c].reduce((m, v) => Math.abs(p - v) < Math.abs(p - m) ? v : m)
      out[i + 1] = row[i] - ([0, a, b, (a + b) >> 1, near][filter] || 0)
    }
    return out
  })
  const head = Buffer.alloc(13)
  head.writeUInt32BE(claim?.[0] ?? 64, 0)
  head.writeUInt32BE(claim?.[1] ?? height, 4)
  head.set([depth, color, 0, 0, interlaced ? 1 : 0], 8)
  return Buffer.concat([
    Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'),
    chunk('IHDR', head),
    chunk('tEXt', Buffer.from('Comment\0made for a test')),
    ...(color === 3 ? [chunk('PLTE', Buffer.from(COLORS.slice(0, palette).flatMap(c => c.slice(0, 3)))), chunk('tRNS', Buffer.from([0]))] : []),
    chunk('IDAT', zlib.deflateSync(bomb ? Buffer.alloc(50e6) : Buffer.concat(packed))),
    chunk('IEND', Buffer.alloc(0))
  ])
}

module.exports = { png }
