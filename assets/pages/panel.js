const $ = (id) => document.getElementById(id)
const el = (tag, text, cls) => { const e = document.createElement(tag); if (text != null) e.textContent = text; if (cls) e.className = cls; return e }
const drawBag = showBag($('bag'))

async function command (name, ...args) {
  $('reply').textContent = ''
  try {
    const r = await fetch('command', { method: 'POST', headers: { 'content-type': 'application/json', 'x-panel': '1' }, body: JSON.stringify({ name, args }) })
    const j = await r.json()
    $('reply').textContent = j.reply || j.error || ''
  } catch { $('reply').textContent = "Couldn't reach the bot." }
  refresh()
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
  drawBag({ armour: s.armour, offhand: s.offhand, items: s.items, held: s.held })
  // It wears a new skin from the next time it joins.
  draw('skin', s.online, async () => {
    try { drawBag({ skin: await (await fetch('skin')).json() }) } catch { delete shown.skin }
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
$('tell').onsubmit = (e) => {
  e.preventDefault()
  command('tell', e.target.elements.text.value)
  e.target.reset()
}
for (const b of document.querySelectorAll('[data-gear]')) b.onclick = () => command('gear', b.dataset.gear)
$('food').onclick = () => command('food')
$('surface').onclick = () => command('surface')

// ---- Building plans ----
const plans = $('build').elements.plan
async function showPlan (file) {
  const name = file?.name || plans.value
  if (!name) { $('plan-text').textContent = 'No plans yet. Choose a .schem, .schematic, .litematic or .mcstructure file.'; return }
  $('plan-text').textContent = `Reading ${name}. A big one takes a while.`
  // A new file goes along as it is, on the line after its name.
  const parts = [JSON.stringify({ name }), ...(file ? ['\n', file] : [])]
  try {
    const r = await fetch('plan', { method: 'POST', headers: { 'x-panel': '1' }, body: new Blob(parts) })
    const j = await r.json()
    // Another may have been chosen meanwhile.
    if (!file && plans.value !== name) return
    $('plan-text').textContent = j.text || j.error
    return j.error ? undefined : j
  } catch { $('plan-text').textContent = "Couldn't reach the bot." }
}
async function showPlans (choose) {
  let names = []
  try { names = (await (await fetch('plans')).json()).names || [] } catch { return }
  const was = choose || plans.value
  plans.replaceChildren(...names.map(n => new Option(n, n)))
  if (names.includes(was)) plans.value = was
  showPlan()
}
plans.onchange = () => showPlan()
$('plan-choose').onclick = () => $('plan-file').click()
$('plan-file').onchange = async () => {
  const file = $('plan-file').files[0]
  $('plan-file').value = '' // so the same file can be chosen again
  if (!file) return
  if (file.size > 256 * 1024 * 1024) { $('plan-text').textContent = 'That file is too big for a plan. It may be 256 MB at most.'; return }
  const told = await showPlan(file)
  if (told) showPlans(told.name)
}
$('build').onsubmit = (e) => {
  e.preventDefault()
  if (!plans.value) return
  const at = e.target.elements.at.value.trim().split(/[\s,]+/).filter(Boolean)
  if (at.length && at.length !== 3) { $('reply').textContent = 'A place is three numbers: x, height and z.'; return }
  command('build', plans.value, ...(at.length ? ['at', ...at, ...(e.target.elements.around.value ? ['clear-all'] : [])] : []))
}
showPlans()
$('stop').onclick = () => command('stop')
refresh()
setInterval(refresh, 500)
