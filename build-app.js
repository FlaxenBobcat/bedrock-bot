// Makes the portable Windows program: node build-app.js
//
// Puts node.exe, our files and the packages they use in dist/Bot Console, and
// zips that. Needs what "npm ci" installs, and nothing else: the launcher
// (app/BotConsole.cs) is compiled with the compiler that comes with Windows.
// Fails if anything personal, or with an unknown licence, would end up in the zip.

const fs = require('fs')
const os = require('os')
const path = require('path')
const { createRequire, isBuiltin } = require('module')
const { execFileSync, spawnSync } = require('child_process')
const { GAME } = require('./server-check')

const ROOT = __dirname
const DIST = path.join(ROOT, 'dist')
const OUT = path.join(DIST, 'Bot Console')
const APP = path.join(OUT, 'app')
const ZIP = path.join(DIST, 'BotConsole.zip')
const PAGES = ['console.html', 'console.css', 'console-page.js', 'panel.html']
// All of these allow passing on copies, if the licence text comes along.
const ALLOWED = new Set(['MIT', 'ISC', '0BSD', 'BSD', 'BSD-2-Clause', 'BSD-3-Clause', 'Apache-2.0', 'Unlicense'])
// Only for roles we don't play: native networking (the bots use jsp-raknet).
const LEFT_OUT = new Set(['raknet-native', 'raknet-node', 'bindings', 'file-uri-to-path'])

const stop = (why) => { console.error(`\nNOT BUILT: ${why}`); process.exit(1) }
const read = (f) => fs.readFileSync(f, 'utf8')
const json = (f) => JSON.parse(read(f))
const mb = (n) => `${(n / 1e6).toFixed(1)} MB`
function files (dir, all = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const f = path.join(dir, e.name)
    e.isDirectory() ? files(f, all) : all.push(f)
  }
  return all
}

if (process.platform !== 'win32' || process.arch !== 'x64') stop('this has to run on 64-bit Windows.')
if (!fs.existsSync(path.join(ROOT, 'node_modules', 'bedrock-protocol'))) stop('run "npm ci" first.')
const NODE_LICENSE = path.join(ROOT, 'app', 'node-LICENSE.txt')
if (!fs.existsSync(NODE_LICENSE)) stop(`app/node-LICENSE.txt is missing. It's the LICENSE file of Node.js ${process.version}.`)

// ---- What do we use? Follow every require from the two programs we run ----
const own = new Set()
const packages = new Map() // folder -> its package.json
const needed = [] // the files of those that get loaded
function packageOf (file) {
  for (let d = path.dirname(file); d.includes('node_modules'); d = path.dirname(d)) {
    const f = path.join(d, 'package.json')
    if (fs.existsSync(f)) { const j = json(f); if (j.name && j.version) return [d, j] }
  }
  return stop(`no package for ${file}`)
}
{
  const seen = new Set()
  const todo = ['console.js', 'bot.js'].map(f => path.join(ROOT, f))
  while (todo.length) {
    const f = todo.pop()
    if (seen.has(f)) continue
    seen.add(f)
    if (f.includes('node_modules')) {
      const [dir, j] = packageOf(f)
      if (LEFT_OUT.has(j.name)) continue
      packages.set(dir, j)
      if (!f.includes(path.join('minecraft-data', 'minecraft-data', 'data'))) needed.push(f)
    } else own.add(path.relative(ROOT, f))
    if (!/\.[cm]?js$/.test(f) || /minecraft-data.data\.js$/.test(f)) continue
    for (const [, what] of read(f).matchAll(/(?:\brequire\(|\bfrom\s*|\bimport\(?\s*)['"]([^'"\n]+)['"]/g)) {
      if (isBuiltin(what)) continue
      try { todo.push(createRequire(f).resolve(what)) } catch (e) {
        if (!f.includes('node_modules')) { if (what !== './config.json') stop(`${path.relative(ROOT, f)} needs ${what}, which isn't there.`) }
      }
    }
  }
}
if ([...own].some(f => f.includes(path.sep))) stop(`unexpected files: ${[...own].join(', ')}`)

// ---- Copy ----
if (fs.existsSync(path.join(OUT, 'data'))) stop(`"${OUT}" has been used: it has a data folder. Move or delete it first.`)
fs.rmSync(OUT, { recursive: true, force: true })
fs.rmSync(ZIP, { force: true })
fs.mkdirSync(path.join(OUT, 'licenses'), { recursive: true })
fs.mkdirSync(APP)
for (const f of [...own, ...PAGES]) fs.copyFileSync(path.join(ROOT, f), path.join(APP, f))
fs.copyFileSync(process.execPath, path.join(APP, 'node.exe'))
fs.writeFileSync(path.join(OUT, 'README.txt'), read(path.join(ROOT, 'app', 'README.txt')).replaceAll('@GAME@', GAME).replace(/\r?\n/g, '\r\n'))

const JUNK_DIR = /^(node_modules|test|tests|__tests__|doc|docs|example|examples|benchmark|coverage|typings|types|tools|bin|\..*)$/i
const JUNK_FILE = /(\.d\.[cm]?ts|\.ts|\.map|\.md|\.markdown|\.yml|\.ya?ml|\.node|\.tgz|\.log|\.html|tsconfig.*\.json|package-lock\.json)$|^\./i
const LICENCE = /^(licen[sc]e|copying|notice|copyright)/i
const data = path.join('minecraft-data', 'minecraft-data')
function copyPackage (from) {
  const to = path.join(APP, path.relative(ROOT, from))
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const f = path.join(dir, e.name)
      if (e.isDirectory()) { if (!JUNK_DIR.test(e.name) && !f.endsWith(data)) walk(f); continue }
      if (JUNK_FILE.test(e.name) && !LICENCE.test(e.name)) continue
      const there = path.join(to, path.relative(from, f))
      fs.mkdirSync(path.dirname(there), { recursive: true })
      fs.copyFileSync(f, there)
    }
  }
  walk(from)
}
for (const dir of packages.keys()) copyPackage(dir)
// Some keep real code in folders with those names.
for (const f of needed) {
  const there = path.join(APP, path.relative(ROOT, f))
  fs.mkdirSync(path.dirname(there), { recursive: true })
  fs.copyFileSync(f, there)
}

// ---- The game data: one version instead of every one there ever was ----
{
  const from = path.join(ROOT, 'node_modules', data, 'data')
  const to = path.join(APP, 'node_modules', data, 'data')
  // Written again without the spaces.
  const take = (f) => { fs.mkdirSync(path.dirname(path.join(to, f)), { recursive: true }); fs.writeFileSync(path.join(to, f), JSON.stringify(json(path.join(from, f)))) }
  for (const t of ['pc', 'bedrock']) for (const f of fs.readdirSync(path.join(from, t, 'common'))) if (f.endsWith('.json')) take(path.join(t, 'common', f))
  const where = json(path.join(from, 'dataPaths.json')).bedrock[GAME] || stop(`minecraft-data has no Bedrock ${GAME}.`)
  const getters = []
  for (const [what, dir] of Object.entries(where)) {
    const f = `${dir}/${what}.json`
    if (!fs.existsSync(path.join(from, f))) continue // (the .yml ones are only for building)
    take(f)
    getters.push(`      get ${what} () { return require('./minecraft-data/data/${f}') }`)
  }
  fs.writeFileSync(path.join(APP, 'node_modules', 'minecraft-data', 'data.js'), `// Cut down by build-app.js\nmodule.exports = {\n  pc: {},\n  bedrock: {\n    '${GAME}': {\n${getters.join(',\n')}\n    }\n  }\n}\n`)
}

// Looking for a server uses a native part that needs Microsoft's C++ files,
// which not every PC has. The JavaScript one does the same.
{
  const f = path.join(APP, 'node_modules', 'bedrock-protocol', 'src', 'createClient.js')
  const s = read(f)
  if (s.split("initRaknet('raknet-native')").length !== 2) stop('bedrock-protocol has changed: look at how createClient.js picks its networking.')
  fs.writeFileSync(f, s.replace("initRaknet('raknet-native')", "initRaknet('jsp-raknet')"))
}

// ---- Licences ----
{
  const MIT = 'Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.'
  const AS_IS = 'THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.'
  const ISC = 'Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.\n\n' + AS_IS
  const BSD = 'Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:\n\n1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.\n2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.\n3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.\n\nTHIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.'
  const USUAL = { MIT, ISC, BSD, 'BSD-3-Clause': BSD }
  const parts = []
  for (const [dir, j] of [...packages].sort((a, b) => a[1].name.localeCompare(b[1].name))) {
    const kind = typeof j.license === 'string' ? j.license : j.license?.type || j.licenses?.[0]?.type
    if (!ALLOWED.has(kind)) stop(`${j.name} has the licence "${kind}", which nobody has looked at yet.`)
    const texts = fs.readdirSync(dir).filter(f => LICENCE.test(f) && fs.statSync(path.join(dir, f)).isFile()).map(f => read(path.join(dir, f)).trim())
    const author = typeof j.author === 'string' ? j.author : j.author?.name
    if (!texts.length) texts.push(`(The package has no licence file of its own. It says "${kind}", by ${author || 'its contributors'}; this is the usual text.)\n\nCopyright (c) ${author || `the ${j.name} contributors`}\n\n${USUAL[kind] || stop(`${j.name} has no licence text.`)}`)
    const link = typeof j.repository === 'string' ? j.repository : j.repository?.url
    parts.push(`${'='.repeat(78)}\n${j.name} ${j.version}  (${kind})\n${link || `https://www.npmjs.com/package/${j.name}`}\n${'='.repeat(78)}\n\n${texts.join('\n\n')}\n`)
  }
  const start = `The packages Bot Console uses, with their licences. Two were changed for it by\nbuild-app.js: minecraft-data was cut down to one version of the game, and\nbedrock-protocol looks for servers with jsp-raknet instead of raknet-native.\n\n`
  fs.writeFileSync(path.join(OUT, 'licenses', 'packages.txt'), (start + parts.join('\n')).replace(/\r?\n/g, '\r\n'))
  fs.copyFileSync(NODE_LICENSE, path.join(OUT, 'licenses', 'node.txt'))
}

// ---- The launcher ----
{
  // A small robot's face, as an .ico: header, then pixels from the bottom up.
  const face = ['................', '.......aa.......', '.......gg.......', '..gggggggggggg..', '.gggggggggggggg.', '.gg..........gg.', '.gg.ww....ww.gg.', '.gg.ww....ww.gg.', '.gg.ww....ww.gg.', '.gg..........gg.', '.gg..wwwwww..gg.', '.gg..........gg.', '.gggggggggggggg.', '..gggggggggggg..', '................', '................']
  const colour = { a: [0x58, 0xa6, 0xdf, 255], g: [0x3c, 0x6b, 0x2f, 255], w: [0x88, 0xf0, 0xa0, 255], d: [0x18, 0x1b, 0x17, 255] }
  const images = [16, 32, 48].map(size => {
    const px = []
    for (let y = size - 1; y >= 0; y--) {
      for (let x = 0; x < size; x++) {
        const r = Math.floor(y * 16 / size); const c = Math.floor(x * 16 / size)
        const p = face[r][c]
        px.push(...(colour[p] || (r > 3 && r < 13 && c > 1 && c < 14 ? colour.d : [0, 0, 0, 0])))
      }
    }
    const head = Buffer.alloc(40)
    head.writeUInt32LE(40, 0); head.writeInt32LE(size, 4); head.writeInt32LE(size * 2, 8); head.writeUInt16LE(1, 12); head.writeUInt16LE(32, 14)
    return { size, bytes: Buffer.concat([head, Buffer.from(px), Buffer.alloc(Math.ceil(size / 32) * 4 * size)]) }
  })
  const dir = Buffer.alloc(6 + 16 * images.length)
  dir.writeUInt16LE(1, 2); dir.writeUInt16LE(images.length, 4)
  let at = dir.length
  images.forEach(({ size, bytes }, i) => {
    const o = 6 + 16 * i
    dir[o] = dir[o + 1] = size
    dir.writeUInt16LE(1, o + 4); dir.writeUInt16LE(32, o + 6); dir.writeUInt32LE(bytes.length, o + 8); dir.writeUInt32LE(at, o + 12)
    at += bytes.length
  })
  const ico = path.join(DIST, 'BotConsole.ico')
  const manifest = path.join(DIST, 'BotConsole.manifest')
  fs.writeFileSync(ico, Buffer.concat([dir, ...images.map(i => i.bytes)]))
  fs.writeFileSync(manifest, `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" name="BotConsole"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware></windowsSettings></application>
</assembly>`)
  const csc = path.join(process.env.SystemRoot, 'Microsoft.NET', 'Framework64', 'v4.0.30319', 'csc.exe')
  const r = spawnSync(csc, ['/nologo', '/target:winexe', '/platform:anycpu', '/optimize+', '/codepage:65001', `/win32icon:${ico}`, `/win32manifest:${manifest}`, `/out:${path.join(OUT, 'BotConsole.exe')}`, '/r:System.Windows.Forms.dll', '/r:System.Drawing.dll', path.join(ROOT, 'app', 'BotConsole.cs')], { encoding: 'utf8' })
  if (r.status !== 0) stop(`the launcher didn't compile.\n${r.error || r.stdout}`)
  fs.rmSync(ico); fs.rmSync(manifest)
}

// ---- Nothing personal may go along ----
const all = files(OUT)
{
  const bad = []
  const mine = [...own, ...PAGES].map(f => path.join(APP, f))
  const expected = new Set([...mine, path.join(APP, 'node.exe'), ...['BotConsole.exe', 'README.txt', 'licenses/node.txt', 'licenses/packages.txt'].map(f => path.join(OUT, f))])
  // The settings here say which words to look for.
  const words = new Set([os.userInfo().username, os.hostname(), os.homedir()])
  const git = (...a) => spawnSync('git', a, { cwd: ROOT, encoding: 'utf8' }).stdout?.trim()
  words.add(git('config', 'user.email')); words.add(git('config', 'user.name'))
  const common = git('rev-parse', '--git-common-dir') // the main folder, when this is a worktree
  for (const dir of new Set([ROOT, common ? path.resolve(ROOT, common, '..') : ROOT])) {
    for (const f of ['config.json', 'config-local.json']) {
      try { for (const v of [json(path.join(dir, f)).host]) words.add(v) } catch {}
    }
    try { for (const v of json(path.join(dir, 'bots', 'names.json'))) if (!require('./names').BUILT_IN.test(v)) words.add(v) } catch {}
  }
  const look = [...words].filter(w => w && w.length > 3 && !/^(127\.0\.0\.1|localhost)$/.test(w)).map(w => new RegExp(`(?<![a-z0-9])${w.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&')}(?![a-z0-9])`, 'i'))
  for (const f of all) {
    const name = path.relative(OUT, f)
    const theirs = name.startsWith(path.join('app', 'node_modules') + path.sep)
    if (!theirs && !expected.has(f)) bad.push(`${name}: not on the list`)
    if (/(^|[\\/])(config(-local)?\.json|settings\.json|names\.json|homes\.json|console\.json|running\.json|auth-cache|sign-in|bots|notes|dev|guards|arena|STOP|CMD|\.git|\.claude)([\\/]|$)|\.(log|jsonl|sh|node)$|_(live|msal|xbl|mca|bed)-cache\.json$/i.test(name)) bad.push(`${name}: shouldn't be there`)
    if (f.endsWith('node.exe')) continue
    // latin1 for the exe, with the zeros of its UTF-16 text taken out.
    const text = f.endsWith('.exe') ? fs.readFileSync(f, 'latin1').replaceAll('\0', '') : read(f)
    if (look.some(r => r.test(text))) bad.push(`${name}: has a name or address from this PC in it`)
    if (mine.includes(f) && /(?<![\d.])(10\.\d+|172\.(1[6-9]|2\d|3[01])|192\.168)\.\d+\.\d+(?![\d.])/.test(text.replaceAll('192.168.1.20 ', ''))) bad.push(`${name}: has a home network address in it`)
  }
  if (fs.readFileSync(path.join(APP, 'node.exe')).compare(fs.readFileSync(process.execPath))) bad.push('node.exe: not an exact copy')
  if (bad.length) stop(`the zip would hold things it shouldn't:\n  ${bad.slice(0, 30).join('\n  ')}`)
}

// ---- Does it load, away from this folder's own packages? ----
{
  const test = `
    const d = require('minecraft-data')('bedrock_${GAME}')
    if (!d.itemsArray.length || !d.blocksArray.length || !d.protocol || !d.recipes) throw new Error('game data missing')
    const c = require('bedrock-protocol')
    new (require('./world').World)({ on () {}, once () {} }, '${GAME}', () => {})
    require('jsp-raknet'); require('nethernet')
    for (const f of ${JSON.stringify([...own].filter(f => !['console.js', 'bot.js'].includes(f)))}) require('./' + f)
    const { createSerializer } = require('bedrock-protocol/src/transforms/serializer'); createSerializer('${GAME}')
    for (const f of Object.keys(require.cache)) if (!f.startsWith(process.cwd())) throw new Error('from elsewhere: ' + f)
    process.exit(0)`
  const r = spawnSync(path.join(APP, 'node.exe'), ['-e', test], { cwd: APP, encoding: 'utf8', timeout: 60000 })
  if (r.status !== 0) stop(`it doesn't load.\n${(r.error || r.stderr).toString().slice(0, 1500)}`)
}

execFileSync(path.join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-a', '--options', 'zip:compression-level=9', '-cf', ZIP, '-C', DIST, 'Bot Console'])
const size = (list) => list.reduce((n, f) => n + fs.statSync(f).size, 0)
console.log(`Made ${path.relative(ROOT, ZIP)}: ${mb(fs.statSync(ZIP).size)} zipped, ${mb(size(all))} unpacked, ${all.length} files.`)
console.log(`Of that, node.exe ${mb(fs.statSync(path.join(APP, 'node.exe')).size)}, packages ${mb(size(files(path.join(APP, 'node_modules'))))} (${packages.size}).`)
