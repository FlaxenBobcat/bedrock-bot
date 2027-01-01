// The console's map: the land the bots have seen from above, north up, with everyone on it. Click a spot to send bots there, or
// mark out some land to give them work on it. While a building plan is chosen, a click says where it goes. `tools` is what it uses of the console's own script.
const liveMap = (tools) => {
  const { $, el, put, both, toast, order, ask, openBot, openTiming } = tools
  const SVG = 'http://www.w3.org/2000/svg'
  const draw = (tag, attrs, text) => { const e = document.createElementNS(SVG, tag); for (const k in attrs) e.setAttribute(k, attrs[k]); if (text != null) e.textContent = text; return e }
  const box = $('map')
  const SQUARE = 256 // blocks along the side of a picture
  const DIMENSIONS = ['the Overworld', 'the Nether', 'the End']
  const CLOSEST = 32
  const WIDEST = 0.04
  // What bots can do with a piece of land, and how long its sides may be.
  const WORK = {
    look: { most: 1024, hint: 'Walks round until all of it is on the map.' },
    chop: { most: 128, hint: 'Chops the trees that nobody built with.' },
    harvest: { most: 128, hint: 'Harvests what’s ripe and plants it again.' },
    clear: { most: 48, hint: 'Digs out everything between the two heights. Refuses if something is built there.' }
  }

  let mode = 'all' // 'all': everyone in view. 'follow': stay with the chosen bots. 'free': where it was dragged to.
  let view = null // { x, z: the middle, scale: pixels per block }
  let asked = null // the dimension chosen by hand
  let dimension = 0
  let land = new Map() // "x.z" of each square there is, and when it last changed
  let landOf = null // the dimension that's for
  let isMarking = false
  let picked = null // { x: [from, to], z: [from, to], is: 'spot' or 'land', ground }
  const pictures = new Map()

  let asking = null // the plan that was last asked about, as the page has it
  let ghost = null // { id, name, size: [x, y, z], sunk } of the plan that's shown
  let hover = null // the block under the mouse
  let guessed = null // the height we filled in ourselves
  let site = null // what's known of the land under it: { key, ground }

  let solid = null // the 3D view, while it's open
  let isOpening = false
  let isClear = null // whether to see through the ground there. Null: nobody has said

  const X = (x) => box.clientWidth / 2 + (x - view.x) * view.scale
  const Y = (z) => box.clientHeight / 2 + (z - view.z) * view.scale
  const blockAt = (px, py) => [Math.floor(view.x + (px - box.clientWidth / 2) / view.scale), Math.floor(view.z + (py - box.clientHeight / 2) / view.scale)]

  // ---- The land ----
  async function fetchLand () {
    if (document.hidden) return
    const of = dimension
    try {
      const squares = await (await fetch(`/api/land/squares/${of}`)).json()
      if (!Array.isArray(squares) || of !== dimension) return
      land = new Map(squares.map(([x, z, changed]) => [`${x}.${z}`, changed]))
      landOf = of
      show()
    } catch {} // the rest of the page says so
  }

  /** The pictures in view, each kept where it is for as long as it's there. */
  function showLand () {
    const step = view.scale < 0.35 ? 4 : 1 // blocks to a pixel
    const size = SQUARE * step
    const wanted = new Map()
    const [x0, z0] = blockAt(0, 0), [x1, z1] = blockAt(box.clientWidth, box.clientHeight)
    if (landOf === dimension) {
      for (const [place, changed] of land) {
        const [x, z] = place.split('.').map(n => Math.floor(n / step))
        if ((x + 1) * size <= x0 || x * size > x1 || (z + 1) * size <= z0 || z * size > z1) continue
        const key = `${dimension}/${step}/${x}.${z}`
        wanted.set(key, { x, z, changed: Math.max(changed, wanted.get(key)?.changed || 0) })
      }
    }
    for (const [key, img] of pictures) if (!wanted.has(key)) { img.remove(); pictures.delete(key) }
    for (const [key, { x, z, changed }] of wanted) {
      let img = pictures.get(key)
      if (!img) {
        img = el('img')
        img.alt = ''
        img.draggable = false
        pictures.set(key, img)
        $('land').append(img)
      }
      const src = `/land/${key}.png?v=${changed}`
      if (img.getAttribute('src') !== src) img.src = src
      // Rounded alike on both sides, so that there are no gaps.
      const left = Math.round(X(x * size)), top = Math.round(Y(z * size))
      Object.assign(img.style, { left: `${left}px`, top: `${top}px`, width: `${Math.round(X((x + 1) * size)) - left}px`, height: `${Math.round(Y((z + 1) * size)) - top}px` })
    }
  }

  // ---- The building that's about to be placed ----

  /** Its lowest corner as the form has it. The height may be missing. Null: it has no place yet. */
  function corner () {
    const [x, y, z] = ['x', 'y', 'z'].map(k => { const v = $(k).value.trim(); return /^-?\d+$/.test(v) ? Number(v) : null })
    return x === null || z === null ? null : { x, y, z }
  }

  /** The corner it would have with its middle at a block. */
  const around = ([x, z]) => ({ x: x - Math.floor(ghost.size[0] / 2), y: null, z: z - Math.floor(ghost.size[2] / 2) })

  /** Which layer is shown, counted from 0 at the bottom. Null: all of it. */
  const layer = () => Number($('ghost-layer').value) < ghost.size[1] ? Number($('ghost-layer').value) : null

  /** Keeps up with the plan that's chosen on the page. */
  async function fetchGhost () {
    const { plan } = tools
    if (plan === asking) return
    asking = plan
    const was = ghost
    ghost = null
    if (!plan) return
    const told = await ask('preview', { name: plan.name })
    if (asking !== plan) return
    if (told.error) return toast(told.error, true)
    ghost = told
    if (was?.id === ghost.id) return show()
    close()
    $('ghost-layer').max = ghost.size[1] // first, as the value can't be more
    $('ghost-layer').value = ghost.size[1]
    find()
  }

  /** Goes to where it is, and far enough out to see all of it. */
  function find () {
    if (!ghost || !box.clientWidth) return
    const at = corner()
    const fits = Math.min(box.clientWidth / ghost.size[0], box.clientHeight / ghost.size[2]) * 0.7
    const scale = Math.max(WIDEST, Math.min(view?.scale ?? 4, fits))
    if (at) view = { x: at.x + ghost.size[0] / 2, z: at.z + ghost.size[2] / 2, scale }
    else if (view) view = { ...view, scale }
    if (view) mode = 'free'
    show()
    solid?.aim()
  }

  function placeAt (block) {
    const { x, z } = around(block)
    $('x').value = x
    $('z').value = z
    $('x').dataset.dimension = dimension
    if (guessed !== null && $('y').value.trim() === String(guessed)) $('y').value = ''
    show()
  }

  /** Looks up the land under it, and fills in the height if there's none: as bots choose it, on the ground. */
  async function fetchSite (at) {
    const [w, , d] = ghost.size
    const key = `${ghost.id}/${dimension}/${at.x}/${at.z}`
    // Asked again now and then, as the bots see more of it.
    if (site?.key !== key || Date.now() - site.asked > 10000) {
      const mine = site = { key, asked: Date.now(), ground: site?.key === key ? site.ground : null }
      if (Math.max(w, d) > 1024) return
      try {
        const ground = await (await fetch(`/api/land/ground/${dimension}/${at.x}/${at.z}/${at.x + w - 1}/${at.z + d - 1}`)).json()
        if (site !== mine || ground.error) return
        // A single column comes without a middle.
        mine.ground = { ...ground, mid: ground.mid ?? ground.low }
      } catch { return }
      return show()
    }
    if (site.ground?.seen && $('y').value.trim() === '' && document.activeElement !== $('y')) {
      $('y').value = guessed = site.ground.mid + 1 - ghost.sunk
      show()
    }
  }

  function showGhost (svg) {
    $('ghost').hidden = !ghost
    box.classList.toggle('placing', !!ghost)
    const at = ghost && (corner() || (hover && !drag && around(hover)))
    const img = $('ghost-picture')
    img.hidden = !at
    if (!ghost) return
    const [w, h, d] = ghost.size
    const placed = corner()
    const n = layer()
    put($('ghost-title'), `${ghost.name}: ${w} by ${d} blocks, ${h} high`)
    put($('ghost-shown'), n === null ? (solid ? 'All of it' : 'All of it, from above') : `Layer ${n + 1} of ${h}${placed?.y != null ? `, height ${placed.y + n}` : ''}`)
    const lines = []
    const land = site?.ground
    if (!placed) lines.push('Click the map where its middle should go.')
    else {
      lines.push(placed.y === null ? `It goes from ${placed.x}, ${placed.z} to ${placed.x + w - 1}, ${placed.z + d - 1}. Give a height too.` : `It goes from ${placed.x}, ${placed.y}, ${placed.z} to ${placed.x + w - 1}, ${placed.y + h - 1}, ${placed.z + d - 1}.`)
      if (land?.seen) lines.push(land.low === land.high ? `The land there is at height ${land.low}.` : `The land there is between heights ${land.low} and ${land.high}, mostly around ${land.mid}.`)
      if (land && land.seen < w * d) lines.push(land.seen ? `The bots have seen ${Math.max(1, Math.floor(land.seen / (w * d) * 100))}% of that land so far.` : 'Nobody has seen that land yet.')
      lines.push('Click elsewhere to move it.')
      fetchSite(placed)
    }
    put($('ghost-text'), lines.join(' '))
    // Only greyed out, so that the map under them stays where it is.
    $('ghost-find').disabled = $('ghost-clear').disabled = !placed
    $('ghost-level').disabled = !placed || n === null || !land?.seen
    if (!at) return
    img.classList.toggle('loose', !placed)
    const src = `/plan/${ghost.id}/${n ?? 'all'}.png`
    if (img.getAttribute('src') !== src) img.src = src
    const left = Math.round(X(at.x)), top = Math.round(Y(at.z))
    const width = Math.round(X(at.x + w)) - left, height = Math.round(Y(at.z + d)) - top
    Object.assign(img.style, { left: `${left}px`, top: `${top}px`, width: `${width}px`, height: `${height}px` })
    svg.append(draw('rect', { class: `site${placed ? '' : ' loose'}`, x: left, y: top, width, height }))
  }

  // ---- The 3D view ----

  /** A colour of the page as plain numbers, light or dark as it is now. */
  function ink (name) {
    box.style.outlineColor = `var(--${name})`
    const colour = getComputedStyle(box).outlineColor
    box.style.outlineColor = ''
    return colour
  }

  async function openDeep () {
    if (isOpening) return
    isOpening = true
    try {
      const { openSolid } = await import('/solid.js')
      solid = openSolid(box, ink, (why) => why ? toast(why, true) : readAgain())
    } catch (e) {
      console.warn(e)
      toast('This browser can’t show the 3D view. It needs WebGL, which may be turned off in its settings.', true)
    }
    isOpening = false
    if (solid) { mark(false); close(); box.focus({ preventScroll: true }) }
    show()
  }

  function showDeep (all) {
    box.classList.toggle('deep', !!solid)
    $('in-3d').setAttribute('aria-pressed', !!solid)
    $('see-through').hidden = !solid
    $('full').hidden = !solid || !document.fullscreenEnabled
    for (const id of ['fit', 'follow', 'mark']) $(id).disabled = !!solid
    if (!solid) return
    const at = ghost && corner()
    // Through the ground from the start, if there would be nothing to see otherwise.
    const isUnder = at?.y != null && site?.ground?.seen > 0 && at.y + ghost.size[1] / 2 < site.ground.mid
    $('clear-ground').checked = isClear ?? isUnder
    solid.show({
      dimension,
      focus: { x: Math.floor(view.x), z: Math.floor(view.z), y: all.find(d => d.in === dimension)?.at.y },
      land: landOf === dimension ? land : new Map(),
      isClear: $('clear-ground').checked,
      ghost: ghost && { id: ghost.id, size: ghost.size, at, layer: layer() },
      everyone: all.filter(d => d.in === dimension).map(d => ({ name: d.name, at: d.at, colour: ink(d.round ? 'person' : d.cls.includes('trouble') ? 'bad' : 'accent') }))
    })
  }

  // ---- Everyone on it ----
  function dotsNow () {
    const { state } = tools
    return [
      ...state.people.filter(p => p.at).map(p => ({ name: p.name, at: p.at, in: p.dimension, cls: `${p.bot ? 'stranger' : 'person'}${p.seen ? '' : ' faded'}`, round: !p.bot })),
      ...state.bots.filter(b => b.position).map(b => ({ name: b.name, at: b.position, in: b.dimension, cls: `bot${b.warnings.some(w => w.level === 'bad') ? ' trouble' : ''}`, open: true }))
    ]
  }

  const middle = (dots, k) => dots.reduce((n, d) => n + d.at[k] + 0.5, 0) / dots.length

  /** Where to look, unless it was dragged somewhere. */
  function aim (dots, isAsked) {
    // It holds still while something is being picked.
    if (view && (mode === 'free' || (!isAsked && (picked || ghost || drag || isMarking)))) return
    if (mode === 'follow') {
      const bots = dots.filter(d => d.open)
      const mine = bots.filter(d => tools.picked.has(d.name))
      const with_ = mine.length ? mine : bots.slice(0, 1)
      if (with_.length) view = { x: middle(with_, 'x'), z: middle(with_, 'z'), scale: view?.scale ?? 4 }
      if (view) return
    }
    let edges = dots.map(d => [d.at.x, d.at.z])
    if (!edges.length && landOf === dimension) edges = [...land.keys()].flatMap(k => { const [x, z] = k.split('.').map(Number); return [[x * SQUARE, z * SQUARE], [(x + 1) * SQUARE, (z + 1) * SQUARE]] })
    if (!edges.length) { view = { x: 0, z: 0, scale: 2 }; return }
    // Rounded outwards, so it doesn't slide about with every step.
    const span = (i) => { const v = edges.map(e => e[i]); return [Math.floor((Math.min(...v) - 24) / 16) * 16, Math.ceil((Math.max(...v) + 24) / 16) * 16] }
    const [x0, x1] = span(0), [z0, z1] = span(1)
    const scale = Math.min(box.clientWidth / (x1 - x0), box.clientHeight / (z1 - z0))
    view = { x: (x0 + x1) / 2, z: (z0 + z1) / 2, scale: Math.max(WIDEST, Math.min(scale, 8)) }
  }

  function show (isAsked = false) {
    fetchGhost()
    const { state } = tools
    const width = box.clientWidth, height = box.clientHeight
    if (!state || !width) return
    const all = dotsNow()
    const bots = all.filter(d => d.open)
    const of = asked ?? (bots.find(d => tools.picked.has(d.name)) ?? bots[0])?.in ?? dimension
    if (of !== dimension) { dimension = of; if (picked) close(); fetchLand() }
    for (const b of $('map-dimension').children) b.setAttribute('aria-pressed', Number(b.value) === dimension)
    const dots = all.filter(d => d.in === dimension)
    aim(dots, isAsked)
    showLand()

    const lost = state.people.filter(p => !p.at).map(p => p.name)
    const others = all.filter(d => d.in !== dimension)
    const where = DIMENSIONS.map((name, i) => [name, others.filter(d => d.in === i).map(d => d.name)]).filter(w => w[1].length)
    const notes = [solid ? `Drag to turn, scroll to zoom, and move with W, A, S and D after a click on it, or by dragging with the right button (or two fingers). Full screen, the mouse looks around.${ghost ? ' Click the ground to place the building.' : ' Choose “Build”, “A building” and a plan to see it here.'} Only the top of the land is known, so trees look like pillars and caves don’t show.` : ghost ? 'Squares are bots, circles are players. Drag to move, scroll to zoom. Click to place the building.' : dots.length || land.size ? 'Squares are bots, circles are players. Drag to move, scroll to zoom. Click a spot to send bots there, or press “Mark out land” and drag over some to give them work on it.' : 'Nothing to show yet. The map fills in as the bots get about.']
    if (where.length) notes.push(`${where.map(([name, who]) => `In ${name}: ${both(who)}`).join('. ')}.`)
    if (lost.length) notes.push(`Position not known: ${both(lost)}.`)
    put($('map-note'), notes.join(' '))
    $('follow').setAttribute('aria-pressed', mode === 'follow')
    $('fit').setAttribute('aria-pressed', mode === 'all')

    const svg = draw('svg', { role: 'img', 'aria-label': `Map. ${dots.map(d => `${d.name} at ${d.at.x}, ${d.at.z}`).join('; ')}` })
    const step = [5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 1e5, 1e6].find(s => s * view.scale >= 90) || 1e7
    const [x0, z0] = blockAt(0, 0), [x1, z1] = blockAt(width, height)
    for (let x = Math.ceil(x0 / step) * step; x <= x1; x += step) svg.append(draw('line', { class: 'grid', x1: X(x), x2: X(x), y1: 0, y2: height }), draw('text', { class: 'scale', x: X(x) + 4, y: height - 6 }, `X ${x}`))
    for (let z = Math.ceil(z0 / step) * step; z <= z1; z += step) svg.append(draw('line', { class: 'grid', y1: Y(z), y2: Y(z), x1: 0, x2: width }), draw('text', { class: 'scale', x: 4, y: Y(z) - 4 }, `Z ${z}`))
    showDeep(all)
    if (picked) {
      const at = [X(picked.x[0]), Y(picked.z[0])]
      const size = [(picked.x[1] - picked.x[0] + 1) * view.scale, (picked.z[1] - picked.z[0] + 1) * view.scale]
      if (picked.is === 'land') svg.append(draw('rect', { class: 'marked', x: at[0], y: at[1], width: size[0], height: size[1] }))
      else svg.append(draw('circle', { class: 'marked', cx: at[0] + size[0] / 2, cy: at[1] + size[1] / 2, r: Math.max(8, size[0]) }))
    }
    showGhost(svg)
    showDots(svg, dots, width, height)
    $('marks').replaceChildren(svg)
    showCard()
  }

  function showDots (svg, dots, width, height) {
    // Names go beside their dot, or on the nearest free line when it's crowded.
    const at = (d) => [X(d.at.x + 0.5), Y(d.at.z + 0.5)]
    const used = dots.map(d => { const [x, y] = at(d); return { l: x - 6, r: x + 6, t: y - 6, b: y + 6 } })
    for (const d of [...dots].sort((a, b) => a.at.z - b.at.z || a.name.localeCompare(b.name))) {
      const [px, py] = at(d)
      if (px < -20 || py < -20 || px > width + 20 || py > height + 20) continue
      const g = draw('g', { class: d.cls })
      const wide = d.name.length * 7.6 + 4
      let spot = null
      for (let n = 0; n < 24 && !spot; n++) {
        const dy = (n % 2 ? 1 : -1) * Math.ceil(n / 2) * 16
        for (const left of [false, true]) {
          const l = left ? px - 12 - wide : px + 12
          const s = { l, r: l + wide, t: py + dy - 8, b: py + dy + 8 }
          if (s.t < 0 || s.b > height - 16 || s.l < 0 || s.r > width) continue
          if (!used.some(u => u.l < s.r && u.r > s.l && u.t < s.b && u.b > s.t)) { spot = { ...s, dy, left }; break }
        }
      }
      if (spot) {
        used.push(spot)
        if (spot.dy) g.append(draw('line', { class: 'lead', x1: px, y1: py, x2: spot.left ? spot.r - 2 : spot.l - 2, y2: py + spot.dy }))
        g.append(draw('text', { x: spot.l, y: py + spot.dy + 5 }, d.name))
      }
      g.append(d.round ? draw('circle', { cx: px, cy: py, r: 6 }) : draw('rect', { x: px - 5.5, y: py - 5.5, width: 11, height: 11, rx: 1 }))
      g.append(draw('title', {}, `${d.name}: ${d.at.x}, ${d.at.y}, ${d.at.z}`))
      if (d.open) g.dataset.bot = d.name
      svg.append(g)
    }
  }

  // ---- What was picked, and what to do there ----

  /** The ticked bots, or the only one there is. Those in another dimension can't go there. */
  function crew () {
    const here = tools.state.bots.filter(b => b.position)
    const ticked = here.filter(b => tools.picked.has(b.name))
    const all = ticked.length ? ticked : here.length === 1 ? here : []
    return { bots: all.filter(b => b.dimension === dimension).map(b => b.name), away: all.filter(b => b.dimension !== dimension).map(b => b.name) }
  }

  const work = () => $('spot').elements.work.value
  const across = (pair) => pair[1] - pair[0] + 1

  async function pick (is, x, z) {
    const sorted = (a) => [...a].sort((m, n) => m - n)
    const mine = picked = { is, x: sorted(x), z: sorted(z), ground: null }
    show()
    const [w, d] = [across(mine.x), across(mine.z)]
    if (Math.max(w, d) > 1024) return
    try {
      const ground = await (await fetch(`/api/land/ground/${dimension}/${mine.x[0]}/${mine.z[0]}/${mine.x[1]}/${mine.z[1]}`)).json()
      if (picked !== mine) return
      mine.ground = ground
      if (is === 'land' && ground.seen) {
        // Down to the lowest ground there is.
        $('spot-low').value = Math.min(ground.low + 1, ground.high)
        $('spot-high').value = ground.high
      }
      show()
    } catch {}
  }

  function close () { picked = null; $('spot').hidden = true }

  function showCard () {
    const card = $('spot')
    card.hidden = !picked || drag?.isLand === true
    if (card.hidden) return
    const { x, z, ground, is } = picked
    const isLand = is === 'land'
    // Beside what was picked, not over it.
    card.classList.toggle('left', X((x[0] + x[1]) / 2) > box.clientWidth / 2)
    const name = ground?.name && ground.name[0].toUpperCase() + ground.name.slice(1)
    put($('spot-title'), isLand ? `${across(x)} by ${across(z)} blocks` : name ? `${name} at ${x[0]}, ${ground.high}, ${z[0]}` : `${x[0]}, ${z[0]}`)
    $('spot-work').hidden = !isLand
    $('spot-heights').hidden = !isLand || work() !== 'clear'
    const { bots, away } = crew()
    const lines = []
    let isFine = bots.length > 0
    if (isLand) {
      lines.push(WORK[work()].hint)
      const { most } = WORK[work()]
      if (Math.max(across(x), across(z)) > most) { lines.push(`That’s too big for this: a side can be up to ${most} blocks.`); isFine = false }
      if (ground && ground.seen < across(x) * across(z)) lines.push(ground.seen ? 'Not all of it has been seen yet.' : 'Nobody has seen it yet.')
      if (bots.length > 1) lines.push('They share it between them.')
    } else if (ground && !ground.seen) lines.push('Nobody has seen this spot yet.')
    put($('spot-hint'), lines.join(' '))
    const far = away.length ? ` ${both(away)} ${away.length > 1 ? 'are' : 'is'} in another dimension.` : ''
    put($('spot-who'), (bots.length ? `For ${both(bots)}.` : away.length ? '' : 'Tick one or more bots above first.') + far)
    put($('spot-now'), isLand ? 'Start now' : 'Go here')
    $('spot-now').disabled = $('spot-later').disabled = $('spot-times').disabled = !isFine
  }

  function submit (when) {
    if (!picked) return
    const { bots } = crew()
    const { x, z, ground, is } = picked
    let job = { type: 'goto', x: x[0], y: ground?.feet ?? '', z: z[0] }
    if (is === 'land') {
      job = { type: 'area', work: work(), land: { x, z } }
      if (work() === 'clear') {
        job.land.y = [$('spot-low'), $('spot-high')].map(i => i.value.trim() === '' ? NaN : Number(i.value))
        if (!job.land.y.every(Number.isInteger)) return toast('Give both heights as whole numbers.', true)
      }
    }
    const done = () => { close(); show() }
    if (when === 'schedule') return openTiming({ bots, job, dimension, done })
    order('job', { bots, job, when }, when === 'now' ? `${both(bots)}: job given.` : `Added to the queue of ${both(bots)}.`).then(ok => { if (ok) done() })
  }
  $('spot').onsubmit = (e) => { e.preventDefault(); submit('now') }
  $('spot-later').onclick = () => submit('queue')
  $('spot-times').onclick = () => submit('schedule')
  $('spot-close').onclick = () => { close(); show() }
  $('spot').onchange = showCard

  // ---- Moving about ----
  const held = new Map() // fingers or the mouse on the map
  let drag = null
  let pressed = null // where the 3D view was pressed
  let frame = 0
  const soon = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; show() }) }
  const spotOf = (e) => { const r = box.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top] }

  /** Closer or further out, with what's at a point staying there. */
  function zoomBy (by, px = box.clientWidth / 2, py = box.clientHeight / 2) {
    if (solid) return solid.zoom(by)
    if (!view) return
    const scale = Math.max(WIDEST, Math.min(CLOSEST, view.scale * by))
    if (mode === 'follow') view.scale = scale
    else {
      const dx = px - box.clientWidth / 2, dy = py - box.clientHeight / 2
      view = { x: view.x + dx / view.scale - dx / scale, z: view.z + dy / view.scale - dy / scale, scale }
      mode = 'free'
    }
    soon()
  }
  function mark (on) {
    isMarking = on
    $('mark').setAttribute('aria-pressed', on)
    box.classList.toggle('marking', on)
  }

  box.addEventListener('pointerdown', (e) => {
    if (!view || e.button || e.target.closest('#spot, #zoom')) return
    const at = spotOf(e)
    if (solid) { pressed = at; return }
    held.set(e.pointerId, at)
    box.setPointerCapture(e.pointerId)
    if (held.size > 1) { drag = null; return }
    drag = { at, from: { ...view }, first: blockAt(...at), isLand: isMarking || e.shiftKey, bot: e.target.closest('[data-bot]')?.dataset.bot, moved: false }
  })
  box.addEventListener('pointermove', (e) => {
    if (solid) return
    if (!held.has(e.pointerId)) {
      if (!ghost || e.pointerType === 'touch' || corner()) return
      hover = e.target.closest('#spot, #zoom') ? null : blockAt(...spotOf(e))
      return soon()
    }
    const at = spotOf(e)
    if (held.size === 2) { // a pinch
      const other = [...held].find(([id]) => id !== e.pointerId)[1]
      const apart = (a) => Math.hypot(a[0] - other[0], a[1] - other[1])
      const was = held.get(e.pointerId)
      held.set(e.pointerId, at)
      if (apart(was) > 10) zoomBy(apart(at) / apart(was), (at[0] + other[0]) / 2, (at[1] + other[1]) / 2)
      return
    }
    held.set(e.pointerId, at)
    if (!drag) return
    const [dx, dy] = [at[0] - drag.at[0], at[1] - drag.at[1]]
    if (!drag.moved && Math.hypot(dx, dy) < 5) return
    drag.moved = true
    if (drag.isLand) {
      const last = blockAt(...at)
      const sorted = (i) => [drag.first[i], last[i]].sort((a, b) => a - b)
      picked = { is: 'land', x: sorted(0), z: sorted(1), ground: null }
    } else {
      mode = 'free'
      view = { ...view, x: drag.from.x - dx / view.scale, z: drag.from.z - dy / view.scale }
    }
    soon()
  })
  const release = (e) => {
    if (solid) {
      const [from, at] = [pressed, spotOf(e)]
      pressed = null
      if (!from || !ghost || e.button || e.type === 'pointercancel' || Math.hypot(at[0] - from[0], at[1] - from[1]) > 5) return
      const column = solid.columnAt(...at)
      if (column) placeAt(column)
      return
    }
    if (!held.delete(e.pointerId) || !drag) return
    const { moved, isLand, bot, first } = drag
    drag = null
    if (e.type === 'pointercancel') return
    if (moved && isLand) {
      mark(false)
      pick('land', picked.x, picked.z)
    } else if (!moved && bot) openBot(bot)
    else if (!moved && ghost && !isLand) placeAt(first)
    else if (!moved) pick('spot', [first[0], first[0]], [first[1], first[1]])
  }
  box.addEventListener('pointerup', release)
  box.addEventListener('pointercancel', release)
  box.addEventListener('wheel', (e) => {
    if (solid || e.target.closest('#spot')) return
    e.preventDefault()
    zoomBy(Math.exp(-Math.sign(e.deltaY) * Math.min(Math.abs(e.deltaY), 120) / 400), ...spotOf(e))
  }, { passive: false })
  box.addEventListener('keydown', (e) => {
    if (e.target !== box || !view) return
    const way = !solid && { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key]
    if (way) { mode = 'free'; view = { ...view, x: view.x + way[0] * 60 / view.scale, z: view.z + way[1] * 60 / view.scale } }
    else if (e.key === '+' || e.key === '=') zoomBy(1.4)
    else if (e.key === '-') zoomBy(1 / 1.4)
    else if (e.key === 'Escape') { mark(false); close() }
    else return
    e.preventDefault()
    soon()
  })

  box.addEventListener('pointerleave', () => { if (hover) { hover = null; soon() } })
  $('job').addEventListener('input', soon)
  $('job').addEventListener('change', soon)
  $('ghost-layer').oninput = soon
  // The console lets go of a plan after a while, and then has to read it again.
  let failed = 0
  $('ghost-picture').onerror = () => {
    $('ghost-picture').removeAttribute('src')
    readAgain()
  }
  function readAgain () {
    if (Date.now() - failed < 10000) return
    failed = Date.now()
    asking = null
    soon()
  }
  $('in-3d').onclick = () => {
    if (!solid) return openDeep()
    solid.close()
    solid = null
    show()
  }
  $('full').onclick = () => solid?.fly()
  $('clear-ground').onchange = () => { isClear = $('clear-ground').checked; show() }
  $('ghost-find').onclick = find
  for (const k of ['x', 'z']) $(k).addEventListener('input', () => { delete $('x').dataset.dimension })
  $('ghost-clear').onclick = () => { for (const k of ['x', 'y', 'z']) $(k).value = ''; delete $('x').dataset.dimension; hover = guessed = null; show() }
  $('ghost-level').onclick = () => { $('y').value = site.ground.mid - layer(); show() }

  $('closer').onclick = () => zoomBy(1.6)
  $('wider').onclick = () => zoomBy(1 / 1.6)
  $('fit').onclick = () => { mode = 'all'; show(true) }
  $('follow').onclick = () => { mode = 'follow'; if (view) view.scale = Math.max(view.scale, 3); show(true) }
  $('mark').onclick = () => mark(!isMarking)
  for (const b of $('map-dimension').children) b.onclick = () => { asked = Number(b.value); if (mode === 'free') mode = 'all'; show(true) }
  $('map-wipe').onclick = () => toast('Wipe all the land on this map, in every dimension? What the bots see now comes back, the rest has to be seen again.', false, {
    text: 'Wipe it',
    run: () => order('wipe-map', {}, 'The map is wiped.').then(fetchLand)
  })
  new ResizeObserver(() => show()).observe(box)
  fetchLand()
  setInterval(fetchLand, 2000)
  return show
}
