// Bodyguards: node guards.js <player> [how many]
//
// Starts extra bots on the server in config.json, each with its own control
// panel, and has them guard a player. They make themselves iron gear first.
// Create a file named GUARDS_STOP to send them home.

const { spawn } = require('child_process')
const fs = require('fs')
const path = require('path')

const player = process.argv[2]
const count = Math.min(Number(process.argv[3]) || 3, 8)
if (!player) { console.log('Usage: node guards.js <player> [how many]'); process.exit(1) }

const NAMES = ['GuardOne', 'GuardTwo', 'GuardThree', 'GuardFour', 'GuardFive', 'GuardSix', 'GuardSeven', 'GuardEight']
const base = require('./config.json')
const stopFile = path.join(__dirname, 'GUARDS_STOP')
fs.rmSync(stopFile, { force: true })
const guards = []

function launch (name, i) {
  const home = path.join(__dirname, 'guards', name)
  fs.mkdirSync(home, { recursive: true })
  for (const f of ['STOP', 'CMD']) fs.rmSync(path.join(home, f), { force: true })
  // "#" instead of "!", so orders to HelperBot aren't obeyed by everyone.
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ ...base, username: name, commandPrefix: '#', panelPort: 8421 + i }, null, 2))
  const out = fs.createWriteStream(path.join(home, 'bot.log'))
  const bot = spawn(process.execPath, ['bot.js'], {
    cwd: __dirname,
    windowsHide: true,
    env: { ...process.env, BOT_CONFIG: path.join(home, 'config.json'), BOT_COMMANDS: home }
  })
  const read = (data) => {
    out.write(data)
    // Also after a reconnect: give it a moment to load the map, then the order.
    if (/Spawned\./.test(data)) setTimeout(() => fs.writeFileSync(path.join(home, 'CMD'), `guard ${player}`), 4000)
    // Not online right now: keep asking until they are.
    if (/I can't find /.test(data)) setTimeout(() => fs.writeFileSync(path.join(home, 'CMD'), `guard ${player}`), 15000)
  }
  bot.stdout.on('data', read)
  bot.stderr.on('data', read)
  bot.on('exit', () => console.log(`${name} has left`))
  guards.push({ name, home, bot })
  console.log(`${name}: http://localhost:${8421 + i}`)
}

for (let i = 0; i < count; i++) setTimeout(() => launch(NAMES[i], i), i * 4000)

setInterval(() => {
  if (!fs.existsSync(stopFile)) return
  fs.rmSync(stopFile, { force: true })
  for (const g of guards) fs.writeFileSync(path.join(g.home, 'STOP'), '')
  setTimeout(() => process.exit(), 5000)
}, 1000)
