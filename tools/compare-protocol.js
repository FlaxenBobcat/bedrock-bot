// Lists what a new version of the game changes in the messages the bot reads and sends.
//   npm install --prefix tools && node tools/compare-protocol.js [--to 1.26.80] [--from 1.26.70] [--latest] [--all]
//
// The descriptions of the messages come from minecraft-data. Which messages the bot uses comes from src/proto.
// This only reads: it changes neither the bot nor its data. --latest looks in the newest minecraft-data instead of
// the one in tools/package.json, in a temporary folder that it deletes again.

const { execSync } = require('node:child_process')
const { parseArgs } = require('node:util')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')

const { values: opt } = parseArgs({
  options: {
    from: { type: 'string' }, // the version the bot is built for, unless this says otherwise
    to: { type: 'string' }, // the newest version there is a description of, unless this says otherwise
    latest: { type: 'boolean', default: false },
    all: { type: 'boolean', default: false } // also new names in lists, which rarely matter
  }
})

const stop = (message) => { console.error(message); process.exit(1) }
const source = (file) => fs.readFileSync(path.join(__dirname, '..', 'src', file), 'utf8')
const found = (text, pattern, what) => text.match(pattern)?.[1] ?? stop(`Can't find ${what} in the bot's code. This script has to be changed to match.`)

// ---- What the bot uses ----

/** The number of each message the bot uses, with the places in the code. */
function used () {
  const places = new Map()
  const add = (id, place) => places.set(id, [...(places.get(id) ?? []), place])
  let inside = false
  let arms = 0
  source('proto/packets.rs').split('\n').forEach((line, i) => {
    if (line.includes('match id {')) inside = true
    else if (inside && /^ {8}_ =>/.test(line)) inside = false
    const arm = inside && line.match(/^ {8}(\d+(?: \| \d+)*) =>/)
    if (arm) for (const id of arm[1].split(' | ')) { add(Number(id), `read in src/proto/packets.rs:${i + 1}`); arms++ }
  })
  let sent = 0
  source('proto/send.rs').split('\n').forEach((line, i) => {
    const id = line.match(/Writer::packet\((\d+)\)/)
    if (id) { add(Number(id[1]), `sent in src/proto/send.rs:${i + 1}`); sent++ }
  })
  if (!arms || !sent) stop("Can't find which messages the bot uses. This script has to be changed to match src/proto.")
  return places
}

// ---- The descriptions ----

function dataFolder () {
  if (!opt.latest) return path.join(__dirname, 'node_modules', 'minecraft-data')
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'minecraft-data-'))
  process.on('exit', () => fs.rmSync(folder, { recursive: true, force: true }))
  execSync('npm install --no-save --ignore-scripts --no-audit --no-fund --silent --prefix . minecraft-data@latest', { cwd: folder, stdio: ['ignore', 'ignore', 'inherit'] })
  return path.join(folder, 'node_modules', 'minecraft-data')
}

const root = dataFolder()
if (!fs.existsSync(root)) stop('minecraft-data is missing. Run: npm install --prefix tools')
const json = (...file) => JSON.parse(fs.readFileSync(path.join(root, ...file), 'utf8'))
const folders = json('minecraft-data', 'data', 'dataPaths.json').bedrock
const numbers = (version) => version.split('.').map(Number)
const newerLast = (a, b) => { const [x, y] = [numbers(a), numbers(b)]; const i = x.findIndex((n, i) => n !== y[i]); return i < 0 ? 0 : x[i] - (y[i] ?? 0) }
const versions = Object.keys(folders).filter(v => /^[\d.]+$/.test(v) && folders[v].protocol).sort(newerLast)

function load (version) {
  if (!versions.includes(version)) stop(`minecraft-data ${json('package.json').version} doesn't describe ${version}. The newest it has are ${versions.slice(-5).join(', ')}.`)
  const read = (what) => json('minecraft-data', 'data', folders[version][what], `${what}.json`)
  const { types } = read('protocol')
  const field = (name) => types.mcpe_packet[1].find(f => f.name === name).type[1]
  const ids = new Map(Object.entries(field('name').mappings).map(([id, name]) => [Number(id), name]))
  return { version, number: read('version').version, types, ids, bodies: field('params').fields }
}

// ---- Comparing ----

/** Whether a name stands for a description of its own, rather than something basic such as a byte. */
const isNamed = (side, type) => typeof type === 'string' && Object.hasOwn(side.types, type) && side.types[type] !== 'native'

/** A description with every name replaced by what it stands for. */
function whole (side, type, outer = []) {
  if (isNamed(side, type)) return outer.includes(type) ? `again ${type}` : whole(side, side.types[type], [...outer, type])
  if (Array.isArray(type)) return type.map(t => whole(side, t, outer))
  if (type && typeof type === 'object') {
    // The first of these hold names of fields, not descriptions. The cases of a switch can have any name.
    const inside = (k, v) => {
      if (['name', 'compareTo', 'count', 'mappings', 'flags'].includes(k)) return v
      return k === 'fields' ? Object.fromEntries(Object.entries(v).map(([name, t]) => [name, whole(side, t, outer)])) : whole(side, v, outer)
    }
    return Object.fromEntries(Object.entries(type).map(([k, v]) => [k, inside(k, v)]))
  }
  return type
}
const same = (a, one, b, other) => JSON.stringify(whole(a, one)) === JSON.stringify(whole(b, other))

/** A description as a list of lines, one for each thing on the wire. A named part is one line: `ref`. */
function lines (side, type, at = '') {
  if (isNamed(side, type)) return [{ at, text: type, ref: type }]
  if (!Array.isArray(type)) return [{ at, text: String(type) }]
  const [kind, info] = type
  const inner = (type, more) => lines(side, type, at + more)
  const count = info.countType ?? (info.count === undefined ? '' : `${info.count}`)
  switch (kind) {
    case 'container':
      return info.length ? info.flatMap(f => inner(f.type, f.anon || !f.name ? '' : `${at ? '.' : ''}${f.name}`)) : [{ at, text: 'nothing' }]
    case 'array':
    case 'maybeIncompleteArray':
      return [{ at, text: `list, counted with ${count}` }, ...inner(info.type, '[]')]
    case 'option':
      return [{ at, text: 'optional' }, ...inner(info, '?')]
    case 'switch': {
      const cases = Object.entries(info.fields).flatMap(([name, type]) => inner(type, ` (if ${info.compareTo} is ${name})`))
      return [{ at, text: `depends on ${info.compareTo}` }, ...cases, ...(info.default === undefined ? [] : inner(info.default, ' (otherwise)'))]
    }
    case 'mapper':
      return [{ at, text: `${JSON.stringify(info.type).replaceAll('"', '')} with names`, names: info.mappings }]
    case 'bitflags': {
      const flags = Array.isArray(info.flags) ? Object.fromEntries(info.flags.map((name, bit) => [bit, name])) : Object.fromEntries(Object.entries(info.flags).map(([name, bit]) => [bit, name]))
      return [{ at, text: `${JSON.stringify(info.type).replaceAll('"', '')} with a name for each bit`, names: flags }]
    }
    case 'encapsulated':
      return [{ at, text: `block, its size in ${info.lengthType}` }, ...inner(info.type, '')]
    default:
      return [{ at, text: JSON.stringify(type).replaceAll('"', '') }]
  }
}

/** Lines of both sides next to each other, `null` where one side has none. */
function align (olds, news, alike) {
  const best = Array.from({ length: olds.length + 1 }, () => new Array(news.length + 1).fill(0))
  for (let i = olds.length - 1; i >= 0; i--) {
    for (let j = news.length - 1; j >= 0; j--) best[i][j] = alike(olds[i], news[j]) ? best[i + 1][j + 1] + 1 : Math.max(best[i + 1][j], best[i][j + 1])
  }
  const pairs = []
  let [i, j] = [0, 0]
  while (i < olds.length || j < news.length) {
    if (i < olds.length && j < news.length && alike(olds[i], news[j])) pairs.push([olds[i++], news[j++]])
    else if (j >= news.length || (i < olds.length && best[i + 1][j] >= best[i][j + 1])) pairs.push([olds[i++], null])
    else pairs.push([null, news[j++]])
  }
  return pairs
}

/** What changed in a list of names. A name that moved to another number, or is gone, matters. A new one rarely does. */
function changedNames (olds, news) {
  const numberOf = (names) => new Map(Object.entries(names).map(([number, name]) => [name, number]))
  const [before, after] = [numberOf(olds), numberOf(news)]
  const moved = [...before].filter(([name, n]) => after.has(name) && after.get(name) !== n).map(([name, n]) => `${name} was ${n}, now ${after.get(name)}`)
  const gone = [...before].filter(([name]) => !after.has(name))
    .map(([name, n]) => Object.hasOwn(news, n) && !before.has(news[n]) ? `${n} was ${name}, now ${news[n]}` : `${name} (${n}) is gone`)
  const added = [...after].filter(([name, n]) => !before.has(name) && !Object.hasOwn(olds, n)).map(([name, n]) => `${name} (${n})`)
  return { matters: [...moved, ...gone], added }
}

/** Goes through everything a message is made of, and notes each part that changed once, with the messages it is in. */
function compare (a, b, messages) {
  const parts = new Map()
  const visit = (title, one, other, message, seen) => {
    if (seen.has(title)) return
    seen.add(title)
    if (same(a, one, b, other)) return
    const alike = (x, y) => x.at === y.at && (x.text === y.text || Boolean(x.ref && y.ref))
    const part = parts.get(title) ?? { messages: new Set(), layout: [], names: [], added: [] }
    const isNew = !parts.has(title)
    parts.set(title, part)
    part.messages.add(message)
    for (const [x, y] of align(lines(a, one), lines(b, other), alike)) {
      if (x?.ref && y?.ref) {
        if (same(a, x.ref, b, y.ref)) continue
        const next = x.ref === y.ref ? x.ref : `${x.ref}, now ${y.ref}`
        visit(next, a.types[x.ref], b.types[y.ref], message, seen)
      } else if (isNew && x && y) {
        const { matters, added } = changedNames(x.names ?? {}, y.names ?? {})
        const where = x.at ? `${x.at.trim()}: ` : ''
        part.names.push(...matters.map(m => where + m))
        if (added.length) part.added.push(`${where}new ${added.join(', ')}`)
      } else if (isNew) {
        const line = x ?? y
        part.layout.push(`${x ? '-' : '+'} ${line.at.trim() || '(the whole)'}: ${line.text}`)
      }
    }
  }
  for (const { id, name } of messages) visit(`${name} (${id})`, a.bodies[name], b.bodies[b.ids.get(id)], name, new Set())
  return parts
}

// ---- The report ----

const places = used()
const built = found(source('net/identity.rs'), /GAME_VERSION: &str = "([\d.]+)"/, 'GAME_VERSION')
const speaks = Number(found(source('proto/packets.rs'), /PROTOCOL: i32 = (\d+)/, 'PROTOCOL'))
const a = load(opt.from ?? built)
const b = load(opt.to ?? versions.at(-1))

console.log(`Minecraft ${a.version} (network version ${a.number}) to ${b.version} (network version ${b.number}), from minecraft-data ${json('package.json').version}`)
console.log(`The bot is built for ${built} (${speaks}) and uses ${places.size} messages.\n`)
if (a.version === built && a.number !== speaks) console.log(`Careful: minecraft-data has ${a.number} for ${built}, but the bot says ${speaks}.\n`)

const show = (title, list) => { if (list.length) console.log(`${title}\n${list.map(l => `  ${l}`).join('\n')}\n`) }
const numberIn = (side, name) => [...side.ids].find(([, n]) => n === name)?.[0]
const gone = []
const messages = []
for (const id of [...places.keys()].sort((x, y) => x - y)) {
  const name = a.ids.get(id)
  const where = places.get(id).join(', ')
  if (!name) { gone.push(`${id}: ${a.version} has no message with this number (${where})`); continue }
  const now = numberIn(b, name)
  if (now === id) messages.push({ id, name })
  else if (now !== undefined) gone.push(`${name} was ${id}, now ${now} (${where})`)
  else if (b.ids.has(id) && numberIn(a, b.ids.get(id)) === undefined) {
    // The same number under a new name is most likely the same message.
    gone.push(`${id} was called ${name}, now ${b.ids.get(id)} (${where})`)
    messages.push({ id, name })
  } else gone.push(`${name} (${id}) is gone (${where})`)
}
const parts = compare(a, b, messages)

show('MESSAGES THAT ARE GONE, OR HAVE ANOTHER NUMBER OR NAME', gone)

const whereUsed = (part) => [...part.messages].map(name => {
  const { id } = messages.find(m => m.name === name)
  return `${name} (${id}), ${places.get(id).join(', ')}`
})
const matters = [...parts].filter(([, p]) => p.layout.length || p.names.length)
if (matters.length) console.log('CHANGED, TO CHECK IN THE CODE   (- is the old version, + is the new one)')
for (const [title, part] of matters) {
  console.log(`\n  ${title}`)
  for (const line of whereUsed(part)) console.log(`      in ${line}`)
  for (const line of [...part.layout, ...part.names]) console.log(`    ${line}`)
}
if (matters.length) console.log('\n  The bot skips the end of some messages, so a change there may not matter to it.\n')

const added = [...parts].filter(([, p]) => p.added.length)
if (opt.all) show('ONLY NEW NAMES IN A LIST, WHICH THE BOT CAN MOST LIKELY IGNORE', added.flatMap(([title, p]) => p.added.map(l => `${title}: ${l}`)))
else if (added.length) console.log(`New names in lists, which the bot can most likely ignore: ${added.map(([title]) => title).join(', ')}. --all shows them.\n`)

const others = [...a.ids].filter(([id, name]) => !places.has(id) && b.bodies[name] && !same(a, a.bodies[name], b, b.bodies[name])).length
const fresh = [...b.ids].filter(([, name]) => numberIn(a, name) === undefined).map(([id, name]) => `${name} (${id})`)
if (others) console.log(`${others} messages the bot doesn't use changed too.`)
if (fresh.length) console.log(`New messages: ${fresh.join(', ')}.`)

if (a.number === b.number) console.log('The network version is the same, so the bot can join both.')
else if (gone.length || matters.length) console.log(`\nIn short: the network version changed, and there ${gone.length + matters.length === 1 ? 'is 1 thing' : `are ${gone.length + matters.length} things`} above to check.`)
else console.log('\nIn short: the network version changed, but nothing the bot reads or sends did. It needs the new number, and new game data.')
