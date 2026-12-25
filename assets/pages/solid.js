// The console's 3D view: the land the bots have seen, and on it the building that's about to be placed. map.js opens it and
// tells it what to show. The land comes in tiles, the nearest first. Everything counts from a place nearby rather than from the
// middle of the world, as far from there the browser's numbers are too coarse.
import * as THREE from '/three.js?v=0.188.0'

const UNSEEN = -32768
const TILE = 64 // blocks along the side of a tile, which is 4 chunks
const FAR = 512 // how far off land is shown: 32 chunks
const FARTHEST = 1536 // the same around a building that's wider than that
const SQUARE = 256 // the map says for squares of this many blocks when they last changed
const AT_ONCE = 6 // tiles asked for at the same time
const FRESH = 5000 // a tile stays as it is for so long, though the bots see something new in it all the time
const PACE = [4, 200] // the slowest and the fastest one can fly, in blocks a second
const FACE = 16 // bytes for each rectangle of the building
// How light each side of a block is: down, up, north, south, west, east.
const LIGHT = [0.5, 1, 0.8, 0.8, 0.64, 0.64]

/** Collects rectangles, and makes them one shape. */
class Shape {
  constructor (most) {
    this.at = new Int16Array(most * 16)
    this.colour = new Uint8Array(most * 16)
    this.count = 0
  }

  /** One with a corner at x, y, z that's w by h big, and faces a side. `r`, `g`, `b`: from 0 to 255. */
  add (side, x, y, z, w, h, r, g, b) {
    if ((this.count + 1) * 16 > this.at.length) {
      const [at, colour] = [new Int16Array(this.at.length * 2), new Uint8Array(this.at.length * 2)]
      at.set(this.at); colour.set(this.colour)
      Object.assign(this, { at, colour })
    }
    const { at, colour } = this
    let i = this.count++ * 16 // three numbers for each corner and one to spare, as graphics cards like it
    for (let n = 0; n < 4; n++, i += 4) {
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
      colour[i + 3] = 255 // the fourth of a colour is how solid it is
    }
  }

  geometry () {
    const g = new THREE.BufferGeometry()
    g.setAttribute('position', new THREE.BufferAttribute(this.at.slice(0, this.count * 16), 4))
    g.setAttribute('color', new THREE.BufferAttribute(this.colour.slice(0, this.count * 16), 4, true))
    g.setIndex(new THREE.BufferAttribute(cornersOf(this.count), 1))
    return g
  }
}

let corners = new Uint32Array(0)
/** Two triangles for each rectangle. */
function cornersOf (count) {
  if (corners.length < count * 6) {
    corners = new Uint32Array(Math.max(count, 16384) * 6)
    for (let q = 0; q * 6 < corners.length; q++) corners.set([q * 4, q * 4 + 1, q * 4 + 2, q * 4, q * 4 + 2, q * 4 + 3], q * 6)
  }
  return corners.subarray(0, count * 6)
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

/** A tile of land: a flat top on each column, and walls down to its lower neighbours. `bytes` has a column more on every side
 * than the tile. */
function landOf (bytes, step) {
  const wide = TILE / step
  const row = wide + 2
  const height = new Int16Array(row * row)
  let base = Infinity
  for (let i = 0; i < height.length; i++) {
    height[i] = bytes[i * 5] | bytes[i * 5 + 1] << 8
    if (height[i] !== UNSEEN && height[i] < base) base = height[i]
  }
  const shape = new Shape(wide * wide * 2)
  const near = [[2, 0, -1], [3, 0, 1], [4, -1, 0], [5, 1, 0]]
  for (let z = 0; z < wide; z++) {
    let from = 0
    for (let x = 0; x < wide; x++) {
      const i = (z + 1) * row + x + 1
      const h = height[i]
      const [r, g, b] = [bytes[i * 5 + 2], bytes[i * 5 + 3], bytes[i * 5 + 4]]
      const next = i + 1
      const isSame = x + 1 < wide && height[next] === h && bytes[next * 5 + 2] === r && bytes[next * 5 + 3] === g && bytes[next * 5 + 4] === b
      if (!isSame) {
        if (h !== UNSEEN) shape.add(1, from * step, h, z * step, (x + 1 - from) * step, step, r, g, b)
        from = x + 1
      }
      if (h === UNSEEN) continue
      for (const [side, dx, dz] of near) {
        const there = height[i + dz * row + dx]
        // Coarser tiles don't meet their neighbours exactly, so there the wall goes a bit deeper.
        const isEdge = step > 1 && (x + dx < 0 || z + dz < 0 || x + dx >= wide || z + dz >= wide)
        const low = there === UNSEEN ? base - 4 : isEdge ? Math.min(there, h) - 3 : there
        // A wall stands on the far edge of its column, however wide that is.
        if (low < h) shape.add(side, x * step + (side === 5 ? step - 1 : 0), low + 1, z * step + (side === 3 ? step - 1 : 0), step, h - low, r, g, b)
      }
    }
  }
  return { geometry: shape.count ? shape.geometry() : null, height, row }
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
  // Room for what's written over the view.
  const note = document.createElement('p')
  note.className = 'solid-note'
  box.append(note)

  // Each is drawn twice, first only how far off it is and then its colours. That way one looks through to what's behind it,
  // and not to its own far side.
  const twice = (more) => [new THREE.MeshBasicMaterial({ transparent: true, colorWrite: false, ...more }), new THREE.MeshBasicMaterial({ transparent: true, vertexColors: true, ...more })]
  const cut = new THREE.Plane(new THREE.Vector3(0, -1, 0), Infinity)
  const ofGhost = { side: THREE.DoubleSide, clippingPlanes: [cut], polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -2 }
  const materials = { land: twice({}), solid: new THREE.MeshBasicMaterial({ vertexColors: true }), ghost: twice(ofGhost) }
  const pair = ([first, second]) => [first, second].map(m => { const mesh = new THREE.Mesh(new THREE.BufferGeometry(), m); mesh.visible = false; scene.add(mesh); return mesh })
  const ghost = pair(materials.ghost)
  // The layer it's cut off at, as the picture the map has of it.
  const lid = new THREE.Mesh(new THREE.BufferGeometry(), new THREE.MeshBasicMaterial({ transparent: true, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -4 }))
  // Its edges, in view even when it's all underground.
  const edges = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: ink('accent'), transparent: true, depthTest: false }))
  lid.visible = edges.visible = false
  scene.add(lid, edges)
  const loader = new THREE.TextureLoader()

  let origin = null // { x, z }: what everything counts from
  let shown = {} // which building and which lid
  let last = null // what we were told to show
  let isAimed = false
  let isClosed = false
  let isClear = false
  let frame = 0
  const draw = () => { if (!frame && !isClosed) frame = requestAnimationFrame(render) }
  function render (now) {
    frame = 0
    const isMoving = move(now)
    renderer.render(scene, camera)
    showNote()
    if (isMoving) draw()
  }
  controls.addEventListener('change', () => { draw(); fetchLand() })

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

  const tiles = new Map() // "x.z" of a tile: { x, z, step, changed, at, bytes, meshes, height, row }
  const asked = new Set()
  let next = 0 // when to look again for land that has changed

  /** Where the land is needed: around the one who flies, or around what's being looked at. */
  const middle = () => { const p = isFlying ? camera.position : controls.target; return [p.x + origin.x, p.z + origin.z] }

  function reach () {
    const g = last.ghost
    return isFlying || !g?.at ? FAR : Math.min(FARTHEST, Math.max(FAR, Math.hypot(g.size[0], g.size[2]) / 2 + 64))
  }

  /** The tiles there should be, the nearest first. */
  function wantedTiles () {
    const [mx, mz] = middle()
    const far = reach()
    const at = (n) => Math.floor(n / TILE)
    const wanted = []
    for (let x = at(mx - far); x <= at(mx + far); x++) {
      for (let z = at(mz - far); z <= at(mz + far); z++) {
        const off = Math.hypot((x + 0.5) * TILE - mx, (z + 0.5) * TILE - mz)
        if (off > far) continue
        const changed = last.land.get(`${Math.floor(x * TILE / SQUARE)}.${Math.floor(z * TILE / SQUARE)}`)
        if (changed === undefined) continue
        const key = `${x}.${z}`
        // Far off, a block stands for 2 by 2 or 4 by 4. One that's there already may be finer for a while.
        const was = tiles.get(key)?.step
        const steps = (d) => d < FAR / 2 ? 1 : d < FARTHEST / 2 ? 2 : 4
        const step = was && was === steps(off - TILE) ? was : steps(off)
        wanted.push({ key, x, z, off, step, changed })
      }
    }
    return wanted.sort((a, b) => a.off - b.off)
  }

  function fetchLand () {
    if (isClosed || !origin || asked.size >= AT_ONCE) return
    const now = performance.now()
    const wanted = wantedTiles()
    const [mx, mz] = middle()
    const far = reach() + 2 * TILE
    for (const [key, t] of tiles) if (Math.hypot((t.x + 0.5) * TILE - mx, (t.z + 0.5) * TILE - mz) > far) dropTile(key)
    // New land comes before what has only changed.
    const missing = wanted.filter(w => !asked.has(w.key) && tiles.get(w.key)?.step !== w.step)
    const old = wanted.filter(w => { const t = tiles.get(w.key); return t && !asked.has(w.key) && t.step === w.step && t.changed !== w.changed && now - t.at > (w.off < FAR / 2 ? FRESH : FRESH * 4) })
    for (const w of [...missing, ...old].slice(0, AT_ONCE - asked.size)) fetchTile(w)
  }

  async function fetchTile ({ key, x, z, step, changed }) {
    const of = last.dimension
    asked.add(key)
    try {
      const row = TILE / step + 2
      const r = await fetch(`/relief/${of}/${x * TILE - step}/${z * TILE - step}/${row}/${row}/${step}`)
      if (!r.ok) throw new Error(`${r.status}`)
      const bytes = new Uint8Array(await r.arrayBuffer())
      if (isClosed || of !== last.dimension) return
      const was = tiles.get(key)
      const told = { changed, at: performance.now() }
      if (was?.step === step && was.bytes.every((b, i) => b === bytes[i])) return Object.assign(was, told)
      const { geometry, height, row: wide } = landOf(bytes, step)
      dropTile(key)
      const t = { x, z, step, bytes, height, row: wide, meshes: [], ...told }
      if (geometry) {
        geometry.computeBoundingSphere()
        t.meshes = [materials.land[0], materials.land[1], materials.solid].map(m => new THREE.Mesh(geometry, m))
        scene.add(...t.meshes)
      }
      tiles.set(key, t)
      showTile(t)
      draw()
    } catch {
      await new Promise(resolve => setTimeout(resolve, 1000)) // the console may be busy
    } finally {
      asked.delete(key)
      fetchLand()
    }
  }

  /** Puts a tile in its place. Land one looks through is drawn after the building, and in two goes. */
  function showTile (t) {
    t.meshes.forEach((mesh, i) => {
      mesh.position.set(t.x * TILE - origin.x, 0, t.z * TILE - origin.z)
      mesh.visible = (i < 2) === isClear
      mesh.renderOrder = isClear ? 10 + i : 0
    })
  }

  function dropTile (key) {
    const t = tiles.get(key)
    if (!t) return
    t.meshes[0]?.geometry.dispose()
    scene.remove(...t.meshes)
    tiles.delete(key)
  }

  /** The height of the land at a place, counted as the view does. */
  const heightAt = (x, z) => {
    const [bx, bz] = [Math.floor(x) + origin.x, Math.floor(z) + origin.z]
    const t = tiles.get(`${Math.floor(bx / TILE)}.${Math.floor(bz / TILE)}`)
    return t ? t.height[(Math.floor((bz - t.z * TILE) / t.step) + 1) * t.row + Math.floor((bx - t.x * TILE) / t.step) + 1] : UNSEEN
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
    const isReady = !!at && shown.isReady === g.id
    for (const mesh of ghost) mesh.visible = isReady
    edges.visible = isReady
    lid.visible = isReady && g.layer !== null && shown.lidReady === shown.lid && !!shown.lid
    if (!g) return
    fetchGhost(g)
    showLid(g)
    if (!isReady) return
    const [x, z] = [at.x - origin.x, at.z - origin.z]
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
      dots.get(key).position.set(d.at.x + 0.5 - origin.x, d.at.y + 1, d.at.z + 0.5 - origin.z)
    }
  }

  // ---- All of it ----

  /** `what`: { dimension, focus: { x, z }, land: when each square of the map last changed, everyone, isClear: whether to see
   * through the ground, ghost: null or { id, size, at: null or { x, y, z }, layer } }. */
  function show (what) {
    if (last && last.dimension !== what.dimension) for (const key of [...tiles.keys()]) dropTile(key)
    last = what
    if (!origin) origin = { x: what.focus.x, z: what.focus.z }
    if (what.isClear !== isClear) {
      isClear = what.isClear
      for (const t of tiles.values()) showTile(t)
    }
    materials.land[1].opacity = 0.35
    materials.ghost[1].opacity = isClear ? 1 : 0.72
    lid.material.opacity = isClear ? 1 : 0.85
    // What one looks through has to come last.
    ghost.forEach((mesh, i) => { mesh.renderOrder = 5 + i })
    lid.renderOrder = 7
    edges.renderOrder = 15
    if (!isAimed) aim()
    fetchLand()
    showGhost(what.ghost)
    showDots(what.everyone)
    draw()
  }

  /** Looks at the building from the south east and above, or at the middle of the map. */
  function aim () {
    if (!last) return
    isAimed = true
    const g = last.ghost
    const at = g?.at
    const [w, h, d] = at ? g.size : [96, 8, 96]
    const to = at ? { x: at.x + Math.floor(w / 2), z: at.z + Math.floor(d / 2) } : last.focus
    // Everything counts from here now.
    origin = { x: to.x, z: to.z }
    for (const t of tiles.values()) showTile(t)
    const ground = heightAt(0, 0)
    const y = at?.y != null ? at.y + h / 2 : ground !== UNSEEN ? ground : last.focus.y ?? 64
    const far = Math.max(24, Math.hypot(w, h, d) * 1.05)
    controls.target.set(0, y, 0)
    camera.position.set(far * 0.45, y + far * 0.62, far * 0.65)
    controls.update()
    if (at) showGhost(g)
    showDots(last.everyone)
    fetchLand()
    draw()
  }

  // ---- Flying ----
  // W, A, S and D always work. Full screen, the mouse looks around, without a button held.
  const WAYS = { KeyW: [0, 0, 1], KeyS: [0, 0, -1], KeyA: [-1, 0, 0], KeyD: [1, 0, 0], Space: [0, 1, 0], ShiftLeft: [0, -1, 0], ShiftRight: [0, -1, 0] }
  const down = new Set()
  let isFlying = false
  let pace = 40
  let moved = 0 // when we last moved
  const canvas = renderer.domElement

  /** Goes where the keys say. Returns whether any is held. */
  function move (now) {
    const [side, up, ahead] = [0, 1, 2].map(i => [...down].reduce((sum, k) => sum + WAYS[k][i], 0))
    const time = Math.min(0.1, (now - moved) / 1000)
    moved = now
    if (!side && !up && !ahead) return false
    // Ahead is where we look, but level, as in the game.
    const look = camera.getWorldDirection(new THREE.Vector3())
    const level = new THREE.Vector3(look.x, 0, look.z)
    if (level.lengthSq() < 1e-6) level.set(0, 0, -1).applyQuaternion(camera.quaternion).setY(0)
    level.normalize()
    const by = new THREE.Vector3(level.x * ahead - level.z * side, up, level.z * ahead + level.x * side)
    const speed = isFlying ? pace : Math.max(20, camera.position.distanceTo(controls.target) * 0.7)
    by.normalize().multiplyScalar(speed * time)
    camera.position.add(by)
    controls.target.add(by)
    if (now - next > 250) { next = now; fetchLand() }
    return true
  }

  function onKey (e) {
    if (!(e.code in WAYS)) return
    if (e.type === 'keyup') return down.delete(e.code)
    const isOurs = isFlying || document.activeElement === box
    if (!isOurs || e.ctrlKey || e.metaKey || e.altKey) return
    e.preventDefault() // the space bar would scroll the page
    if (!down.size) moved = performance.now()
    down.add(e.code)
    draw()
  }
  const letGo = () => down.clear()

  let hasMouse = false
  function onMouse (e) {
    const had = hasMouse
    hasMouse = document.pointerLockElement === canvas
    // The first one can be a jump from where the mouse was, and would swing the view round.
    if (!hasMouse || !had) return
    const turn = 0.0022
    // Up to almost straight up and down.
    const look = camera.getWorldDirection(new THREE.Vector3())
    const tilt = Math.max(-1.55, Math.min(1.55, Math.asin(Math.max(-1, Math.min(1, look.y))) - e.movementY * turn))
    const way = Math.atan2(look.x, look.z) - e.movementX * turn
    look.set(Math.sin(way) * Math.cos(tilt), Math.sin(tilt), Math.cos(way) * Math.cos(tilt))
    camera.lookAt(look.add(camera.position))
    draw()
  }

  function onWheel (e) {
    if (!isFlying) return
    e.preventDefault()
    pace = Math.max(PACE[0], Math.min(PACE[1], pace * Math.exp(-Math.sign(e.deltaY) * 0.2)))
    draw()
  }

  // Some browsers give the mouse back for a moment only, or not at all. A click takes it again.
  const takeMouse = () => { if (isFlying && document.pointerLockElement !== canvas) Promise.resolve(canvas.requestPointerLock?.()).catch(() => {}) }

  function fly () {
    Promise.resolve(box.requestFullscreen()).catch(() => told('The browser didn’t allow full screen.'))
  }

  function onScreen () {
    const is = document.fullscreenElement === box
    if (is === isFlying) return
    isFlying = is
    letGo()
    controls.enabled = !is
    if (is) {
      box.focus()
      takeMouse()
    } else {
      if (document.pointerLockElement === canvas) document.exitPointerLock()
      // Turning goes around what's in the middle of the view now.
      const look = camera.getWorldDirection(new THREE.Vector3())
      let far = 8
      while (far < 200) {
        const p = look.clone().multiplyScalar(far).add(camera.position)
        const h = heightAt(p.x, p.z)
        if (h !== UNSEEN && p.y <= h + 1) break
        far += 2
      }
      controls.target.copy(look.multiplyScalar(far).add(camera.position))
      controls.update()
    }
    fetchLand()
    draw()
  }

  function showNote () {
    const p = camera.position
    const [x, y, z] = origin ? [Math.floor(p.x) + origin.x, Math.floor(p.y), Math.floor(p.z) + origin.z] : [0, 0, 0]
    const text = isFlying ? `X ${x}, height ${y}, Z ${z}. ${Math.round(pace)} blocks a second.\nW A S D to move, the mouse to look, Space up, Shift down, scroll for speed, Esc to leave.` : ''
    if (note.textContent !== text) note.textContent = text
  }

  const listeners = [[window, 'keydown', onKey], [window, 'keyup', onKey], [window, 'blur', letGo], [document, 'mousemove', onMouse], [document, 'fullscreenchange', onScreen], [canvas, 'wheel', onWheel], [canvas, 'click', takeMouse]]
  for (const [what, name, run] of listeners) what.addEventListener(name, run, { passive: false })

  /** The column of land that's seen at a point of the box. Null: there's none. */
  function columnAt (px, py) {
    const ray = new THREE.Vector3(px / box.clientWidth * 2 - 1, 1 - py / box.clientHeight * 2, 0.5).unproject(camera).sub(camera.position).normalize()
    const p = camera.position.clone()
    for (let i = 0; i < 16000 && origin; i++, p.addScaledVector(ray, 0.5)) {
      const h = heightAt(p.x, p.z)
      if (h !== UNSEEN && p.y <= h + 1) return [Math.floor(p.x) + origin.x, Math.floor(p.z) + origin.z]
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
    for (const [what, name, run] of listeners) what.removeEventListener(name, run)
    if (document.fullscreenElement === box) document.exitFullscreen()
    for (const key of [...tiles.keys()]) dropTile(key)
    note.remove()
    controls.dispose()
    for (const key of [...dots.keys()]) drop(key)
    for (const mesh of [ghost[0], lid, edges]) mesh.geometry.dispose()
    lid.material.map?.dispose()
    renderer.dispose()
    renderer.domElement.remove()
  }

  const watcher = new ResizeObserver(resize)
  watcher.observe(box)
  resize()
  return { show, aim, columnAt, zoom, fly, close }
}
