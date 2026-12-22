// The list of fighting settings at the top of survival.js. A name written twice
// in it is not an error to Node: the second quietly replaces the first.

const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')

function namesAndObject (source, opening) {
  const from = source.indexOf(opening) + opening.length - 1
  const text = source.slice(from).replace(/\/\/.*$/gm, '').replace(/'[^'\n]*'|"[^"\n]*"/g, "''")
  const names = []
  let depth = 0
  let word = ''
  let i = 0
  do {
    const c = text[i]
    if ('{[('.includes(c)) depth++
    else if ('}])'.includes(c)) depth--
    else if (c === ':' && depth === 1 && word) names.push(word)
    if (/[\w$]/.test(c)) word = /[\w$]/.test(text[i - 1]) ? word + c : c
    else if (!/\s/.test(c)) word = ''
  } while (depth > 0 && ++i < text.length)
  return { names, value: vm.runInNewContext(`(${text.slice(0, i + 1)})`) }
}

test('every fighting setting is listed once', () => {
  const source = fs.readFileSync(path.join(__dirname, '..', 'survival.js'), 'utf8')
  const { names, value } = namesAndObject(source, 'const TACTICS = {')
  assert.deepEqual([...new Set(names)].sort(), Object.keys(value).sort(), 'the scan and the object disagree about which settings there are')
  assert.deepEqual(names.filter((name, i) => names.indexOf(name) !== i), [])
})
