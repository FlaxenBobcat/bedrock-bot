const $ = (id) => document.getElementById(id)
const el = (tag, text, cls) => { const e = document.createElement(tag); if (text != null) e.textContent = text; if (cls) e.className = cls; return e }
const ARMOUR = ['No helmet', 'No chestplate', 'No leggings', 'No boots']

async function command (name, ...args) {
  $('reply').textContent = ''
  try {
    const r = await fetch('command', { method: 'POST', headers: { 'content-type': 'application/json', 'x-panel': '1' }, body: JSON.stringify({ name, args }) })
    const j = await r.json()
    $('reply').textContent = j.reply || j.error || ''
  } catch { $('reply').textContent = "Couldn't reach the bot." }
  refresh()
}

function slot (item, empty = '') {
  const s = el('div', item ? item.name : empty, 'slot' + (item ? '' : ' dim'))
  if (!item) return s
  s.title = item.name
  if (item.count > 1) s.append(el('span', item.count, 'count'))
  if (item.max) {
    const left = Math.max(0, item.max - item.damage)
    s.title += `: ${left} of ${item.max} durability left`
    const wear = el('div', null, 'wear'), i = el('i')
    i.style.width = 100 * left / item.max + '%'
    i.style.background = left / item.max > 0.5 ? 'var(--good)' : left / item.max > 0.2 ? 'var(--hunger)' : 'var(--health)'
    wear.append(i); s.append(wear)
  }
  return s
}

// Only touch parts of the page that changed, so buttons keep focus.
const shown = {}
function draw (key, data, render) {
  const text = JSON.stringify(data)
  if (shown[key] === text) return
  shown[key] = text
  render()
}

function meter (id, value, extra) {
  $(id).querySelector('b').textContent = `${Math.ceil(value)} / 20${extra ? ` (+${Math.ceil(extra)})` : ''}`
  $(id).querySelector('i').style.width = Math.min(100, value * 5) + '%'
}

let lastLog = 0
function show (s) {
  document.title = `${s.name}: ${s.task}`
  $('name').textContent = s.name
  $('connection').textContent = s.online ? 'Online' : 'Offline'
  $('connection').className = s.online ? '' : 'off'
  $('place').textContent = s.position ? `${s.position.x}, ${s.position.y}, ${s.position.z}` : ''
  $('task').textContent = s.task
  $('order').textContent = s.order || ''
  meter('health', s.health, s.absorption)
  meter('hunger', s.hunger)
  draw('armour', s.armour, () => $('armour').replaceChildren(...s.armour.map((i, n) => slot(i, ARMOUR[n]))))
  draw('items', [s.items, s.held], () => {
    const all = s.items.map((i) => slot(i))
    all[s.held]?.classList.add('held')
    $('hotbar').replaceChildren(...all.slice(0, 9))
    $('bag').replaceChildren(...all.slice(9))
  })
  draw('players', [s.players.map(p => p.name), s.following], () => {
    $('players').replaceChildren(...(s.players.length
      ? s.players.map(p => {
        const row = el('div', null, 'player')
        const name = el('span', p.name)
        name.append(el('br'), el('small', '', 'dim'))
        const follow = el('button', s.following === p.name ? 'Following' : 'Follow', s.following === p.name ? '' : 'main')
        follow.disabled = s.following === p.name
        follow.onclick = () => command('follow', p.name)
        const come = el('button', 'Go to them')
        come.onclick = () => command('come', p.name)
        const guard = el('button', 'Guard')
        guard.onclick = () => command('guard', p.name)
        row.append(name, follow, come, guard)
        return row
      })
      : [el('p', 'Nobody else is online.', 'dim')]))
  })
  s.players.forEach((p, n) => { const d = $('players').children[n]?.querySelector('small'); if (d) d.textContent = `${p.distance} blocks away` })
  const log = $('log')
  const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 40
  if (s.log.length && s.log.at(-1).id < lastLog) { lastLog = 0; log.replaceChildren() } // the bot restarted
  for (const line of s.log) {
    if (line.id <= lastLog) continue
    lastLog = line.id
    const row = el('div')
    row.append(el('time', line.time), line.text)
    log.append(row)
    if (log.children.length > 300) log.firstChild.remove()
  }
  if (atEnd) log.scrollTop = log.scrollHeight
}

async function refresh () {
  try { show(await (await fetch('state')).json()) } catch {
    $('connection').textContent = 'The bot program is not running'
    $('connection').className = 'off'
  }
}

$('goto').onsubmit = (e) => {
  e.preventDefault()
  const f = e.target.elements
  const v = [f.x, f.y, f.z].map(i => i.value.trim()).filter(Boolean)
  command('goto', ...v)
}
$('mine').onsubmit = (e) => {
  e.preventDefault()
  command('mine', e.target.elements.what.value, e.target.elements.count.value)
}
for (const b of document.querySelectorAll('[data-gear]')) b.onclick = () => command('gear', b.dataset.gear)
$('surface').onclick = () => command('surface')
$('stop').onclick = () => command('stop')
refresh()
setInterval(refresh, 500)
