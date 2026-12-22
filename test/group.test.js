const test = require('node:test')
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')

const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
async function until (what, ms = 15000) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) if (what()) return
  assert.fail(`waited ${ms} ms for ${what}`)
}

// A stand-in for bot.js that remembers something in another file, counts, and does what its "do" file says.
const BOT = `
const fs = require('fs'), path = require('path')
const config = require(process.env.BOT_CONFIG)
const memory = require('./memory')
memory.list.push(config.username)
const deeper = require('./state/memory')
deeper.list.push(config.username)
const shared = require('a-package')
shared.list.push(config.username)
console.log('in a folder', deeper.list.join(), 'in a package', shared.list.length)
console.log('hello', memory.list.join(), config.word, process.env.EXTRA)
setInterval(() => console.log('tick'), 50)
setInterval(() => {
  const file = path.join(process.env.BOT_COMMANDS, 'do')
  if (!fs.existsSync(file)) return
  const what = fs.readFileSync(file, 'utf8')
  fs.unlinkSync(file)
  if (what === 'leave') process.exit(0)
  if (what === 'throw') throw new Error('broken bot')
  if (what === 'reject') Promise.reject(new Error('broken promise'))
}, 50)
process.on('exit', (code) => console.log('goodbye', code))
`

async function group (t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'group-'))
  const script = path.join(root, 'bot.js')
  fs.writeFileSync(script, BOT)
  fs.writeFileSync(path.join(root, 'memory.js'), 'module.exports = { list: [] }')
  for (const dir of ['state', 'node_modules/a-package']) fs.mkdirSync(path.join(root, dir), { recursive: true })
  // It gets at the other file from where it is itself.
  fs.writeFileSync(path.join(root, 'state', 'memory.js'), "module.exports = require('./list')")
  fs.writeFileSync(path.join(root, 'state', 'list.js'), 'module.exports = { list: [] }')
  fs.writeFileSync(path.join(root, 'node_modules', 'a-package', 'index.js'), 'module.exports = { list: [] }')
  const child = spawn(process.execPath, [path.join(__dirname, '..', 'group.js'), root, script], { stdio: 'ignore' })
  t.after(async () => {
    if (child.exitCode === null) { child.kill(); await new Promise(resolve => child.once('exit', resolve)) }
    fs.rmSync(root, { recursive: true, force: true })
  })
  const folder = path.join(root, String(child.pid))
  fs.mkdirSync(folder)
  const home = (name) => path.join(root, name)
  return {
    child,
    folder,
    add (name, word) {
      fs.mkdirSync(home(name), { recursive: true })
      fs.writeFileSync(path.join(home(name), 'config.json'), JSON.stringify({ username: name, word }))
      fs.writeFileSync(path.join(home(name), 'RUNS'), String(child.pid))
      fs.writeFileSync(path.join(folder, name), JSON.stringify({ home: home(name), env: { EXTRA: `for ${name}` } }))
      fs.renameSync(path.join(folder, name), path.join(folder, name + '.json'))
    },
    tell: (name, what) => fs.writeFileSync(path.join(home(name), 'do'), what),
    log: (name) => { try { return fs.readFileSync(path.join(home(name), 'bot.log'), 'utf8') } catch { return '' } },
    runs: (name) => fs.readFileSync(path.join(home(name), 'RUNS'), 'utf8')
  }
}

test('bots in a group have their own settings and memory, and the group ends with the last of them', async (t) => {
  const g = await group(t)
  g.add('One', 'red')
  g.add('Two', 'blue')
  await until(() => /tick/.test(g.log('One')) && /tick/.test(g.log('Two')))
  assert.match(g.log('One'), /^hello One red for One$/m)
  assert.match(g.log('Two'), /^hello Two blue for Two$/m)
  const packages = ['One', 'Two'].map(n => new RegExp(`^in a folder ${n} in a package (\\d)$`, 'm').exec(g.log(n))?.[1])
  assert.deepEqual(packages.sort(), ['1', '2'], 'code in a folder is their own, a package is shared')

  g.tell('One', 'leave')
  await until(() => g.runs('One') === 'ended')
  await until(() => /goodbye 0\n$/.test(g.log('One')))
  const before = g.log('Two').length
  await until(() => g.log('Two').length > before)
  assert.match(g.log('One'), /goodbye 0\n$/, 'its timers have stopped')

  g.add('One', 'green')
  await until(() => /hello One green for One/.test(g.log('One')))

  g.tell('One', 'leave')
  g.tell('Two', 'leave')
  await until(() => g.child.exitCode === 0)
  assert.ok(!fs.existsSync(g.folder))
})

test('a bot that crashes leaves the others in its group running', async (t) => {
  const g = await group(t)
  for (const name of ['Good', 'Throws', 'Rejects']) g.add(name)
  await until(() => ['Good', 'Throws', 'Rejects'].every(n => /tick/.test(g.log(n))))
  g.tell('Throws', 'throw')
  g.tell('Rejects', 'reject')
  await until(() => g.runs('Throws') === 'crashed' && g.runs('Rejects') === 'crashed')
  await until(() => /broken bot/.test(g.log('Throws')) && /broken promise/.test(g.log('Rejects')))
  const before = g.log('Good').length
  await until(() => g.log('Good').length > before)
  assert.equal(g.runs('Good'), String(g.child.pid))
  assert.doesNotMatch(g.log('Good'), /broken/)
})
