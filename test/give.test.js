const test = require('node:test')
const assert = require('node:assert/strict')
const minecraftData = require('minecraft-data')
const { Planner } = require('../planner')
const { giveOrder } = require('../worker')

const ITEMS = ['gear', 'dirt', 'wood', 'iron_ingot', 'oak_log', 'golden_apple', 'enchanted_golden_apple', 'diamond', 'diamond_sword']
const known = (name) => ITEMS.includes(name)
const reads = (words, what, count, to) => assert.deepEqual(giveOrder(words.split(' ').filter(Boolean), known), { what, count, to }, `give ${words}`)

test('give with one word for the item reads as it always did', () => {
  reads('', 'gear', 64, null)
  reads('gear', 'gear', 64, null)
  reads('dirt', 'dirt', 64, null)
  reads('Dirt', 'dirt', 64, null)
  reads('dirt 5', 'dirt', 5, null)
  reads('dirt 0', 'dirt', 64, null)
  reads('dirt 2.5', 'dirt', 2, null)
  reads('dirt 5 Steve', 'dirt', 5, 'Steve')
  reads('dirt 5 007', 'dirt', 5, '007')
  reads('dirt all', 'dirt', 64, null)
  reads('dirt all Steve', 'dirt', 64, 'Steve')
  reads('gear please', 'gear', 64, null)
  reads('nonsense 3 Steve', 'nonsense', 3, 'Steve')
})

test('give reads the orders that the web console sends', () => {
  reads('iron_ingot 5 Steve', 'iron_ingot', 5, 'Steve')
  reads('gear 64 Steve', 'gear', 64, 'Steve')
  reads('wood 12 Steve', 'wood', 12, 'Steve')
})

test('a word that every JavaScript object knows is no item', () => {
  const planner = new Planner(minecraftData('bedrock_' + minecraftData.versions.bedrock[0].minecraftVersion))
  for (const word of ['__proto__', 'constructor', 'valueOf']) assert.equal(planner.tokenFor(word), null, word)
  assert.equal(planner.tokenFor('iron'), 'iron_ingot')
})

test('give takes an item name of several words', () => {
  reads('oak log', 'oak_log', 64, null)
  reads('Diamond Sword', 'diamond_sword', 64, null)
  reads('iron ingot 5', 'iron_ingot', 5, null)
  reads('oak log 1 Steve', 'oak_log', 1, 'Steve')
  reads('enchanted golden apple 2 Steve', 'enchanted_golden_apple', 2, 'Steve')
  reads('diamond 2 Steve', 'diamond', 2, 'Steve')
})

test('give takes a player name with a space in it', () => {
  reads('dirt 5 Big Steve', 'dirt', 5, 'Big Steve')
  reads('oak log 1 Big Steve', 'oak_log', 1, 'Big Steve')
})
