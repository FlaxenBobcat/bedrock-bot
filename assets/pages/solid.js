// The console's 3D view: the land the bots have seen, and on it the building that's about to be placed. map.js opens it and
// tells it what to show. It counts from a corner of the land rather than from the middle of the world, as far from there the
// browser's numbers are too coarse.
import * as THREE from '/three.js?v=0.188.0'

const UNSEEN = -32768
const MOST = 512 // columns of land each way. Of more land than that only every second, third... column is shown
const MARGIN = 48 // blocks of land around the building
const FACE = 16 // bytes for each rectangle of the building
// How light each side of a block is: down, up, north, south, west, east.
const LIGHT = [0.5, 1, 0.8, 0.8, 0.64, 0.64]

/** Collects rectangles, and makes them one shape. */
class Shape {
  constructor (most) {
    this.at = new Float32Array(most * 12)
    this.colour = new Uint8Array(most * 12)
    this.count = 0
  }

  /** One with a corner at x, y, z that's w by h big, and faces a side. `r`, `g`, `b`: from 0 to 255. */
  add (side, x, y, z, w, h, r, g, b) {
    if ((this.count + 1) * 12 > this.at.length) {
      const [at, colour] = [new Float32Array(this.at.length * 2), new Uint8Array(this.at.length * 2)]
      at.set(this.at); colour.set(this.colour)
      Object.assign(this, { at, colour })
    }
    const { at, colour } = this
    let i = this.count++ * 12
    for (let n = 0; n < 4; n++, i += 3) {
      // Round it one way or the other, so that its front is outside.
      const far = (side === 1 || side === 2 || side === 5) ? n === 2 || n === 3 : n === 1 || n === 2
      const up = (side === 1 || side === 2 || side === 5) ? n === 1 || n === 2 : n === 2 || n === 3
      const [u, v] = [far ? w : 0, up ? h : 0]
      at[i] = x + (side < 4 ? u : side === 5 ? 1 : 0)
      at[i + 1] = y + (side < 2 ? (side === 1 ? 1 : 0) : v)
      at[i + 2] = z + (side < 2 ? v : side < 4 ? (side === 3 ? 1 : 0) : u)
      colour[i] = r * LIGHT[side]
      colour[i + 1] = g * LIGHT[side]
      colour[i + 2] = b * LIGHT[side]
    }
  }

  geometry () {
    const g = new THREE.BufferGeometry()
    g.setAttribute('position', new THREE.BufferAttribute(this.at.slice(0, this.count * 12), 3))
    g.setAttribute('color', new THREE.BufferAttribute(this.colour.slice(0, this.count * 12), 3, true))
    const index = new Uint32Array(this.count * 6)
    for (let q = 0; q < this.count; q++) index.set([q * 4, q * 4 + 1, q * 4 + 2, q * 4, q * 4 + 2, q * 4 + 3], q * 6)
    g.setIndex(new THREE.BufferAttribute(index, 1))
    return g
  }
}

/** The building, from the rectangles the console sends. */
function buildingOf (bytes) {
  const data = new DataView(bytes)
  const shape = new Shape(bytes.byteLength / FACE || 1)
  for (let i = 0; i < bytes.byteLength; i += FACE) {
    const n = (k) => data.getUint16(i + k * 2, true)
    shape.add(data.getUint8(i + 10), n(0), n(1), n(2), n(3), n(4), data.getUint8(i + 11), data.getUint8(i + 12), data.getUint8(i + 13))
  }
  return shape.geometry()
}

/** The land: a flat top on each column, and walls down to its lower neighbours. At its edge they go down to the lowest. */
function landOf ({ wide, deep, step }, height, colours) {
  const shape = new Shape(wide * deep * 2)
  let base = Infinity
  for (const h of height) if (h !== UNSEEN && h < base) base = h
  const near = [[2, 0, -1], [3, 0, 1], [4, -1, 0], [5, 1, 0]]
  for (let z = 0; z < deep; z++) {
    let from = 0
    for (let x = 0; x < wide; x++) {
      const i = z * wide + x
      const h = height[i]
      const [r, g, b] = [colours[i * 3], colours[i * 3 + 1], colours[i * 3 + 2]]
      const next = x + 1 < wide ? i + 1 : -1
      const isSame = next > 0 && height[next] === h && colours[next * 3] === r && colours[next * 3 + 1] === g && colours[next * 3 + 2] === b
      if (!isSame) {
        if (h !== UNSEEN) shape.add(1, from * step, h, z * step, (x + 1 - from) * step, step, r, g, b)
        from = x + 1
      }
      if (h === UNSEEN) continue
      for (const [side, dx, dz] of near) {
        const [nx, nz] = [x + dx, z + dz]
        const there = nx < 0 || nz < 0 || nx >= wide || nz >= deep ? UNSEEN : height[nz * wide + nx]
        const low = there === UNSEEN ? base - 1 : there
        // A wall stands on the far edge of its column, however wide that is.
        const shift = side === 3 || side === 5 ? step - 1 : 0
        if (low < h) shape.add(side, x * step + (side === 5 ? shift : 0), low + 1, z * step + (side === 3 ? shift : 0), step, h - low, r, g, b)
      }
    }
  }
  return shape.geometry()
}

/** Shows the 3D view in a box. `ink`: gives a colour of the page by its name. `told`: gets a line of text when something can't
 * be shown, or null if the plan has to be read again. */
export function openSolid (box, ink, told) {
  THREE.ColorManagement.enabled = false // the colours are fine as they are
  const renderer = new THREE.WebGLRenderer({ antialias: true })
  renderer.outputColorSpace = THREE.LinearSRGBColorSpace
  renderer.localClippingEnabled = true
  renderer.setClearColor(ink('sky'))
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2))
  renderer.domElement.className = 'solid'
  box.prepend(renderer.domElement)
  const scene = new THREE.Scene()
  const camera = new THREE.PerspectiveCamera(50, 1, 1, 8000)
  const controls = new THREE.OrbitControls(camera, renderer.domElement)
  controls.maxPolarAngle = Math.PI
  controls.maxDistance = 4000
  controls.zoomToCursor = true
  controls.listenToKeyEvents(box)

  // Each is drawn twice, first only how far off it is and then its colours. That way one looks through to what's behind it,
  // and not to its own far side.
  const twice = (more) => [new THREE.MeshBasicMaterial({ transparent: true, colorWrite: false, ...more }), new THREE.MeshBasicMaterial({ transparent: true, vertexColors: true, ...more })]
  const cut = new THREE.Plane(new THREE.Vector3(0, -1, 0), Infinity)
  const ofGhost = { side: THREE.DoubleSide, clippingPlanes: [cut], polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -2 }
  const materials = { land: twice({}), ghost: twice(ofGhost) }
  const pair = ([first, second]) => [first, second].map(m => { const mesh = new THREE.Mesh(new THREE.BufferGeometry(), m); mesh.visible = false; scene.add(mesh); return mesh })
  const land = pair(materials.land)
  const ghost = pair(materials.ghost)
  // The layer it's cut off at, as the picture the map has of it.
  const lid = new THREE.Mesh(new THREE.BufferGeometry(), new THREE.MeshBasicMaterial({ transparent: true, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -4 }))
  // Its edges, in view even when it's all underground.
  const edges = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: ink('accent'), transparent: true, depthTest: false }))
  lid.visible = edges.visible = false
  scene.add(lid, edges)
  const loader = new THREE.TextureLoader()

  let region = null // { key, x, z: its corner, wide, deep: in columns, step } of the land that's shown or on its way
  let heights = null
  let isAsking = false
  let shown = {} // which building and which lid
  let last = null // what we were told to show
  let isAimed = false
  let isClosed = false
  let frame = 0
  const draw = () => { if (!frame && !isClosed) frame = requestAnimationFrame(() => { frame = 0; renderer.render(scene, camera) }) }
  controls.addEventListener('change', draw)

  function resize () {
    const [w, h] = [box.clientWidth, box.clientHeight]
    if (!w || !h) return
    renderer.setSize(w, h)
    camera.aspect = w / h
    camera.updateProjectionMatrix()
    for (const s of dots.values()) sizeOf(s)
    draw()
  }

  // ---- The land ----

  /** Which land to show: that around the building, or around the middle of the map. */
  function wantedRegion ({ dimension, focus, ghost: g }) {
    const at = g?.at
    const [x0, z0, x1, z1] = at ? [at.x - MARGIN, at.z - MARGIN, at.x + g.size[0] + MARGIN, at.z + g.size[2] + MARGIN] : [focus.x - 128, focus.z - 128, focus.x + 128, focus.z + 128]
    // It stays as it is while the building only moves a little.
    if (region && region.dimension === dimension && region.isForGhost === !!at) {
      const [w, d] = [region.wide * region.step, region.deep * region.step]
      const spare = at ? MARGIN - 16 : 64
      if (x0 + spare >= region.x && z0 + spare >= region.z && x1 - spare <= region.x + w && z1 - spare <= region.z + d && w <= (x1 - x0) * 2 && d <= (z1 - z0) * 2) return region
    }
    const step = Math.ceil(Math.max(x1 - x0, z1 - z0) / MOST)
    const down = (n) => Math.floor(n / 16) * 16
    const [x, z] = [down(x0), down(z0)]
    return { dimension, isForGhost: !!at, x, z, step, wide: Math.ceil((x1 - x) / step), deep: Math.ceil((z1 - z) / step), changed: null }
  }

  async function fetchLand () {
    if (isAsking || isClosed) return
    const to = wantedRegion(last)
    // What the bots see changes all the time, so it's only drawn anew now and then.
    if (to === region && (region.changed === last.changed || Date.now() - region.at < 5000)) return
    isAsking = true
    const next = { ...to, changed: last.changed, at: Date.now() }
    try {
      const r = await fetch(`/relief/${to.dimension}/${to.x}/${to.z}/${to.wide}/${to.deep}/${to.step}`)
      if (!r.ok || isClosed) return
      const bytes = new Uint8Array(await r.arrayBuffer())
      const n = to.wide * to.deep
      const [height, colours] = [new Int16Array(n), new Uint8Array(n * 3)]
      for (let i = 0; i < n; i++) {
        height[i] = bytes[i * 5] | bytes[i * 5 + 1] << 8
        colours.set(bytes.subarray(i * 5 + 2, i * 5 + 5), i * 3)
      }
      // The view stays put although we count from another corner.
      if (region) {
        const by = new THREE.Vector3(region.x - next.x, 0, region.z - next.z)
        camera.position.add(by)
        controls.target.add(by)
      }
      const geometry = landOf(next, height, colours)
      land[0].geometry.dispose()
      for (const mesh of land) { mesh.geometry = geometry; mesh.visible = true }
      heights = height
      region = next
    } catch {} finally { isAsking = false }
    if (last) show(last)
  }

  const heightAt = (x, z) => {
    if (!region || !heights) return UNSEEN
    const [i, j] = [Math.floor(x / region.step), Math.floor(z / region.step)]
    return i < 0 || j < 0 || i >= region.wide || j >= region.deep ? UNSEEN : heights[j * region.wide + i]
  }

  // ---- The building ----
  async function fetchGhost (g) {
    if (shown.ghost === g.id) return
    shown.ghost = g.id
    for (const mesh of ghost) mesh.visible = false
    try {
      const r = await fetch(`/faces/${g.id}`)
      if (shown.ghost !== g.id || isClosed) return
      if (!r.ok) {
        const { error } = await r.json()
        // Not found: the console has let go of the plan, and the map has it read again.
        if (r.status === 404) { shown.ghost = null; return told(null) }
        return told(error)
      }
      const geometry = buildingOf(await r.arrayBuffer())
      if (shown.ghost !== g.id) return geometry.dispose()
      ghost[0].geometry.dispose()
      for (const mesh of ghost) mesh.geometry = geometry
      shown.isReady = g.id
      const [w, h, d] = g.size
      const corners = [[0, 0, 0], [w, 0, 0], [w, 0, d], [0, 0, d], [0, h, 0], [w, h, 0], [w, h, d], [0, h, d]]
      const lines = [0, 1, 1, 2, 2, 3, 3, 0, 4, 5, 5, 6, 6, 7, 7, 4, 0, 4, 1, 5, 2, 6, 3, 7].flatMap(i => corners[i])
      edges.geometry.dispose()
      edges.geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.BufferAttribute(new Float32Array(lines), 3))
      lid.geometry.dispose()
      lid.geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.BufferAttribute(new Float32Array([0, 0, 0, w, 0, 0, w, 0, d, 0, 0, d]), 3))
        .setAttribute('uv', new THREE.BufferAttribute(new Float32Array([0, 1, 1, 1, 1, 0, 0, 0]), 2)).setIndex([0, 1, 2, 0, 2, 3])
      show(last)
    } catch { shown.ghost = null }
  }

  function showLid (g) {
    const src = g.layer === null ? null : `/plan/${g.id}/${g.layer}.png`
    if (shown.lid === src) return
    shown.lid = src
    if (!src) { lid.visible = false; return }
    loader.load(src, (picture) => {
      if (shown.lid !== src || isClosed) return picture.dispose()
      picture.magFilter = THREE.NearestFilter
      picture.minFilter = THREE.NearestFilter
      picture.generateMipmaps = false
      lid.material.map?.dispose()
      lid.material.map = picture
      lid.material.needsUpdate = true
      shown.lidReady = src
      show(last)
    }, undefined, () => { if (shown.lid === src) shown.lid = null })
  }

  function showGhost (g) {
    const at = g?.at?.y != null ? g.at : null
    const isReady = !!at && shown.isReady === g.id && !!region
    for (const mesh of ghost) mesh.visible = isReady
    edges.visible = isReady
    lid.visible = isReady && g.layer !== null && shown.lidReady === shown.lid && !!shown.lid
    if (!g) return
    fetchGhost(g)
    showLid(g)
    if (!isReady) return
    const [x, z] = [at.x - region.x, at.z - region.z]
    for (const thing of [...ghost, edges]) thing.position.set(x, at.y, z)
    const top = at.y + (g.layer === null ? g.size[1] : g.layer + 1)
    lid.position.set(x, top, z)
    cut.constant = top + (g.layer === null ? 1 : 0)
  }

  // ---- Everyone ----
  const dots = new Map()
  function dotOf (name, colour) {
    const canvas = document.createElement('canvas')
    const pen = canvas.getContext('2d')
    const font = '600 26px "Segoe UI", system-ui, sans-serif'
    pen.font = font
    const text = Math.ceil(pen.measureText(name).width)
    canvas.width = 2 * (text + 24) // with room on the left too, so that its middle is the square
    canvas.height = 36
    const middle = canvas.width / 2
    pen.font = font
    pen.textBaseline = 'middle'
    pen.lineWidth = 6
    pen.lineJoin = 'round'
    pen.strokeStyle = ink('bg')
    pen.strokeText(name, middle + 18, 18)
    pen.fillStyle = ink('text')
    pen.fillText(name, middle + 18, 18)
    pen.strokeRect(middle - 11, 7, 22, 22)
    pen.fillStyle = colour
    pen.fillRect(middle - 11, 7, 22, 22)
    const map = new THREE.CanvasTexture(canvas)
    map.generateMipmaps = false
    map.minFilter = THREE.NearestFilter
    const s = new THREE.Sprite(new THREE.SpriteMaterial({ map, transparent: true, depthTest: false, sizeAttenuation: false }))
    s.userData = { wide: canvas.width / 2, high: canvas.height / 2 }
    s.renderOrder = 20
    sizeOf(s)
    scene.add(s)
    return s
  }
  // As big as its picture, however far off it is.
  function sizeOf (s) {
    const pixel = 2 * Math.tan(camera.fov * Math.PI / 360) / (box.clientHeight || 480)
    s.scale.set(s.userData.wide * pixel, s.userData.high * pixel, 1)
  }
  function drop (key) {
    const s = dots.get(key)
    s.material.map.dispose()
    s.material.dispose()
    scene.remove(s)
    dots.delete(key)
  }
  function showDots (everyone) {
    const here = new Map(everyone.map(d => [`${d.name}/${d.colour}`, d]))
    for (const key of [...dots.keys()]) if (!here.has(key)) drop(key)
    for (const [key, d] of here) {
      if (!dots.has(key)) dots.set(key, dotOf(d.name, d.colour))
      dots.get(key).position.set(d.at.x + 0.5 - region.x, d.at.y + 1, d.at.z + 0.5 - region.z)
    }
  }

  // ---- All of it ----

  /** `what`: { dimension, focus: { x, z }, changed, everyone, isClear: whether to see through the ground, ghost: null or
   * { id, size, at: null or { x, y, z }, layer } }. */
  function show (what) {
    last = what
    fetchLand()
    if (!region) return
    const { isClear } = what
    materials.land.forEach((m, i) => { m.opacity = isClear && i ? 0.35 : 1 })
    materials.ghost.forEach((m, i) => { m.opacity = isClear || !i ? 1 : 0.72 })
    lid.material.opacity = isClear ? 1 : 0.85
    // What one looks through has to come last.
    land.forEach((mesh, i) => { mesh.renderOrder = (isClear ? 10 : 0) + i })
    ghost.forEach((mesh, i) => { mesh.renderOrder = 5 + i })
    lid.renderOrder = 7
    edges.renderOrder = 15
    showGhost(what.ghost)
    showDots(what.everyone)
    if (!isAimed) aim()
    draw()
  }

  /** Looks at the building from the south east and above, or at the middle of the land. */
  function aim () {
    if (!region || !last) return
    isAimed = true
    const g = last.ghost
    const at = g?.at
    const [w, h, d] = at ? g.size : [96, 8, 96]
    const [x, z] = at ? [at.x - region.x + w / 2, at.z - region.z + d / 2] : [last.focus.x - region.x, last.focus.z - region.z]
    const ground = heightAt(x, z)
    const y = at?.y != null ? at.y + h / 2 : ground === UNSEEN ? 64 : ground
    const far = Math.max(24, Math.hypot(w, h, d) * 1.05)
    controls.target.set(x, y, z)
    camera.position.set(x + far * 0.45, y + far * 0.62, z + far * 0.65)
    controls.update()
    draw()
  }

  /** The column of land that's seen at a point of the box. Null: there's none. */
  function columnAt (px, py) {
    const ray = new THREE.Vector3(px / box.clientWidth * 2 - 1, 1 - py / box.clientHeight * 2, 0.5).unproject(camera).sub(camera.position).normalize()
    const p = camera.position.clone()
    for (let i = 0; i < 16000 && region; i++, p.addScaledVector(ray, 0.5)) {
      const h = heightAt(p.x, p.z)
      if (h !== UNSEEN && p.y <= h + 1) return [Math.floor(p.x + region.x), Math.floor(p.z + region.z)]
      if (p.y < -80 && ray.y < 0) return null
    }
    return null
  }

  function zoom (by) {
    camera.position.sub(controls.target).divideScalar(by).add(controls.target)
    controls.update()
    draw()
  }

  function close () {
    isClosed = true
    cancelAnimationFrame(frame)
    watcher.disconnect()
    controls.dispose()
    for (const key of [...dots.keys()]) drop(key)
    for (const mesh of [land[0], ghost[0], lid, edges]) mesh.geometry.dispose()
    lid.material.map?.dispose()
    renderer.dispose()
    renderer.domElement.remove()
  }

  const watcher = new ResizeObserver(resize)
  watcher.observe(box)
  resize()
  return { show, aim, columnAt, zoom, close }
}
