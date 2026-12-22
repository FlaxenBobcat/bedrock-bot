// Benchmark: how long it takes to get each of a fixed list of items, starting
// from the same place with an empty bag. Run it with `bench <version> <x> <z>
// all` (or names instead of `all`) in the CMD file. Each result is added to bench-results.jsonl;
// `node bench.js` prints the table.

const fs = require('fs')
const path = require('path')
const FILE = process.env.BOT_BENCH || path.join(__dirname, 'bench-results.jsonl')
const LIMIT_MINUTES = 8 // give up on an item after this long

// Each takes the worker and returns a job. `get` is the planner; before it was
// written there were only `make` and `mine`, kept here for the first row.
const any = (w, name, count, old) => w.obtain ? w.obtain(name, count) : old ? old() : w.make(name, count)
const farm = (label, token, n) => ({ label: `Farm ${label}`, run: (w, s) => w.farm(token, null, n, s.farm), check: (w) => w.count(token) >= n })
const FARM = {
  f_cobblestone: farm('16 cobblestone', 'cobblestone', 16),
  f_iron: farm('3 iron', 'iron_ingot', 3),
  f_coal: farm('5 coal', 'coal', 5),
  f_diamond: farm('1 diamond', 'diamond', 1),
  f_oak_log: farm('16 oak logs', 'oak_log', 16),
  f_sand: farm('16 sand', 'sand', 16),
  f_wool: farm('3 wool', 'wool', 3),
  f_cooked_beef: farm('2 cooked beef', 'cooked_beef', 2)
}
// From an empty bag, starting after dark.
const atNight = (f) => ({ ...f, label: f.label + ' at night', night: true })
const ITEMS = {
  n_oak_log: atNight(FARM.f_oak_log),
  n_iron: atNight(FARM.f_iron),
  ...FARM,
  planks: { label: '16 oak planks', run: (w) => any(w, 'oak_planks', 16, () => w.get('planks', 16)), check: (w) => w.count('planks') >= 16 },
  stone_tools: {
    label: 'Stone tools (4)',
    run: (w) => w.obtainAll
      ? w.obtainAll({ stone_pickaxe: 1, stone_axe: 1, stone_shovel: 1, stone_sword: 1 })
      : (function * () { for (const t of ['pickaxe', 'axe', 'shovel', 'sword']) yield * w.make('stone_' + t) })(),
    check: (w) => ['pickaxe', 'axe', 'shovel', 'sword'].every(t => w.count('stone_' + t))
  },
  torches: { label: '8 torches', run: (w) => any(w, 'torch', 8), check: (w) => w.count('torch') >= 8 },
  meat: {
    label: '10 cooked meat',
    run: (w) => any(w, 'cooked_meat', 10, () => w.make('cooked_beef', 10)),
    check: (w) => w.inv.items.reduce((t, i) => t + (/^cooked_(beef|porkchop|mutton|chicken|rabbit)$/.test(w.inv.nameOf(i)) ? i.count : 0), 0) >= 10
  },
  bucket: { label: 'Bucket', run: (w) => any(w, 'bucket', 1), check: (w) => w.count('bucket') },
  shield: { label: 'Shield', run: (w) => any(w, 'shield', 1), check: (w) => w.owns('shield') },
  iron_gear: { label: 'Iron gear (6 pieces)', run: (w) => w.gear('iron'), check: (w) => ['pickaxe', 'sword', 'helmet', 'chestplate', 'leggings', 'boots'].every(k => w.hasAtLeast('iron', k)) }
}

function * walk (w, p, range) {
  // Out in the open, not in a tunnel underneath.
  const open = (x, y, z) => { for (let h = y + 2; h < y + 40; h++) if (w.isSolid({ x, y: h, z }) && !/leaves|log/.test(w.bot.world.info(x, h, z).name)) return false; return y > 60 }
  return yield * w.travel((x, y, z) => Math.hypot(x - p.x, z - p.z) <= range && open(x, y, z), w.estimateTo({ ...p, y: 68 }), 12)
}

// Throw away everything, armour included.
function * empty (w) {
  const { inv } = w
  {
    inv.refresh() // or it's refused: the ids of things just crafted have changed
    yield * w.wait(25)
    let opened = !!inv.screen
    if (!opened) { inv.withScreen(() => { opened = true }); yield * w.until(() => opened, 30) }
    for (const list of [inv.items, inv.armour]) {
      for (let slot = 0; slot < list.length; slot++) {
        if (!list[slot].network_id) continue
        const armour = list === inv.armour
        const source = armour ? inv.slotInfo({ slot, armour }) : w.slotInfo({ slot })
        yield * w.ask([{ type_id: 'drop', legacy_type_id: 3, count: list[slot].count, source, randomly: false }], `dropped ${inv.nameOf(list[slot])}`)
      }
    }
    inv.closeScreen()
    inv.refresh()
  }
}

// state: which item we're on, since dying starts the job again from the top.
function * bench (w, names, start, version, state) {
  for (; state.index < names.length; state.index++, state.began = null) {
    const name = names[state.index]
    const item = ITEMS[name]
    let error = ''
    if (!state.began) {
      // Drop things well away from the start, or they'd be picked up again.
      // and what they leave lying is picked up again if we hang about.
      const { inv } = w
      if (item.night && !w.isNight()) yield * walk(w, start, 8) // be there when it gets dark
      while (item.night ? !w.isNight() : w.isNight?.()) yield {} // only days are worth comparing, and it would start with nothing in hand
      // The way there isn't part of the test: go armed.
      if (w.beforeDark && Math.hypot(w.bot.feet().x - start.x, w.bot.feet().z - start.z) > 60 && !['wooden_sword', 'stone_sword', 'iron_sword'].some(s => w.count(s))) {
        try { yield * w.obtain('wooden_sword', 1) } catch (e) { w.bot.log(`No sword for the way: ${e.message}`) }
      }
      for (let round = 0; round < 4; round++) {
        error = ''
        yield * walk(w, { x: start.x - 30, z: start.z + round * 8 }, 4)
        // Throw them away from where we go next, or we'd walk into them.
        const at = w.bot.feet()
        for (let i = 0; i < 12; i++) yield { look: w.bot.face({ x: at.x - 10, y: at.y + 1.5, z: at.z }) }
        yield * empty(w)
        if (!(yield * walk(w, start, 4))) error = "couldn't get to the start"
        inv.refresh()
        yield * w.wait(25)
        if (!error && ![...inv.items, ...inv.armour].some(i => i.network_id && !/_sapling|leaf_litter|^stick$|apple/.test(inv.nameOf(i)))) break
        error ||= "couldn't empty the bag"
      }
      w.table = null
      w.skip.clear()
      state.began = Date.now()
      state.deaths = 0
      state.farm = {}
      state.night = !!w.isNight?.()
    } else state.deaths++
    const { began, deaths } = state
    const job = item.run(w, state)
    try {
      while (!error) {
        const r = job.next()
        if (r.done) break
        if (Date.now() - began > LIMIT_MINUTES * 60000) { error = `over ${LIMIT_MINUTES} minutes`; break }
        yield r.value || {}
      }
    } catch (e) { error = e.message; if (!e.constructor.name.includes('Failure')) w.bot.log(e.stack) } finally { job.return() }
    yield * w.until(() => item.check(w), 20)
    const ok = !error && !!item.check(w)
    const result = { version, item: name, ok, seconds: Math.round((Date.now() - began) / 1000), error: ok ? '' : error || 'finished without it', at: new Date().toISOString(), deaths, night: state.night }
    fs.appendFileSync(FILE, JSON.stringify(result) + '\n')
    w.bot.log(`BENCH ${JSON.stringify(result)}`)
  }
}

function table () {
  const rows = fs.existsSync(FILE) ? fs.readFileSync(FILE, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse) : []
  const versions = [...new Set(rows.map(r => r.version))]
  const cell = (v, item) => {
    const runs = rows.filter(r => r.version === v && r.item === item)
    if (!runs.length) return '-'
    const good = runs.filter(r => r.ok).map(r => r.seconds).sort((a, b) => a - b)
    const median = good.length ? `${good[(good.length - 1) >> 1]} s` : 'failed'
    return runs.length > 1 || good.length < runs.length ? `${median} (${good.length} of ${runs.length} worked)` : median
  }
  return [`| Item | ${versions.join(' | ')} |`, `|---${'|---'.repeat(versions.length)}|`,
    ...Object.entries(ITEMS).map(([k, i]) => `| ${i.label} | ${versions.map(v => cell(v, k)).join(' | ')} |`)].join('\n')
}

module.exports = { bench, ITEMS }
if (require.main === module) console.log(table())
