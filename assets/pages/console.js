// The console's page. Names and chat come from other people, so everything is
// put on the page as text, never as HTML.

const $ = (id) => document.getElementById(id)
const el = (tag, text, cls) => { const e = document.createElement(tag); if (text != null) e.textContent = text; if (cls) e.className = cls; return e }
const put = (e, text) => { if (e.textContent !== text) e.textContent = text }
const both = (names) => names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
const STATUS = { online: 'In the game', joining: 'Joining…', starting: 'Starting…', leaving: 'Leaving…', off: 'Not running' }

let state = null
let made = 0 // how many rows for bots there have been
let items = [] // [id, name]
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

// ---- Menus and tabs ----
/** Puts a menu below its button, or above it if there's more room there. */
function placeMenu (menu) {
  const b = document.querySelector(`[popovertarget="${menu.id}"]`).getBoundingClientRect()
  const below = innerHeight - b.bottom - 13, above = b.top - 13
  const isUp = menu.scrollHeight > below && above > below
  menu.style.maxHeight = `${isUp ? above : below}px`
  menu.style.left = `${Math.max(8, Math.min(b.left < innerWidth / 4 ? b.left : b.right - menu.offsetWidth, innerWidth - menu.offsetWidth - 8))}px`
  menu.style.top = `${isUp ? b.top - 5 - menu.offsetHeight : b.bottom + 5}px`
}
const openMenu = () => document.querySelector('.pop:popover-open')
document.addEventListener('toggle', (e) => {
  if (!e.target.matches?.('.pop')) return
  if (e.newState === 'open') placeMenu(e.target)
  e.target.classList.toggle('placed', e.newState === 'open')
}, true) // it doesn't bubble
document.addEventListener('click', (e) => { if (!e.target.closest('form.pop')) e.target.closest('.pop button, .pop a')?.closest('.pop').hidePopover() })
document.addEventListener('scroll', (e) => { const menu = openMenu(); if (menu && !menu.contains(e.target)) menu.hidePopover() }, true)
addEventListener('resize', () => openMenu()?.hidePopover())

/** Tabs that each show the page they name. Gives what opens one by its id. */
function tabs (list, shown) {
  const all = [...list.querySelectorAll('[role=tab]')]
  const show = (id) => {
    for (const t of all) {
      const isIt = t.id === id
      t.setAttribute('aria-selected', isIt)
      t.tabIndex = isIt ? 0 : -1
      $(t.getAttribute('aria-controls')).hidden = !isIt
    }
    shown?.(id)
  }
  for (const t of all) t.onclick = () => show(t.id)
  list.onkeydown = (e) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]
    if (!step) return
    e.preventDefault()
    const next = all[(all.indexOf(document.activeElement) + step + all.length) % all.length]
    show(next.id)
    next.focus()
  }
  show(all[0].id)
  return show
}

// Once it's been removed it stays away in this browser. Settings says the same.
$('unofficial').hidden = localStorage.getItem('noticeSeen') === 'yes'
$('unofficial-close').onclick = () => { localStorage.setItem('noticeSeen', 'yes'); $('unofficial').hidden = true }

// ---- The bots ----
const cards = new Map()

function makeCard (name, id) {
  const li = el('li')
  const tick = el('input'); tick.type = 'checkbox'; tick.id = `pick-${id}`; tick.setAttribute('aria-label', `Choose ${name}`)
  const c = { li, tick, status: el('span', '', 'status'), task: el('span', '', 'task'), warnings: el('span', null, 'warnings'), next: el('div', '', 'next'), signIn: el('div', null, 'sign-in') }
  const meter = (what) => {
    const m = el('div', null, 'meter'), text = el('span'), track = el('div', null, 'track'), fill = el('i')
    track.append(fill); m.append(text, track)
    return { m, set: (v) => { put(text, `${what} ${Math.ceil(v)}`); m.title = `${what}: ${Math.ceil(v)} of 20`; fill.style.width = `${Math.min(100, v * 5)}%`; m.classList.toggle('low', v <= 8) } }
  }
  c.health = meter('Health'); c.hunger = meter('Food')
  const button = (to, text, run, cls) => { const b = el('button', text, cls); b.type = 'button'; b.setAttribute('aria-label', `${text}: ${name}`); b.onclick = run; to.append(b); return b }
  const about = el('div', null, 'about'), top = el('div', null, 'top'), numbers = el('div', null, 'numbers'), ends = el('div', null, 'ends'), menu = el('div', null, 'pop')
  const open = button(top, name, () => openBot(name), 'name')
  open.setAttribute('aria-label', `Open ${name}`)
  top.append(c.status, c.task)
  const below = el('div', null, 'sub')
  below.append(c.warnings, c.next)
  about.append(top, c.signIn, below)
  numbers.append(c.health.m, c.hunger.m)
  c.numbers = numbers
  c.stop = button(ends, 'Stop', () => order('stop', { bots: [name] }, `${name} has stopped its job.`))
  c.start = button(ends, 'Start', () => startBot(name))
  menu.id = `menu-${id}`; menu.popover = 'auto'
  const more = button(ends, '⋯', null, 'dots')
  more.setAttribute('aria-label', `More for ${name}`)
  more.setAttribute('popovertarget', menu.id)
  button(menu, 'Open', () => openBot(name))
  c.skip = button(menu, 'Next job', () => order('skip', { bots: [name] }))
  c.goals = button(menu, 'Work on its own', () => turnGoals([name], c.goals.getAttribute('aria-pressed') !== 'true'), 'switch')
  c.leave = button(menu, 'Leave server', () => order('leave', { bots: [name] }, `${name} is leaving.`))
  c.remove = button(menu, 'Remove from the list', () => order('remove', { bots: [name] }, `${name} is off the list.`), 'danger')
  tick.onchange = () => { tick.checked ? picked.add(name) : picked.delete(name); choose() }
  li.append(tick, about, numbers, ends, menu)
  return c
}

const turnGoals = (bots, on) => order('goals', { bots, on }, `${both(bots)} now ${on ? `${bots.length > 1 ? 'work on their' : 'works on its'} own goals when there are no orders` : `${bots.length > 1 ? 'wait' : 'waits'} for orders`}.`)
const startBot = (name) => order('start', { name }, `${name} is starting. It takes about 10 seconds to join.`)

function nextText (b) {
  const q = b.queue
  const waiting = q.length ? `Next: ${q[0].label}${q.length > 1 ? `, and ${q.length - 1} more` : ''}` : ''
  if (!waiting) return ''
  if (b.held && !q[0].scheduled) return `Queue on hold. ${waiting}`
  if (b.current?.endless) return `${waiting}. Starts when you press “Next job”.`
  if (b.otherwise) return `Waiting, as it's ${b.otherwise}. ${waiting}`
  return waiting
}

function jobText (b) {
  const j = b.current
  if (!j && b.goal) return `Own goal: ${b.goal}`
  if (!j) return b.otherwise ? `Busy ${b.otherwise} (not ordered here)` : ''
  return `Job: ${j.label}${j.steps > 1 ? ` (part ${j.step + 1} of ${j.steps})` : ''}${j.note ? `. ${j.note}` : ''}`
}

function showBots () {
  const names = new Set(state.bots.map(b => b.name))
  for (const [n, c] of cards) if (!names.has(n)) { c.li.remove(); cards.delete(n) }
  for (const n of picked) if (!names.has(n)) picked.delete(n)
  state.bots.forEach((b, i) => {
    let c = cards.get(b.name)
    if (!c) { c = makeCard(b.name, ++made); cards.set(b.name, c) }
    if ($('bots').children[i] !== c.li) $('bots').insertBefore(c.li, $('bots').children[i] || null)
    const here = b.status === 'online'
    put(c.status, here ? '' : STATUS[b.status]); c.status.className = `status ${b.status}`
    put(c.task, here ? b.task : b.signIn ? 'Waiting for you to sign in with Microsoft' : b.problem || '')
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
    }
    const w = JSON.stringify(b.warnings)
    if (c.shown !== w) { c.shown = w; c.warnings.replaceChildren(...b.warnings.map(x => el('span', x.text, x.level))) }
    c.warnings.hidden = !b.warnings.length
    const lines = [jobText(b), nextText(b)].filter(Boolean)
    if (b.position) lines.push(`At ${b.position.x}, ${b.position.y}, ${b.position.z}`)
    if (c.lines !== lines.join('\n')) { c.lines = lines.join('\n'); c.next.replaceChildren(...lines.map(t => el('div', t))) }
    c.next.hidden = !lines.length
    const up = b.status !== 'off'
    c.li.classList.toggle('off', !up)
    c.stop.hidden = !(b.current || b.otherwise)
    c.goals.hidden = !here || b.onItsOwn === null
    c.goals.setAttribute('aria-pressed', !!b.onItsOwn)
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
  put($('summary'), `${here} ${here === 1 ? 'bot' : 'bots'} in the game${trouble ? `, ${trouble} in trouble` : ''}.`)
  $('summary').className = 'dim'
  showPlayers(state.server)
  document.title = trouble ? `(${trouble}!) Bot console` : 'Bot console'
  if (!shown) showButtons()

  const free = JSON.stringify(state.free)
  if ($('add').dataset.free !== free) {
    $('add').dataset.free = free
    $('add-names').replaceChildren(...state.free.map(n => new Option(n)))
  }
  const isMost = state.bots.filter(b => b.status !== 'off').length >= state.maxBots
  $('add-button').disabled = isMost
  $('add-full').hidden = !isMost
  put($('add-full'), isMost ? `No more than ${state.maxBots} at once. You can change that in Settings.` : '')
}

/** How many are playing on the server and how many it takes, as it says itself. */
function showPlayers ({ state: now, used, max }) {
  const isFull = now === 'on' && used !== null && max !== null && used >= max
  const text = now === 'off' ? 'The server isn’t answering. Is it on?'
    : now === 'looking' ? 'Looking for the server…'
    : now !== 'on' ? ''
    : used === null ? 'The server is on, but doesn’t say how many are playing.'
    : max === null ? `${used} ${used === 1 ? 'player' : 'players'} on the server`
    : `${used} of ${max} players on the server${isFull ? ': it’s full' : ''}`
  put($('players'), text)
  $('players').className = isFull || now === 'off' ? 'warn' : 'dim'
}

$('add').onsubmit = async (e) => {
  e.preventDefault()
  if (await startBot($('add-name').value.trim())) { $('add-name').value = ''; $('add').hidePopover() }
}
$('all').onchange = () => { picked = new Set($('all').checked ? state.bots.map(b => b.name) : []); choose() }

// ---- Giving jobs ----
// The kinds of jobs, and what's under each. `fields`: what to ask.
const GROUPS = {
  Gather: ['farm', 'food'],
  Go: ['goto', 'come', 'follow', 'ride', 'nether', 'overworld', 'surface'],
  Protect: ['protect', 'guard', 'raid', 'wither', 'dragon', 'spar'],
  Build: ['build', 'settle', 'light', 'portal'],
  Items: ['give', 'bring', 'fill', 'store', 'chest'],
  Gear: ['gear', 'repair', 'enchant', 'brew'],
  Trade: ['buy', 'sell', 'villagers']
}
const TYPES = [
  { id: 'farm', name: 'Farm an item', fields: ['item', 'count', 'then', 'split', 'endless'] },
  { id: 'food', name: 'Gather food', fields: [], hint: 'Gets whatever food is quickest to reach, such as animals and ripe crops, and cooks it. It stops with about 20 steaks’ worth more than it had, or when it can’t find any more.' },
  { id: 'settle', name: 'A shared home', fields: ['whose'], hint: 'They build a home together 100 to 250 blocks from here: a house with furnaces, a bunkhouse with a bed for each of them, and chests. Bots without a home join one nearby that has room.' },
  { id: 'protect', name: 'Protect a player', fields: ['player'], hint: 'Stays with them and fights off mobs until you stop it. Makes iron gear first if it has none.' },
  { id: 'guard', name: 'Guard a place', fields: ['radius', 'xyz'], hint: 'Walks around it and fights off mobs, and players who attack first, until you stop it. Leave the place empty to guard its home chest, or click a spot on the map. Makes iron gear first if it has none.' },
  { id: 'follow', name: 'Follow a player', fields: ['player'], hint: 'Keeps following until you stop it.' },
  { id: 'goto', name: 'To a place', fields: ['xyz'], hint: 'Or click a spot on the map.' },
  { id: 'come', name: 'To a player', fields: ['player'] },
  { id: 'gear', name: 'Make gear', fields: ['tier'], hint: 'Pickaxe, sword and full armour, starting from nothing if need be.' },
  { id: 'ride', name: 'Ride somewhere', fields: ['vehicle', 'xyz'], hint: 'Or click a spot on the map. It uses a boat, tame horse or minecart nearby, and can make a boat itself. A minecart only goes where the rails go.' },
  { id: 'build', name: 'A building', fields: ['plan', 'around', 'xyz'], hint: 'They fetch the materials themselves, and share the work. Click the map to say where, or leave the place empty and they pick free ground. X, height and Z are its lowest corner.' },
  { id: 'light', name: 'Light an area', fields: ['radius', 'xyz'], hint: 'Puts torches wherever mobs could spawn, as few as it can. Leave the place empty to light the area around the bot. It gets the torches itself.' },
  { id: 'nether', name: 'To the Nether', fields: [], hint: 'Walks through the nearest portal it knows or sees.' },
  { id: 'overworld', name: 'To the Overworld', fields: [], hint: 'Walks through the nearest portal in the Nether.' },
  { id: 'portal', name: 'A Nether portal', fields: ['xyz'], hint: 'Builds a Nether portal and lights it. It gets the obsidian itself if it has none, which takes a while. Leave the place empty to build it near the bot.' },
  { id: 'raid', name: 'Fight off a raid', fields: [], hint: 'Fights the raiders of a village nearby until the raid is over. Several bots do better than one.' },
  { id: 'wither', name: 'Fight the wither', fields: [], hint: 'For a wither that’s already there. It needs good armour, a sword, a bow and 64 arrows.' },
  { id: 'dragon', name: 'Fight the ender dragon', fields: [], hint: 'Goes through an open End portal nearby. It needs good armour, a sword, a bow and 64 arrows, and a stack of cobblestone helps to get across.' },
  { id: 'give', name: 'Give to a player', fields: ['what', 'item', 'count', 'player'] },
  { id: 'chest', name: 'Empty its bag', fields: ['near'], hint: 'Puts everything except its armour and best sword in the chest. The chest has to be within 10 blocks.' },
  { id: 'store', name: 'Put things away', fields: [], hint: 'Puts what it doesn’t need in the chests at home, each thing where it belongs.' },
  { id: 'fill', name: 'Fill the chests', fields: ['item', 'count'], hint: 'Gets this until there are so many in the chests at home. Pick several bots with the same home and they share the work.' },
  { id: 'bring', name: 'Bring from the chests', fields: ['item', 'count', 'player'], hint: 'Takes it out of the chests at home and hands it over.' },
  { id: 'buy', name: 'Buy from villagers', fields: ['item', 'count'], hint: 'Goes to the villager that asks the least. It pays with what it carries, and with what’s in the chests at home.' },
  { id: 'sell', name: 'Sell to villagers', fields: ['item', 'count'], hint: 'Goes to the villager that pays the most.' },
  { id: 'villagers', name: 'See what villagers sell', fields: [], hint: 'Goes round the villagers nearby and remembers what each of them buys and sells.' },
  { id: 'enchant', name: 'Enchant', fields: ['item', 'offer'], hint: 'Uses an enchanting table nearby or at home. The item and the lapis lazuli come out of its bag or the chests at home, and the levels are its own.' },
  { id: 'repair', name: 'Repair gear', fields: [], hint: 'Makes one out of two worn ones, or uses an anvil nearby or at home. The material comes out of its bag or the chests at home, and the anvil costs it levels.' },
  { id: 'brew', name: 'Brew potions', fields: ['potion', 'form', 'count', 'splash'], hint: 'Uses a brewing stand nearby or at home. The ingredients, glass bottles and blaze powder come out of its bag or the chests at home, and it fills the bottles at water nearby.' },
  { id: 'surface', name: 'Dig to the surface', fields: [] },
  { id: 'spar', name: 'Practice fight', fields: ['until'], hint: 'The two bots fight each other.' }
]
for (const t of TYPES) {
  const label = el('label', null, 'type'), radio = el('input')
  radio.type = 'radio'; radio.name = 'type'; radio.value = t.id; radio.checked = t.id === 'farm'
  radio.onchange = () => { showFields(); if (t.id === 'build') showPlans(); if (t.id === 'brew' && $('count').value > 12) $('count').value = 3 }
  label.append(radio, el('span', t.name))
  t.label = label
}
const lastOf = {} // the job chosen last in each group
for (const [group, ids] of Object.entries(GROUPS)) {
  $('types').append(...ids.map(id => TYPES.find(t => t.id === id).label))
  const b = el('button', group)
  b.type = 'button'
  b.onclick = () => {
    const radio = [...$('job').elements.type].find(r => r.value === (lastOf[group] || ids[0]))
    if (radio.checked) return
    radio.checked = true
    radio.dispatchEvent(new Event('change', { bubbles: true }))
  }
  $('groups').append(b)
}
const type = () => TYPES.find(t => t.id === $('job').elements.type.value)
const chosen = () => state ? state.bots.filter(b => picked.has(b.name)) : []

function choose () {
  localStorage.setItem('picked', JSON.stringify([...picked]))
  for (const [n, c] of cards) { c.tick.checked = picked.has(n); c.li.classList.toggle('picked', picked.has(n)) }
  const all = state.bots.length
  put($('how-many'), picked.size ? `${picked.size} of ${all} chosen` : 'Choose all')
  $('all').checked = all > 0 && picked.size === all
  $('all').indeterminate = picked.size > 0 && picked.size < all
  showFields()
}

function showFields () {
  const who = chosen()
  const names = who.map(b => b.name)
  const t = type()
  for (const b of $('groups').children) {
    const isOpen = GROUPS[b.textContent].includes(t.id)
    b.setAttribute('aria-expanded', isOpen)
    if (!isOpen) continue
    lastOf[b.textContent] = t.id
    for (const other of TYPES) other.label.hidden = !GROUPS[b.textContent].includes(other.id)
  }
  const on = new Set(t.fields)
  if (t.id === 'farm') {
    if ($('then').value.match(/give|player/)) on.add('player')
    if (who.length < 2) on.delete('split')
    if ($('endless').checked) for (const f of ['count', 'then', 'player', 'split']) on.delete(f)
  }
  if (t.id === 'give' && $('what').value === 'gear') { on.delete('item'); on.delete('count') }
  if (t.id === 'chest' && $('near').value === 'player') on.add('player')
  if (t.id === 'settle' && $('whose').value) on.add('player')
  if (on.has('player') && $('player').value === '') on.add('other')
  for (const f of document.querySelectorAll('[data-for]')) f.hidden = !on.has(f.dataset.for)
  $('count').max = t.id === 'brew' ? 12 : t.id === 'give' || t.id === 'bring' ? 2304 : 640

  let hint = t.hint || ''
  if (t.id === 'farm') {
    if ($('then').value.startsWith('chest') && on.has('then')) hint += ' Everything except its armour and best sword goes in the chest.'
    if (on.has('count') && who.length > 1 && !$('split').checked) hint += ' Each bot fetches this many.'
  }
  if (t.id === 'spar' && who.length !== 2) hint = 'Choose exactly two bots.'
  if (!who.length) hint = `Tick one or more bots above first. ${hint}`
  const busy = who.filter(b => b.current || b.otherwise)
  if (busy.length) hint += ` “Start now” replaces what ${both(busy.map(b => b.name))} ${busy.length > 1 ? 'are' : 'is'} doing.`
  put($('hint'), hint.trim())

  const ready = who.length > 0 && !(t.id === 'spar' && who.length !== 2)
  put($('now'), who.length > 1 ? `Start now, ${who.length} bots` : who.length ? `Start now, ${names[0]}` : 'Start now')
  $('now').disabled = $('when').disabled = !ready
  $('stop').disabled = !busy.length
  $('leave').disabled = !who.some(b => b.status !== 'off')
  const here = who.filter(b => b.status === 'online')
  $('more').disabled = !who.length
  put($('more-for'), who.length > 4 ? `For ${who.length} bots` : `For ${both(names)}`)
  $('skip').disabled = !here.some(b => b.queue.length)
  $('wake').disabled = !who.some(b => b.status === 'off')
  $('goals-on').disabled = !here.some(b => b.onItsOwn === false)
  $('goals-off').disabled = !here.some(b => b.onItsOwn)
}

for (const id of ['then', 'what', 'near', 'whose', 'player', 'split', 'endless']) $(id).addEventListener('change', showFields)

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
  if (t.id === 'enchant') job.offer = $('offer').value
  if (t.id === 'brew') { job.potion = $('potion').value; job.form = $('form').value; job.splash = $('splash').checked }
  if (t.id === 'light' || t.id === 'guard') {
    const least = t.id === 'guard' ? 4 : 1
    job.radius = Number($('radius').value)
    if (!Number.isInteger(job.radius) || job.radius < least || job.radius > 48) return complain('radius', `It has to be from ${least} to 48 blocks.`)
  }
  if (t.id === 'build') {
    job.plan = $('plan').value
    if (!job.plan) return complain('plan-choose', 'Choose a plan file first.')
    job.clear_all = $('around').value === 'all'
  }
  if (t.id === 'build' || t.id === 'light' || t.id === 'guard' || t.id === 'portal') {
    if (['x', 'y', 'z'].some(k => $(k).value.trim())) {
      for (const k of ['x', 'y', 'z']) {
        job[k] = $(k).value.trim()
        if (!/^-?\d+$/.test(job[k])) return complain(k, 'Give X, height and Z as whole numbers, or leave all three empty.')
      }
    }
  }
  if (t.id === 'spar') job.friendly = $('until').value === 'friendly'
  if (t.id === 'ride') job.vehicle = $('vehicle').value
  if (t.id === 'goto' || t.id === 'ride') {
    for (const k of ['x', 'y', 'z']) {
      job[k] = $(k).value.trim()
      if (k === 'y' && !job[k]) continue
      if (!/^-?\d+$/.test(job[k])) return complain(k, `${k === 'y' ? 'The height' : k.toUpperCase()} has to be a whole number, such as 120 or -45.`)
    }
  }
  return job
}
function complain (id, text) { toast(text, true); $(id).focus(); return null }

// ---- Building plans ----
let planShown = null // { name } of the plan the page has read, for the map. Another one each time, as a file can change.
/** Fills the list of plans, keeping or setting the chosen one. */
async function showPlans (choose) {
  let names = []
  try { names = (await (await fetch('/api/plans')).json()).names || [] } catch { return }
  const was = choose || $('plan').value
  $('plan').replaceChildren(...names.map(n => new Option(n, n)))
  if (names.includes(was)) $('plan').value = was
  showPlan()
}

async function showPlan (file) {
  const name = file?.name || $('plan').value
  planShown = null
  if (!name) return put($('plan-text'), 'No plans yet. Choose a .schem, .schematic, .litematic or .mcstructure file.')
  put($('plan-text'), `Reading ${name}. A big one takes a while.`)
  // A new file goes along as it is, on the line after its name.
  const parts = [JSON.stringify({ name }), ...(file ? ['\n', file] : [])]
  try {
    const r = await fetch('/api/plan', { method: 'POST', headers: { 'x-panel': '1' }, body: new Blob(parts) })
    const j = await r.json()
    // Another may have been chosen meanwhile.
    if (!file && $('plan').value !== name) return
    put($('plan-text'), j.error || j.text)
    if (j.error) return toast(j.error, true)
    planShown = { name: j.name }
    showMap()
    return j
  } catch { put($('plan-text'), ''); toast('The console program is not answering. Is it still running?', true) }
}

$('plan').onchange = () => showPlan()
$('plan-choose').onclick = () => $('plan-file').click()
$('plan-file').onchange = async () => {
  const file = $('plan-file').files[0]
  $('plan-file').value = '' // so the same file can be chosen again
  if (!file) return
  if (file.size > 256 * 1024 * 1024) return toast('That file is too big for a plan. It may be 256 MB at most.', true)
  const told = await showPlan(file)
  if (told) showPlans(told.name)
}

function submit (when) {
  const job = readJob()
  if (!job) return
  const names = chosen().map(b => b.name)
  order('job', { bots: names, job, when }, when === 'now' ? `${both(names)}: job given.` : `Added to the queue of ${both(names)}.`)
}
$('tell').onsubmit = async (e) => {
  e.preventDefault()
  const bots = chosen().map(b => b.name)
  if (!bots.length) return toast('Tick one or more bots above first.', true)
  const r = await ask('tell', { bots, text: $('tell-text').value })
  if (r.error) return toast(r.error, true)
  put($('tell-reply'), r.replies.join('\n'))
  $('tell-text').value = ''
  refresh()
}
$('job').onsubmit = (e) => { e.preventDefault(); if (!$('now').disabled) submit('now') }
$('later').onclick = () => submit('queue')
$('plan-times').onclick = () => { const job = readJob(); if (job) openTiming({ bots: chosen().map(b => b.name), job }) }
$('stop').onclick = () => { const bots = chosen().filter(b => b.current || b.otherwise).map(b => b.name); order('stop', { bots }, `Stopped ${both(bots)}.`) }
$('leave').onclick = () => { const bots = chosen().filter(b => b.status !== 'off').map(b => b.name); order('leave', { bots }, `${both(bots)} ${bots.length > 1 ? 'are' : 'is'} leaving.`) }

$('skip').onclick = () => { const bots = chosen().filter(b => b.status === 'online' && b.queue.length).map(b => b.name); order('skip', { bots }, `${both(bots)}: on to the next job.`) }
for (const [id, on] of [['goals-on', true], ['goals-off', false]]) $(id).onclick = () => turnGoals(chosen().filter(b => b.status === 'online' && b.onItsOwn === !on).map(b => b.name), on)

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
  const score = (n) => n === words.join(' ') ? 0 : n.startsWith(words.join(' ')) ? 1 : words.every(w => n.split(' ').some(p => p.startsWith(w))) ? 2 : 3
  return items.filter(i => words.every(w => i[1].toLowerCase().includes(w)))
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

// ---- Map ----
const showMap = liveMap({ $, el, put, both, toast, order, ask, openTiming: (what) => openTiming(what), openBot: (name) => openBot(name), get plan () { return type().id === 'build' ? planShown : null }, get state () { return state }, get picked () { return picked } })

// ---- Jobs on a schedule ----
const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
let timed = null // what the dialog is about: { bots, job } for a new schedule, { id } for one there is

DAYS.forEach((day, n) => {
  const label = el('label', null, 'type'), tick = el('input')
  tick.type = 'checkbox'; tick.value = n; tick.setAttribute('aria-label', day)
  label.append(tick, el('span', day.slice(0, 3)))
  $('timing-days').append(label)
})
const dayTicks = () => [...$('timing-days').querySelectorAll('input')]

function addTime (minutes) {
  const row = el('span', null, 'time'), time = el('input'), remove = el('button', 'Remove')
  time.type = 'time'; time.required = true; time.setAttribute('aria-label', 'Time')
  time.value = [Math.floor(minutes / 60), minutes % 60].map(n => String(n).padStart(2, '0')).join(':')
  remove.type = 'button'; remove.setAttribute('aria-label', 'Remove this time')
  remove.onclick = () => { row.remove(); showTiming() }
  row.append(time, remove)
  $('timing-times').append(row)
  showTiming()
  return time
}

function showTiming () {
  const isEvery = $('timing-form').elements.how.value === 'every'
  $('timing-at').hidden = isEvery
  $('timing-every').hidden = !isEvery
  $('timing-count').disabled = !isEvery // or the hidden ones would keep the form from being sent
  const rows = [...$('timing-times').children]
  for (const row of rows) { row.querySelector('input').disabled = isEvery; row.querySelector('button').hidden = rows.length < 2 }
  $('timing-more').hidden = rows.length >= 24
}
$('timing-form').onchange = showTiming
$('timing-more').onclick = () => {
  const last = $('timing-times').lastElementChild?.querySelector('input').value.split(':').map(Number)
  addTime(last?.length === 2 ? (last[0] * 60 + last[1] + 60) % 1440 : 480).focus()
}

/** Asks when. `what` is { bots, job, done } for a new schedule, or one there is. */
function openTiming (what) {
  timed = what
  const { at, every } = what.timing || { at: { times: [480], days: [0, 1, 2, 3, 4, 5, 6] } }
  $('timing-form').elements.how.value = every ? 'every' : 'at'
  $('timing-times').replaceChildren()
  for (const t of at?.times || [480]) addTime(t)
  for (const d of dayTicks()) d.checked = !at || at.days.includes(Number(d.value))
  const unit = every ? [1440, 60, 1].find(u => every % u === 0) : 60
  $('timing-unit').value = unit
  $('timing-count').value = every ? every / unit : 2
  $('timing-first').checked = !!what.first
  $('timing-join').checked = !!what.join
  const hasPlace = what.dimension != null || what.job?.x != null
  $('timing-world').hidden = !hasPlace
  if (hasPlace) {
    const first = state.bots.find(b => what.bots.includes(b.name) && b.dimension != null)
    $('timing-dimension').value = what.dimension ?? $('x').dataset.dimension ?? first?.dimension ?? 0
    // Map selections and existing schedules already have a fixed dimension.
    $('timing-dimension').disabled = what.dimension != null
  }
  put($('timing-title'), what.id ? 'Change the schedule' : 'Do this job on a schedule')
  const names = both(what.id ? what.bots.map(b => b.name) : what.bots)
  put($('timing-job'), what.id ? `${what.label}, by ${names}` : `For ${names}.`)
  // The console may run on another computer, with another time zone.
  const here = new Date(), [h, m] = state.clock.split(':').map(Number)
  const apart = Math.abs(h * 60 + m - here.getHours() * 60 - here.getMinutes())
  const isOff = Math.min(apart, 1440 - apart) > 2
  put($('timing-clock'), isOff ? `The console’s clock says ${state.clock}, which isn’t the time here. These times are by the console’s clock.` : `The console’s clock says ${state.clock}.`)
  $('timing-clock').className = isOff ? 'warn' : 'dim'
  showTiming()
  $('timing').showModal()
}
$('timing-close').onclick = () => $('timing').close()
$('timing-form').onsubmit = async (e) => {
  e.preventDefault()
  let timing
  if ($('timing-form').elements.how.value === 'every') timing = { every: Number($('timing-count').value) * Number($('timing-unit').value) }
  else {
    const days = dayTicks().filter(d => d.checked).map(d => Number(d.value))
    if (!days.length) return toast('Choose a day.', true)
    timing = { at: { times: [...$('timing-times').querySelectorAll('input')].map(i => { const [h, m] = i.value.split(':').map(Number); return h * 60 + m }), days } }
  }
  const { id, bots, job, done } = timed
  const dimension = $('timing-world').hidden ? undefined : Number($('timing-dimension').value)
  const r = await ask('schedule', { ...(id ? { id } : { bots, job }), rules: { timing, dimension, first: $('timing-first').checked, join: $('timing-join').checked } })
  if (r.error) return toast(r.error, true)
  $('timing').close()
  toast(`Saved. The next time is ${r.next}.`)
  done?.()
  refresh()
}

const RAN = { done: 'done', failed: 'failed', stopped: 'stopped', skipped: 'skipped' }
/** How each bot is getting on with it. With many bots, only how many. */
function runLines (s) {
  const endless = (name) => state.bots.find(b => b.name === name)?.current?.endless
  const doing = (b) => b.doing === 'running' ? 'busy with it now' : b.doing === 'waiting' ? `will do it ${endless(b.name) ? 'once you stop its current job, which has no end' : 'as soon as it can'}` : ''
  const last = (b) => b.last ? `${RAN[b.last.result]} ${b.last.at}${b.last.message && b.last.result !== 'done' ? `. ${b.last.message}` : ''}` : ''
  if (s.bots.length <= 4) return s.bots.map(b => [doing(b), last(b)].filter(Boolean).join('. Last time: ')).map((t, i) => t && `${s.bots[i].name}: ${t}`).filter(Boolean)
  const count = (text, n) => n && `${n} ${text}`
  const ran = Object.keys(RAN).map(k => count(RAN[k], s.bots.filter(b => b.last?.result === k).length)).filter(Boolean)
  const now = [count('busy with it now', s.bots.filter(b => b.doing === 'running').length), count('still to do it', s.bots.filter(b => b.doing === 'waiting').length)].filter(Boolean)
  return [now.join(', '), ran.length && `Last time: ${ran.join(', ')}`].filter(Boolean)
}

let shownSchedules = ''
function showSchedules () {
  const all = state.schedules.map(s => ({ s, lines: runLines(s) }))
  const key = JSON.stringify(all)
  if (shownSchedules === key || openMenu()?.id.startsWith('schedule-')) return // not from under the mouse
  shownSchedules = key
  put($('schedule-count'), all.length)
  $('schedule-count').hidden = !all.length
  // Whoever is on a button with the keyboard stays there.
  const at = document.activeElement?.dataset?.schedule
  $('schedules-none').hidden = all.length > 0
  $('schedule-list').replaceChildren(...all.map(({ s, lines }) => {
    const li = el('li'), text = el('div'), row = el('div', null, 'pop'), more = el('button', '⋯', 'dots')
    row.id = `schedule-${s.id}`; row.popover = 'auto'
    more.type = 'button'; more.dataset.schedule = s.id; more.setAttribute('aria-label', `More for ${s.label}`); more.setAttribute('popovertarget', row.id)
    const button = (name, run) => { const b = el('button', name); b.type = 'button'; b.setAttribute('aria-label', `${name}: ${s.label}`); b.onclick = run; row.append(b) }
    const names = s.bots.length > 4 ? `${s.bots.length} bots` : both(s.bots.map(b => b.name))
    text.append(el('strong', s.label), el('div', `${s.when}, by ${names}. ${s.on ? `Next: ${s.next}.` : 'Paused.'}`, s.on ? '' : 'warn'), ...lines.map(l => el('div', l, 'dim')))
    button('Do it now', () => order('schedule-now', { id: s.id }, 'Job given.'))
    button('Change', () => openTiming(s))
    button(s.on ? 'Pause' : 'Go on', () => order('schedule-on', { id: s.id, on: !s.on }))
    button('Remove', () => order('schedule-remove', { id: s.id }, `No longer planned: ${s.label}.`))
    li.append(text, more, row)
    return li
  }))
  if (at) document.querySelector(`[data-schedule="${at}"]`)?.focus()
}

// ---- Shared homes ----
let shownHomes = ''
async function showHomes () {
  if ($('page-homes').hidden) return
  let homes
  try { ({ homes } = await (await fetch('/api/homes')).json()) } catch { return } // the rest of the page says so
  if (!homes) return
  const cooks = state.bots.filter(b => b.cook).map(b => b.name)
  const key = JSON.stringify([homes, cooks])
  if (shownHomes === key) return
  shownHomes = key
  $('homes-none').hidden = homes.length > 0
  $('home-list').replaceChildren(...homes.map(h => {
    const li = el('li'), cook = h.members.find(n => cooks.includes(n))
    li.append(el('strong', h.at ? `${h.isBegun ? 'Home' : 'A new home'} at ${h.at.join(', ')}` : 'A new home, still looking for a place'),
      el('div', h.members.length ? `${h.members.length} ${h.members.length === 1 ? 'bot' : 'bots'}: ${both(h.members)}.` : 'Nobody lives here now.'))
    if (cook) li.append(el('div', `${cook} looks after the food.`, 'dim'))
    return li
  }))
}
tabs(document.querySelector('#work .tabs'), showHomes)

// ---- One bot, opened ----
let opened = null
let lastLine = 0
let drawn = {}
const drawBag = showBag($('open-bag'))
const showPage = tabs(document.querySelector('#open .tabs'), (id) => { if (id === 'tab-log') $('open-log').scrollTop = $('open-log').scrollHeight })
$('skin-change').onclick = () => { showPage('tab-skin'); $('tab-skin').focus() }

function openBot (name) {
  opened = name
  lastLine = 0
  drawn = {}
  drawBag({ armour: [], items: [], offhand: null, skin: undefined })
  $('open-log').replaceChildren()
  put($('open-name'), name)
  showPage('tab-bag')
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
  $('open-goals').hidden = !here || b.onItsOwn === null
  $('open-goals').setAttribute('aria-pressed', !!b.onItsOwn)
  $('open-goals').title = 'On its own, a bot without orders works on a home, tools, iron and diamond gear and food'
  $('open-goals').onclick = () => turnGoals([name], !b.onItsOwn)
  $('open-cook').hidden = !here || !b.onItsOwn || b.cook !== false
  $('open-cook').title = 'One bot of each shared home hunts, harvests and cooks for all of them'
  $('open-cook').onclick = () => order('cook', { bots: [name], on: true }, `${name} now looks after the food for its home.`)
  $('open-skill').hidden = !here || b.skilled === null
  $('open-skill').setAttribute('aria-pressed', !!b.skilled)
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
      li.append(el('span', j.scheduled ? `${j.label} (on a schedule)` : j.label), x)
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
  drawBag({ armour: b.armour, offhand: b.offhand, items: b.items, held: b.held_slot })
  $('open-page').hidden = $('open-more').hidden = !up
  $('open-page').href = `/bot/${name}/`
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
  if (atEnd && !$('page-log').hidden) box.scrollTop = box.scrollHeight
}
$('open-stop').onclick = () => order('stop', { bots: [opened] }, `${opened} has stopped its job.`)
$('open-leave').onclick = () => order('leave', { bots: [opened] }, `${opened} is leaving.`)
$('open-start').onclick = () => startBot(opened)
$('open-skip').onclick = () => order('skip', { bots: [opened] })
$('open-clear').onclick = () => order('clear', { bots: [opened] }, 'Queue cleared.')

// ---- Skins ----
let builtIn // their names, asked for once
async function showSkin (name, { waiting }) {
  let skin
  try {
    builtIn ||= await (await fetch('/api/skins')).json()
    skin = await (await fetch(`/api/skin?name=${encodeURIComponent(name)}`)).json()
  } catch { delete drawn.skin; return }
  if (opened !== name) return
  drawBag({ skin: skin.rgba ? skin : null })
  const later = waiting ? ' Others will see it the next time the bot joins.' : ''
  put($('skin-text'), skin.error || (skin.built_in ? `The ${skin.built_in}.${later}` : `Its own picture, with ${skin.arms} arms.${later}`))
  $('skin-built-in').replaceChildren(...builtIn.map(which => {
    const b = document.createElement('button'), face = document.createElement('canvas'), picture = new Image()
    b.type = 'button'
    b.title = which[0].toUpperCase() + which.slice(1)
    b.setAttribute('aria-label', b.title)
    b.setAttribute('aria-pressed', String(which === skin.built_in))
    face.width = face.height = 8
    picture.onload = () => { for (const x of [8, 40]) face.getContext('2d').drawImage(picture, x, 8, 8, 8, 0, 0, 8, 8) }
    picture.src = `/skins/${which}`
    b.append(face)
    b.onclick = () => order('skin', { bot: name, built_in: which }, `${name} is now the ${which}. It shows the next time the bot joins.`)
    return b
  }))
  $('skin-arms').hidden = !skin.arms || !!skin.built_in
  put($('skin-arms'), skin.arms === 'slim' ? 'Use wide arms' : 'Use slim arms')
  $('skin-arms').onclick = () => order('skin', { bot: name, arms: skin.arms === 'slim' ? 'wide' : 'slim' }, 'Saved. It shows the next time the bot joins.')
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

// ---- Who the bots listen to in game chat ----
let shownListeners = ''
function showListeners () {
  const names = state.listeners
  const others = state.people.filter(p => !p.bot && !names.some(n => n.toLowerCase() === p.name.toLowerCase())).map(p => p.name)
  const key = JSON.stringify([names, others])
  if (shownListeners === key) return
  shownListeners = key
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

// ---- Settings and quitting ----
let shown = false
const showSettings = tabs($('setup-tabs'))
function showButtons () {
  shown = true
  $('app-buttons').hidden = false
  if (!state.outside) {
    $('quit').hidden = false
    new EventSource('/api/window') // open as long as this page is
  }
  if (!state.ready) openSetup()
}

async function openSetup () {
  $('setup-tabs').hidden = !state.ready
  if (!$('setup').open) showSettings('set-server')
  $('setup-form').hidden = state.fixed
  if (state.outside) put($('setup-same'), 'Use the server’s address on your network, not 127.0.0.1, even if it runs on the same machine as the bots.')
  $('limit').hidden = !state.ready // there's nowhere to keep this yet, nor what's on the other pages
  const s = await (await fetch('/api/settings')).json()
  $('setup-host').value = s.host
  $('setup-port').value = s.port
  $('ore-in-sight').checked = s.onlyOreInSight
  $('chores').checked = s.autoChores
  $('own-gear').checked = s.autoGear
  $('warn').checked = s.warnPlayers
  $('home-size').value = s.homeSize
  $('home-size').max = s.largestHome
  $('most-bots').value = s.maxBots
  $('most-bots').max = s.highestMaxBots
  put($('setup-version'), s.version)
  $('setup-form').elements.signin.value = s.offline ? 'offline' : 'microsoft'
  $('setup-close').hidden = !s.ready
  setupResult('')
  if (!$('setup').open) $('setup').showModal()
}
function setupResult (text, cls = '') { put($('setup-result'), text); $('setup-result').className = cls }
const readSetup = () => ({ host: $('setup-host').value.trim(), port: Number($('setup-port').value), offline: $('setup-form').elements.signin.value === 'offline' })
async function ask (what, body) {
  try {
    return await (await fetch(`/api/${what}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-panel': '1' }, body: JSON.stringify(body) })).json()
  } catch { return { error: 'The console program is not answering. Close this window and start it again.' } }
}
for (const [id, what] of [['ore-in-sight', 'ore'], ['chores', 'chores'], ['own-gear', 'own-gear'], ['warn', 'warn']]) {
  const box = $(id)
  box.onchange = async () => {
    const on = box.checked
    box.disabled = true
    const r = await ask(what, { on })
    box.disabled = false
    if (r.error) { box.checked = !on; return toast(r.error, true) }
    toast(r.restart ? 'Saved. Bots that are already playing change when you start them again.' : 'Saved.')
  }
}
$('home').onsubmit = async (e) => {
  e.preventDefault()
  const size = Number($('home-size').value)
  await order('home-size', { most: size }, 'Saved. Bots that are already playing change when you start them again.')
}
$('most').onsubmit = async (e) => {
  e.preventDefault()
  const most = Number($('most-bots').value)
  await order('most', { most }, `Saved. Up to ${most} ${most === 1 ? 'bot' : 'bots'} may run at once.`)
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
$('setup-close').onclick = () => $('setup').close()
$('setup').oncancel = (e) => { if ($('setup-close').hidden) e.preventDefault() }

$('quit').onclick = () => {
  const up = state.bots.filter(b => b.status !== 'off').map(b => b.name)
  put($('quit-text'), up.length ? `${both(up)} ${up.length > 1 ? 'leave' : 'leaves'} the server now, and will be back when you start the console again. You can also just close this window: then everything goes on.` : 'No bots are running.')
  $('quitting').showModal()
}
$('quit-cancel').onclick = () => $('quitting').close()
$('quit-now').onclick = async () => {
  for (const b of $('quitting').querySelectorAll('button')) b.disabled = true
  put($('quit-text'), 'Closing. This can take a few seconds…')
  const r = await ask('quit', {})
  for (const b of $('quitting').querySelectorAll('button')) b.disabled = false
  $('quitting').close()
  if (r.error) return toast(r.error, true)
  window.close() // where the browser allows it
  setTimeout(refresh, 600)
}

// ---- Keeping up to date ----
async function refresh () {
  try {
    state = await (await fetch('/api/state')).json()
  } catch {
    put($('summary'), 'The console program is not running. To go on, start it again.')
    $('summary').className = 'bad'
    put($('players'), '')
    $('players').className = 'dim'
    return
  }
  showBots()
  showPeople()
  showListeners()
  showSchedules()
  showHomes()
  choose()
  showMap()
  showOpened()
}
fetch('/api/items').then(r => r.json()).then(i => { items = i }).catch(() => {})
refresh()
setInterval(refresh, 1000)
