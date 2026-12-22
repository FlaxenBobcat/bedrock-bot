// Sends one order to a running bot and prints where it is: node cmd.js [order args...] [--wait regex seconds]
const a = process.argv.slice(2)
const w = a.indexOf('--wait')
const [re, secs] = w < 0 ? [] : a.splice(w, 3).slice(1)
const url = 'http://localhost:8431'
const state = async () => (await fetch(url + '/state')).json()
async function main () {
  const last = (await state()).log.at(-1)?.id ?? 0
  if (a.length) await fetch(url + '/command', { method: 'POST', headers: { 'x-panel': '1' }, body: JSON.stringify({ name: a[0], args: a.slice(1) }) })
  const t = Date.now()
  let s = await state()
  let hit
  while (re && !hit && Date.now() - t < secs * 1000) {
    await new Promise(resolve => setTimeout(resolve, 250))
    s = await state()
    hit = s.log.find(l => l.id > last && new RegExp(re).test(l.text))
  }
  const items = s.items.filter(Boolean).map(i => `${i.name}x${i.count}`).join(', ')
  console.log(`${a.join(' ')}: ${hit?.text ?? '-'} ${((Date.now() - t) / 1000).toFixed(1)} s, at ${Object.values(s.position ?? ['nowhere yet'])}, health ${s.health}, ${s.task} | ${items}`)
}
main().catch(e => { console.error(e.message); process.exit(1) })
