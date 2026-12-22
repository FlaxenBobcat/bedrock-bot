// Which players are our own bots. They count as friends, and may be sparred with
// without asking. The console lets people name bots, and keeps the names it
// knows in a file that every bot reads.
const fs = require('fs')
const path = require('path')

const BUILT_IN = /^(HelperBot|Guard(One|Two|Three|Four|Five|Six|Seven|Eight)|TestBot\w*)$/
const FILE = path.join(__dirname, 'bots', 'names.json')

// What's wrong with a name for a new bot, or null. (It's also a folder's name.)
function badName (name) {
  if (!/^[A-Za-z]\w{2,15}$/.test(name)) return 'A name needs 3 to 16 letters, numbers or underscores, starting with a letter. No spaces.'
  if (/^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name)) return "Windows doesn't allow that name. Choose another."
  return null
}

// A list to ask: test(name). Looks at the file again at most every 2 seconds.
function botNames (file = FILE) {
  let names = new Set()
  let looked = 0
  let changed = 0
  return {
    test (name) {
      if (BUILT_IN.test(name)) return true
      if (Date.now() - looked > 2000) {
        looked = Date.now()
        try {
          const at = fs.statSync(file).mtimeMs
          if (at !== changed) { names = new Set(JSON.parse(fs.readFileSync(file, 'utf8'))); changed = at }
        } catch (e) { if (e.code === 'ENOENT') names = new Set() } // (half written: keep what we had)
      }
      return names.has(name)
    }
  }
}

// ---- Who may give orders in game chat ----
const MOST_LISTENED = 50
const sameName = (a, b) => a.toLowerCase() === b.toLowerCase()

// What's wrong with a player's name, or null.
function badPlayer (name) {
  if (typeof name === 'string' && name.trim() && name.length <= 32 && !/[\p{C}§]/u.test(name)) return null
  return "Type the player's name as it shows in the game, up to 32 characters."
}

// The names in "listenTo" of a config. Anything else in there counts for nobody.
function listenedTo (config) {
  return Array.isArray(config?.listenTo) ? config.listenTo.filter(n => !badPlayer(n)).map(n => n.trim()) : []
}

// The list with one player added or taken off. Doing it twice changes nothing more.
function changeListeners (list, name, on) {
  const others = list.filter(n => !sameName(n, name))
  if (!on) return others
  return others.length < list.length ? list : [...list, name]
}

// To ask whether a player is in "listenTo" of a config file. Looks at the file
// again at most every 2 seconds, so a change also counts for bots already playing.
function listeners (file) {
  let names = []
  let looked = 0
  let changed = 0
  return (name) => {
    if (Date.now() - looked > 2000) {
      looked = Date.now()
      try {
        const at = fs.statSync(file).mtimeMs
        if (at !== changed) { names = listenedTo(JSON.parse(fs.readFileSync(file, 'utf8'))); changed = at }
      } catch { names = []; changed = 0 } // no list to be read: listen to nobody
    }
    return names.some(n => sameName(n, name))
  }
}

module.exports = { BUILT_IN, MOST_LISTENED, badName, badPlayer, botNames, changeListeners, listenedTo, listeners }
