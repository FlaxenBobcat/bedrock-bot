// The console's page. Names and chat come from other people, so everything is
// put on the page as text, never as HTML.

const $ = (id) => document.getElementById(id)
const el = (tag, text, cls) => { const e = document.createElement(tag); if (text != null) e.textContent = text; if (cls) e.className = cls; return e }
const put = (e, text) => { if (e.textContent !== text) e.textContent = text }
const both = (names) => names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
const STATUS = { online: 'In the game', joining: 'Joining…', starting: 'Starting…', leaving: 'Leaving…', off: 'Not running' }

let state = null
let items = [] // [id, name, can every bot get it]
let picked = new Set(JSON.parse(localStorage.getItem('picked') || '[]'))

// ---- Talking to the console ----
async function order (what, body, done) {
  try {
    const r = await fetch(`/api/${what}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-panel': '1' }, body: JSON.stringify(body) })
    const j = await r.json()
    if (j.error) toast(j.error, true, j.full && { text: 'Try anyway', run: () => order(what, { ...body, anyway: true }, done) })
    else if (done) toast(done)
    refresh()
    return !j.error
  } catch {
    toast('The console program is not answering. Is it still running?', true)
    return false
  }
}

let toastTimer
function toast (text, error, extra) {
  const t = $('toast')
  t.className = error ? 'error' : ''
  t.querySelector('span').textContent = text
  $('toast-do').hidden = !extra
  if (extra) { $('toast-do').textContent = extra.text; $('toast-do').onclick = () => { t.hidePopover(); extra.run() } }
  if (t.matches(':popover-open')) t.hidePopover() // reopening puts it above an open bot
  t.showPopover()
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => t.hidePopover(), error ? 12000 : 5000)
}
$('toast-close').onclick = () => $('toast').hidePopover()

// ---- The bots ----
const cards = new Map()

function makeCard (name) {
  const li = el('li')
  const tick = el('input'); tick.type = 'checkbox'; tick.id = `pick-${name}`
  const label = el('label', name); label.htmlFor = tick.id
  const top = el('div', null, 'top')
  const c = { li, tick, status: el('span', '', 'status'), task: el('div', '', 'task'), numbers: el('div', null, 'numbers'), warnings: el('div', null, 'warnings'), next: el('div', '', 'next'), signIn: el('div', null, 'sign-in'), row: el('div', null, 'row') }
  top.append(tick, label, c.status)
  const meter = (what) => {
    const m = el('div', null, 'meter'), text = el('span'), track = el('div', null, 'track'), fill = el('i')
    track.append(fill); m.append(text, track)
    return { m, set: (v) => { put(text, `${what} ${Math.ceil(v)}/20`); fill.style.width = `${Math.min(100, v * 5)}%`; m.classList.toggle('low', v <= 8) } }
  }
  c.health = meter('Health'); c.hunger = meter('Food'); c.place = el('span', '', 'dim')
  c.numbers.append(c.health.m, c.hunger.m, c.place)
  const button = (text, run) => { const b = el('button', text); b.type = 'button'; b.setAttribute('aria-label', `${text}: ${name}`); b.onclick = run; c.row.append(b); return b }
  button('Open', () => openBot(name))
  c.stop = button('Stop job', () => order('stop', { bots: [name] }, `${name} has stopped its job.`))
  c.skip = button('Next job', () => order('skip', { bots: [name] }))
  c.start = button('Start bot', () => startBot(name))
  c.leave = button('Leave server', () => order('leave', { bots: [name] }, `${name} is leaving.`))
  c.remove = button('Remove', () => order('remove', { bots: [name] }, `${name} is off the list.`))
  tick.onchange = () => { tick.checked ? picked.add(name) : picked.delete(name); choose() }
  li.append(top, c.task, c.signIn, c.numbers, c.warnings, c.next, c.row)
  return c
}

const startBot = (name) => order('start', { name }, `${name} is starting. It takes about 10 seconds to join.`)

function nextText (b) {
  const q = b.queue
  const waiting = q.length ? `Next: ${q[0].label}${q.length > 1 ? `, and ${q.length - 1} more` : ''}` : ''
  if (!waiting) return ''
  if (b.held) return `Queue on hold. ${waiting}`
  if (b.current?.endless) return `${waiting}. Starts when you press “Next job”.`
  if (b.otherwise) return `Waiting, as it's ${b.otherwise}. ${waiting}`
  return waiting
}

function jobText (b) {
  const j = b.current
  if (!j) return b.otherwise ? `Busy ${b.otherwise} (not ordered here)` : ''
  return `Job: ${j.label}${j.steps > 1 ? ` (part ${j.step + 1} of ${j.steps})` : ''}${j.note ? `. ${j.note}` : ''}`
}

function showBots () {
  const names = new Set(state.bots.map(b => b.name))
  for (const [n, c] of cards) if (!names.has(n)) { c.li.remove(); cards.delete(n) }
  for (const n of picked) if (!names.has(n)) picked.delete(n)
  state.bots.forEach((b, i) => {
    let c = cards.get(b.name)
    if (!c) { c = makeCard(b.name); cards.set(b.name, c) }
    if ($('bots').children[i] !== c.li) $('bots').insertBefore(c.li, $('bots').children[i] || null)
    const here = b.status === 'online'
    put(c.status, STATUS[b.status]); c.status.className = `status ${b.status}`
    put(c.task, here ? b.task : b.signIn ? 'Waiting for you to sign in with Microsoft' : b.problem || (b.status === 'off' ? '' : 'Not in the game yet'))
    c.task.classList.toggle('bad', !here && !!b.problem && !b.signIn)
    const code = b.signIn?.code || ''
    if (c.code !== code) {
      c.code = code
      c.signIn.replaceChildren()
      if (code) {
        const a = el('a', 'Open Microsoft’s sign-in page'); a.href = b.signIn.url; a.target = '_blank'; a.rel = 'noopener'
        c.signIn.append(a, ' and enter this code: ', el('strong', code))
      }
    }
    c.signIn.hidden = !code
    c.numbers.hidden = !here
    if (here) {
      c.health.set(b.health); c.hunger.set(b.hunger)
      put(c.place, b.position ? `${b.position.x}, ${b.position.y}, ${b.position.z}` : '')
    }
    const w = JSON.stringify(b.warnings)
    if (c.shown !== w) { c.shown = w; c.warnings.replaceChildren(...b.warnings.map(x => el('span', x.text, x.level))) }
    c.warnings.hidden = !b.warnings.length
    const lines = [jobText(b), nextText(b)].filter(Boolean)
    if (c.lines !== lines.join('\n')) { c.lines = lines.join('\n'); c.next.replaceChildren(...lines.map(t => el('div', t))) }
    c.next.hidden = !lines.length
    const up = b.status !== 'off'
    c.stop.hidden = !(b.current || b.otherwise)
    c.skip.hidden = !b.queue.length || !here
    put(c.skip, b.held && !b.current ? 'Start queue' : 'Next job')
    c.skip.setAttribute('aria-label', `${c.skip.textContent}: ${b.name}`)
    c.leave.hidden = !up || b.status === 'leaving'
    c.start.hidden = up
    c.remove.hidden = up
  })
  $('none').hidden = state.bots.length > 0

  const here = state.bots.filter(b => b.status === 'online').length
  const trouble = state.bots.filter(b => b.problem || b.warnings.some(w => w.level === 'bad')).length
  const { used, max } = state.places
  put($('summary'), `${here} ${here === 1 ? 'bot' : 'bots'} in the game${trouble ? `, ${trouble} in trouble` : ''}. ${used === null ? '' : `${used} of ${max} places on the server taken${used >= max ? ': it is full' : ''}.`}`)
  $('summary').className = used !== null && used >= max ? 'warn' : 'dim'
  document.title = trouble ? `(${trouble}!) Bot console` : 'Bot console'
  if (document.activeElement !== $('max')) $('max').value = max
  if (state.app) showApp()
  showListeners()

  const free = JSON.stringify(state.free)
  if ($('add').dataset.free !== free) {
    $('add').dataset.free = free
    $('add-names').replaceChildren(...state.free.map(n => new Option(n)))
  }
  $('add-button').disabled = state.bots.filter(b => b.status !== 'off').length >= state.maxBots
}

$('add').onsubmit = async (e) => {
  e.preventDefault()
  if (await startBot($('add-name').value.trim())) $('add-name').value = ''
}
$('max').onchange = () => order('places', { max: Number($('max').value) }, 'Saved.')
$('all').onchange = () => { picked = new Set($('all').checked ? state.bots.map(b => b.name) : []); choose() }

// ---- Who the bots listen to in game chat ----
function showListeners () {
  const names = state.listeners
  const others = state.people.filter(p => !p.bot && !names.some(n => n.toLowerCase() === p.name.toLowerCase())).map(p => p.name)
  const shown = JSON.stringify([names, others])
  if ($('listeners').dataset.shown === shown) return
  $('listeners').dataset.shown = shown
  put($('chat-note'), names.length ? 'The bots only take orders in game chat from these players. Changes count within a few seconds.' : 'Nobody. The bots ignore all orders in game chat until you add a player here.')
  $('listen-names').replaceChildren(...others.map(n => new Option(n)))
  $('listeners').replaceChildren(...names.map(name => {
    const li = el('li')
    const remove = el('button', 'Remove')
    remove.type = 'button'
    remove.setAttribute('aria-label', `Stop listening to ${name}`)
    remove.onclick = () => order('listen', { name, on: false }, `The bots no longer listen to ${name}.`)
    li.append(el('span', name), remove)
    return li
  }))
}
$('listen').onsubmit = async (e) => {
  e.preventDefault()
  const name = $('listen-name').value.trim()
  if (await order('listen', { name, on: true }, `The bots now listen to ${name}.`)) $('listen-name').value = ''
}

// ---- Giving jobs ----
// needs: the bot command it takes. fields: what to ask.
const TYPES = [
  { id: 'farm', name: 'Farm', needs: ['get', 'mine'], fields: ['item', 'count', 'then', 'split', 'endless'] },
  { id: 'protect', name: 'Protect', needs: ['guard'], fields: ['player'], hint: 'Stays with them and fights off mobs until you stop it. Makes iron gear first if it has none.' },
  { id: 'follow', name: 'Follow', needs: ['follow'], fields: ['player'], hint: 'Keeps following until you stop it.' },
  { id: 'goto', name: 'Go to a place', needs: ['goto'], fields: ['xyz'], hint: 'Or click a spot on the map.' },
  { id: 'come', name: 'Go to a player', needs: ['come'], fields: ['player'] },
  { id: 'gear', name: 'Make gear', needs: ['gear'], fields: ['tier'], hint: 'Pickaxe, sword and full armour, starting from nothing if need be.' },
  { id: 'give', name: 'Give', needs: ['give'], fields: ['what', 'item', 'count', 'player'] },
  { id: 'chest', name: 'Empty its bag', needs: ['deposit'], fields: ['near'], hint: 'Puts everything except its armour and best sword in the chest. The chest has to be within 10 blocks.' },
  { id: 'surface', name: 'Dig to the surface', needs: ['surface'], fields: [] },
  { id: 'spar', name: 'Practice fight', needs: ['duel'], fields: ['until'], hint: 'The two bots fight each other.' }
]
for (const t of TYPES) {
  const label = el('label', null, 'type'), radio = el('input')
  radio.type = 'radio'; radio.name = 'type'; radio.value = t.id; radio.checked = t.id === 'farm'
  radio.onchange = showFields
  label.append(radio, el('span', t.name))
  $('types').append(label)
}
const type = () => TYPES.find(t => t.id === $('job').elements.type.value)
const chosen = () => state ? state.bots.filter(b => picked.has(b.name)) : []
const can = (b, c) => !b.commands || b.commands.includes(c)

function choose () {
  localStorage.setItem('picked', JSON.stringify([...picked]))
  for (const [n, c] of cards) { c.tick.checked = picked.has(n); c.li.classList.toggle('picked', picked.has(n)) }
  const all = state.bots.length
  $('all').checked = all > 0 && picked.size === all
  $('all').indeterminate = picked.size > 0 && picked.size < all
  showFields()
}

function showFields () {
  const who = chosen()
  const names = who.map(b => b.name)
  put($('who'), names.length ? `For ${both(names)}.` : 'Tick one or more bots above first.')
  for (const radio of $('job').elements.type) {
    const t = TYPES.find(t => t.id === radio.value)
    radio.disabled = who.some(b => !t.needs.some(c => can(b, c)))
  }
  const t = type()
  const on = new Set(t.fields)
  if (t.id === 'farm') {
    if ($('then').value.match(/give|player/)) on.add('player')
    if (who.length < 2) on.delete('split')
    if (!who.length || who.some(b => !can(b, 'farm') || !b.commands)) on.delete('endless')
    else if ($('endless').checked) for (const f of ['count', 'then', 'player', 'split']) on.delete(f)
  }
  if (t.id === 'give' && $('what').value === 'gear') { on.delete('item'); on.delete('count') }
  if (t.id === 'chest' && $('near').value === 'player') on.add('player')
  if (on.has('player') && $('player').value === '') on.add('other')
  for (const f of document.querySelectorAll('[data-for]')) f.hidden = !on.has(f.dataset.for)
  $('count').max = t.id === 'give' ? 2304 : 640

  let hint = t.hint || ''
  if (t.id === 'farm') {
    if (who.some(b => !can(b, 'get'))) hint = 'These bots can only fetch basic materials: wood, stone, ores, sand and dirt.'
    if ($('then').value.startsWith('chest') && on.has('then')) hint += ' Everything except its armour and best sword goes in the chest.'
    if (on.has('count') && who.length > 1 && !$('split').checked) hint += ' Each bot fetches this many.'
  }
  if (t.id === 'spar' && who.length !== 2) hint = 'Choose exactly two bots.'
  const busy = who.filter(b => b.current || b.otherwise)
  if (busy.length) hint += ` “Start now” replaces what ${both(busy.map(b => b.name))} ${busy.length > 1 ? 'are' : 'is'} doing.`
  put($('hint'), hint.trim())

  const ready = who.length > 0 && !(t.id === 'spar' && who.length !== 2) && ![...$('job').elements.type].find(r => r.checked).disabled
  $('now').disabled = $('later').disabled = !ready
  $('stop').disabled = !busy.length
  $('leave').disabled = !who.some(b => b.status !== 'off')
  $('wake').hidden = !who.some(b => b.status === 'off')
}

for (const id of ['then', 'what', 'near', 'player', 'split', 'endless']) $(id).addEventListener('change', showFields)

// Real players first, then the bots. Keeps whoever was chosen.
function showPeople () {
  const people = state.people.filter(p => !p.bot).map(p => p.name)
  const friends = [...state.people.filter(p => p.bot).map(p => p.name), ...state.bots.filter(b => b.status === 'online').map(b => b.name)]
  const key = JSON.stringify([people, friends])
  const s = $('player')
  if (s.dataset.key === key) return
  const first = s.dataset.key === undefined
  s.dataset.key = key
  const was = s.value
  const group = (label, names) => { const g = document.createElement('optgroup'); g.label = label; g.append(...names.map(n => new Option(n, n))); return g }
  if (was && !people.includes(was) && !friends.includes(was)) people.push(was)
  s.replaceChildren(...[people.length && group('Players', people), friends.length && group('Bots', friends), new Option('Someone else…', '')].filter(Boolean))
  s.value = first ? people[0] || '' : was
  if (!first && was === '' && people.length && !$('other').value && document.activeElement !== $('other') && document.activeElement !== s) s.value = people[0]
  showFields()
}

function readJob () {
  const t = type()
  const job = { type: t.id }
  const shown = (f) => !document.querySelector(`[data-for="${f}"]`).hidden
  if (shown('player')) job.player = $('player').value || $('other').value.trim()
  if (shown('player') && !job.player) return complain('other', 'Type the player’s name.')
  if (shown('item')) {
    job.item = itemId()
    if (!job.item) return complain('item', 'Choose an item from the list.')
  }
  if (shown('count')) {
    job.count = Number($('count').value)
    if (!Number.isInteger(job.count) || job.count < 1 || job.count > Number($('count').max)) return complain('count', `How many has to be from 1 to ${$('count').max}.`)
  }
  if (t.id === 'farm') {
    if (shown('endless') && $('endless').checked) job.endless = true
    else {
      job.then = $('then').value.replace('-player', '')
      job.split = shown('split') && $('split').checked
    }
  }
  if (t.id === 'give' && $('what').value === 'gear') job.item = 'gear'
  if (t.id === 'gear') job.tier = $('tier').value
  if (t.id === 'spar') job.friendly = $('until').value === 'friendly'
  if (t.id === 'goto') {
    for (const k of ['x', 'y', 'z']) {
      job[k] = $(k).value.trim()
      if (k === 'y' && !job[k]) continue
      if (!/^-?\d+$/.test(job[k])) return complain(k, `${k === 'y' ? 'The height' : k.toUpperCase()} has to be a whole number, such as 120 or -45.`)
    }
  }
  return job
}
function complain (id, text) { toast(text, true); $(id).focus(); return null }

function submit (when) {
  const job = readJob()
  if (!job) return
  const names = chosen().map(b => b.name)
  order('job', { bots: names, job, when }, when === 'now' ? `${both(names)}: job given.` : `Added to the queue of ${both(names)}.`)
}
$('job').onsubmit = (e) => { e.preventDefault(); if (!$('now').disabled) submit('now') }
$('later').onclick = () => submit('queue')
$('stop').onclick = () => { const bots = chosen().filter(b => b.current || b.otherwise).map(b => b.name); order('stop', { bots }, `Stopped ${both(bots)}.`) }
$('leave').onclick = () => { const bots = chosen().filter(b => b.status !== 'off').map(b => b.name); order('leave', { bots }, `${both(bots)} ${bots.length > 1 ? 'are' : 'is'} leaving.`) }

$('wake').onclick = async () => {
  const bots = chosen().filter(b => b.status === 'off').map(b => b.name)
  for (const name of bots) if (!await order('start', { name }, `${both(bots)} ${bots.length > 1 ? 'are' : 'is'} starting, one after the other.`)) break
}

// ---- Choosing an item ----
let shownItems = []
let active = -1
const itemId = () => items.find(i => i[1].toLowerCase() === $('item').value.trim().toLowerCase())?.[0] || null

function findItems () {
  const words = $('item').value.trim().toLowerCase().split(/\s+/).filter(Boolean)
  const basic = type().id === 'farm' && chosen().some(b => !can(b, 'get'))
  const score = (n) => n === words.join(' ') ? 0 : n.startsWith(words.join(' ')) ? 1 : words.every(w => n.split(' ').some(p => p.startsWith(w))) ? 2 : 3
  return items.filter(i => (!basic || i[2]) && words.every(w => i[1].toLowerCase().includes(w)))
    .map(i => ({ i, s: score(i[1].toLowerCase()) })).sort((a, b) => a.s - b.s || a.i[1].length - b.i[1].length || a.i[1].localeCompare(b.i[1])).slice(0, 40).map(x => x.i)
}
function listItems (open) {
  const box = $('item-list')
  if (!open) { box.hidden = true; $('item').setAttribute('aria-expanded', 'false'); $('item').removeAttribute('aria-activedescendant'); active = -1; return }
  shownItems = findItems()
  active = shownItems.length && $('item').value.trim() ? 0 : -1
  box.replaceChildren(...(shownItems.length
    ? shownItems.map((i, n) => {
      const li = el('li', i[1]); li.role = 'option'; li.id = `item-${n}`
      li.onpointerdown = (e) => { e.preventDefault(); pickItem(n) } // before the box loses focus
      return li
    })
    : [el('li', 'Nothing by that name.', 'empty')]))
  box.hidden = false
  $('item').setAttribute('aria-expanded', 'true')
  mark()
}
function mark () {
  [...$('item-list').children].forEach((li, n) => { if (li.role) li.setAttribute('aria-selected', String(n === active)) })
  if (active >= 0) { $('item').setAttribute('aria-activedescendant', `item-${active}`); $('item-list').children[active].scrollIntoView({ block: 'nearest' }) } else $('item').removeAttribute('aria-activedescendant')
}
function pickItem (n) { $('item').value = shownItems[n][1]; listItems(false) }
$('item').oninput = () => listItems(true)
$('item').onclick = () => listItems(true)
$('item').onblur = () => listItems(false)
$('item').onkeydown = (e) => {
  const open = !$('item-list').hidden
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault()
    if (!open) return listItems(true)
    if (shownItems.length) { active = (active + (e.key === 'ArrowDown' ? 1 : active < 0 ? 0 : -1) + shownItems.length) % shownItems.length; mark() }
  } else if (e.key === 'Enter' && open) {
    e.preventDefault()
    if (active >= 0) pickItem(active)
  } else if (e.key === 'Escape' && open) { e.preventDefault(); listItems(false) }
}

// ---- Map: seen from above, north up ----
const SVG = 'http://www.w3.org/2000/svg'
const draw = (tag, attrs, text) => { const e = document.createElementNS(SVG, tag); for (const k in attrs) e.setAttribute(k, attrs[k]); if (text != null) e.textContent = text; return e }
let zoom = 1
let view = null // { x, z: the middle, scale: pixels per block }

function showMap () {
  const box = $('map').getBoundingClientRect()
  if (!state || !box.width) return
  const dots = [
    ...state.people.filter(p => p.at).map(p => ({ name: p.name, at: p.at, cls: `${p.bot ? 'stranger' : 'person'}${p.seen ? '' : ' faded'}`, round: !p.bot })),
    ...state.bots.filter(b => b.position).map(b => ({ name: b.name, at: b.position, cls: `bot${b.warnings.some(w => w.level === 'bad') ? ' trouble' : ''}`, open: true }))
  ]
  const lost = state.people.filter(p => !p.at).map(p => p.name)
  put($('map-note'), dots.length ? `North is up. Squares are bots, circles are players. Click a bot to open it, or a spot to send bots there.${lost.length ? ` Position not known: ${both(lost)}.` : ''}` : 'Nobody is in the game, so there is nothing to show.')
  if (!dots.length) { $('map').replaceChildren(); view = null; return }

  // Rounded outwards, so it doesn't slide about with every step.
  const span = (k) => { const v = dots.map(d => d.at[k]); return [Math.floor((Math.min(...v) - 4) / 16) * 16, Math.ceil((Math.max(...v) + 4) / 16) * 16] }
  let [x0, x1] = span('x'), [z0, z1] = span('z')
  let mx = (x0 + x1) / 2, mz = (z0 + z1) / 2
  const scale = Math.min((box.width - 60) / Math.max(x1 - x0, 32), (box.height - 50) / Math.max(z1 - z0, 32)) * zoom
  if (zoom > 1) { // closer in: stay with the chosen bots, or the first
    const near = dots.filter(d => d.open && (!picked.size || picked.has(d.name)))
    const mid = near.length ? near : dots
    mx = Math.round(mid.reduce((n, d) => n + d.at.x, 0) / mid.length / 4) * 4
    mz = Math.round(mid.reduce((n, d) => n + d.at.z, 0) / mid.length / 4) * 4
  }
  view = { x: mx, z: mz, scale }
  const X = (x) => box.width / 2 + (x - mx) * scale
  const Y = (z) => box.height / 2 + (z - mz) * scale
  const svg = draw('svg', { role: 'img', 'aria-label': `Map. ${dots.map(d => `${d.name} at ${d.at.x}, ${d.at.z}`).join('; ')}` })

  const step = [5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 1e5, 1e6].find(s => s * scale >= 70) || 1e7
  x0 = mx - box.width / 2 / scale; x1 = mx + box.width / 2 / scale
  z0 = mz - box.height / 2 / scale; z1 = mz + box.height / 2 / scale
  for (let x = Math.ceil(x0 / step) * step; x <= x1; x += step) svg.append(draw('line', { class: 'grid', x1: X(x), x2: X(x), y1: 0, y2: box.height }), draw('text', { class: 'scale', x: X(x) + 4, y: box.height - 6 }, `X ${x}`))
  for (let z = Math.ceil(z0 / step) * step; z <= z1; z += step) svg.append(draw('line', { class: 'grid', y1: Y(z), y2: Y(z), x1: 0, x2: box.width }), draw('text', { class: 'scale', x: 4, y: Y(z) - 4 }, `Z ${z}`))

  // Names go beside their dot, or on the nearest free line when it's crowded.
  const used = dots.map(d => ({ l: X(d.at.x) - 6, r: X(d.at.x) + 6, t: Y(d.at.z) - 6, b: Y(d.at.z) + 6 }))
  for (const d of [...dots].sort((a, b) => a.at.z - b.at.z || a.name.localeCompare(b.name))) {
    const px = X(d.at.x), py = Y(d.at.z)
    if (px < -20 || py < -20 || px > box.width + 20 || py > box.height + 20) continue
    const g = draw('g', { class: d.cls })
    const wide = d.name.length * 7.6 + 4
    let spot = null
    for (let n = 0; n < 24 && !spot; n++) {
      const dy = (n % 2 ? 1 : -1) * Math.ceil(n / 2) * 16
      for (const left of [false, true]) {
        const l = left ? px - 12 - wide : px + 12
        const s = { l, r: l + wide, t: py + dy - 8, b: py + dy + 8 }
        if (s.t < 0 || s.b > box.height - 16 || s.l < 0 || s.r > box.width) continue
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
  $('map').replaceChildren(svg)
}
// (On the box, not the picture: that is redrawn all the time.)
$('map').onclick = (e) => {
  const bot = e.target.closest?.('[data-bot]')?.dataset.bot
  if (bot) return openBot(bot)
  if (!view) return
  const box = $('map').getBoundingClientRect()
  $('x').value = Math.floor(view.x + (e.clientX - box.left - box.width / 2) / view.scale)
  $('z').value = Math.floor(view.z + (e.clientY - box.top - box.height / 2) / view.scale)
  $('y').value = ''
  const go = [...$('job').elements.type].find(r => r.value === 'goto')
  if (!go.disabled) { go.checked = true; showFields() }
  toast(`Go to ${$('x').value}, ${$('z').value}: press “Start now” to send ${chosen().length ? both(chosen().map(b => b.name)) : 'the bots you tick'}.`)
}
$('closer').onclick = () => { zoom = Math.min(zoom * 1.6, 40); showMap() }
$('wider').onclick = () => { zoom = Math.max(zoom / 1.6, 0.1); showMap() }
$('fit').onclick = () => { zoom = 1; showMap() }
new ResizeObserver(showMap).observe($('map'))

// ---- One bot, opened ----
let opened = null
let lastLine = 0
let drawn = {}
const ARMOUR = ['No helmet', 'No chestplate', 'No leggings', 'No boots']

function slot (item, empty = '') {
  const s = el('div', item ? item.name : empty, `slot${item ? '' : ' dim'}`)
  if (!item) return s
  s.title = item.name
  if (item.count > 1) s.append(el('span', item.count, 'count'))
  if (item.max) {
    const left = Math.max(0, item.max - item.damage)
    s.title += `: ${left} of ${item.max} uses left`
    const track = el('div', null, `track ${left / item.max <= 0.2 ? 'low' : left / item.max <= 0.5 ? 'half' : ''}`), fill = el('i')
    fill.style.width = `${100 * left / item.max}%`
    track.append(fill); s.append(track)
  }
  return s
}

function openBot (name) {
  opened = name
  lastLine = 0
  drawn = {}
  $('open-log').replaceChildren()
  put($('open-name'), name)
  showOpened()
  if (!$('open').open) $('open').showModal()
}
$('open').onclose = () => { opened = null }
$('open').onclick = (e) => { if (e.target === $('open')) $('open').close() } // beside it
$('close').onclick = () => $('open').close()

async function showOpened () {
  const name = opened
  if (!name) return
  let b
  try { b = await (await fetch(`/api/bot?name=${encodeURIComponent(name)}`)).json() } catch { return }
  if (opened !== name) return
  if (b.error) return $('open').close()
  // Only redraw what changed, so buttons keep their focus.
  const changed = (key, data) => { const t = JSON.stringify(data); if (drawn[key] === t) return false; drawn[key] = t; return true }
  const here = b.status === 'online'
  const up = b.status !== 'off'
  put($('open-status'), STATUS[b.status]); $('open-status').className = `status ${b.status}`
  put($('open-task'), here ? b.task : b.problem || 'Not in the game')
  put($('open-job'), [here && `Health ${Math.ceil(b.health)}/20, food ${Math.ceil(b.hunger)}/20${b.position ? `, at ${b.position.x}, ${b.position.y}, ${b.position.z}` : ''}.`, b.warnings.length && `${b.warnings.map(w => w.text).join(', ')}.`, jobText(b)].filter(Boolean).join(' '))
  $('open-stop').hidden = !(b.current || b.otherwise)
  $('open-leave').hidden = !up || b.status === 'leaving'
  $('open-start').hidden = up
  $('open-skill').hidden = !here || b.skilled === null
  put($('open-skill'), b.skilled ? 'Fight plainly' : 'Fight skilfully')
  $('open-skill').title = 'Skilful fighting uses critical hits and footwork'
  $('open-skill').onclick = () => order('skill', { bots: [name], on: !b.skilled }, b.skilled ? `${name} now fights without critical hits and footwork.` : `${name} now uses critical hits and footwork.`)

  put($('open-held'), !b.queue.length ? 'Nothing queued.' : b.held ? 'On hold until you start it.' : b.current?.endless ? 'The current job goes on until you move to the next one.' : b.otherwise ? `Waiting, as it's ${b.otherwise} (not ordered here).` : '')
  $('open-held').hidden = !$('open-held').textContent
  if (changed('queue', b.queue)) {
    $('open-queue').replaceChildren(...b.queue.map(j => {
      const li = el('li'), x = el('button', 'Remove')
      x.type = 'button'
      x.setAttribute('aria-label', `Remove: ${j.label}`)
      x.onclick = () => order('unqueue', { bots: [name], id: j.id })
      li.append(el('span', j.label), x)
      return li
    }))
  }
  $('open-clear').hidden = !b.queue.length
  $('open-skip').hidden = !b.queue.length || !here
  put($('open-skip'), b.held && !b.current ? 'Start queue' : 'Next job')
  if (changed('history', b.history)) {
    const RESULT = { done: 'Done', failed: 'Failed', stopped: 'Stopped' }
    $('open-history').replaceChildren(...(b.history.length
      ? b.history.map(h => { const li = el('li'); li.append(el('b', RESULT[h.result] || '', h.result), ` ${new Date(h.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })} ${h.label}`); if (h.message) li.append(el('div', h.message, 'dim')); return li })
      : [el('li', 'None yet.', 'dim')]))
  }
  if (changed('armour', b.armour)) $('open-armour').replaceChildren(...b.armour.map((i, n) => slot(i, ARMOUR[n])))
  if (changed('items', [b.items, b.held_slot])) {
    const all = b.items.map(i => slot(i))
    all[b.held_slot]?.classList.add('held')
    $('open-hotbar').replaceChildren(...all.slice(0, 9))
    $('open-bag').replaceChildren(...all.slice(9))
  }
  if (changed('page', [b.port, b.old])) {
    $('open-page').replaceChildren()
    if (b.port) {
      const a = el('a', `localhost:${b.port}`); a.href = `http://localhost:${b.port}/`; a.target = '_blank'; a.rel = 'noreferrer'
      $('open-page').append('Its own page: ', a, b.old ? '. This bot runs an older version, so some things are not shown.' : '')
    }
  }
  if (changed('skin', b.skin)) showSkin(name, b.skin)
  const box = $('open-log')
  const atEnd = box.scrollHeight - box.scrollTop - box.clientHeight < 40
  if (changed('running', up) || (b.log.length && b.log.at(-1).id < lastLine)) { lastLine = 0; box.replaceChildren() }
  for (const l of b.log) {
    if (l.id <= lastLine) continue
    lastLine = l.id
    const row = el('div')
    if (l.time) row.append(el('time', l.time))
    row.append(l.text)
    box.append(row)
    if (box.children.length > 300) box.firstChild.remove()
  }
  if (atEnd) box.scrollTop = box.scrollHeight
}
$('open-stop').onclick = () => order('stop', { bots: [opened] }, `${opened} has stopped its job.`)
$('open-leave').onclick = () => order('leave', { bots: [opened] }, `${opened} is leaving.`)
$('open-start').onclick = () => startBot(opened)
$('open-skip').onclick = () => order('skip', { bots: [opened] })
$('open-clear').onclick = () => order('clear', { bots: [opened] }, 'Queue cleared.')

// ---- Skins ----
async function showSkin (name, { id, waiting }) {
  let skin = { arms: null }
  if (id) try { skin = await (await fetch(`/api/skin?name=${encodeURIComponent(name)}`)).json() } catch { return }
  if (opened !== name) return
  $('skin-view').hidden = !skin.arms
  $('skin-arms').hidden = !skin.arms
  $('skin-reset').hidden = !id
  put($('skin-text'), skin.error || (!skin.arms ? 'The default skin.' : `Its own skin, with ${skin.arms} arms.${waiting ? ' Others will see it the next time the bot joins.' : ''}`))
  if (!skin.arms) return
  put($('skin-arms'), skin.arms === 'slim' ? 'Use wide arms' : 'Use slim arms')
  $('skin-arms').onclick = () => order('skin', { bot: name, arms: skin.arms === 'slim' ? 'wide' : 'slim' }, 'Saved. It shows the next time the bot joins.')
  drawSkin(skin)
}

function drawSkin ({ arms, rgba }) {
  const sheet = new OffscreenCanvas(64, 64)
  sheet.getContext('2d').putImageData(new ImageData(Uint8ClampedArray.from(atob(rgba), c => c.charCodeAt(0)), 64, 64), 0, 0)
  const view = $('skin-view').getContext('2d')
  const a = arms === 'slim' ? 3 : 4
  view.clearRect(0, 0, 36, 32)
  const part = (sx, sy, w, h, x, y) => view.drawImage(sheet, sx, sy, w, h, x, y, w, h)
  // Where each part is on the sheet, then its place in the picture; the layer over it second.
  for (const over of [false, true]) {
    const o = (x, y) => over ? y : x
    // From the front: the bot's right side is on our left.
    part(o(8, 40), 8, 8, 8, 5, 0)
    part(20, o(20, 36), 8, 12, 5, 8)
    part(44, o(20, 36), a, 12, 5 - a, 8)
    part(o(36, 52), 52, a, 12, 13, 8)
    part(4, o(20, 36), 4, 12, 5, 20)
    part(o(20, 4), 52, 4, 12, 9, 20)
    // From behind.
    part(o(24, 56), 8, 8, 8, 23, 0)
    part(32, o(20, 36), 8, 12, 23, 8)
    part(48 + a, o(20, 36), a, 12, 31, 8)
    part(o(40, 56) + a, 52, a, 12, 23 - a, 8)
    part(12, o(20, 36), 4, 12, 27, 20)
    part(o(28, 12), 52, 4, 12, 23, 20)
  }
}

$('skin-choose').onclick = () => $('skin-file').click()
$('skin-file').onchange = async () => {
  const name = opened
  const file = $('skin-file').files[0]
  $('skin-file').value = '' // so the same file can be chosen again
  if (!file || !name) return
  if (file.size > 256 * 1024) return toast('That file is too big for a skin. A skin is a PNG of 64 by 64 pixels.', true)
  let png = ''
  for (const byte of new Uint8Array(await file.arrayBuffer())) png += String.fromCharCode(byte)
  await order('skin', { bot: name, png: btoa(png) }, `${name} has a new skin. It shows the next time the bot joins.`)
}
$('skin-reset').onclick = () => order('skin', { bot: opened, reset: true }, 'Back to the default skin the next time the bot joins.')

// ---- The portable program: settings and quitting ----
let appShown = false
function showApp () {
  if (appShown) return
  appShown = true
  $('app-buttons').hidden = false
  new EventSource('/api/window') // open as long as this page is
  if (!state.app.ready) openSetup()
}

async function openSetup () {
  const s = await (await fetch('/api/settings')).json()
  $('setup-host').value = s.host
  $('setup-port').value = s.port
  $('setup-max').value = s.max
  put($('setup-version'), s.version)
  $('setup-form').elements.signin.value = s.offline ? 'offline' : 'microsoft'
  $('setup-cancel').hidden = !s.ready
  setupResult('')
  if (!$('setup').open) $('setup').showModal()
}
function setupResult (text, cls = '') { put($('setup-result'), text); $('setup-result').className = cls }
const readSetup = () => ({ host: $('setup-host').value.trim(), port: Number($('setup-port').value), max: Number($('setup-max').value), offline: $('setup-form').elements.signin.value === 'offline' })
async function ask (what, body) {
  try {
    return await (await fetch(`/api/${what}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-panel': '1' }, body: JSON.stringify(body) })).json()
  } catch { return { error: 'Bot Console is not answering. Close this window and start it again.' } }
}
// "address:port" in one go is fine too.
$('setup-host').onchange = () => {
  const m = /^\s*([^:\s]+):(\d+)\s*$/.exec($('setup-host').value)
  if (m) { $('setup-host').value = m[1]; $('setup-port').value = m[2] }
}
$('setup-form').oninput = () => setupResult('')
$('setup-test').onclick = async () => {
  if (!$('setup-form').reportValidity()) return
  $('setup-test').disabled = true
  setupResult('Looking for the server…', 'dim')
  const r = await ask('test', readSetup())
  $('setup-test').disabled = false
  if (r.max) $('setup-max').value = r.max
  setupResult(r.error || r.text, r.ok ? 'good' : 'bad')
}
$('setup-form').onsubmit = async (e) => {
  e.preventDefault()
  const r = await ask('settings', readSetup())
  if (r.error) return setupResult(r.error, 'bad')
  $('setup').close()
  toast(r.restart ? 'Saved. Bots that are already playing stay where they are until you start them again.' : 'Saved. Now name a bot and press “Add bot”.')
  refresh()
}
$('settings').onclick = openSetup
$('setup-cancel').onclick = () => $('setup').close()
$('setup').oncancel = (e) => { if ($('setup-cancel').hidden) e.preventDefault() }

$('quit').onclick = () => {
  const up = state.bots.filter(b => b.status !== 'off').map(b => b.name)
  put($('quit-text'), up.length ? `${both(up)} ${up.length > 1 ? 'are' : 'is'} running. If they keep playing, they go on without this window but start no new jobs. Start BotConsole again to make them leave.` : 'No bots are running.')
  put($('quit-leave'), up.length ? 'Bots leave, then quit' : 'Quit')
  $('quit-stay').hidden = !up.length
  $('quitting').showModal()
}
$('quit-cancel').onclick = () => $('quitting').close()
for (const [id, bots] of [['quit-leave', 'leave'], ['quit-stay', 'stay']]) {
  $(id).onclick = async () => {
    for (const b of $('quitting').querySelectorAll('button')) b.disabled = true
    put($('quit-text'), bots === 'leave' ? 'Closing. This can take a few seconds…' : 'Closing…')
    const r = await ask('quit', { bots })
    for (const b of $('quitting').querySelectorAll('button')) b.disabled = false
    $('quitting').close()
    if (r.error) return toast(r.error, true)
    window.close() // where the browser allows it
    setTimeout(refresh, 600)
  }
}

// ---- Keeping up to date ----
async function refresh () {
  try {
    state = await (await fetch('/api/state')).json()
  } catch {
    put($('summary'), state?.app ? 'Bot Console has closed. You can close this window. To come back, start BotConsole again.' : 'The console program is not running. Start it with: node console.js')
    $('summary').className = 'bad'
    return
  }
  showBots()
  showPeople()
  choose()
  showMap()
  showOpened()
}
fetch('/api/items').then(r => r.json()).then(i => { items = i }).catch(() => {})
refresh()
setInterval(refresh, 1000)
