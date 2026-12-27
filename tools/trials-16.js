// Trials of the scaffolding block. Run them with --file tools/trials-16.js; see docs/trials.md.
const fs = require('fs')
const os = require('os')
const path = require('path')
const { walls, tower, crew6, cellar6 } = require('./trials-1')

const BLOCKS = 32
const HIGH = 12
// A ledge with smooth walls that no bot digs or climbs by itself, and nothing but scaffolding to get up on it.
const ledge = async (c) => {
  await c.fill([-6, -1, -6], [18, -1, 6], 'quartz_block')
  await c.fill([6, 0, -4], [14, HIGH - 1, 4], 'quartz_block')
}
const standing = (c) => c.blocks([-8, 0, -8], [18, HIGH + 12, 8]).then(f => f.scaffolding || 0)
const lying = (c) => c.near('item', 40).then(all => all.map(i => ({ n: i.item?.n ?? 1, up: Math.round(i.at.y - c.origin[1]) })))
const isUp = (c, p) => p.onGround && p.at.y > c.origin[1] + HIGH - 0.2 && p.at.x >= c.origin[0] + 6
const alive = async (c) => { for (const b of c.bots) if ((await c.tally(b)).deaths?.length) throw new Error(`${b.name} died`) }
const goto = (c, b, to) => b.order('goto', ...c.at(...to).map(String))
const withFrames = (trial, about) => ({ ...trial, about, kit: { ...trial.kit, scaffolding: BLOCKS } })

// Enough in their bags that nobody has to go and look for wood.
const rich = { ...crew6, seconds: 300, kit: { ...crew6.kit, cobblestone: 512, oak_planks: 768 } }

// Where the bots of framestock write down what they build.
const SITES = path.join(os.tmpdir(), `framestock-${process.pid}.json`)

module.exports = {
  ledge: {
    about: 'Up a smooth wall 12 high with nothing but scaffolding: stands on top',
    kit: { scaffolding: BLOCKS }, seconds: 40, prepare: ledge, order: (c) => goto(c, c.bot, [10, HIGH, 0]),
    check: async (c) => { const p = await c.player(); return { ok: isUp(c, p), note: `at ${p.at.y - c.origin[1]}, ${await standing(c)} standing` } }, after: alive
  },
  upanddown: {
    about: 'Up on a ledge 12 high and back down: unhurt, and its scaffolding in its bag again',
    kit: { scaffolding: BLOCKS }, seconds: 60, prepare: ledge, long: true, order: (c) => goto(c, c.bot, [7, HIGH, 0]),
    check: async (c) => {
      const p = await c.player()
      if (!c.isBack && isUp(c, p)) { c.isBack = true; await goto(c, c.bot, [-3, 0, 0]) }
      const [there, has] = [await standing(c), await c.count('scaffolding')]
      const drops = await lying(c)
      const [low, high] = [drops.filter(d => d.up < HIGH), drops.filter(d => d.up >= HIGH).reduce((n, d) => n + d.n, 0)]
      // The top of the tower stands against the ledge, so a few may land on that.
      return { ok: c.isBack && p.onGround && p.at.y < c.origin[1] + 0.5 && !there && !low.length && has + high === BLOCKS && high <= 4, note: `${has} in its bag, ${there} standing, ${low.length} lying below, ${high} up on the ledge` }
    },
    after: async (c) => { await alive(c); if ((await c.tally()).damage) throw new Error('it got hurt') }
  },
  oneforall: {
    about: 'Four bots up the same ledge at once, with scaffolding each: all on top, by one or two towers',
    kit: { scaffolding: BLOCKS }, team: 4, together: true, settings: { maxBots: 100 }, seconds: 60, prepare: ledge,
    order: async (c) => { await Promise.all(c.bots.map((b, i) => goto(c, b, [8 + i, HIGH, i - 2]))) },
    check: async (c) => {
      const all = await Promise.all(c.bots.map(b => c.player(b)))
      const [up, there] = [all.filter(p => isUp(c, p)).length, await standing(c)]
      return { ok: up === 4 && there <= HIGH * 2, note: `${up} of 4 up, ${there} standing` }
    },
    after: alive
  },
  framedwall: withFrames(walls, 'Builds a wall 12 by 5 with scaffolding in its bag as well: none of it left standing'),
  framedtower: withFrames(tower, 'Builds a tower with scaffolding in its bag as well: none of it left standing'),
  richcrew6: { ...rich, about: 'Six bots build two storeys of rooms with more than enough in their bags' },
  framedcrew6: withFrames(rich, 'Six bots build two storeys of rooms with scaffolding in their bags as well: compare with richcrew6'),
  framestock: {
    about: 'Builds a wall 14 high from the chests by a site, and takes scaffolding from there too',
    kit: { iron_axe: 1, dirt: 32 }, seconds: 150, settings: { buildingsFile: SITES },
    prepare: async (c) => { await c.chest(0, 0, -8, { oak_planks: 64, crafting_table: 1, scaffolding: 64 }) },
    ready: async (c) => {
      // It gets to know the chest, and that it belongs to a site that isn't finished.
      const said = await c.ask(`home ${c.at(0, 0, -8).join(' ')}`, /I'll use.*|I can't.*|no chest.*/i)
      if (!/I'll use/.test(said)) throw new Error('the chest is not there')
      await c.ask('chests')
      for (let i = 0; i < 60 && (await c.bot.state()).job; i++) await new Promise(resolve => setTimeout(resolve, 500))
      const known = fs.existsSync(SITES) ? JSON.parse(fs.readFileSync(SITES, 'utf8')) : []
      known.push({ plan: 'other.schem', server: `127.0.0.1:${c.world.port}`, dimension: 0, at: c.at(0, 0, -30), size: [4, 4, 4], done: false, yard: { at: c.at(0, 0, -8), out: [0, 1] } })
      fs.writeFileSync(SITES, JSON.stringify(known))
    },
    order: (c) => c.order('build', 'wall', '3', '14', 'oak_planks', 'at', ...c.at(4, 0, 4)),
    check: async (c) => {
      const f = await c.blocks([-8, 0, -6], [18, 30, 14])
      const has = await c.count('scaffolding')
      // It stays up there at the end, so a step it can't get back down to may be left.
      return { ok: f.oak_planks === 42 && has > 32 && (f.scaffolding || 0) <= 1, note: `${f.oak_planks || 0} of 42, ${has} scaffolding in its bag, ${f.scaffolding || 0} standing` }
    },
    after: alive
  },
  framedcellar6: withFrames(cellar6, 'Six bots dig out and build rooms under the ground with scaffolding in their bags as well')
}
