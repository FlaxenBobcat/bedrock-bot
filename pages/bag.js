// Shows what a bot carries the way the game does, and the bot in its skin and armour. Both kinds of page use it.
// The pictures come from Mojang through our program. Without them there are names instead.
const showBag = (() => {
  const make = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e }
  const canvas = (width, height) => Object.assign(document.createElement('canvas'), { width, height })
  const brush = (c) => { const g = c.getContext('2d'); g.imageSmoothingEnabled = false; return g }

  // ---- Pictures ----
  const index = fetch('pictures.json').then(r => r.json()).catch(() => ({ items: {} }))
  const images = new Map()
  let failed = 0 // when we last didn't get one
  /** One of Mojang's pictures. Null if we can't get it now; it's asked for again the next time. */
  function image (name) {
    if (!images.has(name)) {
      images.set(name, new Promise(resolve => {
        const i = new Image()
        i.onload = () => resolve(i)
        i.onerror = () => { images.delete(name); failed = Date.now(); resolve(null) }
        i.src = `picture/${name}`
      }))
    }
    return images.get(name)
  }

  /** The part of a picture to show, darker or in another colour if need be. Moving ones have their frames below each other. */
  function cut (picture, part, colour) {
    const [x, y, w, h] = part ? part.split(',').map(Number) : [0, 0, picture.width, Math.min(picture.width, picture.height)]
    const c = canvas(w, h), g = brush(c)
    g.drawImage(picture, x, y, w, h, 0, 0, w, h)
    return colour ? tint(c, colour) : c
  }

  /** Leather comes in gray. What isn't quite solid keeps its own colour. */
  function tint (c, [red, green, blue]) {
    const g = brush(c), all = g.getImageData(0, 0, c.width, c.height), d = all.data
    for (let i = 0; i < d.length; i += 4) {
      if (!d[i + 3]) continue
      if (d[i + 3] === 255) { d[i] *= red / 255; d[i + 1] *= green / 255; d[i + 2] *= blue / 255 }
      d[i + 3] = 255
    }
    g.putImageData(all, 0, 0)
    return c
  }
  const LEATHER = [160, 101, 64]
  const dye = (name) => /(^|\/)leather_/.test(name) ? LEATHER : null

  const shade = (c, dark) => { const s = canvas(c.width, c.height), g = brush(s); g.drawImage(c, 0, 0); g.globalCompositeOperation = 'source-atop'; g.fillStyle = `rgb(0 0 0 / ${dark})`; g.fillRect(0, 0, s.width, s.height); return s }

  /** Puts part of a picture on a flat face in space: where its top left corner goes, and one step right and down in it. */
  function put (g, picture, [x, y, w, h], [ox, oy], [rx, ry], [dx, dy]) {
    const more = 0.04 // so that no line shows between two faces
    g.setTransform(rx, ry, dx, dy, ox, oy)
    g.drawImage(picture, x, y, w, h, 0, 0, w + more, h + more)
  }

  /** A block from a corner above, as in the game's inventory: its front on the left. */
  function block ([top, front, side], boxes = [[0, 0, 0, 16, 16, 16]]) {
    const size = 96, c = canvas(size, size), g = brush(c)
    const s = size / 2 / 16.4, flat = 0.5 // how far we look down on it
    const at = (x, y, z) => [size / 2 + (x - z) * s, size * 0.265 + ((x + z) * flat - y * 1.12 + 16 * 1.12 - 8) * s]
    const step = (x, y, z) => { const a = at(0, 0, 0), b = at(x, y, z); return [b[0] - a[0], b[1] - a[1]] }
    const faces = [top, shade(front, 0.2), shade(side, 0.4)]
    for (const [x0, y0, z0, x1, y1, z1] of [...boxes].sort((a, b) => a[0] + a[1] + a[2] + a[3] + a[4] + a[5] - b[0] - b[1] - b[2] - b[3] - b[4] - b[5])) {
      const k = faces.map(f => f.width / 16)
      const face = (n, [u, v, w, h], from, right, down) => put(g, faces[n], [u * k[n], v * k[n], w * k[n], h * k[n]], from, right.map(p => p / k[n]), down.map(p => p / k[n]))
      face(1, [x0, 16 - y1, x1 - x0, y1 - y0], at(x0, y1, z1), step(1, 0, 0), step(0, -1, 0))
      face(2, [16 - z1, 16 - y1, z1 - z0, y1 - y0], at(x1, y1, z1), step(0, 0, -1), step(0, -1, 0))
      face(0, [x0, z0, x1 - x0, z1 - z0], at(x0, y1, z0), step(1, 0, 0), step(0, 0, 1))
    }
    return c
  }

  const icons = new Map()
  /** The picture of an item, ready to be copied. Null: there's none. */
  async function icon (id) {
    if (icons.has(id)) return icons.get(id)
    const spec = (await index).items[id]
    if (!spec) return null
    const drawn = await (async () => {
      if (typeof spec === 'string') {
        const [name, part] = spec.split('#')
        const picture = await image(name)
        return picture && cut(picture, part, dye(name))
      }
      const [names, boxes] = spec
      const faces = await Promise.all(names.map(image))
      if (faces.includes(null)) return null
      const [top, front = top, side = front] = faces.map(f => cut(f))
      return block([top, front, side], boxes)
    })()
    if (drawn) icons.set(id, drawn)
    return drawn
  }

  // ---- The bot ----
  const LAYERS = { leather: 'leather', chainmail: 'chain', iron: 'iron', golden: 'gold', diamond: 'diamond', netherite: 'netherite', copper: 'copper', turtle: 'turtle' }
  const BARE = 'entity/steve'

  /**
   * The parts, each a box with its place on the sheets: x and y from the middle of the feet. They're in the order the game
   * draws them, which settles what shows where two are equally near.
   */
  function parts (arm) {
    return [
      { is: 'body', box: [-4, 12, -2, 4, 24, 2], skin: [16, 16], over: [16, 32], worn: [16, 16], width: 8 },
      { is: 'arm', box: [-4 - arm, 12, -2, -4, 24, 2], skin: [40, 16], over: [40, 32], worn: [40, 16], width: arm },
      { is: 'arm', box: [4, 12, -2, 4 + arm, 24, 2], skin: [32, 48], over: [48, 48], worn: [40, 16], turned: true, width: arm },
      { is: 'leg', box: [-4, 0, -2, 0, 12, 2], skin: [0, 16], over: [0, 32], worn: [0, 16], width: 4 },
      { is: 'leg', box: [0, 0, -2, 4, 12, 2], skin: [16, 48], over: [0, 48], worn: [0, 16], turned: true, width: 4 },
      { is: 'head', box: [-4, 24, -4, 4, 32, 4], skin: [0, 0], over: [32, 0], worn: [0, 0], width: 8 }
    ]
  }

  /** A picture's pixels: red, green, blue and how solid, row by row. */
  function pixelsOf (picture) {
    const g = brush(canvas(picture.width, picture.height))
    g.drawImage(picture, 0, 0)
    return g.getImageData(0, 0, picture.width, picture.height)
  }

  /**
   * Flat faces in space that hide each other pixel by pixel, as in the game. Parts and armour reach into each other, so no
   * order of whole faces would be right.
   */
  function scene (width, height) {
    const pixels = new ImageData(width, height), nearest = new Float64Array(width * height).fill(-Infinity)
    /** Puts part of a sheet on a face: where its top left corner goes, and one step right and down in it, each as [across, down, nearness]. */
    function face (sheet, [u, v, w, h], [ox, oy, oz], [rx, ry, rz], [dx, dy, dz], light) {
      const det = rx * dy - dx * ry
      const xs = [0, w * rx, h * dx, w * rx + h * dx], ys = [0, w * ry, h * dy, w * ry + h * dy]
      const first = (start, steps) => Math.max(0, Math.floor(start + Math.min(...steps)))
      const past = (start, steps, most) => Math.min(most, Math.ceil(start + Math.max(...steps)))
      const slack = 1e-6 // for rounding, where two faces meet or lie in one plane
      for (let y = first(oy, ys); y < past(oy, ys, height); y++) {
        for (let x = first(ox, xs); x < past(ox, xs, width); x++) {
          const px = x + 0.5 - ox, py = y + 0.5 - oy
          const a = (dy * px - dx * py) / det, b = (rx * py - ry * px) / det
          if (a < -slack || b < -slack || a > w + slack || b > h + slack) continue
          const near = oz + a * rz + b * dz, i = y * width + x
          if (near < nearest[i] - slack) continue
          const at = ((v + Math.max(0, Math.min(h - 1, Math.floor(b)))) * sheet.width + u + Math.max(0, Math.min(w - 1, Math.floor(a)))) * 4
          const solid = sheet.data[at + 3] / 255
          if (!solid) continue
          nearest[i] = near
          const under = pixels.data[i * 4 + 3] / 255 * (1 - solid), both = solid + under
          for (let c = 0; c < 3; c++) pixels.data[i * 4 + c] = (sheet.data[at + c] * light * solid + pixels.data[i * 4 + c] * under) / both
          pixels.data[i * 4 + 3] = both * 255
        }
      }
    }
    return { pixels, face }
  }

  async function figure (c, skin, armour) {
    const slim = skin?.arms === 'slim'
    const bare = skin?.rgba ? null : await image(BARE)
    const sheet = skin?.rgba ? new ImageData(Uint8ClampedArray.from(atob(skin.rgba), b => b.charCodeAt(0)), 64, 64) : bare && pixelsOf(bare)
    // What it wears: [sheet, how far it stands out, which parts of the body]
    const layers = []
    for (const [slot, on, sheetOf, out] of [[2, ['body', 'leg'], 2, 0.5], [3, ['leg'], 1, 1], [1, ['body', 'arm'], 1, 1], [0, ['head'], 1, 1]]) {
      const material = LAYERS[armour[slot]?.id.match(/^([a-z]+)_(helmet|chestplate|leggings|boots)$/)?.[1]]
      if (!material) continue
      const name = `models/armor/${material}_${sheetOf}${material === 'leather' ? '.tga' : ''}`
      const picture = await image(name)
      if (picture) layers.push([pixelsOf(cut(picture, `0,0,${picture.width},${picture.height}`, dye(name))), out, on])
    }
    const g = c.getContext('2d')
    g.clearRect(0, 0, c.width, c.height)
    if (!sheet) return false
    // Drawn twice as big and then scaled down, so that the edges are smooth.
    const [bigWidth, bigHeight] = [c.width * 2, c.height * 2]
    const seen = scene(bigWidth, bigHeight), s = bigHeight / 37
    const turn = 0.42, tilt = 0.2 // it looks a little past us, and we look down on it a little
    const [ct, st, ci, si] = [Math.cos(turn), Math.sin(turn), Math.cos(tilt), Math.sin(tilt)]
    const at = (x, y, z) => [bigWidth / 2 + (x * ct - z * st) * s, bigHeight / 2 + s * ((16 - y) * ci + (x * st + z * ct) * si), (x * st + z * ct) * ci + y * si]
    const step = (x, y, z) => { const a = at(0, 0, 0); return at(x, y, z).map((n, i) => n - a[i]) }
    /** A box around a part. Seen from the front, a turned one has its picture the other way round. */
    const draw = (picture, [u, v], w, h, d, [x0, y0, z0, x1, y1, z1], out, turned) => {
      const k = picture.width / 64
      ;[x0, y0, z0, x1, y1, z1] = [x0 - out, y0 - out, z0 - out, x1 + out, y1 + out, z1 + out]
      const [bx, by, bz] = [(x1 - x0) / w / k, (y1 - y0) / h / k, (z1 - z0) / d / k]
      const face = (part, from, right, down, light = 1) => seen.face(picture, part.map(n => n * k), at(...from), step(...right), step(...down), light)
      const side = 0.72 // sides are darker than what faces us
      // Its left side, on our right, is the one we see.
      if (turned) {
        face([u, v + d, d, h], [x1, y1, z0], [0, 0, bz], [0, -by, 0], side)
        face([u + d, v + d, w, h], [x1, y1, z1], [-bx, 0, 0], [0, -by, 0])
        face([u + d, v, w, d], [x1, y1, z0], [-bx, 0, 0], [0, 0, bz])
      } else {
        face([u + d + w, v + d, d, h], [x1, y1, z1], [0, 0, -bz], [0, -by, 0], side)
        face([u + d, v + d, w, h], [x0, y1, z1], [bx, 0, 0], [0, -by, 0])
        face([u + d, v, w, d], [x0, y1, z0], [bx, 0, 0], [0, 0, bz])
      }
    }
    for (const { is, box, skin: place, over, worn, turned, width } of parts(slim ? 3 : 4)) {
      const [h, d] = is === 'head' ? [8, 8] : [12, 4]
      draw(sheet, place, width, h, d, box, 0)
      draw(sheet, over, width, h, d, box, is === 'head' ? 0.5 : 0.25)
      for (const [picture, out, on] of layers) {
        if (on.includes(is)) draw(picture, worn, is === 'arm' ? 4 : width, h, d, box, out, turned)
      }
    }
    const big = canvas(bigWidth, bigHeight)
    big.getContext('2d').putImageData(seen.pixels, 0, 0)
    g.drawImage(big, 0, 0, c.width, c.height)
    return true
  }

  // ---- Slots ----
  const EMPTY = ['No helmet', 'No chestplate', 'No leggings', 'No boots', 'Nothing in its off hand']
  const OUTLINES = ['helmet', 'chestplate', 'leggings', 'boots', 'shield'].map(s => `items/empty_armor_slot_${s}`)

  function slot (item, place = -1) {
    const s = make('div', `slot${item ? '' : ' empty'}`)
    if (!item) {
      if (place < 0) return s
      s.title = EMPTY[place]
      image(OUTLINES[place]).then(p => { if (p) { const c = cut(p); c.className = 'icon faint'; s.append(c) } else s.append(make('span', 'name', EMPTY[place])) })
      return s
    }
    const left = item.max && Math.max(0, item.max - item.damage)
    s.title = `${item.count > 1 ? `${item.count} ` : ''}${item.name}${item.max ? `: ${left} of ${item.max} uses left` : ''}`
    s.setAttribute('role', 'img')
    s.setAttribute('aria-label', s.title)
    icon(item.id).then(drawn => {
      if (!drawn) return s.prepend(make('span', 'name', item.name))
      const c = canvas(drawn.width, drawn.height)
      c.className = `icon${drawn.width < 64 ? ' pixels' : ''}`
      c.getContext('2d').drawImage(drawn, 0, 0)
      s.prepend(c)
    })
    if (item.count > 1) s.append(make('b', '', item.count))
    // As in the game, the bar only shows once something has been used.
    if (item.max && item.damage > 0) {
      const share = left / item.max
      const bar = make('div', `wear${share <= 0.2 ? ' low' : share <= 0.5 ? ' half' : ''}`), fill = make('i')
      fill.style.width = `${100 * share}%`
      bar.append(fill); s.append(bar)
    }
    return s
  }

  /** Fills \`root\` with the bag. What's already in \`root\` goes beside the figure. Each call brings what is new; the figure waits for \`skin\`, which is null for the default one. */
  return (root) => {
    const beside = make('div', 'beside'), upper = make('div', 'upper'), worn = make('div', 'worn'), off = make('div', 'off'), body = canvas(400, 520)
    body.className = 'figure'
    beside.append(...root.childNodes)
    upper.append(worn, body, off, beside)
    const bag = make('div', 'places'), bar = make('div', 'places')
    root.classList.add('bag')
    root.replaceChildren(upper, bag, bar)
    let seen = {}, since = Date.now()
    const changed = (key, data) => { const t = JSON.stringify(data) ?? ''; if (seen[key] === t) return false; seen[key] = t; return true }
    let turn = 0
    const now = { armour: [], offhand: null, items: [], held: -1, skin: undefined }
    return (news) => {
      const { armour, offhand, items, held, skin } = Object.assign(now, news)
      // After a while we try again to get what we didn't.
      if (failed > since && Date.now() - failed > 65_000) { seen = {}; since = Date.now() }
      if (changed('worn', [armour, offhand])) {
        worn.replaceChildren(...armour.map((item, i) => slot(item, i)))
        off.replaceChildren(slot(offhand, 4))
      }
      if (changed('items', [items, held])) {
        const all = items.map(item => slot(item))
        all[held]?.classList.add('held')
        bar.replaceChildren(...all.slice(0, 9))
        bag.replaceChildren(...all.slice(9))
      }
      if (changed('body', [armour.map(a => a?.id), skin === undefined, skin])) {
        const mine = ++turn, g = body.getContext('2d')
        if (skin === undefined) g.clearRect(0, 0, body.width, body.height)
        else {
          const fresh = canvas(body.width, body.height) // drawn aside, as it takes a while
          figure(fresh, skin, armour).then(done => {
            if (mine !== turn) return
            g.clearRect(0, 0, body.width, body.height)
            g.drawImage(fresh, 0, 0)
          })
        }
      }
      body.setAttribute('role', 'img')
      body.setAttribute('aria-label', `The bot, wearing ${armour.filter(Boolean).map(a => a.name).join(', ') || 'no armour'}`)
    }
  }
})()
