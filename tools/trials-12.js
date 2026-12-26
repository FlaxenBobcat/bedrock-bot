// Trials of making things from what's in the chests at home. Run them with --file tools/trials-12.js; see docs/trials.md.

const home = async (c, items = {}) => { await c.chest(0, 0, -6, items); c.home = c.at(0, 0, -6) }
const settle = async (c) => {
  const said = await c.ask(`home ${c.home.join(' ')}`, /I'll use.*|I can't.*|no chest.*/i)
  if (!/I'll use/.test(said)) throw new Error('the chest is not there')
  await c.ask('chests')
  for (let i = 0; i < 60 && (await c.bot.state()).job; i++) await new Promise(resolve => setTimeout(resolve, 500))
}
const KINDS = { head: 'helmet', chest: 'chestplate', legs: 'leggings', feet: 'boots' }
const left = async (c) => (await c.chests([-1, 0, -7], [1, 0, -5])).flatMap(b => b.items).reduce((o, t) => ({ ...o, [t.id]: (o[t.id] || 0) + t.n }), {})
const mined = async (c, what) => { const t = await c.tally(); return Object.entries(t.broke || {}).filter(([k]) => what.test(k)).reduce((n, [, v]) => n + v, 0) }

module.exports = {
  chestarmour: {
    about: 'Iron armour and tools from 60 iron and 16 logs in the chest, with an empty bag, and no ore or stone mined for it',
    seconds: 180, prepare: (c) => home(c, { iron_ingot: 60, oak_log: 16 }), ready: settle, order: ['gear', 'iron'],
    check: async (c) => { const w = (await c.player()).worn; const n = Object.entries(KINDS).filter(([s, k]) => w[s]?.id === `iron_${k}`).length; return { ok: n === 4, note: `${n} of 4 worn` } },
    after: async (c) => { const n = await mined(c, /stone|_ore$|_log$/); if (n) throw new Error(`it mined ${n}`) }
  },
  chestpick: {
    about: 'An iron pickaxe from what is in the chest, taking no more than that needs',
    seconds: 90, prepare: (c) => home(c, { iron_ingot: 20, stick: 20, crafting_table: 1 }), ready: settle, order: ['get', 'iron_pickaxe', '1'],
    check: async (c) => { const n = await c.count('iron_pickaxe'); return { ok: n === 1, note: `${n}` } },
    after: async (c) => { const l = await left(c); if (l.iron_ingot !== 17 || l.stick !== 18) throw new Error(`left in the chest: ${JSON.stringify(l)}`) }
  },
  chestwall: {
    about: 'A wall of planks 6 by 3 from the planks in the chest, without felling a tree',
    seconds: 180, prepare: (c) => home(c, { oak_planks: 32, dirt: 32 }), ready: settle, order: (c) => c.order('build', 'wall', '6', '3', 'oak_planks', 'at', ...c.at(4, 0, 4)),
    check: async (c) => { const n = (await c.blocks([2, 0, 2], [13, 4, 13])).oak_planks || 0; return { ok: n === 18, note: `${n} of 18` } }
  },
  chestfarm: {
    about: 'Told to get 8 more cobblestone with some in the chest: what is in the chest stays there',
    seconds: 120, prepare: async (c) => { await home(c, { cobblestone: 40 }); await c.fill([4, 0, 0], [6, 1, 2], 'stone') }, kit: { stone_pickaxe: 1 }, ready: settle, order: ['get', 'cobblestone', '8'],
    check: async (c) => { const n = await c.count('cobblestone'); return { ok: n >= 8, note: `${n}` } },
    after: async (c) => { const l = await left(c); if (l.cobblestone !== 40) throw new Error(`left in the chest: ${JSON.stringify(l)}`) }
  },
  fullbag: {
    about: 'An iron set from ingots in the bag, in a narrow tunnel with a full bag and more stone lying at its feet',
    seconds: 40, kit: {}, settings: { autoStore: false, autoChores: false },
    ready: async (c) => {
      const junk = ['andesite', 'granite', 'diorite', 'dirt', 'gravel', 'tuff']
      await c.fill([-6, 0, -6], [6, 4, 6], 'stone')
      await c.fill([-1, 0, 0], [1, 1, 0], 'air')
      await c.run(`tp ${c.bot.name} ${c.at(0, 0, 0).join(' ')}`, `clear ${c.bot.name}`, `give ${c.bot.name} iron_ingot 24`)
      await c.run(...['crafting_table', 'iron_pickaxe', 'iron_sword', 'iron_axe', 'iron_shovel', 'shield'].map(t => `give ${c.bot.name} ${t} 1`))
      await c.run(...Array.from({ length: 34 }, (_, i) => `give ${c.bot.name} ${junk[i % junk.length]} 64`))
    },
    order: ['gear', 'iron'],
    check: async (c) => { const w = (await c.player()).worn; const n = Object.entries(KINDS).filter(([s, k]) => w[s]?.id === `iron_${k}`).length; return { ok: n === 4, note: `${n} of 4 worn` } }
  }
}
