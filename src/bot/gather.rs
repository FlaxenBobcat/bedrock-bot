//! Getting any item: following a plan from `planner` by mining, hunting, crafting and smelting, and going out to look
//! for what isn't in view.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::bag::{food_points, is_put_by, lasting, spaced, weapon_score};
use super::claims::{TAKEN, is_shared_out};
use super::craft::stack_size;
use super::entities::{Entity, LONG_AGO};
use super::fish::Tally;
use super::food::{Trip, spare_pairs};
use super::hands::{PLACE_SLOT, REACH, side_facing};
use super::light::{explores_from_above, is_underground};
use super::mine::{Shaft, is_buried};
use super::planner::{self, Act, Blocked, CROPS, Means, PlanStep, Sight, Token, Way, crop, fits, is_animal, is_log, is_planks, tries_for};
use super::script::{Step, turn, until, wait};
use super::stores::away;
use super::travel::apart;
use super::walk::{distance, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::{Kind, is_natural};
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::path::router::{Goal, STEP};
use crate::proto::send::{self, Touch};
use crate::proto::{Pos, Vec3, pos, vec3};

/// What a block on the sea bed costs on top, in ticks: digging under water is slow, and there's the way back up for air.
const DIVING: f64 = 120.0;
/// A crop is ripe at this stage, and a bush has berries from this one.
const RIPE: i64 = 7;
const BERRIES: i64 = 2;
/// After so many trips for something that came to nothing, we give up on it.
const MOST_WASTED: u32 = 8;

/// A kind of animal and the square it was in.
type Herd = (&'static str, i32, i32);

/// What gathering remembers.
#[derive(Default)]
pub struct Memory {
    /// Goes up with every block dug and animal hunted, to tell a slow job from one that's stuck.
    progress: Cell<u32>,
    census: RefCell<Option<Census>>,
    /// Where animals were, for when we want some, in squares of 32 blocks.
    herds: RefCell<FxHashMap<Herd, (Pos, i64)>>,
    /// Where the herd is that we're hunting for food.
    pub(super) herd: Cell<Option<Vec3>>,
    /// Where we've been looking, in the same squares, and when.
    looked: RefCell<FxHashMap<(i32, i32), i64>>,
    heading: Cell<Option<f64>>,
    /// Animals we've checked for belonging to someone: when, where, and whether they do.
    kept: RefCell<FxHashMap<u64, (i64, Vec3, bool)>>,
    skip_mobs: RefCell<FxHashMap<u64, i64>>,
    /// Trips for each thing that came to nothing.
    pub(super) trouble: RefCell<FxHashMap<Token, u32>>,
    /// What we've been told to bring: not to be eaten.
    pub ordered: RefCell<Vec<Token>>,
    /// Busy with an errand of our own on the way to something else.
    sparing: Cell<bool>,
    /// Working for a chest, which is where a full bag is emptied.
    pub farming: Cell<bool>,
    /// The land we keep to, whatever its height.
    field: Cell<Option<Cuboid>>,
    /// The land we've been told to dig out.
    digs: Cell<Option<Cuboid>>,
    /// The armour we make is our own, to be put on at once.
    pub dressing: Cell<bool>,
    /// How good a pickaxe we set out with. Without it we'd rather make another than go on digging by hand.
    pub pick: Cell<u8>,
    pub next: super::needs::Next,
    /// Set while seeing to food.
    pub(super) shopping: Cell<Option<Trip>>,
    /// Ore we've had in view.
    pub(super) seen: RefCell<FxHashSet<Pos>>,
    /// Parts of caves and mines we've been to, in squares of 8 blocks.
    pub(super) explored: RefCell<FxHashSet<(i32, i32, i32)>>,
    /// The mine we're digging.
    pub(super) shaft: Cell<Option<Shaft>>,
    /// Where the way down the mine turns, from the top.
    pub(super) turns: RefCell<Vec<Pos>>,
    /// Steps of mining that haven't shown what we're after.
    pub(super) fruitless: Cell<u32>,
}

impl Memory {
    pub fn note_progress(&self) {
        self.progress.set(self.progress.get() + 1);
    }

    /// Leaves an animal alone for a while.
    pub(super) fn skip_mob(&self, id: u64, until: i64) {
        self.skip_mobs.borrow_mut().insert(id, until);
    }

    pub(super) fn is_skipped_mob(&self, id: u64, tick: i64) -> bool {
        self.skip_mobs.borrow().get(&id).is_some_and(|&until| until > tick)
    }

    /// The next look around starts over.
    pub(super) fn forget_census(&self) {
        self.census.take();
    }

    /// Whether we've given up on something for now.
    pub(super) fn has_failed(&self, token: Token) -> bool {
        self.trouble.borrow().get(token).is_some_and(|&n| n > MOST_WASTED)
    }

    pub fn is_sparing(&self) -> bool {
        self.sparing.get()
    }

    /// Gathers only on this land, until the result is dropped.
    pub(super) fn keep_to(&self, land: Cuboid) -> Field<'_> {
        self.field.set(Some(land));
        Field(&self.field)
    }

    /// Whether a block is on the land we keep to, if any. An errand of our own may lead anywhere.
    pub(super) fn is_in_field(&self, p: Pos) -> bool {
        self.is_sparing() || self.field.get().is_none_or(|f| f.contains(pos(p.x, f.min.y, p.z)))
    }

    /// Digs only this land out, and beside it only if there's no other way, until the result is dropped.
    pub(super) fn dig_out(&self, land: Cuboid) -> Field<'_> {
        self.digs.set(Some(land));
        Field(&self.digs)
    }

    /// The land we're digging out, if any. An errand of our own may lead anywhere.
    pub(super) fn digs_out(&self) -> Option<Cuboid> {
        self.digs.get().filter(|_| !self.is_sparing())
    }

    pub(super) fn may_dig_at(&self, p: Pos) -> bool {
        self.digs_out().is_none_or(|land| land.contains(p))
    }

    /// Off on an errand of our own, until the result is dropped.
    pub fn spare(&self) -> Errand<'_> {
        Errand { sparing: &self.sparing, before: self.sparing.replace(true) }
    }
}

/// We keep to a piece of land for as long as this is around.
pub struct Field<'a>(&'a Cell<Option<Cuboid>>);

impl Drop for Field<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

pub struct Errand<'a> {
    sparing: &'a Cell<bool>,
    before: bool,
}

impl Drop for Errand<'_> {
    fn drop(&mut self) {
        self.sparing.set(self.before);
    }
}

/// What we take from the chests at home when we make something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Parts {
    /// Only what it's made of.
    Ingredients,
    /// The thing itself too, if it's no tool or armour.
    Anything,
    /// Tools and armour as well.
    Gear,
}

/// Things that wear out.
pub(super) fn is_gear(name: &str) -> bool {
    stack_size(name) == 1 && !name.ends_with("bucket") && !name.ends_with("bed")
}

/// How far the nearest of each kind of block is, roughly.
struct Census {
    tick: i64,
    at: Vec3,
    near: FxHashMap<&'static str, f64>,
}

/// An animal or a monster to go for. Its position is at the feet.
#[derive(Clone, Debug)]
pub struct Quarry {
    pub id: u64,
    pub kind: &'static str,
    pub pos: Vec3,
    /// To be shorn instead of killed.
    pub shear: bool,
    pub away: f64,
    /// In a pen that we look after.
    pub penned: bool,
}

/// A block we've found.
#[derive(Clone, Copy, Debug)]
pub(super) struct Found {
    pub(super) at: Pos,
    pub away: f64,
}

pub(super) enum Choice {
    Hunt(PlanStep, Quarry),
    Dig {
        job: PlanStep,
        vein: Vec<Found>,
        /// We can reach for it, rather than having to stand right by it.
        reach: bool,
        /// How many of the blocks it takes.
        need: usize,
    },
}

fn blocks_of(job: &PlanStep) -> &[&'static str] {
    if let Act::Gather { blocks, .. } = &job.act { blocks } else { &[] }
}

fn pick_for(job: &PlanStep) -> u8 {
    if let Act::Gather { pick, .. } = job.act { pick } else { 0 }
}

/// Picked up along the way to other things.
fn is_common(token: &str) -> bool {
    matches!(token, "rock" | "cobblestone" | "cobbled_deepslate" | "dirt" | "netherrack")
}

fn is_meat(token: &str) -> bool {
    food_points(token) > 0.0 || matches!(token, "raw_meat" | "cooked_meat")
}

fn is_wood(job: &PlanStep) -> bool {
    job.token == "log" || job.token.ends_with("_log")
}

/// Signs that someone built here. Mines have planks and rails, so ores don't count.
fn looks_man_made(k: &Kind) -> bool {
    k.name != "air"
        && !k.natural
        && name_is!(
            k.name,
            r"planks$|_stairs|_slab|door|glass|fence|bricks$|^bed$|^torch$|chest|barrel|carpet|ladder|lantern|crafting_table|furnace|smoker|composter|hay_block|_wool$|^campfire|_sign|bookshelf"
        )
}

/// Whether there's something to harvest. Whatever isn't a crop always is.
pub(super) fn is_ripe(k: &Kind) -> bool {
    let ripe = match k.name {
        "sweet_berry_bush" => BERRIES,
        name if crop(name).is_some() => RIPE,
        _ => return true,
    };
    data().property(k.state, "growth").and_then(serde_json::Value::as_i64).is_none_or(|g| g >= ripe)
}

/// Berries are picked, and grow again.
fn has_berries(name: &str) -> bool {
    name == "sweet_berry_bush" || name.ends_with("_with_berries")
}

/// Whether water is on top of a block, or of the few above it.
pub(super) fn is_on_sea_bed(world: &World, p: Pos) -> bool {
    (1..5).any(|up| world.kind(p.x, p.y + up, p.z).is_some_and(|k| k.water))
}

fn is_beside_water(world: &World, p: Pos) -> bool {
    [(0, 1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].iter().any(|(x, y, z)| world.kind(p.x + x, p.y + y, p.z + z).is_some_and(|k| k.water))
}

/// The block that something with its feet here is in.
pub(super) fn block_of(feet: Vec3) -> Pos {
    pos(feet.x.floor() as i32, (feet.y + 0.1).floor() as i32, feet.z.floor() as i32)
}

fn cube(r: i32) -> impl Iterator<Item = (i32, i32, i32)> {
    (-r..=r).flat_map(move |x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| (x, y, z))))
}

/// Blocks grouped into clumps, nearest clump first.
fn veins(found: &[Found], gap: i32) -> Vec<Vec<Found>> {
    let mut left: FxHashMap<Pos, Found> = found.iter().map(|f| (f.at, *f)).collect();
    let mut list = Vec::new();
    for f in found {
        if left.remove(&f.at).is_none() {
            continue;
        }
        let mut vein = vec![*f];
        let mut i = 0;
        while i < vein.len() && vein.len() < 64 {
            let v = vein[i].at;
            for (dx, dy, dz) in cube(gap) {
                vein.extend(left.remove(&pos(v.x + dx, v.y + dy, v.z + dz)));
            }
            i += 1;
        }
        list.push(vein);
    }
    list
}

/// Where to stand to dig one of these blocks: within reach, or right beside it for what's in the ground.
fn goal_at(vein: Rc<[Pos]>, reach: bool) -> Goal {
    let targets = vein.clone();
    let is_near = move |f: Pos, p: &Pos| {
        // We never dig the block we stand on, so on top of it is no place to go.
        if (f.x, f.y - 1, f.z) == (p.x, p.y, p.z) {
            false
        } else if reach {
            let (dx, dy, dz) = (f64::from(p.x - f.x), f64::from(p.y - f.y) + 0.5 - EYE, f64::from(p.z - f.z));
            (dx * dx + dy * dy + dz * dz).sqrt() <= REACH - 0.4
        } else {
            (f.x - p.x).abs() + (f.z - p.z).abs() <= 1 && (-1..=2).contains(&(p.y - f.y))
        }
    };
    let off = if reach { 4 } else { 1 };
    let guess = move |f: Pos| {
        let one = |p: &Pos| ((f.x - p.x).abs() + (f.z - p.z).abs() - off).max(0) + ((f.y - p.y).abs() - off).max(0);
        f64::from(targets.iter().map(one).min().unwrap_or(0)) * STEP
    };
    Goal { reached: Rc::new(move |f| vein.iter().any(|p| is_near(f, p))), guess: Rc::new(guess) }
}

/// Right beside the lowest part of a tree.
fn goal_beside(vein: Rc<[Pos]>) -> Option<Goal> {
    let low = *vein.iter().min_by_key(|p| p.y)?;
    let is_beside = move |f: Pos| (f.x - low.x).abs() + (f.z - low.z).abs() == 1 && (-1..=2).contains(&(low.y - f.y));
    Some(Goal { reached: Rc::new(is_beside), ..goal_at(Rc::new([low]), false) })
}

fn names_of(jobs: &[PlanStep]) -> String {
    let mut names: Vec<String> = Vec::new();
    for name in jobs.iter().map(|j| spaced(j.token)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

impl Bot {
    // ---- What's around ----

    /// How far into a place to be left alone this is. 0: outside of them all.
    pub fn into_forbidden(&self, x: f64, z: f64) -> f64 {
        self.life.settings.keep_away.iter().map(|k| k.r - (x - k.x).hypot(z - k.z)).fold(0.0, f64::max)
    }

    pub fn is_forbidden(&self, x: f64, z: f64) -> bool {
        self.into_forbidden(x, z) > 0.0
    }

    pub(super) fn may_go(&self, p: Pos) -> bool {
        let tick = self.tick.get();
        !self.is_forbidden(p.x.into(), p.z.into()) && !self.work.backoff.is_barred(p, tick) && self.work.skip.borrow().get(&p).is_none_or(|&until| until < tick)
    }

    /// Leaves a block alone for a while.
    pub fn skip(&self, p: Pos, ticks: i64) {
        let (mut skip, t) = (self.work.skip.borrow_mut(), self.tick.get());
        if skip.len() == skip.capacity() {
            skip.retain(|_, until| *until >= t);
        }
        skip.insert(p, t + ticks);
    }

    /// Looks through the map for the nearest of each kind of block, from the kinds each section of it lists. Done again
    /// only once we've moved on or some time has passed.
    fn take_census(&self) {
        let (t, me) = (self.tick.get(), self.position.get());
        let memory = &self.work.gather;
        if memory.census.borrow().as_ref().is_some_and(|c| t - c.tick < 200 && flat(me, c.at) < 12.0) {
            return;
        }
        let off = |p: f64, side: i32| (f64::from(side) - p).max(p - f64::from(side) - 16.0).max(0.0);
        let states = self.world.borrow().nearest_of_each(|corner| {
            let is_free = !self.is_forbidden(f64::from(corner.x + 8), f64::from(corner.z + 8));
            is_free.then(|| 4.0 + off(me.x, corner.x).hypot(off(me.z, corner.z)).hypot(off(me.y, corner.y) * 1.2))
        });
        let mut near: FxHashMap<&'static str, f64> = FxHashMap::default();
        let is_fair = self.life.settings.only_ore_in_sight;
        for (k, away) in states.into_iter().filter(|(k, _)| is_ripe(k) && !(is_fair && is_buried(k.name))) {
            near.entry(k.name).and_modify(|d| *d = d.min(away)).or_insert(away);
        }
        if is_fair {
            self.look_for_ore();
            for (p, name) in self.known_ore() {
                let away = distance(middle(p), me);
                near.entry(name).and_modify(|d| *d = d.min(away)).or_insert(away);
            }
        }
        memory.census.replace(Some(Census { tick: t, at: me, near }));
        let prey = self.prey(None, false);
        let mut herds = memory.herds.borrow_mut();
        for q in prey.iter().filter(|q| is_animal(q.kind) && q.kind != "rabbit") {
            let p = block_of(q.pos);
            herds.insert((q.kind, p.x >> 5, p.z >> 5), (p, t));
        }
    }

    /// The nearest animals that would do for these jobs, of those we've seen but can't see now.
    fn herd_for(&self, jobs: &[PlanStep]) -> Option<(&'static str, Pos)> {
        let (t, me) = (self.tick.get(), self.position.get());
        let mut herds = self.work.gather.herds.borrow_mut();
        // Been there, or long ago.
        herds.retain(|_, (p, seen)| flat(middle(*p), me) >= 30.0 && t - *seen <= 24000);
        let is_wanted = |kind| jobs.iter().any(|j| matches!(&j.act, Act::Hunt { mobs } if mobs.contains(&kind)));
        let near = herds.iter().map(|(k, h)| (k.0, h.0, flat(middle(h.0), me))).filter(|h| h.2 < 350.0 && is_wanted(h.0));
        near.min_by(|a, b| a.2.total_cmp(&b.2)).map(|h| (h.0, h.1))
    }

    pub(super) fn sight(&self) -> Sight {
        self.take_census();
        let mut mobs: FxHashMap<&'static str, f64> = FxHashMap::default();
        for q in self.prey(None, true) {
            mobs.entry(q.kind).and_modify(|d| *d = d.min(q.away)).or_insert(q.away);
        }
        let blocks = self.work.gather.census.borrow().as_ref().map_or_else(Default::default, |c| c.near.clone());
        Sight { blocks, mobs }
    }

    /// Whether an animal is, or may be, somebody's: marked as such, or near anything built (a pen, a house).
    fn is_kept(&self, id: u64, e: &Entity) -> bool {
        if self.work.owned.borrow().contains(&id) {
            return true;
        }
        let t = self.tick.get();
        let checks = &self.work.gather.kept;
        if let Some(&(at, place, kept)) = checks.borrow().get(&id)
            && t - at < 200
            && flat(place, e.pos) < 3.0
        {
            return kept;
        }
        let kept = self.is_built_around(block_of(e.pos), 10, -4..=5);
        checks.borrow_mut().insert(id, (t, e.pos, kept));
        kept
    }

    /// Whether someone has built something around here. Our own table, chest and houses don't count.
    pub(super) fn is_built_around(&self, c: Pos, r: i32, heights: RangeInclusive<i32>) -> bool {
        let ours = [self.work.table.get(), self.home()];
        let houses = self.houses();
        // A furnace we've put down to cook the first of a herd doesn't make the rest of it somebody's.
        let own = self.life.own.borrow();
        let world = self.world.borrow();
        let is_ours = |p: Pos| ours.contains(&Some(p)) || own.contains(&p) || houses.iter().any(|h| h.contains(p));
        // A torch in a mine or cave is how one is lit, by us or anybody: only one under the open sky marks a home.
        let is_mine_light = |p: Pos| world.at(p).is_some_and(|k| k.name == "torch") && is_underground(p, |p| world.at(p));
        let is_built = |p: Pos| world.at(p).is_some_and(looks_man_made) && !is_ours(p) && !is_mine_light(p);
        heights.into_iter().any(|y| (-r..=r).any(|x| (-r..=r).any(|z| is_built(pos(c.x + x, c.y + y, c.z + z)))))
    }

    /// Mobs that may be hunted, nearest first. Only wild animals, and not the last pair of a kind. With shears and wool wanted, sheep are to be shorn.
    pub fn prey(&self, kinds: Option<&[&str]>, wool: bool) -> Vec<Quarry> {
        let clip = wool && self.count("shears") > 0;
        let (t, me) = (self.tick.get(), self.position.get());
        let mut list = Vec::new();
        for (&id, e) in self.entities.borrow().iter().filter(|(_, e)| e.item.is_none()) {
            let is_unwanted =
                kinds.is_some_and(|k| !k.contains(&e.kind)) || self.work.young.borrow().contains(&e.unique) || self.is_forbidden(e.pos.x, e.pos.z);
            if is_unwanted || self.work.gather.skip_mobs.borrow().get(&id).is_some_and(|&until| until > t) {
                continue;
            }
            let shear = clip && e.kind == "sheep";
            if shear && self.work.shorn.borrow().contains(&id) || is_animal(e.kind) && (self.is_kept(id, e) || self.is_in_pen(e.pos)) {
                continue;
            }
            // Nothing here can swim down after a fish.
            let above = pos(e.pos.x.floor() as i32, (e.pos.y + 1.0).floor() as i32, e.pos.z.floor() as i32);
            if matches!(e.kind, "cod" | "salmon" | "squid" | "glow_squid") && self.is_water(above) {
                continue;
            }
            let away = distance(vec3(e.pos.x, e.pos.y + 1.0, e.pos.z), me);
            list.push(Quarry { id, kind: e.kind, pos: e.pos, shear, away, penned: false });
        }
        list.sort_by(|a, b| a.away.total_cmp(&b.away));
        if !list.is_empty() && !self.is_starving() {
            spare_pairs(&mut list);
        }
        list
    }

    /// Everything we have and wear, by name.
    pub fn belongings(&self) -> Vec<(&'static str, i32)> {
        let mut have: Vec<(&'static str, i32)> = Vec::new();
        let mut add = |name: &'static str, n: i32| match have.iter_mut().find(|h| h.0 == name) {
            Some(h) => h.1 += n,
            None => have.push((name, n)),
        };
        for item in self.bag.items().iter().filter(|i| !i.is_empty()) {
            add(self.bag.name_of(item), item.count.into());
        }
        self.bag.armour_names().into_iter().filter(|n| !n.is_empty()).for_each(|n| add(n, 1));
        have
    }

    /// The same, but for tools that are put by for a repair.
    fn belongings_in_use(&self) -> Vec<(&'static str, i32)> {
        let mut have = self.belongings();
        for item in self.bag.items().iter() {
            let name = self.bag.name_of(item);
            if is_put_by(name, item)
                && let Some(h) = have.iter_mut().find(|h| h.0 == name)
            {
                h.1 -= 1;
            }
        }
        have.retain(|h| h.1 > 0);
        have
    }

    // ---- Getting things ----

    pub fn plan_for(&self, targets: &[(Token, i32)], blocked: &Blocked) -> Result<Vec<PlanStep>, String> {
        let planner = self.planner().ok_or("I have not learned the recipes yet")?;
        planner.plan(targets, &self.means(blocked))
    }

    pub(super) fn means(&self, blocked: &Blocked) -> Means {
        let sight = self.sight();
        let water = sight.blocks.get("water").copied().filter(|&d| d <= 64.0);
        Means {
            have: self.belongings_in_use(),
            sight,
            water,
            pick: self.pick_level(),
            table: self.near_table().is_some(),
            furnaces: self.near_furnaces().len() as i32,
            smokers: self.near_smokers().len() as i32,
            blasts: self.near_blasts().len() as i32,
            blocked: blocked.clone(),
        }
    }

    /// What the chests at home have for these targets, if it's worth going there for it. `use_for`: what comes out of them.
    pub(super) fn parts_at_home(&self, targets: &[(Token, i32)], use_for: Parts) -> Vec<(&'static str, i32)> {
        /// So far we go for what's quickly dug anywhere, for the rest, and in the middle of something else.
        const COMMON: f64 = 48.0;
        const FAR: f64 = 200.0;
        const ERRAND: f64 = 32.0;
        let memory = &self.work.gather;
        // Working for the chests, we'd only carry things round in a circle.
        let is_for_chests = memory.farming.get() || self.work.chores.is_careful() || memory.field.get().is_some();
        let Some(home) = self.home() else { return Vec::new() };
        let trip = away(self.feet(), home);
        if !self.life.settings.auto_store || is_for_chests || self.is_home_elsewhere() || trip > if memory.is_sparing() { ERRAND } else { FAR } {
            return Vec::new();
        }
        let Some(planner) = self.planner() else { return Vec::new() };
        let is_for_us = |name: &'static str| {
            let is_quickly_dug = is_common(name) || is_log(name) || is_planks(name);
            (trip <= COMMON || !is_quickly_dug)
                // Tools may be worn, and only the server knows how much.
                && (use_for == Parts::Gear || !is_gear(name))
                && (use_for != Parts::Ingredients || !targets.iter().any(|t| fits(t.0, name)))
        };
        let mut stock: Vec<(&'static str, i32)> = Vec::new();
        for chest in self.chests_at_home().iter().filter(|c| self.is_open_to_us(c)) {
            for (name, pile) in &chest.items {
                let name = lasting(name);
                match stock.iter_mut().find(|s| s.0 == name) {
                    Some(s) => s.1 += pile.count,
                    None if is_for_us(name) => stock.push((name, pile.count)),
                    None => {}
                }
            }
        }
        if stock.is_empty() { stock } else { planner.from_stock(targets, &self.means(&Blocked::default()), stock) }
    }

    /// Gets those out of the chests. It's no matter if that fails: then we get everything from scratch.
    pub(super) async fn fetch_parts(self: &Rc<Self>, targets: &[(Token, i32)], use_for: Parts) {
        let mut parts = self.parts_at_home(targets, use_for);
        if parts.is_empty() {
            return;
        }
        let list: Vec<String> = parts.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect();
        self.log(format!("The chests at home have {}", list.join(", ")));
        if let Err(why) = self.go_to_chests().await {
            return self.log(format!("Not from the chests: {why}"));
        }
        if self.bag.free_slots() <= parts.len() {
            self.put_away(None).await;
            parts = self.parts_at_home(targets, use_for);
        }
        for (name, n) in parts {
            self.take_from_stock(name, n).await;
        }
    }

    /// The same. With a furnace needed anyway, what raw food we have goes in as well.
    fn plan_with_food(&self, targets: &[(Token, i32)], blocked: &Blocked) -> Result<Vec<PlanStep>, String> {
        let plan = self.plan_for(targets, blocked)?;
        if self.work.gather.is_sparing() || !plan.iter().any(|s| matches!(s.act, Act::Smelt(_))) {
            return Ok(plan);
        }
        let more: Vec<(Token, i32)> = targets.iter().copied().chain(self.raw_food()).collect();
        if more.len() == targets.len() { Ok(plan) } else { self.plan_for(&more, blocked).or(Ok(plan)) }
    }

    /// Says what it would take to get some more of something, or why that can't be done.
    pub fn explain(&self, token: Token, count: i32) -> Result<String, String> {
        match self.plan_for(&[(token, self.count(token) + count)], &Blocked::default()) {
            Ok(steps) => Ok(planner::describe(&steps)),
            Err(why) => {
                // Perhaps with what's in the chests.
                let targets = [(token, self.count(token) + count)];
                let parts = self.parts_at_home(&targets, Parts::Ingredients);
                let mut means = self.means(&Blocked::default());
                means.have.extend(&parts);
                match self.planner().filter(|_| !parts.is_empty()).and_then(|p| p.plan(&targets, &means).ok()) {
                    Some(steps) => Ok(format!("take what the chests have; {}", planner::describe(&steps))),
                    None => Err(format!("I can't get {}: {why}.", spaced(token))),
                }
            }
        }
    }

    /// Holds `count` of something by the end, whatever it takes.
    pub async fn obtain(self: &Rc<Self>, token: Token, count: i32) -> Outcome {
        self.obtain_all(vec![(token, count)]).await
    }

    /// The same for several things: plans the whole lot together, does one part, then plans again from what it now has.
    pub async fn obtain_all(self: &Rc<Self>, targets: Vec<(Token, i32)>) -> Outcome {
        // (Getting one thing can mean getting another first.)
        Box::pin(self.clone().obtain_these(targets)).await
    }

    async fn obtain_these(self: Rc<Self>, targets: Vec<(Token, i32)>) -> Outcome {
        struct Before<'a>(&'a Memory, FxHashMap<Token, u32>, Vec<Token>);
        impl Drop for Before<'_> {
            fn drop(&mut self) {
                self.0.trouble.replace(std::mem::take(&mut self.1));
                self.0.ordered.replace(std::mem::take(&mut self.2));
            }
        }
        let memory = &self.work.gather;
        let ordered = memory.ordered.borrow().clone();
        let is_first = ordered.is_empty() && !memory.is_sparing();
        let _before = Before(memory, memory.trouble.take(), ordered);
        if is_first {
            memory.ordered.replace(targets.iter().map(|t| t.0).collect());
        }
        // A building and our own errands can do with the very thing. Who is told to get some wants more than there is.
        let is_ours = memory.is_sparing() || memory.dressing.get() || !self.work.needed.borrow().is_empty();
        self.fetch_parts(&targets, if memory.dressing.get() { Parts::Gear } else if is_ours { Parts::Anything } else { Parts::Ingredients }).await;
        let mut blocked = Blocked::default();
        let mut last = None;
        let (mut stalls, mut failures) = (0, 0);
        for round in 0..2000 {
            until(60, || !self.bag.is_waiting()).await;
            let mut plan = self.plan_with_food(&targets, &blocked);
            if plan.as_ref().map_or(true, Vec::is_empty) {
                // Be sure, as our record can be behind.
                self.refresh_bag();
                wait(if round > 0 { 8 } else { 2 }).await;
                plan = self.plan_with_food(&targets, &blocked);
            }
            let plan = plan.map_err(GiveUp::Because)?;
            if plan.is_empty() {
                return Ok(());
            }
            let text = planner::describe(&plan);
            if round == 0 {
                self.log(format!("Plan: {text}"));
            }
            let now = Some((text, memory.progress.get()));
            stalls = if now == last { stalls + 1 } else { 0 };
            last = now;
            if stalls > 12 {
                return GiveUp::because(format!("I'm getting nowhere with {}. Take me somewhere else and ask again", spaced(plan[0].token)));
            }
            let result = match self.look_after(&plan).await {
                Ok(true) => continue,
                Ok(false) => self.advance(&plan).await,
                Err(why) => Err(why),
            };
            let Err(why) = result else { continue };
            if why == GiveUp::Full && memory.farming.get() {
                return Err(why); // a farm has a chest for that
            }
            // Fishing has its own patience: another go would only take as long again.
            if matches!(plan[0].act, Act::Fish) && matches!(why, GiveUp::Because(_)) {
                return Err(why);
            }
            self.log(format!("Setback: {why}"));
            if let GiveUp::OutOf { gather, hunt, .. } = why {
                blocked.gather.extend(gather);
                blocked.hunt.extend(hunt);
            } else {
                failures += 1;
                if failures > 6 {
                    return Err(why);
                }
            }
            self.close_screen();
            self.refresh_bag();
            wait(22).await;
        }
        GiveUp::because("it is taking forever. Take me where there is more of it")
    }

    fn holds_for(&self, way: &Way) -> bool {
        way.needs.iter().all(|&(want, n)| self.count(want) >= n) && (way.size <= 2 || self.near_table().is_some() || self.count("crafting_table") > 0)
    }

    /// Does the next useful part of a plan.
    async fn advance(self: &Rc<Self>, plan: &[PlanStep]) -> Outcome {
        // A better pickaxe as soon as it can be made: it speeds up the rest.
        let upgrade = plan.iter().find_map(|s| match &s.act {
            Act::Craft(way) if s.token.ends_with("_pickaxe") => Some((s, way)),
            _ => None,
        });
        let next = upgrade.filter(|(_, way)| self.holds_for(way)).map_or(&plan[0], |u| u.0);
        match &next.act {
            Act::Craft(way) => return self.craft_step(next.token, next.count, way).await,
            Act::Fill(liquid) => return self.fill(*liquid, next.count).await,
            Act::Obsidian => return self.make_obsidian(next.count).await,
            Act::Smelt(_) => {
                // All that's ready for it at once.
                let mut inputs: Vec<(Token, i32)> = Vec::new();
                for s in std::iter::once(next).chain(plan.iter().filter(|s| !std::ptr::eq(*s, next))) {
                    let Act::Smelt(way) = &s.act else { continue };
                    let input = way.needs[0].0;
                    if let Some(same) = inputs.iter_mut().find(|i| i.0 == input) {
                        same.1 += s.count;
                    } else if inputs.is_empty() || self.count(input) >= s.count {
                        inputs.push((input, s.count));
                    }
                }
                return self.smelt(&inputs).await;
            }
            Act::Fish => {
                let (token, total) = (next.token, self.count(next.token) + next.count);
                self.make_room(&[token]).await?;
                return Box::pin(self.fish(&Tally::default(), &|| self.count(token) >= total)).await;
            }
            _ => {}
        }
        let level = self.pick_level();
        let is_job = |s: &&PlanStep| matches!(s.act, Act::Gather { .. } | Act::Hunt { .. }) && pick_for(s) <= level;
        let mut jobs: Vec<PlanStep> = plan.iter().filter(is_job).cloned().collect();
        let stone_for_it = upgrade.and_then(|(_, way)| way.needs.iter().find(|n| n.0 == "rock")).map(|n| n.1);
        if let (Some(needed), Some(rock)) = (stone_for_it, jobs.iter().find(|j| j.token == "rock").cloned()) {
            // Just enough for the better pickaxe first.
            jobs = vec![PlanStep { count: (needed - self.count("rock")).max(1), ..rock }];
        } else if jobs.iter().any(|j| !is_common(j.token) && pick_for(j) > 0) {
            jobs.retain(|j| !is_common(j.token)); // comes by itself on the way
        }
        // Starting out with a long list, a couple of logs to spare save a trip back to the trees.
        if level == 0 && plan.len() > 3 {
            jobs.iter_mut().filter(|j| is_wood(j)).for_each(|j| j.count += 2);
        }
        // Two logs make a table and a sword: have that before anything else.
        let wood = self.count("log") * 4 + self.count("planks") + if self.count("crafting_table") > 0 { 4 } else { 0 };
        if wood < 8 && self.bag.best(weapon_score).is_none() {
            jobs.iter_mut().filter(|j| is_wood(j)).for_each(|j| j.count = j.count.min((8 - wood + 3) / 4));
        }
        self.fetch(jobs).await
    }

    /// The next thing to go for among several jobs. All of them need doing, so it's whichever is the shortest way off.
    fn choose(&self, jobs: &[PlanStep]) -> Option<Choice> {
        jobs.iter().filter_map(|job| self.choose_for(job)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1)
    }

    /// Where to go for one job, and what the way there costs: wherever each piece costs the least time.
    pub(super) fn choose_for(&self, job: &PlanStep) -> Option<(f64, Choice)> {
        let blocks = match &job.act {
            Act::Gather { blocks, .. } => blocks,
            Act::Hunt { mobs } => {
                let way = |q: &Quarry| q.away * 10.0 + if q.kind == "rabbit" { 400.0 } else { 0.0 }; // they outrun us
                let mut prey = self.prey(Some(mobs), job.token.ends_with("wool"));
                // The animals we look after are for eating, and for nothing else.
                if is_meat(job.token) {
                    prey.extend(self.livestock(mobs));
                }
                let (way, quarry) = prey.into_iter().map(|q| (way(&q), q)).min_by(|a, b| a.0.total_cmp(&b.0))?;
                return Some((way, Choice::Hunt(job.clone(), quarry)));
            }
            _ => return None,
        };
        // On our own account we keep off fields that look like somebody's.
        let is_picky = self.work.gather.shopping.get().is_some() && !self.is_starving();
        let is_risky = self.is_night() && self.is_poorly_equipped();
        let first = blocks[0];
        let is_crop = crop(first).is_some();
        let reach = !blocks.iter().all(|b| is_natural(b)) || ["_log", "_stem", "leaves"].iter().any(|w| first.contains(w));
        let mut found = self.find_blocks(blocks, if is_common(job.token) { 60 } else { 200 });
        if self.life.settings.only_ore_in_sight && is_buried(first) {
            self.look_for_ore();
            found = self
                .known_ore()
                .into_iter()
                .filter(|&(p, name)| blocks.contains(&name) && self.may_take_ore(p))
                .map(|(at, _)| Found { at, away: self.distance_to(at) })
                .collect();
            found.sort_by(|a, b| a.away.total_cmp(&b.away));
        }
        let need = (f64::from(job.count) * tries_for(first, job.token)).ceil().max(1.0) as usize;
        // What another bot is after makes clumps of its own, and those are worth less.
        let taken = if is_shared_out(first) { self.taken() } else { Default::default() };
        let (theirs, free): (Vec<Found>, Vec<Found>) = found.into_iter().partition(|f| taken.contains(&f.at));
        let gap = if reach { 3 } else { 1 };
        let clumps = veins(&free, gap).into_iter().take(25).map(|v| (v, 0.0)).chain(veins(&theirs, gap).into_iter().take(10).map(|v| (v, TAKEN)));
        let mut best: Option<(f64, f64, Vec<Found>)> = None;
        for (vein, claimed) in clumps {
            let size = vein.len().min(need) as f64;
            let at = vein[0].at;
            let is_deep = at.y < 55 && !self.block_name(at).contains("log");
            let toll = if is_risky && !is_deep { 4.0 } else { 1.0 };
            // Sand on the beach before sand on the sea bed.
            let is_wet = is_on_sea_bed(&self.world.borrow(), at);
            let way = vein[0].away * if is_deep { 24.0 } else { 12.0 } * toll + if is_wet { DIVING } else { 0.0 } + claimed;
            let score = way / size + 25.0 * toll + if is_wet { DIVING } else { 0.0 };
            if best.as_ref().is_some_and(|b| score >= b.0) {
                continue;
            }
            if (reach || self.work.chores.is_careful()) && !is_crop && self.is_built_around(at, 3, -3..=3) {
                vein.iter().for_each(|f| self.skip(f.at, 12000));
                continue;
            }
            if is_crop && is_picky && self.is_built_around(at, 8, -3..=5) {
                continue;
            }
            best = Some((score, way, vein));
        }
        best.map(|(_, way, vein)| (way, Choice::Dig { job: job.clone(), vein, reach, need }))
    }

    /// Blocks of these kinds that we may take, nearest first.
    fn find_blocks(&self, blocks: &[&str], limit: usize) -> Vec<Found> {
        let world = self.world.borrow();
        let is_one = |k: &Kind| blocks.contains(&k.name);
        let is_there = |x, y, z| world.kind(x, y, z).is_some_and(is_one);
        let kept = self.kept();
        let may_take = |p: Pos| self.may_go(p) && self.may_gather(p) && !kept.iter().any(|b| b.contains(p));
        let near = world.find_where(|k| is_one(k) && is_ripe(k), may_take, self.position.get(), limit);
        let mut found: Vec<Found> = near.into_iter().map(|(at, away)| Found { at, away }).collect();
        // Those that pass, if there are any.
        let prefer = |found: &mut Vec<Found>, test: &dyn Fn(Pos) -> bool| {
            if found.iter().any(|f| test(f.at)) {
                found.retain(|f| test(f.at));
            }
        };
        match blocks[0] {
            // Take the top of a cane or cactus and it grows back.
            "reeds" | "bamboo" | "cactus" | "kelp" => prefer(&mut found, &|p| is_there(p.x, p.y - 1, p.z) && !is_there(p.x, p.y - 2, p.z)),
            _ => {}
        }
        found
    }

    /// Counts a wasted trip, and gives up on something after a few.
    fn wasted(&self, token: Token) -> Outcome {
        let mut trouble = self.work.gather.trouble.borrow_mut();
        let n = trouble.entry(token).or_default();
        *n += 1;
        if *n > MOST_WASTED {
            return Err(GiveUp::OutOf {
                why: format!("I keep failing to get {}. Take me somewhere else", spaced(token)),
                gather: vec![token],
                hunt: vec![token],
            });
        }
        Ok(())
    }

    fn went_well(&self, token: Token) {
        self.work.gather.trouble.borrow_mut().remove(token);
    }

    pub(super) async fn fetch(self: &Rc<Self>, jobs: Vec<PlanStep>) -> Outcome {
        self.unless_told_off(self.fetch_now(jobs)).await
    }

    async fn fetch_now(self: &Rc<Self>, jobs: Vec<PlanStep>) -> Outcome {
        let choice = self.choose(&jobs);
        let say_so = |job: &PlanStep| self.now(format!("Getting {} ({} {} to go)", names_of(&jobs), job.count, spaced(job.token)));
        let (job, vein, reach, need) = match choice {
            None => return self.search(&jobs).await,
            Some(Choice::Hunt(job, quarry)) => {
                say_so(&job);
                return self.hunt(job.token, quarry).await;
            }
            Some(Choice::Dig { job, vein, reach, need }) => (job, vein, reach, need),
        };
        say_so(&job);
        let first = vein[0];
        if first.away > 6.0 {
            self.pack_up().await; // quicker than making another
        }
        self.work.watch.aim_at(vein.iter().map(|f| f.at));
        let wanted: Vec<Token> = jobs.iter().map(|j| j.token).collect();
        self.make_room(&wanted).await?;
        let had = self.count(job.token);
        let is_dry = !is_beside_water(&self.world.borrow(), first.at); // digging under water takes long
        // Only what we'd dig once there: from dry land that's no block beside water.
        let vein: Rc<[Pos]> = vein.iter().map(|f| f.at).filter(|&p| !is_dry || !is_beside_water(&self.world.borrow(), p)).collect();
        let _claim = self.claim(&vein, self.block_name(first.at));
        // From dry land, if that will do: afloat, digging takes five times as long, or twenty-five.
        let goal = goal_at(vein.clone(), reach);
        let trunk = if is_wood(&job) { goal_beside(vein.clone()) } else { None };
        let is_sunk = !is_dry && [1, 2].iter().all(|up| self.is_water(pos(first.at.x, first.at.y + up, first.at.z)));
        let level = self.pick_level();
        let is_worn_out = || self.pick_level() < level;
        self.work.gather.pick.set(level);
        let is_there = if is_sunk {
            self.dive(goal).await
        } else {
            // Right beside a tree, what we chop falls at our feet.
            let is_beside = match trunk {
                Some(trunk) if is_dry => self.stand_firm(trunk, true).await,
                _ => false,
            };
            is_beside || is_dry && self.stand_firm(goal.clone(), false).await || !is_worn_out() && self.travel(goal, 2).await
        };
        self.work.gather.pick.set(0);
        if !is_there && is_worn_out() {
            return Ok(());
        }
        if !is_there {
            vein.iter().for_each(|&p| self.skip(p, 2400));
            return self.wasted(job.token);
        }
        // Everything we're after within reach, before moving on.
        let mine = blocks_of(&job);
        let also: Vec<&'static str> =
            jobs.iter().filter(|j| j.token != job.token && !is_common(j.token)).flat_map(|j| blocks_of(j).iter().copied()).collect();
        let pick = pick_for(&job);
        let mut broke = 0;
        let mut spot: Option<Pos> = None; // where the drops are
        let mut bare: Vec<(Pos, Token)> = Vec::new();
        for _ in 0..40 {
            if broke >= need || spot.is_some_and(|s| self.distance_to(s) > 7.0) {
                break; // (a fight may have led us away: go back for what's lying there)
            }
            let next = {
                let world = self.world.borrow();
                let will_do = |k: &'static Kind| mine.contains(&k.name) || also.contains(&k.name);
                let mut all = self.within(REACH + 0.3, will_do);
                let is_fair = self.life.settings.only_ore_in_sight;
                let taken = if is_shared_out(mine[0]) { self.taken() } else { Default::default() };
                all.retain(|&(p, k)| {
                    self.may_go(p)
                        && (!taken.contains(&p) || vein.contains(&p))
                        && self.may_gather(p)
                        && !self.is_in_building(p)
                        // (Water may have run in as we dug our way here. We've come for these all the same.)
                        && (vein.contains(&p) || !(is_dry && is_beside_water(&world, p)))
                        && (!is_fair || !is_buried(k.name) || self.is_known(p))
                });
                // What's in view first: to get at the others we have to dig our way through.
                all.iter().find(|b| self.view(b.0).is_ok()).or(all.first()).copied()
            };
            let Some((p, k)) = next else { break };
            let f = self.feet();
            // Keep the floor: don't dig the block we're standing on.
            if p == pos(f.x, f.y - 1, f.z) || !is_ripe(k) {
                self.skip(p, 200);
                continue;
            }
            if pick > 0 && self.uses_left("pickaxe", pick) < 2 {
                break; // sort out a new one first
            }
            self.work.watch.aim_at([p]);
            let foot = self.foot_of_tree(p);
            let is_done = if has_berries(k.name) { self.pick(p).await } else { self.dig(p).await };
            if !is_done {
                if self.distance_to(p) > REACH + 1.0 {
                    break; // up for air, or chased away
                }
                self.skip(p, 1200);
                continue;
            }
            if let Some(sapling) = foot {
                self.note_stump(p, sapling);
            }
            if mine.contains(&k.name) {
                broke += 1;
                spot = Some(p);
            }
            bare.extend(crop(k.name).map(|c| (p, c.seed)));
        }
        if broke == 0 {
            self.log(format!("Got to the {} at {}, {}, {}, but dug nothing", spaced(self.block_name(vein[0])), vein[0].x, vein[0].y, vein[0].z));
            // Once may be a mob in the way. Going back to it again and again is what makes us give up on ore altogether.
            let is_again = self.work.gather.trouble.borrow().get(job.token).is_some_and(|&n| n > 0);
            vein.iter().for_each(|&p| self.skip(p, if is_again { 12000 } else { 600 }));
            return self.wasted(job.token);
        }
        self.light_up(&[]).await; // a vein may have opened into a dark corner
        if let Some(s) = spot
            && self.distance_to(s) > 5.0
        {
            self.pop_over(Goal::near(s, 2.0, 3), 2).await;
        }
        wait(6).await;
        self.collect(&|n| bare.iter().any(|b| b.1 == n) || wanted.iter().any(|w| fits(w, n)), 7.0).await;
        // What we broke by hand shows up in the bag a little later.
        let is_luck = planner::luck(mine[0]).is_some();
        until(if is_luck { 4 } else { 16 }, || self.count(job.token) >= had + broke.min(need) as i32).await;
        for (p, seed) in bare {
            self.sow(p, seed).await;
        }
        if self.count(job.token) > had || is_luck {
            self.went_well(job.token);
            return Ok(());
        }
        self.wasted(job.token)
    }

    /// Picks the berries off a plant. Returns whether that worked.
    async fn pick(&self, p: Pos) -> bool {
        let before = self.kind(p).map(|k| k.state);
        turn(Step::look(self.face(middle(p)))).await;
        self.click(p, side_facing(p, self.position.get()));
        until(12, || self.kind(p).map(|k| k.state) != before).await
    }

    /// Blocks around us that will do, nearest first.
    fn within(&self, range: f64, will_do: impl Fn(&'static Kind) -> bool) -> Vec<(Pos, &'static Kind)> {
        let me = self.position.get();
        let c = pos(me.x.floor() as i32, me.y.floor() as i32, me.z.floor() as i32);
        let world = self.world.borrow();
        let mut list: Vec<(f64, Pos, &'static Kind)> = Vec::new();
        for (x, y, z) in cube(range.ceil() as i32) {
            let p = pos(c.x + x, c.y + y, c.z + z);
            let away = self.distance_to(p);
            if away <= range
                && let Some(k) = world.at(p).filter(|k| will_do(k))
            {
                list.push((away, p, k));
            }
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        list.into_iter().map(|(_, p, k)| (p, k)).collect()
    }

    // ---- Searching ----

    /// Nothing in sight: walks until there is. Keeps to one direction, since the map loads about 10 chunks ahead,
    /// choosing the one with the least water.
    pub(super) async fn search(self: &Rc<Self>, jobs: &[PlanStep]) -> Outcome {
        let memory = &self.work.gather;
        let shopping = memory.shopping.get();
        let names = if shopping.is_some() && jobs.len() > 4 { "food".into() } else { names_of(jobs) };
        let tokens = |hunt: bool| jobs.iter().filter(|j| matches!(j.act, Act::Hunt { .. }) == hunt).map(|j| j.token).collect();
        if shopping.is_some_and(|t| !t.far) {
            // Topping up isn't worth a long walk.
            return Err(GiveUp::OutOf { why: format!("there is no {names} close by. Show me some"), gather: tokens(false), hunt: tokens(true) });
        }
        // Our own animals before a walk into the wild.
        if jobs.iter().any(|j| matches!(j.act, Act::Hunt { .. }) && is_meat(j.token)) && self.visit_pen().await {
            memory.census.take();
            return Ok(());
        }
        // A field that's still growing is worth waiting for.
        let crops: Vec<&'static str> = jobs.iter().flat_map(blocks_of).copied().filter(|b| crop(b).is_some()).collect();
        let only_crops = jobs.iter().all(|j| blocks_of(j).first().is_some_and(|b| crop(b).is_some()));
        if only_crops && !self.world.borrow().find(|k| crops.contains(&k.name), self.position.get(), 1).is_empty() {
            self.now(format!("Waiting for {names} to grow"));
            let _patient = self.work.watch.patiently();
            wait(200).await;
            memory.census.take();
            memory.note_progress(); // (patience isn't a stall)
            return Ok(());
        }
        // Ore that's in the map but never in view isn't found by walking about: that takes a cave or a mine.
        if self.life.settings.only_ore_in_sight
            && let Some(ore) = jobs.iter().find(|j| blocks_of(j).first().is_some_and(|b| is_buried(b)))
            && jobs.iter().all(|j| is_common(j.token) || blocks_of(j).first().is_some_and(|b| is_buried(b)))
        {
            return self.prospect(ore).await;
        }
        if self.roam(&names, jobs, || false).await? {
            return Ok(());
        }
        Err(GiveUp::OutOf { why: format!("I explored and found no {names}. Take me somewhere else"), gather: tokens(false), hunt: tokens(true) })
    }

    /// Walks on into country we haven't looked at until what's sought shows, or what the jobs are after. Returns whether
    /// it did.
    pub(super) async fn roam(self: &Rc<Self>, names: &str, jobs: &[PlanStep], is_found: impl Fn() -> bool) -> Result<bool, GiveUp> {
        let memory = &self.work.gather;
        self.pack_up().await;
        if explores_from_above(self.feet(), self.world.borrow().dimension, |p| self.kind(p)) {
            self.now(format!("Going up to the land to explore for {names}"));
            self.go_up().await;
        }
        let sought: Vec<Token> = jobs.iter().map(|j| j.token).collect();
        let start = self.feet();
        let mut turns = 0;
        for hop in 0..24 {
            // With a full bag, all that we dig on the way would be left lying.
            let _ = self.make_room(&sought).await;
            let f = self.feet();
            // Animals show up from about this far, so there's no use coming back soon.
            for (x, z) in (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))) {
                memory.looked.borrow_mut().insert(((f.x >> 5) + x, (f.z >> 5) + z), self.tick.get());
            }
            self.now(format!("Exploring for {names} ({:.0} blocks so far)", apart(f, start)));
            let herd = if turns < 3 { self.herd_for(jobs) } else { None };
            let ahead = herd.map_or_else(|| self.best_heading(turns > 0), |(_, h)| f64::from(h.z - f.z).atan2(f64::from(h.x - f.x)));
            memory.heading.set(Some(ahead));
            if let Some((kind, h)) = herd
                && hop == 0
            {
                self.log(format!("Going back to the {kind}s seen at {}, {}", h.x, h.z));
            }
            let (dx, dz) = (ahead.cos(), ahead.sin());
            let along = move |p: Pos| f64::from(p.x - f.x) * dx + f64::from(p.z - f.z) * dz;
            let lowest = 50.min(f.y - 6); // over the land, wherever that is, and not down in its caves
            let goal =
                Goal { reached: Rc::new(move |p| along(p) >= 32.0 && p.y >= lowest), guess: Rc::new(move |p| (32.0 - along(p)).max(0.0) * STEP * 1.1) };
            let ok = self.travel(goal, 1).await;
            memory.census.take();
            if is_found() || self.choose(jobs).is_some() || self.look_after(jobs).await? {
                return Ok(true);
            }
            if !ok {
                turns += 1;
                if turns > 6 {
                    break;
                }
            }
        }
        Ok(false)
    }

    fn best_heading(&self, is_lost: bool) -> f64 {
        use std::f64::consts::{PI, TAU};
        let (f, t) = (self.feet(), self.tick.get());
        let memory = &self.work.gather;
        let old = memory.heading.get().unwrap_or_else(|| rand::random::<f64>() * TAU);
        let world = self.world.borrow();
        let looked = memory.looked.borrow();
        let score = |a: f64| {
            let off: f64 = a - old;
            let mut score = off.sin().atan2(off.cos()).abs() * 2.0 + if is_lost { rand::random::<f64>() * 6.0 } else { 0.0 };
            for d in (12..=108).step_by(12) {
                let x = (f64::from(f.x) + a.cos() * f64::from(d)).round() as i32;
                let z = (f64::from(f.z) + a.sin() * f64::from(d)).round() as i32;
                if self.is_forbidden(x.into(), z.into()) {
                    score += 6.0;
                }
                if looked.get(&(x >> 5, z >> 5)).is_some_and(|at| t - at < 12000) {
                    score += 1.5;
                }
                if world.kind(x, 62, z).is_some_and(|k| k.water) && !world.kind(x, 63, z).is_some_and(|k| k.bulk) {
                    score += if d < 60 { 2.0 } else { 1.0 };
                }
            }
            score
        };
        let ways = (0..16).map(|i| old + f64::from(i) * PI / 8.0).map(|a| (a, score(a)));
        ways.min_by(|a, b| a.1.total_cmp(&b.1)).expect("there are sixteen").0
    }

    // ---- Hunting ----

    pub(super) async fn hunt(self: &Rc<Self>, token: Token, quarry: Quarry) -> Outcome {
        let id = quarry.id;
        // One bot at a time takes from a pen, or two of them would each take the last one to spare.
        let turn_there = if quarry.penned { self.take_turn_with(id) } else { None };
        if quarry.penned && (turn_there.is_none() || !self.may_take(id)) {
            self.work.gather.skip_mob(id, self.tick.get() + 200);
            return Ok(());
        }
        if quarry.penned {
            self.come_near_pen(quarry.pos).await;
        }
        let _gently = quarry.penned.then(|| self.work.pens.gently());
        self.work.watch.aim_at_mob(id);
        let had = self.count(token);
        if quarry.away > 14.0 {
            self.pack_up().await;
        }
        if quarry.shear {
            self.hold_shears().await;
        } else if let Some(weapon) = self.bag.best(weapon_score) {
            self.hold(weapon.slot, 0).await;
        }
        let began = self.tick.get();
        let where_is = || self.entities.borrow().get(&id).map(|e| e.pos);
        let mut last = quarry.pos;
        let mut hit = LONG_AGO;
        let mut stuck = 0;
        let mut misses = 0;
        let mut shorn = false;
        while let Some(at) = where_is()
            && self.tick.get() - began < 900
        {
            last = at;
            let me = self.position.get();
            let away = flat(at, me);
            let look = self.face(vec3(at.x, at.y + 0.6, at.z));
            if self.reach_to(at) <= 2.8 && self.can_see(at) {
                if quarry.shear {
                    turn(Step::look(look)).await;
                    if self.bag.held_name() != "shears" {
                        if !self.hold_shears().await {
                            break;
                        }
                        continue;
                    }
                    self.send(send::use_on_entity(id, Touch::Interact, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
                    self.work.shorn.borrow_mut().insert(id);
                    shorn = true;
                    break;
                }
                let now = self.tick.get();
                if quarry.penned && !self.may_take(id) {
                    break; // someone else has taken one meanwhile
                }
                if now - hit >= 10 {
                    hit = now;
                    if let Some(e) = self.entities.borrow_mut().get_mut(&id) {
                        e.hit = now;
                    }
                    self.hold_weapon();
                    self.strike(id);
                }
                stuck = 0;
                if away < 1.5 {
                    turn(Step::look(look)).await;
                    continue;
                }
            }
            let p = block_of(at);
            if away < 6.0 && (at.y - (me.y - EYE)).abs() < 1.3 && stuck < 30 {
                stuck += 1;
                let mut step = self.walk_to(p, self.feet(), None);
                step.sprint = self.is_fresh();
                if away < 3.5 {
                    step.look = Some(look);
                }
                turn(step).await;
                continue;
            }
            stuck = 0;
            let from = self.feet();
            if self.travel(Goal::near(p, 2.0, 1), 1).await {
                misses = 0;
            } else if apart(self.feet(), from) < 4.0 {
                misses += 1; // it may still come our way
            }
            turn(Step::default()).await;
            if misses > 1 || self.tick.get() - began.max(hit) > 400 {
                break;
            }
        }
        if let Some(at) = where_is()
            && !shorn
        {
            // Got away, or there's no way to it. Then there's none to those beside it either.
            let is_beside = |q: &Quarry| misses > 1 && flat(q.pos, at) < 12.0 && (q.pos.y - at.y).abs() < 3.0;
            let beside: Vec<u64> = self.prey(Some(&[quarry.kind]), quarry.shear).iter().filter(|q| is_beside(q)).map(|q| q.id).collect();
            self.work.gather.skip_mobs.borrow_mut().extend(beside.into_iter().chain([id]).map(|id| (id, self.tick.get() + 1200)));
            return self.wasted(token);
        }
        self.work.gather.note_progress();
        let drops =
            || self.entities.borrow().values().any(|e| e.item.as_ref().is_some_and(|i| fits(token, self.bag.name_of(i))) && flat(e.pos, last) < 5.0);
        until(30, || drops() || self.count(token) > had).await;
        let useful = |n: &str| name_is!(n, r"^(leather|feather|beef|porkchop|mutton|chicken|rabbit|string|bone|arrow|gunpowder|\w+_wool)$");
        self.collect(&|n| fits(token, n) || useful(n), 7.0).await;
        if until(8, || self.count(token) > had).await {
            self.went_well(token);
        }
        Ok(())
    }

    async fn hold_shears(&self) -> bool {
        match self.slot_of("shears") {
            Some(slot) => self.hold(slot, 4).await,
            None => false,
        }
    }

    // ---- Tables ----

    /// A crafting table close enough to walk back to.
    pub fn near_table(&self) -> Option<(Pos, f64)> {
        let near = self.world.borrow().find(|k| k.name == "crafting_table", self.position.get(), 4);
        near.into_iter().find(|&(p, away)| away <= 12.0 && self.may_go(p))
    }

    /// Takes our crafting table along before leaving.
    pub async fn pack_up(self: &Rc<Self>) {
        let Some(p) = self.work.table.take() else { return };
        if self.block_name(p) != "crafting_table" {
            return;
        }
        if self.distance_to(p) > REACH && (self.distance_to(p) > 12.0 || !self.pop_over(Goal::in_reach_of(p, REACH - 0.6), 1).await) {
            return;
        }
        self.dig(p).await;
        wait(6).await;
        self.collect(&|n| n == "crafting_table", 7.0).await;
    }

    // ---- Crops ----

    /// Puts seeds in the ground. Returns whether something grows there now.
    async fn sow(self: &Rc<Self>, p: Pos, seed: Token) -> bool {
        let below = pos(p.x, p.y - 1, p.z);
        if self.block_name(below) != "farmland" || self.block_name(p) != "air" || self.slot_of(seed).is_none() {
            return false;
        }
        if self.distance_to(p) > REACH + 0.8 {
            self.travel(Goal::in_reach_of(p, REACH - 0.6), 1).await;
        }
        let Some(slot) = self.slot_of(seed) else { return false };
        if !self.hold(slot, PLACE_SLOT).await {
            return false;
        }
        turn(Step::look(self.face(vec3(f64::from(p.x) + 0.5, p.y.into(), f64::from(p.z) + 0.5)))).await;
        self.work.watch.changed(p, self.block_name(p), self.tick.get());
        self.click(below, 1);
        let ok = until(10, || crop(self.block_name(p)).is_some()).await;
        self.refresh_bag();
        ok
    }

    /// Harvests every ripe crop in view and plants it again.
    pub async fn harvest(self: &Rc<Self>) -> Outcome {
        let total = Cell::new(0);
        self.harvest_all(&total).await?;
        self.say(if total.get() > 0 {
            format!("Harvested {} and planted again.", total.get())
        } else {
            "I see no ripe crops. Take me to a field, or ask me to plant one.".into()
        });
        Ok(())
    }

    /// Chops every tree in view that nobody built with, and adds up the logs.
    pub(super) async fn chop_trees(self: &Rc<Self>, total: &Cell<i32>) -> Outcome {
        let blocks = data().blocks.iter().map(|b| b.name.as_str()).filter(|n| n.ends_with("_log") && planner::is_log(n)).collect();
        self.gather_all(&[PlanStep { token: "log", count: 64, act: Act::Gather { pick: 0, blocks } }], total).await
    }

    async fn gather_all(self: &Rc<Self>, jobs: &[PlanStep], total: &Cell<i32>) -> Outcome {
        for _ in 0..200 {
            let Some(Choice::Dig { job, .. }) = self.choose(jobs) else { break };
            let token = job.token;
            let before = self.count(token);
            self.fetch(vec![job]).await?;
            total.set(total.get() + (self.count(token) - before).max(0));
        }
        Ok(())
    }

    /// Makes a field beside water: tills the soil and plants it.
    pub async fn plant(self: &Rc<Self>, seed: Token, count: i32) -> Outcome {
        if !CROPS.iter().any(|c| c.seed == seed) {
            return GiveUp::because(format!("I can't plant {}. I plant wheat, carrots, potatoes and beetroot", spaced(seed)));
        }
        let hoe = || self.bag.find(|n| n.ends_with("_hoe"));
        let mut wanted = vec![(seed, count)];
        if hoe().is_none() {
            wanted.push(("wooden_hoe", 1));
        }
        self.obtain_all(wanted).await?;
        let mut sown = 0;
        let mut tried = FxHashSet::default();
        for _ in 0..count * 4 {
            if sown >= count {
                break;
            }
            let Some(plot) = self.find_plot(&tried) else {
                if sown > 0 {
                    break;
                }
                return GiveUp::because("I see no soil beside water to plant in. Take me to dirt by water");
            };
            tried.insert(plot);
            self.now(format!("Planting {} ({sown} of {count})", spaced(seed)));
            let above = pos(plot.x, plot.y + 1, plot.z);
            if !self.travel(Goal::in_reach_of(above, REACH - 0.6), 2).await {
                continue;
            }
            if self.block_name(above) != "air" {
                self.dig(above).await;
            }
            if self.block_name(plot) != "farmland" {
                let is_held = match hoe() {
                    Some(slot) => self.hold(slot, PLACE_SLOT).await,
                    None => false,
                };
                if !is_held {
                    return GiveUp::because("I have no hoe. Give me one");
                }
                turn(Step::look(self.face(vec3(f64::from(plot.x) + 0.5, above.y.into(), f64::from(plot.z) + 0.5)))).await;
                self.click(plot, 1);
                if !until(12, || self.block_name(plot) == "farmland").await {
                    continue;
                }
            }
            if self.sow(above, seed).await {
                sown += 1;
            }
        }
        self.say(format!("Planted {sown} {}.", spaced(seed)));
        Ok(())
    }

    /// Soil at the water's edge with open sky above it, nearest first.
    pub(super) fn find_plot(&self, tried: &FxHashSet<Pos>) -> Option<Pos> {
        const FAR: f64 = 60.0;
        let (world, here) = (self.world.borrow(), self.position.get());
        let is = |p: Pos, wanted: fn(&Kind) -> bool| world.kind(p.x, p.y, p.z).is_some_and(wanted);
        // From the water's edge, as on a meadow there's far too much soil to look at.
        let is_edge = |w: Pos| [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().any(|(x, z)| is(pos(w.x + x, w.y, w.z + z), |k| !k.water));
        let edge = world.find_where(|k| k.water, is_edge, here, 600);
        let is_clear = |k: &Kind| matches!(k.name, "air" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "dandelion" | "poppy");
        let will_do = |p: Pos| {
            !tried.contains(&p)
                && is(p, |k| matches!(k.name, "farmland" | "dirt" | "grass_block"))
                && is(pos(p.x, p.y + 1, p.z), is_clear)
                && is(pos(p.x, p.y + 2, p.z), |k| k.name == "air")
                && !self.is_forbidden(p.x.into(), p.z.into())
                && !self.is_in_building(p)
                && !self.is_among_chests(pos(p.x, p.y + 1, p.z))
                && self.work.gather.is_in_field(p)
        };
        let beside = |w: Pos| (-3..=3).flat_map(move |x| (-3..=3).map(move |z| pos(w.x + x, w.y, w.z + z)));
        let mut best: Option<(f64, Pos)> = None;
        for (w, off) in edge {
            // Soil is at most a few blocks nearer than its water.
            if off > FAR || best.is_some_and(|b| b.0 < off - 5.0) {
                break;
            }
            for p in beside(w) {
                let off = distance(middle(p), here);
                if best.is_none_or(|b| off < b.0) && will_do(p) {
                    best = Some((off, p));
                }
            }
        }
        best.map(|b| b.1)
    }
}
