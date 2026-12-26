//! Chests beside a building site for what's dug out there, side by side and stacked: walls of them that look at the building,
//! each for one kind of thing. The bots that build together share them.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::LazyLock;

use super::{Making, share};
use crate::bot::Bot;
use crate::bot::bag::Slot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::chests::is_chest;
use crate::bot::hands::{PLACE_SLOT, REACH, opens};
use crate::bot::planner::{is_log, is_planks};
use crate::bot::script::{Step, turn, until, wait};
use crate::bot::stores::{Chest, Family, away, family_of};
use crate::bot::travel::{apart, ground_at};
use crate::bot::walk::{distance, middle};
use crate::game::cuboid::Cuboid;
use crate::game::kind::{Kind, is_filler};
use crate::game::physics::EYE;
use crate::path::guess_to;
use crate::path::router::Goal;
use crate::proto::{Pos, pos, vec3};

/// With this few free slots we take things to the chests. Making more of those takes some room too.
pub const FILLING_UP: usize = 6;
/// How many chests a wall is wide and high. Any two side by side that look the same way join, and sneaking doesn't prevent
/// it, so an even number makes a wall of double ones.
const WIDE: i32 = 6;
const HIGH: i32 = 3;
const SIZE: usize = (WIDE * HIGH) as usize;
/// Walls to each side of the first one, along the building, and walls behind each other. All of them are close enough to the
/// first to be on our list of chests: a dig of 700,000 blocks takes 400.
const SIDES: i32 = 2;
const TIERS: i32 = 8;
/// From one wall to the next: there are two blocks between any two, for bots to get by each other.
const ALONG: i32 = WIDE + 2;
const BACK: i32 = 3;
/// How far from the building the first ones are.
const OFF: i32 = 3;
/// How much higher or lower than the first the ground of a wall may be, and that of a chest than the rest of its wall: we
/// dig or fill in so much to get them level.
const UNEVEN: i32 = 5;
const LEVELLED: i32 = 2;
/// Good columns that make a wall worth beginning.
const FEWEST_ACROSS: usize = 3;
/// How many walls have to be good for a place to be worth using, of so many that are nearest.
const ENOUGH: usize = 6;
const NEAREST: usize = 10;
/// Places looked at along the edge of the building, this far apart.
const PLACES: usize = 48;
const STEP_ALONG: usize = 8;
/// Chests filled or put down in one go, and made in one go.
const ROUND: usize = 40;
const MADE_AT_ONCE: usize = 4;
/// Free slots it takes to make a chest from nothing: logs, planks, sticks, a sword, a table and the chest, and one to spare.
const TO_CRAFT: usize = 7;
/// Empty chests to have ready for stone and for earth: so many, and one more for every few that are full.
const READY: usize = 2;
const FULL_PER_READY: usize = 4;
const MOST_READY: usize = 10;
/// Ticks to wait for a chest when others are at making them.
const WAITS: u32 = 400;
/// Ticks a jump takes to its top, and then some.
const JUMPS_FOR: u32 = 10;
/// Ticks between two looks at whether it's there.
const LOOKS: i64 = 10;
/// Ticks before we try again after that came to nothing.
const LATER: i64 = 1200;

/// What a spot for a chest has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Free(Pos),
    Chest(Pos),
}

/// The spots of a wall, from the lowest row up. None: no chest can go there, or not yet.
type Spots = [Option<Spot>; SIZE];

/// Where a wall is: so many to the side of the first, and so many behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Wall {
    side: i32,
    tier: i32,
}

/// Things laid down for a while: from where, and which they are.
type Aside = Vec<(Pos, Vec<u64>)>;

/// The walls in the order they're used. Behind each other costs more steps than beside each other: everyone comes from
/// somewhere along the building.
static WALLS: LazyLock<Vec<Wall>> = LazyLock::new(|| {
    let mut all: Vec<Wall> = (-SIDES..=SIDES).flat_map(|side| (0..TIERS).map(move |tier| Wall { side, tier })).collect();
    all.sort_by_key(|w| (w.side.abs() * ALONG + 2 * w.tier * BACK, *w));
    all
});

/// The column of a chest: its wall, and how far across that it is.
fn column(yard: &Yard, wall: Wall, across: i32) -> (i32, i32) {
    let ([x, _, z], [dx, dz]) = (yard.at, yard.out);
    let (aside, back) = (wall.side * ALONG + across - WIDE / 2, wall.tier * BACK);
    (x + dx * back + dz * aside, z + dz * back + dx * aside)
}

/// The wall a chest is in, if it's in one.
fn wall_of(yard: &Yard, p: Pos) -> Option<Wall> {
    WALLS.iter().copied().find(|&wall| (0..WIDE).any(|across| column(yard, wall, across) == (p.x, p.z)))
}

/// Where the lowest chest of a column would stand near a height, whether or not there is one.
fn floor_of(at: impl Fn(Pos) -> Option<&'static Kind>, x: i32, z: i32, near: i32) -> Option<i32> {
    for y in (near - UNEVEN - 1..=near + UNEVEN).rev() {
        let k = at(pos(x, y, z))?;
        if is_chest(k.name) {
            continue;
        }
        if k.water || k.lava {
            return None;
        }
        if k.bulk {
            let will_do = y < near + UNEVEN && !k.built && !k.leaves && !k.danger && !opens(k.name);
            return will_do.then_some(y + 1);
        }
    }
    None
}

/// The spots of a wall. It stands as high as most of its ground.
fn spots_of(at: impl Fn(Pos) -> Option<&'static Kind>, yard: &Yard, wall: Wall) -> Spots {
    let near = yard.at[1];
    let columns: [(i32, i32); WIDE as usize] = std::array::from_fn(|across| column(yard, wall, across as i32));
    let floors = columns.map(|(x, z)| floor_of(&at, x, z, near));
    let as_high = |y: i32| floors.iter().filter(|&&f| f == Some(y)).count();
    let mut spots = [None; SIZE];
    let Some(base) = floors.iter().flatten().copied().max_by_key(|&y| (as_high(y), -(y - near).abs(), -y)) else { return spots };
    let is_good = |across: usize| floors[across].is_some_and(|y| (y - base).abs() <= LEVELLED);
    let is_wall = (0..columns.len()).filter(|&across| is_good(across)).count() >= FEWEST_ACROSS;
    let is_free = |p: Pos| at(p).is_some_and(|k| k.replaceable && !k.water && !k.lava);
    let has_chest = |p: Pos| at(p).is_some_and(|k| is_chest(k.name));
    for (across, &(x, z)) in columns.iter().enumerate() {
        for level in 0..HIGH {
            let p = pos(x, base + level, z);
            let up = pos(x, p.y + 1, z);
            // What sticks out of the ground there is taken away first.
            let is_clear = || is_free(p) && (is_free(up) || has_chest(up)) || level == 0 && floors[across].is_some_and(|y| y > base);
            spots[level as usize * columns.len() + across] = if has_chest(p) {
                Some(Spot::Chest(p))
            } else if is_wall && is_good(across) && is_clear() && (level == 0 || has_chest(pos(x, p.y - 1, z))) {
                Some(Spot::Free(p))
            } else {
                None
            };
        }
    }
    spots
}

/// The chest for an item: one that has some already, else one with its kind of thing. Never one with another kind.
fn chest_for<'a>(name: &str, chests: &'a [Chest], from: Pos) -> Option<&'a Chest> {
    let rank = |c: &Chest| {
        if c.items.contains_key(name) && c.family() == Some(family_of(name)) {
            0
        } else if c.family() == Some(family_of(name)) {
            1
        } else {
            2
        }
    };
    let with_room = chests.iter().filter(|c| c.room_for(name) > 0 && rank(c) < 2);
    with_room.min_by(|a, b| rank(a).cmp(&rank(b)).then(away(a.pos(), from).total_cmp(&away(b.pos(), from))))
}

/// What each wall is for: what its nearest chest with something in it has.
fn kinds_of_walls(yard: &Yard, chests: &[Chest]) -> BTreeMap<Wall, Family> {
    let mut used: Vec<(Wall, i32, Family)> =
        chests.iter().filter_map(|c| Some((wall_of(yard, c.pos())?, apart_from(yard, c.pos()), c.family()?))).collect();
    used.sort_by_key(|u| std::cmp::Reverse(u.1));
    used.into_iter().map(|(wall, _, family)| (wall, family)).collect()
}

/// Whether we know that a chest has something in it.
fn is_used(chests: &[Chest], p: Pos) -> bool {
    chests.iter().any(|c| c.covers(p) && !c.items.is_empty())
}

/// Where the next chest for a kind of thing goes: on in the wall it has, or else in one nobody uses.
fn next_spot(yard: &Yard, chests: &[Chest], family: Family, look: impl Fn(Wall) -> Spots) -> Option<Spot> {
    let kinds = kinds_of_walls(yard, chests);
    let its_own = WALLS.iter().filter(|w| kinds.get(w) == Some(&family));
    let unused = WALLS.iter().filter(|w| !kinds.contains_key(w));
    // A chest we know and that has something in it is full, or it would have been chosen.
    let is_open = |s: &Spot| !matches!(s, Spot::Chest(p) if is_used(chests, *p));
    its_own.chain(unused).find_map(|&wall| look(wall).into_iter().flatten().find(is_open))
}

/// The kinds of things whose walls are short of empty chests, each as often as it's short, and in turn. `look`: as for
/// `next_spot`.
fn short_of(yard: &Yard, chests: &[Chest], look: impl Fn(Wall) -> Spots) -> Vec<Family> {
    let kinds = kinds_of_walls(yard, chests);
    let mut empty: BTreeMap<Option<Family>, usize> = BTreeMap::new();
    for wall in WALLS.iter() {
        let there = look(*wall).into_iter().flatten().filter(|s| matches!(s, Spot::Chest(p) if !is_used(chests, *p))).count();
        *empty.entry(kinds.get(wall).copied()).or_default() += there;
    }
    // Those in walls that nobody uses yet will do for anything.
    let mut spare = empty.get(&None).copied().unwrap_or(0);
    let families: BTreeSet<Family> = [Family::Stone, Family::Earth].into_iter().chain(kinds.values().copied()).collect();
    let short = families.into_iter().map(|family| {
        let full = chests.iter().filter(|c| c.family() == Some(family)).count();
        let is_plenty = matches!(family, Family::Stone | Family::Earth);
        let wanted = if is_plenty { (READY + full / FULL_PER_READY).min(MOST_READY) } else { 1 };
        let mut left = wanted.saturating_sub(empty.get(&Some(family)).copied().unwrap_or(0));
        let from_spare = left.min(spare);
        spare -= from_spare;
        left -= from_spare;
        (family, left)
    });
    let short: Vec<(Family, usize)> = short.collect();
    (0..MOST_READY).flat_map(|turn| short.iter().filter(move |s| s.1 > turn).map(|s| s.0)).collect()
}

/// Rock and earth, which there's always more of.
fn is_common(name: &str) -> bool {
    is_filler(name) || family_of(name) == Family::Earth
}

/// What to lay down first when there's no room: rock and earth, and what a chest is made of last.
fn worth_keeping(name: &str) -> u8 {
    if is_log(name) || is_planks(name) || matches!(name, "stick" | "crafting_table") {
        3
    } else if matches!(family_of(name), Family::Ore | Family::Gear) {
        2
    } else {
        u8::from(!is_common(name))
    }
}

fn apart_from(yard: &Yard, p: Pos) -> i32 {
    (p.x - yard.at[0]).abs() + (p.z - yard.at[2]).abs()
}

/// Places for the chests around a building, and which way is out from each.
fn places(area: Cuboid) -> Vec<Yard> {
    let mut all = Vec::new();
    for x in (area.min.x..=area.max.x).step_by(STEP_ALONG) {
        all.push(Yard { at: [x, 0, area.min.z - OFF], out: [0, -1] });
        all.push(Yard { at: [x, 0, area.max.z + OFF], out: [0, 1] });
    }
    for z in (area.min.z..=area.max.z).step_by(STEP_ALONG) {
        all.push(Yard { at: [area.min.x - OFF, 0, z], out: [-1, 0] });
        all.push(Yard { at: [area.max.x + OFF, 0, z], out: [1, 0] });
    }
    all
}

impl Bot {
    /// Which slots hold more than we need for ourselves and for what we're building.
    fn surplus(&self) -> Vec<usize> {
        let (names, loot) = (self.bag.slot_names(), self.loot(None));
        let counts: Vec<i32> = self.bag.items().iter().map(|i| i.count.into()).collect();
        let mut held: BTreeMap<&str, i32> = BTreeMap::new();
        for slot in (0..names.len()).filter(|s| !loot.contains(s)) {
            *held.entry(names[slot]).or_default() += counts[slot];
        }
        let needed = self.work.needed.borrow();
        let is_surplus = |slot: &usize| {
            let slot = *slot;
            let name = names[slot];
            if name == "chest" || ["_pickaxe", "_shovel", "_axe"].iter().any(|t| name.ends_with(t)) {
                return false;
            }
            let have = held.entry(name).or_default();
            let is_short = needed.iter().any(|n| n.0 == name && *have < n.1);
            if is_short {
                *have += counts[slot];
            }
            !is_short
        };
        loot.into_iter().filter(is_surplus).collect()
    }

    /// Makes room in the bag: into the chests by the site, or by throwing away rock and earth if that can't be. Returns
    /// whether what we dig is still worth picking up.
    pub(super) async fn make_space(self: &Rc<Self>, making: &mut Making<'_>, site: &Building) -> bool {
        if self.put_by(making, site, None).await && self.bag.free_slots() > FILLING_UP {
            return true;
        }
        while self.bag.free_slots() <= FILLING_UP {
            let (names, before) = (self.bag.slot_names(), self.bag.free_slots());
            let is_common = |s: &usize| is_common(names[*s]);
            let Some(slot) = self.surplus().into_iter().find(is_common) else { break };
            self.throw_away(slot, self.bag.item(Slot::Bag(slot)).count, names[slot]).await;
            if self.bag.free_slots() <= before {
                break;
            }
        }
        false
    }

    /// Takes what we don't need to the chests by the site, each kind to its own, and puts down more of them as it takes.
    /// Returns whether it all went in.
    pub(super) async fn put_by(self: &Rc<Self>, making: &mut Making<'_>, site: &Building, known: Option<Yard>) -> bool {
        // The base has a chest of its own.
        if !self.life.settings.auto_store || making.name == "base" || self.tick.get() < making.no_chests_until {
            return false;
        }
        if self.surplus().is_empty() {
            return true;
        }
        self.now("Taking what I dug to the chests by the site");
        let yard = match known {
            Some(yard) => Some(yard),
            None => self.yard_of(site).await,
        };
        let is_done = match yard {
            Some(yard) => self.fill_chests(&yard).await,
            None => {
                self.log("I found no place for chests by the site");
                false
            }
        };
        if !is_done {
            making.no_chests_until = self.tick.get() + LATER;
        }
        is_done
    }

    /// Takes what we have too much of to the chests of a site. Returns whether it all went in.
    pub(in crate::bot) async fn fill_chests(self: &Rc<Self>, yard: &Yard) -> bool {
        self.work.yard.set(Some(yard.pos()));
        // Chests that nothing went into, for whatever reason.
        let mut useless: Vec<Pos> = Vec::new();
        let mut aside: Aside = Vec::new();
        for _ in 0..ROUND {
            let (loot, names, here) = (self.surplus(), self.bag.slot_names(), self.feet());
            if loot.is_empty() && aside.is_empty() {
                return true;
            }
            if loot.is_empty() {
                self.pick_up_again(&mut aside).await;
                continue;
            }
            let chests = self.chests_in_walls(yard);
            let usable: Vec<Chest> = chests.iter().filter(|c| !useless.contains(&c.pos())).cloned().collect();
            let found = loot.iter().filter_map(|&s| chest_for(names[s], &usable, here)).map(Chest::pos);
            let (p, family) = match found.min_by(|&a, &b| away(a, here).total_cmp(&away(b, here))) {
                Some(p) => (p, usable.iter().find(|c| c.pos() == p).and_then(Chest::family)),
                None => {
                    let families: BTreeSet<Family> = loot.iter().map(|&s| family_of(names[s])).collect();
                    let family = family_of(names[loot[0]]);
                    let another = self.another_chest(yard, &chests, family, families.len(), &useless, &mut aside).await;
                    let Some(p) = another else {
                        self.pick_up_again(&mut aside).await;
                        return false;
                    };
                    (p, Some(family))
                }
            };
            let Ok(kind) = self.open_chest(p).await else {
                self.close_screen();
                useless.push(p);
                continue;
            };
            // It may be another bot's by now, for something else.
            self.note_chest(p);
            let now = self.chests_by_site(yard.pos()).iter().find(|c| c.covers(p)).and_then(Chest::family);
            let mut went_in = 0;
            if now.is_none() || now == family {
                let (loot, names) = (self.surplus(), self.bag.slot_names());
                went_in = self.store(kind, |slot| !loot.contains(&slot) || Some(family_of(names[slot])) != family).await.stacks;
            }
            self.leave_chest(p);
            if self.bag.free_slots() >= TO_CRAFT.min(aside.iter().map(|a| a.1.len()).sum()) {
                self.pick_up_again(&mut aside).await;
            }
            if went_in == 0 && now == family {
                useless.push(p);
            }
        }
        self.surplus().is_empty()
    }

    /// With a full bag we can't even make a chest. So we lay a few things down where we are first. What a chest is made of
    /// goes last.
    async fn lay_aside(self: &Rc<Self>, aside: &mut Aside) {
        let before: Vec<u64> = self.work.lost.borrow().keys().copied().collect();
        let mut loot = self.surplus();
        let names = self.bag.slot_names();
        loot.sort_by_key(|&s| worth_keeping(names[s]));
        for slot in loot.into_iter().take(TO_CRAFT.saturating_sub(self.bag.free_slots())) {
            self.throw_away(slot, self.bag.item(Slot::Bag(slot)).count, names[slot]).await;
        }
        let ids = self.work.lost.borrow().keys().copied().filter(|id| !before.contains(id)).collect();
        aside.push((self.feet(), ids));
    }

    /// Fetches what we laid aside.
    async fn pick_up_again(self: &Rc<Self>, aside: &mut Aside) {
        for (at, ids) in std::mem::take(aside) {
            self.work.lost.borrow_mut().retain(|id, _| !ids.contains(id));
            if !ids.is_empty() {
                self.travel(Goal::near(at, 6.0, 4), 4).await;
                self.collect_where(&|id, _| ids.contains(&id), 16.0).await;
            }
        }
    }

    /// Puts down one more chest, or finds one that's there and that we haven't looked into. `most`: how many we may want.
    /// `aside`: what we had to lay down for that.
    async fn another_chest(
        self: &Rc<Self>,
        yard: &Yard,
        chests: &[Chest],
        family: Family,
        most: usize,
        useless: &[Pos],
        aside: &mut Aside,
    ) -> Option<Pos> {
        let mut has_waited = false;
        for _ in 0..4 {
            if apart(self.feet(), yard.pos()) > 32.0 {
                self.go_to_yard(yard).await;
            }
            let look = |wall: Wall| self.look_at_wall(yard, wall, |s| !matches!(s, Spot::Chest(p) if useless.contains(&p)));
            let p = match next_spot(yard, chests, family, look)? {
                Spot::Chest(p) => return Some(p),
                Spot::Free(p) => p,
            };
            if self.count("chest") == 0 && !has_waited && share::has_chests_made(&self.life.settings.username) {
                has_waited = true;
                self.now("Waiting for the next chest by the site");
                let _patient = self.work.watch.patiently();
                let is_there = || matches!(next_spot(yard, chests, family, look), Some(Spot::Chest(_)));
                until(WAITS, || self.tick.get() % LOOKS == 0 && is_there()).await;
                continue;
            }
            if self.count("chest") == 0 {
                if self.bag.free_slots() < TO_CRAFT && aside.is_empty() {
                    self.go_to_yard(yard).await;
                }
                // On the way to the trees we may walk over what we laid down, and what falls out of them takes room too.
                for _ in 0..3 {
                    if self.bag.free_slots() < TO_CRAFT {
                        self.lay_aside(aside).await;
                    }
                    self.try_for("chest", most.clamp(1, MADE_AT_ONCE) as i32).await;
                    if self.count("chest") > 0 || self.bag.free_slots() >= TO_CRAFT {
                        break;
                    }
                }
                self.pack_up().await;
                if self.count("chest") == 0 {
                    return None;
                }
                continue; // somebody else may have used that spot meanwhile
            }
            if self.put_chest(yard, p).await {
                return Some(p);
            }
            self.skip(p, LATER);
        }
        None
    }

    /// The chests by a site that are in its walls.
    fn chests_in_walls(&self, yard: &Yard) -> Vec<Chest> {
        let dimension = self.world.borrow().dimension;
        let mut chests = self.chests_by_site(yard.pos());
        chests.retain(|c| c.dimension == dimension && wall_of(yard, c.pos()).is_some());
        chests
    }

    /// What there should be more empty chests for by a site.
    pub(super) fn walls_short_of_chests(&self, yard: &Yard) -> Vec<Family> {
        short_of(yard, &self.chests_in_walls(yard), |wall| self.look_at_wall(yard, wall, |_| true))
    }

    /// Puts down an empty chest where the next one for a kind of thing goes.
    pub(super) async fn put_chest_ahead(self: &Rc<Self>, yard: &Yard, family: Family) -> Option<Pos> {
        self.work.yard.set(Some(yard.pos()));
        for _ in 0..3 {
            let is_free = |s: Spot| matches!(s, Spot::Free(p) if !self.is_skipped(p));
            let look = |wall: Wall| self.look_at_wall(yard, wall, is_free);
            let Some(Spot::Free(p)) = next_spot(yard, &self.chests_in_walls(yard), family, look) else { return None };
            if self.put_chest(yard, p).await {
                return Some(p);
            }
            self.skip(p, LATER);
        }
        None
    }

    /// Puts so many of these tools into the chest for them, and a new chest for them down if there's none with room.
    /// Returns how many went in.
    pub(super) async fn put_tools_by(self: &Rc<Self>, yard: &Yard, tools: &[(&'static str, i32)]) -> i32 {
        self.work.yard.set(Some(yard.pos()));
        let ready = chest_for(tools[0].0, &self.chests_in_walls(yard), self.feet()).map(Chest::pos);
        let p = match ready {
            Some(p) => p,
            None => {
                if self.count("chest") == 0 {
                    self.try_for("chest", 1).await;
                }
                let Some(p) = self.put_chest_ahead(yard, Family::Gear).await else { return 0 };
                p
            }
        };
        let Ok(kind) = self.open_chest(p).await else {
            self.close_screen();
            self.skip(p, LATER);
            return 0;
        };
        let names = self.bag.slot_names();
        let given: Vec<usize> = tools
            .iter()
            .flat_map(|&(tool, n)| {
                let slots: Vec<usize> = (0..names.len()).filter(|&s| names[s] == tool).collect();
                // The first is the one we use ourselves.
                slots.into_iter().skip(1).take(n as usize)
            })
            .collect();
        let put = self.store(kind, |slot| !given.contains(&slot)).await.stacks;
        self.leave_chest(p);
        put
    }

    /// Takes a tool of some kind that others have put in the chests by the site. Returns whether we got one.
    pub(super) async fn take_tool_at_site(self: &Rc<Self>, tool: &'static str) -> bool {
        let Some(yard) = self.yard_near() else { return false };
        let here = self.feet();
        let has_one = |c: &Chest| c.items.get(tool).is_some_and(|pile| pile.count > 0);
        let chests = self.chests_by_site(yard.pos());
        let Some(p) = chests.iter().filter(|c| has_one(c)).map(Chest::pos).min_by(|&a, &b| away(a, here).total_cmp(&away(b, here))) else {
            return false;
        };
        self.work.yard.set(Some(yard.pos()));
        self.now("Getting a tool from the chests by the site");
        let Ok(kind) = self.open_chest(p).await else {
            self.close_screen();
            return false;
        };
        let slot = (0..self.bag.container().len()).find(|&s| self.name_in_chest(s) == tool);
        let got = match slot {
            Some(slot) => self.take_out(kind, slot, 1).await > 0,
            None => false,
        };
        self.leave_chest(p);
        got
    }

    /// The spots of a wall that we may use, of those that will do.
    fn look_at_wall(&self, yard: &Yard, wall: Wall, will_do: impl Fn(Spot) -> bool) -> Spots {
        let found = {
            let world = self.world.borrow();
            spots_of(|p| world.at(p), yard, wall)
        };
        let is_ours = |s: &Spot| matches!(s, Spot::Chest(_)) || matches!(s, Spot::Free(p) if self.may_go(*p) && !self.is_in_building(*p));
        found.map(|s| s.filter(|s| is_ours(s) && will_do(*s)))
    }

    /// Puts a chest where one goes in a wall, from the side of the building: a chest looks at whoever puts it down. We
    /// sneak meanwhile, so that the one below doesn't open.
    async fn put_chest(self: &Rc<Self>, yard: &Yard, p: Pos) -> bool {
        let below = pos(p.x, p.y - 1, p.z);
        let [dx, dz] = yard.out;
        let bot = self.clone();
        let is_before = move |f: Pos| {
            let (x, z) = (f.x - p.x, f.z - p.z);
            let (off, aside) = (-(x * dx + z * dz), (x * dz + z * dx).abs());
            let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
            (1..=2).contains(&off) && aside < off && distance(eyes, middle(p)) <= REACH - 0.4 && bot.world.borrow().view(eyes, p).is_ok()
        };
        if !self.travel(Goal::around(p, is_before.clone()), 4).await || !is_before(self.feet()) || !self.make_level(p).await {
            return false;
        }
        let Some(slot) = self.slot_of("chest") else { return false };
        if !self.hold(slot, PLACE_SLOT).await {
            return false;
        }
        let top = vec3(f64::from(p.x) + 0.5, f64::from(p.y) - 0.1, f64::from(p.z) + 0.5);
        let still = || Step { sneak: true, ..Step::look(self.face(top)) };
        for _ in 0..3 {
            turn(still()).await;
        }
        // The top of the second row is above our eyes, unless we jump.
        if self.position.get().y < f64::from(p.y) + 0.2 {
            turn(Step { jump: true, ..still() }).await;
            for _ in 0..JUMPS_FOR {
                if self.position.get().y > f64::from(p.y) + 0.4 {
                    break;
                }
                turn(still()).await;
            }
        }
        if !self.is_solid(below) || is_chest(self.block_name(p)) {
            return false;
        }
        self.work.watch.changed(p, self.block_name(p), self.tick.get());
        self.click(below, 1);
        for _ in 0..12 {
            if self.block_name(p) == "chest" {
                self.refresh_bag(); // the stack we placed from has changed
                return true;
            }
            turn(still()).await;
        }
        false
    }

    /// Makes the ground for a chest as high as that of the others in its wall: takes away what sticks out, or fills in what's
    /// missing.
    async fn make_level(self: &Rc<Self>, p: Pos) -> bool {
        for up in (0..=LEVELLED).rev().map(|up| pos(p.x, p.y + up, p.z)) {
            if self.is_solid(up) && !is_chest(self.block_name(up)) && !(self.may_dig(up) && self.dig(up).await) {
                return false;
            }
        }
        for down in (1..=LEVELLED).rev().map(|down| pos(p.x, p.y - down, p.z)) {
            if self.is_solid(down) {
                continue;
            }
            let filler = self.bag.slot_names().into_iter().find(|n| is_filler(n));
            let is_filled = match filler {
                Some(filler) => self.place_against(down, filler).await,
                None => false,
            };
            if !is_filled {
                return false;
            }
        }
        true
    }

    pub(super) async fn go_to_yard(self: &Rc<Self>, yard: &Yard) -> bool {
        let [x, _, z] = yard.at;
        let there = pos(x, 0, z);
        self.travel(Goal { reached: Rc::new(move |f| apart(f, there) <= 8.0), guess: guess_to(x, None, z) }, 8).await
    }

    /// Where the chests of a site are, or are to go: outside of it, on open ground, near the middle of a side, so that
    /// nobody has far to go. Of such places it's one near us.
    pub(super) async fn yard_of(self: &Rc<Self>, site: &Building) -> Option<Yard> {
        let known = || self.life.buildings.latest(site).and_then(|b| b.yard);
        if let Some(yard) = known() {
            return Some(yard);
        }
        let here = self.feet();
        let mut all = places(site.area());
        let centre = site.area().middle();
        let steps = |yard: &Yard| apart(yard.pos(), centre) + apart(yard.pos(), here) / 4.0;
        all.sort_by(|a, b| steps(a).total_cmp(&steps(b)));
        if apart(all.first()?.pos(), here) > 24.0 {
            self.go_to_yard(&all[0]).await;
        }
        for mut yard in all.into_iter().take(PLACES) {
            wait(1).await;
            let ground = ground_at(&self.world.borrow(), yard.at[0], yard.at[2]);
            let Some(ground) = ground else { continue };
            yard.at[1] = ground + 1;
            let walls: Vec<Spots> = WALLS.iter().take(NEAREST).map(|&wall| self.look_at_wall(&yard, wall, |_| true)).collect();
            let has_room = |wall: &&Spots| wall.iter().flatten().count() >= FEWEST_ACROSS;
            // A chest that's there already is somebody's.
            let has_chest = walls.iter().flatten().any(|s| matches!(s, Some(Spot::Chest(_))));
            if has_chest || !has_room(&&walls[0]) || walls.iter().filter(has_room).count() < ENOUGH {
                continue;
            }
            if let Some(yard) = known() {
                return Some(yard);
            }
            let yard = match self.life.buildings.settle_yard(site, yard) {
                Ok(yard) => yard,
                Err(why) => {
                    self.log(format!("I can't write down where the chests are: {why}"));
                    return None;
                }
            };
            let [x, y, z] = yard.at;
            self.say(format!("What we dig up goes into chests by the site, at {x}, {y}, {z}, sorted by kind."));
            return Some(yard);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::stores::Pile;
    use crate::game::world::World;

    const YARD: Yard = Yard { at: [10, 64, 0], out: [1, 0] };

    const FIRST: Wall = Wall { side: 0, tier: 0 };

    /// Where the so-manieth chest of a wall goes on level ground.
    fn place(yard: &Yard, wall: Wall, n: usize) -> Pos {
        let (x, z) = column(yard, wall, n as i32 % WIDE);
        pos(x, 64 + n as i32 / WIDE, z)
    }

    fn chest(wall: Wall, n: usize, item: &str, slots: usize) -> Chest {
        let items = BTreeMap::from([(item.to_string(), Pile { count: slots as i32 * 64, slots })]);
        let p = place(&YARD, wall, n);
        Chest { at: [p.x, p.y, p.z], dimension: 0, other: None, name: "chest".into(), size: 27, items, seen: 0 }
    }

    /// Level ground with these chests on it.
    fn look(chests: &[(Wall, usize)]) -> impl Fn(Wall) -> Spots + use<> {
        let chests = chests.to_vec();
        move |wall| {
            std::array::from_fn(|n| {
                let p = place(&YARD, wall, n);
                Some(if chests.contains(&(wall, n)) { Spot::Chest(p) } else { Spot::Free(p) })
            })
        }
    }

    #[test]
    fn each_kind_gets_a_wall() {
        let second = WALLS[1];
        let chests = [chest(FIRST, 0, "cobblestone", 27), chest(second, 0, "dirt", 3)];
        let here = pos(0, 64, 0);
        assert_eq!(chest_for("gravel", &chests, here).map(Chest::pos), Some(chests[1].pos()));
        assert!(chest_for("granite", &chests, here).is_none(), "the one for stone is full");
        assert!(chest_for("diamond", &chests, here).is_none(), "nothing goes in with another kind");
        let there = look(&[(FIRST, 0), (second, 0)]);
        assert_eq!(next_spot(&YARD, &chests, Family::Stone, &there), Some(Spot::Free(place(&YARD, FIRST, 1))), "on in its own wall");
        assert_eq!(next_spot(&YARD, &chests, Family::Ore, &there), Some(Spot::Free(place(&YARD, WALLS[2], 0))), "a wall nobody uses");
        // An empty chest nearer than the one that's in use doesn't make it anybody's.
        let later = [chest(FIRST, 7, "cobblestone", 27)];
        assert_eq!(next_spot(&YARD, &later, Family::Ore, look(&[])), Some(Spot::Free(place(&YARD, second, 0))));
    }

    #[test]
    fn empty_chests_are_wanted_where_things_come_in() {
        let (stone, earth) = (Family::Stone, Family::Earth);
        let (second, third) = (WALLS[1], WALLS[2]);
        assert_eq!(short_of(&YARD, &[], look(&[])), [stone, earth, stone, earth], "two of each to begin with");
        let used = [chest(FIRST, 0, "cobblestone", 27), chest(second, 0, "dirt", 3)];
        assert_eq!(short_of(&YARD, &used, look(&[(FIRST, 0), (second, 0), (FIRST, 1), (FIRST, 2), (second, 1)])), [earth]);
        let spare = [(FIRST, 0), (second, 0), (third, 0), (third, 1), (third, 2), (third, 3)];
        assert_eq!(short_of(&YARD, &used, look(&spare)), [], "an unused wall will do");
    }

    #[test]
    fn the_wood_for_a_chest_is_laid_down_last() {
        let mut bag = ["oak_log", "diamond", "bone", "stick", "cobblestone"];
        bag.sort_by_key(|n| worth_keeping(n));
        assert_eq!(bag, ["cobblestone", "bone", "diamond", "oak_log", "stick"]);
    }

    #[test]
    fn all_chests_are_near_enough_to_be_remembered_and_outside() {
        let area = Cuboid::new(pos(-20, 60, 5), pos(30, 10, 50));
        for yard in places(area) {
            let mut taken = BTreeSet::new();
            for (wall, across) in WALLS.iter().flat_map(|&wall| (0..WIDE).map(move |across| (wall, across))) {
                let (x, z) = column(&yard, wall, across);
                assert!(taken.insert((x, z)));
                assert!(!area.grown(2).contains(pos(x, 62, z)));
                assert!(away(pos(x, UNEVEN + HIGH, z), yard.pos()) <= crate::bot::stores::AROUND_SITE);
                assert_eq!(wall_of(&yard, pos(x, 0, z)), Some(wall));
            }
        }
    }

    /// The first wall of a world where the ground is as high as this under each of its columns.
    fn wall_on(ground: [i32; WIDE as usize], more: &[(i32, i32, &str)]) -> Vec<Option<(bool, i32)>> {
        let mut w = World::new(0, true);
        for (x, z) in [(0, 0), (0, -1)] {
            w.add_empty(x, z);
        }
        for (across, &high) in ground.iter().enumerate() {
            let (x, z) = column(&YARD, FIRST, across as i32);
            (50..high).for_each(|y| w.set_named(pos(x, y, z), "dirt"));
        }
        for &(across, y, name) in more {
            let (x, z) = column(&YARD, FIRST, across);
            w.set_named(pos(x, y, z), name);
        }
        let seen = |s: Spot| match s {
            Spot::Free(p) => (false, p.y),
            Spot::Chest(p) => (true, p.y),
        };
        spots_of(|p| w.at(p), &YARD, FIRST).into_iter().map(|s| s.map(seen)).collect()
    }

    #[test]
    fn a_wall_goes_up_row_by_row_on_open_ground() {
        const FREE: Option<(bool, i32)> = Some((false, 64));
        const CHEST: Option<(bool, i32)> = Some((true, 64));
        assert_eq!(wall_on([64; 6], &[])[..7], [FREE, FREE, FREE, FREE, FREE, FREE, None], "nothing hangs in the air");
        let begun = wall_on([64; 6], &[(1, 64, "chest"), (1, 65, "chest"), (2, 64, "chest")]);
        assert_eq!(begun[..6], [FREE, CHEST, CHEST, FREE, FREE, FREE]);
        assert_eq!(begun[6..12], [None, Some((true, 65)), Some((false, 65)), None, None, None]);
        assert_eq!(begun[12..], [None, Some((false, 66)), None, None, None, None]);
        let odd = wall_on([64; 6], &[(0, 64, "water"), (1, 63, "oak_planks")]);
        assert_eq!(odd[..6], [None, None, FREE, FREE, FREE, FREE], "nor in water, or on top of what somebody built");
    }

    #[test]
    fn a_wall_is_level_on_a_slope() {
        const FREE: Option<(bool, i32)> = Some((false, 64));
        assert_eq!(wall_on([63, 64, 64, 64, 65, 66], &[])[..6], [FREE; 6], "a little is dug away or filled in");
        assert_eq!(wall_on([64, 64, 64, 64, 67, 68], &[])[..6], [FREE, FREE, FREE, FREE, None, None]);
        assert_eq!(wall_on([58, 60, 64, 67, 70, 73], &[]), [None; SIZE], "too steep for one");
    }
}
