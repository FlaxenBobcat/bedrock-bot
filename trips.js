// Times real trips on the server through the control panel of a running bot:
//   node trips.js [--port 8431] [--limit 60] 174,380 230,380 ...
// Each point is x,z or x,y,z. Prints one line for each trip and a total.
const args = process.argv.slice(2)
const opt = (name, value) => { const i = args.indexOf('--' + name); return i < 0 ? value : Number(args.splice(i, 2)[1]) }
const port = opt('port', 8431)
const limit = opt('limit', 60) // seconds for each trip
const url = `http://localhost:${port}`
const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
const state = async () => (await fetch(url + '/state')).json()
const order = (name, list) => fetch(url + '/command', { method: 'POST', headers: { 'x-panel': '1' }, body: JSON.stringify({ name, args: list }) })

async function main () {
  let arrived = 0
  let total = 0
  let blocks = 0
  for (const point of args) {
    const to = point.split(',').map(Number)
    const [x, z] = [to[0], to[to.length - 1]]
    const before = await state()
    const last = before.log.at(-1)?.id ?? 0
    const from = before.position
    const began = Date.now()
    await order('goto', point.split(','))
    let now = before
    let still = 0 // ms spent not moving
    let stall = 0 // and in one go
    let seen = Date.now()
    let ended = 'ran out of time'
    const lines = []
    while (Date.now() - began < limit * 1000) {
      await sleep(200)
      const old = now.position
      now = await state()
      for (const l of now.log) if (l.id > Math.max(last, lines.at(-1)?.id ?? 0)) lines.push(l)
      const t = Date.now()
      if (now.position && old && old.x === now.position.x && old.y === now.position.y && old.z === now.position.z) { if (t - began > 600) { still += t - seen; stall += t - seen } } else stall = 0
      seen = t
      const end = lines.find(l => /^(\[says\] )?(Arrived at|I'm stuck|I can't|Died)/.test(l.text))
      if (end) { ended = end.text; break }
      if (stall > 12000) { ended = `stalled: ${now.task}`; break }
    }
    const s = (Date.now() - began) / 1000
    const p = now.position
    const left = Math.hypot(p.x + 0.5 - x, p.z + 0.5 - z)
    const far = Math.hypot(from.x - x, from.z - z)
    const ok = left <= 2 && (to.length < 3 || Math.abs(p.y - to[1]) <= 1)
    const count = (re) => lines.filter(l => re.test(l.text)).length
    if (ok) { arrived++; total += s; blocks += far } else await order('stop', [])
    console.log(`${ok ? 'OK  ' : 'FAIL'} ${from.x},${from.y},${from.z} -> ${point}: ${far.toFixed(0)} blocks, ${s.toFixed(1)} s (${(far / s).toFixed(2)}/s), same block ${(still / 1000).toFixed(1)} s, replans ${count(/^No progress/)}, ended ${p.x},${p.y},${p.z} "${ended}", health ${now.health}`)
  }
  console.log(`${arrived}/${args.length} arrived, ${blocks.toFixed(0)} blocks in ${total.toFixed(1)} s = ${(blocks / total || 0).toFixed(2)} blocks/s`)
}
main().catch(e => { console.error(e.message); process.exit(1) })
