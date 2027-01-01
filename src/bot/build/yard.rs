//! Chests beside a building site for what's dug out there: rows that go out from the building, each for one kind of thing.
//! The bots that build together share them.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::{Making, wall};
use crate::bot::Bot;
use crate::bot::bag::{Slot, is_put_by, lasting, spaced, wear};
use crate::bot::buildings::{Building, Yard};
use crate::bot::chests::is_chest;
use crate::bot::hands::opens;
use crate::bot::gather::is_gear;
use crate::bot::planner::{Act, Blocked, Planner, Token, is_log, is_planks, tool_level};
use crate::bot::script::{until, wait};
use crate::bot::stores::{Chest, Family, away, family_of};
use crate::bot::travel::{apart, ground_at};
use crate::game::cuboid::Cuboid;
use crate::game::kind::{Kind, is_filler};
use crate::path::guess_to;
use crate::path::router::Goal;
use crate::proto::{Pos, pos};

/// With this few free slots we take things to the chests. It's more than `TO_CRAFT`, or we'd have to throw things down to make
/// another chest.
pub const FILLING_UP: usize = 8;
/// The walk there has to free this many slots, unless there's hardly any room left.
const WORTH_THE_WAY: usize = 4;
const HARDLY_ANY: usize = 2;
/// How many tools of each kind a builder carries. The others only fill the bag.
const TOOLS: [(&str, usize); 3] = [("pickaxe", 4), ("shovel", 2), ("axe", 1)];
/// Rows to each side of the one in the middle, and chests in a row. There's a block between any two, to walk through and
/// so that they don't join. All of them are close enough to the first to be on our list of chests. A row only gets longer
/// as it fills up, and a dig of 700,000 blocks takes 400 chests.
const ROWS: i32 = 10;
const LONG: i32 = 40;
/// How far along the rows a place has to be any good for them to begin with, and how many rows of it.
const NEAR: i32 = 7;
const NEAR_ROWS: usize = 11;
const APART: i32 = 2;
/// How far from the building the first ones are.
const OFF: i32 = 4;
/// How much higher or lower than the first the ground of a chest may be.
const UNEVEN: i32 = 3;
/// How far below the ground around the building the chests may stand. From farther down we may not get back up.
const LOWEST: i32 = 16;
/// Good spots that make a place worth using.
const ENOUGH: usize = 24;
/// Places looked at along the edge of the building, this far apart.
const PLACES: usize = 24;
const STEP_ALONG: usize = 8;
/// Chests filled or put down in one go, and made in one go.
const ROUND: usize = 40;
const MADE_AT_ONCE: usize = 4;
/// The scaffolding a builder takes along: more when there's less than this, up to so much.
const FRAMES: &str = "scaffolding";
const FEW_FRAMES: i32 = 16;
const ENOUGH_FRAMES: i32 = 48;
/// Free slots it takes to make a chest from nothing: logs, planks, sticks, a sword, a table and the chest, and one to spare.
const TO_CRAFT: usize = 7;
/// Empty chests to have ready for stone and for earth: so many, and one more for every few builders.
const READY: usize = 2;
const BUILDERS_PER_READY: usize = 10;
const MOST_READY: usize = 12;
/// Ticks to wait for a chest when others are at making them.
const WAITS: u32 = 400;
/// Ticks before we try again after that came to nothing.
const LATER: i64 = 1200;
const NO_TRIPS: i64 = 1200;
/// So close to the chests we know which of them are there.
const BESIDE: f64 = 32.0;
/// Rows after the last one in use where there may be empty chests that others have put down.
const NEXT_ROWS: usize = 40;

/// What a spot for a chest has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Free(Pos),
    Chest(Pos),
}

/// Things laid down for a while: from where, and which they are.
type Aside = Vec<(Pos, Vec<u64>)>;

/// The rows, from the middle outwards. Where the chests stand in walls, each wall counts as a row.
fn rows(yard: &Yard) -> Vec<i32> {
    if yard.walls { wall::walls().to_vec() } else { std::iter::once(0).chain((1..=ROWS).flat_map(|r| [r, -r])).collect() }
}

/// How many chests go in a row.
fn long(yard: &Yard) -> i32 {
    if yard.walls { wall::IN_WALL } else { LONG }
}

/// The column of a chest: its row, and how far along it is.
fn column(yard: &Yard, row: i32, n: i32) -> (i32, i32) {
    let ([x, _, z], [dx, dz]) = (yard.at, yard.out);
    (x + APART * (dx * n + dz * row), z + APART * (dz * n + dx * row))
}

/// The row a chest is in, if it's one of these.
fn row_of(yard: &Yard, p: Pos) -> Option<i32> {
    if yard.walls {
        return wall::wall_of(yard, p);
    }
    rows(yard).into_iter().find(|&row| (0..LONG).any(|n| column(yard, row, n) == (p.x, p.z)))
}

/// Where a chest goes, or is, in a column near a height.
fn spot(at: impl Fn(Pos) -> Option<&'static Kind>, x: i32, z: i32, near: i32) -> Option<Spot> {
    for y in (near - UNEVEN - 1..=near + UNEVEN).rev() {
        let (p, up) = (pos(x, y, z), pos(x, y + 1, z));
        let k = at(p)?;
        if is_chest(k.name) {
            return Some(Spot::Chest(p));
        }
        if k.water || k.lava {
            return None;
        }
        if k.bulk {
            let is_free = |p: Pos| at(p).is_some_and(|k| k.replaceable && !k.water && !k.lava);
            let will_do = y < near + UNEVEN && !k.built && !k.leaves && !k.danger && !opens(k.name) && is_free(up) && is_free(pos(x, y + 2, z));
            return will_do.then_some(Spot::Free(up));
        }
    }
    None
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

/// What a dig gives by the thousand. Everything else takes a chest or two.
fn is_plenty(family: Family) -> bool {
    matches!(family, Family::Stone | Family::Earth)
}

/// Where the next chest for a kind of thing goes: on in the row it has, or else in a row nobody uses. Things there are few
/// of share a row. With no row left, it goes on behind whatever is in one.
fn next_spot(yard: &Yard, chests: &[Chest], family: Family, look: impl Fn(i32, i32) -> Option<Spot>) -> Option<Spot> {
    // Each row is for what its first chest has.
    let mut firsts: BTreeMap<i32, (i32, Option<Family>)> = BTreeMap::new();
    for (row, c) in chests.iter().filter_map(|c| Some((row_of(yard, c.pos())?, c))) {
        let new = (apart_from(yard, c.pos()), c.family());
        firsts.entry(row).and_modify(|old| if new.0 < old.0 { *old = new }).or_insert(new);
    }
    let kinds: Vec<(i32, Option<Option<Family>>)> = rows(yard).into_iter().map(|row| (row, firsts.get(&row).map(|f| f.1))).collect();
    let rank = |kind: Option<Option<Family>>| match kind.flatten() {
        Some(kind) if kind == family => 0,
        Some(kind) if !is_plenty(kind) && !is_plenty(family) => 1,
        // A row with nothing in it yet is as good as new.
        None => 2,
        Some(_) => 3,
    };
    let mut kinds = kinds;
    kinds.sort_by_key(|k| rank(k.1));
    kinds.into_iter().find_map(|(row, _)| {
        (0..long(yard)).find_map(|n| {
            let found = look(row, n)?;
            // One we know and that has something in it is full, or it would have been chosen.
            let is_used = matches!(found, Spot::Chest(p) if chests.iter().any(|c| c.covers(p) && !c.items.is_empty()));
            (!is_used).then_some(found)
        })
    })
}

/// The kinds of things whose rows are short of empty chests, each as often as it's short, and in turn. `look`: as for
/// `next_spot`.
fn short_of(yard: &Yard, chests: &[Chest], builders: usize, look: impl Fn(i32, i32) -> Option<Spot>) -> Vec<Family> {
    let is_used = |p: Pos| chests.iter().any(|c| c.covers(p) && !c.items.is_empty());
    let empty_in = |row: i32| (0..long(yard)).filter(|&n| matches!(look(row, n), Some(Spot::Chest(p)) if !is_used(p))).count();
    let used: Vec<(i32, Family)> = chests.iter().filter_map(|c| Some((row_of(yard, c.pos())?, c.family()?))).collect();
    let mut near = rows(yard);
    let last = near.iter().rposition(|row| used.iter().any(|u| u.0 == *row)).unwrap_or(0);
    near.truncate(last + NEXT_ROWS);
    let mut empty: BTreeMap<i32, usize> = near.iter().map(|&row| (row, empty_in(row))).collect();
    let mut take = |row: i32, left: &mut usize| {
        let there = empty.entry(row).or_default();
        let taken = (*there).min(*left);
        *there -= taken;
        *left -= taken;
    };
    let kinds: BTreeSet<Family> = [Family::Stone, Family::Earth].into_iter().chain(used.iter().map(|u| u.1)).collect();
    let wanted = |family: Family| if is_plenty(family) { (READY + builders / BUILDERS_PER_READY).min(MOST_READY) } else { 1 };
    let mut short: Vec<(Family, usize)> = kinds.into_iter().map(|family| (family, wanted(family))).collect();
    // Each its own first. What's left over will do for anything.
    for (family, left) in &mut short {
        used.iter().filter(|u| u.1 == *family).for_each(|u| take(u.0, left));
    }
    for (_, left) in &mut short {
        near.iter().for_each(|&row| take(row, left));
    }
    (0..MOST_READY).flat_map(|turn| short.iter().filter(move |s| s.1 > turn).map(|s| s.0)).collect()
}

/// Rock and earth, which there's always more of.
fn is_common(name: &str) -> bool {
    is_filler(name) || family_of(name) == Family::Earth
}

/// Which tools of one kind to put away: all but the best `most`, and any that are put by for repairs. Of each its slot, its
/// level, the uses it has left, and whether it's put by.
fn spare_tools(mut tools: Vec<(usize, u8, i32, bool)>, most: usize) -> Vec<usize> {
    tools.sort_by_key(|t| (t.3, std::cmp::Reverse((t.1, t.2)), t.0));
    tools.into_iter().enumerate().filter(|(i, t)| *i >= most || t.3).map(|(_, t)| t.0).collect()
}

/// Whether it's time to go to the chests, with so many slots free and so many to empty there.
fn is_worth_the_way(free: usize, spare: usize, room: usize) -> bool {
    free <= room && (spare >= WORTH_THE_WAY || spare > 0 && free <= HARDLY_ANY)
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
pub(super) fn places(area: Cuboid) -> Vec<Yard> {
    let mut all = Vec::new();
    for x in (area.min.x..=area.max.x).step_by(STEP_ALONG) {
        all.push(Yard { at: [x, 0, area.min.z - OFF], out: [0, -1], walls: false });
        all.push(Yard { at: [x, 0, area.max.z + OFF], out: [0, 1], walls: false });
    }
    for z in (area.min.z..=area.max.z).step_by(STEP_ALONG) {
        all.push(Yard { at: [area.min.x - OFF, 0, z], out: [-1, 0], walls: false });
        all.push(Yard { at: [area.max.x + OFF, 0, z], out: [1, 0], walls: false });
    }
    all
}

/// Whether chests at this height would be at the foot of a cliff, seen from the site.
pub(super) fn is_too_low(site: &Building, height: i32) -> bool {
    height < site.ground.unwrap_or(site.at[1]) - LOWEST
}

impl Bot {
    /// Whether there's enough in a bag with no more than so much room to take it to the chests.
    pub(super) fn has_a_load(&self, room: usize) -> bool {
        let free = self.bag.free_slots();
        free <= room && is_worth_the_way(free, self.surplus().len(), room)
    }

    /// The slots with more tools than a builder needs.
    fn tools_to_spare(&self) -> Vec<usize> {
        let (names, items) = (self.bag.slot_names(), self.bag.items());
        let of_kind = |kind: &str| {
            let tools = (0..names.len()).filter(|&s| tool_level(names[s], kind) > 0 && !self.owed.holds(names[s]));
            let known = tools.map(|s| {
                let (uses, damage) = wear(names[s], &items[s]);
                (s, tool_level(names[s], kind), uses - damage, is_put_by(names[s], &items[s]))
            });
            known.collect()
        };
        TOOLS.iter().flat_map(|&(kind, most)| spare_tools(of_kind(kind), most)).collect()
    }

    /// Which slots hold more than we need for ourselves and for what we're building.
    fn surplus(&self) -> Vec<usize> {
        let (names, tools) = (self.bag.slot_names(), self.tools_to_spare());
        // Tools put by for repairs aren't loot otherwise.
        let loot: Vec<usize> = self.loot(None).into_iter().filter(|s| !tools.contains(s)).chain(tools.iter().copied()).collect();
        let counts: Vec<i32> = self.bag.items().iter().map(|i| i.count.into()).collect();
        let mut held: BTreeMap<&str, i32> = BTreeMap::new();
        for slot in (0..names.len()).filter(|s| !loot.contains(s)) {
            *held.entry(names[slot]).or_default() += counts[slot];
        }
        let needed = self.work.needed.borrow();
        let is_surplus = |slot: &usize| {
            let slot = *slot;
            let name = names[slot];
            if ["_pickaxe", "_shovel", "_axe"].iter().any(|t| name.ends_with(t)) {
                return tools.contains(&slot);
            }
            if name == "chest" {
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
        self.put_by(making, site, None).await;
        let free = self.bag.free_slots();
        // With only what we need in the bag, a few slots will do.
        if free > FILLING_UP || free > HARDLY_ANY && self.surplus().is_empty() {
            return true;
        }
        while self.bag.free_slots() <= FILLING_UP {
            let (names, before) = (self.bag.slot_names(), self.bag.free_slots());
            let is_common = |s: &usize| is_common(names[*s]);
            let Some(slot) = self.surplus().into_iter().find(is_common) else { break };
            self.log(format!("No room in the chests by the site: throwing away {}", spaced(names[slot])));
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
            // In with other things is better than on the ground.
            Some(yard) => self.fill_chests(&yard).await || self.fill_any_chest(&yard).await,
            None => {
                self.log("I found no place for chests by the site");
                false
            }
        };
        // A trip that left the bag as good as full isn't worth making again soon.
        if !is_done && self.bag.free_slots() <= 2 * FILLING_UP {
            making.no_chests_until = self.tick.get() + NO_TRIPS;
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
            let chests = self.chests_in_rows(yard);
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

    /// Puts what we have too much of wherever there's room for it in the chests of a site, never mind what else is in there.
    /// Returns whether it all went in.
    async fn fill_any_chest(self: &Rc<Self>, yard: &Yard) -> bool {
        const MOST: usize = 12;
        let mut seen: Vec<Pos> = Vec::new();
        for _ in 0..MOST {
            let (loot, names, here) = (self.surplus(), self.bag.slot_names(), self.feet());
            let has_room = |c: &Chest| !seen.contains(&c.pos()) && loot.iter().any(|&s| c.room_for(names[s]) > 0);
            let near = self.chests_in_rows(yard).iter().filter(|c| has_room(c)).map(Chest::pos).min_by(|&a, &b| away(a, here).total_cmp(&away(b, here)));
            let Some(p) = near else { break };
            seen.push(p);
            if let Ok(kind) = self.open_chest(p).await {
                let put = self.store(kind, |slot| !loot.contains(&slot)).await.stacks;
                self.log(format!("Put {put} stacks in with other things by the site"));
                self.leave_chest(p);
            } else {
                self.close_screen();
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
        let (mut has_waited, mut has_gone_on) = (false, false);
        for _ in 0..4 {
            let here = self.feet();
            if apart(here, yard.pos()) > BESIDE && chests.iter().all(|c| apart(here, c.pos()) > BESIDE) {
                self.go_to_yard(yard).await;
            }
            let is_no_good = |s: &Spot| match s {
                Spot::Chest(p) => useless.contains(p),
                Spot::Free(p) => self.is_skipped(*p),
            };
            let look = |row: i32, n: i32| self.look_at_spot(yard, row, n).filter(|s| !is_no_good(s));
            let p = match next_spot(yard, chests, family, look) {
                Some(Spot::Chest(p)) => return Some(p),
                Some(Spot::Free(p)) => p,
                None if !std::mem::replace(&mut has_gone_on, true) && self.go_to_last_chest(yard, chests).await => continue,
                None => return None,
            };
            if self.count("chest") == 0 && !has_waited && self.building_world().has_chests_coming(&self.life.settings.username) {
                has_waited = true;
                self.now("Waiting for the next chest by the site");
                let _patient = self.work.watch.patiently();
                until(WAITS, || matches!(next_spot(yard, chests, family, look), Some(Spot::Chest(_)))).await;
                continue;
            }
            let wanted = most.clamp(1, MADE_AT_ONCE) as i32;
            if self.count("chest") == 0 {
                // There may be wood in the other chests.
                self.fetch_near(&[("chest", wanted)]).await;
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
                    self.try_for("chest", wanted).await;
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

    /// Goes to the chest that's farthest out, as one can't see from the first ones what's there. Returns whether we did.
    async fn go_to_last_chest(self: &Rc<Self>, yard: &Yard, chests: &[Chest]) -> bool {
        let far = |c: &&Chest| apart(c.pos(), yard.pos());
        let last = chests.iter().max_by(|a, b| far(a).total_cmp(&far(b))).filter(|c| yard.walls && far(c) > BESIDE);
        let Some(p) = last.map(Chest::pos) else { return false };
        self.travel(Goal::near(p, 6.0, 4), 4).await
    }

    /// The chests by a site that are in its rows.
    fn chests_in_rows(&self, yard: &Yard) -> Vec<Chest> {
        let dimension = self.world.borrow().dimension;
        let mut chests = self.chests_by_site(yard.pos());
        chests.retain(|c| c.dimension == dimension && row_of(yard, c.pos()).is_some());
        chests
    }

    /// What there should be more empty chests for by a site.
    pub(super) fn rows_short_of_chests(&self, yard: &Yard, builders: usize) -> Vec<Family> {
        short_of(yard, &self.chests_in_rows(yard), builders, |row, n| self.look_at_spot(yard, row, n))
    }

    async fn put_chest(self: &Rc<Self>, yard: &Yard, p: Pos) -> bool {
        if yard.walls {
            return self.put_in_wall(yard, p).await;
        }
        self.travel(Goal::beside(p), 4).await && matches!(self.place_at(p, "chest", false, false).await, Ok(Some(_)))
    }

    /// Puts down an empty chest where the next one for a kind of thing goes.
    pub(super) async fn put_chest_ahead(self: &Rc<Self>, yard: &Yard, family: Family) -> Option<Pos> {
        self.work.yard.set(Some(yard.pos()));
        let mut has_gone_on = false;
        for _ in 0..3 {
            let is_free = |s: &Spot| matches!(s, Spot::Free(p) if !self.is_skipped(*p));
            let look = |row: i32, n: i32| self.look_at_spot(yard, row, n).filter(is_free);
            let chests = self.chests_in_rows(yard);
            let Some(Spot::Free(p)) = next_spot(yard, &chests, family, look) else {
                if !std::mem::replace(&mut has_gone_on, true) && self.go_to_last_chest(yard, &chests).await {
                    continue;
                }
                return None;
            };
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
        let ready = chest_for(tools[0].0, &self.chests_in_rows(yard), self.feet()).map(Chest::pos);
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
        self.take_at_site(&yard, tool, 1).await > 0
    }

    /// Takes up to so many of something out of the chests of a site. Returns how many we got.
    pub(super) async fn take_at_site(self: &Rc<Self>, yard: &Yard, item: &str, count: i32) -> i32 {
        /// Chests we go to for one thing, and how many of the nearest ones a bot chooses from: many come at the same time.
        const MOST: usize = 12;
        const NEAREST: usize = 4;
        self.work.yard.set(Some(yard.pos()));
        let (mut got, mut seen) = (0, Vec::new());
        for _ in 0..MOST {
            let here = self.feet();
            let has_some = |c: &Chest| c.items.get(item).is_some_and(|pile| pile.count > 0);
            let mut chests: Vec<Pos> = self.chests_by_site(yard.pos()).iter().filter(|c| has_some(c)).map(Chest::pos).collect();
            chests.retain(|p| !seen.contains(p));
            if got >= count || chests.is_empty() || self.bag.free_slots() == 0 {
                break;
            }
            chests.sort_by(|&a, &b| away(a, here).total_cmp(&away(b, here)));
            // For a single thing the nearest will do.
            let choice = if count > 1 { chests.len().min(NEAREST) } else { 1 };
            let p = chests[rand::random_range(0..choice)];
            seen.push(p);
            self.now(format!("Getting {} from the chests by the site", spaced(item)));
            let Ok(kind) = self.open_chest(p).await else {
                self.close_screen();
                continue;
            };
            let slots = self.bag.container().len();
            for slot in 0..slots {
                if got < count && self.name_in_chest(slot) == item {
                    got += self.take_out(kind, slot, count - got).await;
                }
            }
            self.leave_chest(p);
        }
        got
    }

    /// What there is in the chests by the site where we build, besides gear: that may be worn.
    pub(super) fn site_stock(&self) -> Vec<(&'static str, i32)> {
        let Some(yard) = self.yard_near().filter(|_| self.life.settings.auto_store) else { return Vec::new() };
        let mut stock: BTreeMap<&'static str, i32> = BTreeMap::new();
        for chest in self.chests_by_site(yard.pos()) {
            for (name, pile) in chest.items.iter().filter(|(name, _)| !is_gear(name)) {
                *stock.entry(lasting(name)).or_default() += pile.count;
            }
        }
        stock.into_iter().filter(|s| s.1 > 0).collect()
    }

    /// Of these materials, those that the chests by the site have, or have what it takes to make them.
    pub(super) async fn on_hand_at_site(&self, items: Vec<&'static str>) -> Vec<&'static str> {
        let (stock, Some(planner)) = (self.site_stock(), self.planner()) else { return Vec::new() };
        let mut there = Vec::new();
        for item in items.into_iter().filter(|_| !stock.is_empty()) {
            if stock.iter().any(|s| s.0 == item) || self.can_make(&planner, item, 1, &stock) {
                there.push(item);
            }
            // Planning takes a moment, and a big plan has many materials.
            wait(1).await;
        }
        there
    }

    /// Whether a material can be made of what's in the bag and this besides, with nothing to go and look for.
    fn can_make(&self, planner: &Planner, item: Token, n: i32, stock: &[(&'static str, i32)]) -> bool {
        let mut means = self.means(&Blocked::default());
        for &(name, more) in stock {
            match means.have.iter_mut().find(|h| h.0 == name) {
                Some(has) => has.1 += more,
                None => means.have.push((name, more)),
            }
        }
        planner.plan(&[(item, n)], &means).is_ok_and(|steps| steps.iter().all(|s| matches!(s.act, Act::Craft { .. } | Act::Smelt { .. })))
    }

    /// Gets what there is of these materials in the chests by the site, and makes what can be made of that. Nobody goes off to
    /// look for any.
    pub(super) async fn fetch_near(self: &Rc<Self>, targets: &[(Token, i32)]) {
        self.take_materials(targets).await;
        let Some(planner) = self.planner() else { return };
        for &(item, n) in targets {
            // As much as it's enough for.
            let mut wanted = std::iter::successors(Some(n), |n| Some(n / 2).filter(|&n| n > 0));
            let Some(n) = wanted.find(|&n| self.can_make(&planner, item, n, &[])) else { continue };
            if self.count(item) < n && self.obtain(item, n).await.is_err() {
                return;
            }
            wait(1).await;
        }
    }

    /// Gets materials, or what they're made from, out of the chests by the site. The rest has to come from elsewhere.
    pub(super) async fn take_materials(self: &Rc<Self>, targets: &[(Token, i32)]) {
        let (stock, Some(yard), Some(planner)) = (self.site_stock(), self.yard_near(), self.planner()) else { return };
        if stock.is_empty() {
            return;
        }
        let parts = planner.from_stock(targets, &self.means(&Blocked::default()), stock);
        if parts.is_empty() {
            return;
        }
        // While we're there: scaffolding to climb on, as long as there's some.
        let frames = self.count(FRAMES);
        let is_there = self.site_stock().iter().any(|s| s.0 == FRAMES);
        let climbing = (is_there && frames < FEW_FRAMES).then_some((FRAMES, ENOUGH_FRAMES - frames));
        let parts: Vec<_> = parts.into_iter().filter(|p| climbing.is_none() || p.0 != FRAMES).chain(climbing).collect();
        let list: Vec<String> = parts.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect();
        self.log(format!("From the chests by the site: {}", list.join(", ")));
        for (name, n) in parts {
            self.take_at_site(&yard, name, n).await;
        }
    }

    fn look_at_spot(&self, yard: &Yard, row: i32, n: i32) -> Option<Spot> {
        if yard.walls {
            let p = wall::place_in(yard, row, n);
            let below = pos(p.x, p.y - 1, p.z);
            let k = self.kind(p)?;
            if is_chest(k.name) {
                return Some(Spot::Chest(p));
            }
            let is_dry = |p: Pos| self.kind(p).is_some_and(|k| !k.water && !k.lava);
            // At the bottom the land is levelled first. Above, a chest stands on another.
            let is_first = p.y == yard.at[1];
            let will_do = if is_first { is_dry(p) && is_dry(below) } else { is_chest(self.block_name(below)) };
            let is_free = will_do && !self.is_taken(p) && self.may_go(p) && !self.is_in_building(p);
            return (is_free && (!is_first || self.has_room_for(yard, row))).then_some(Spot::Free(p));
        }
        let (x, z) = column(yard, row, n);
        let world = self.world.borrow();
        let found = spot(|p| world.at(p), x, z, yard.at[1])?;
        drop(world);
        match found {
            Spot::Free(p) if !self.may_go(p) || self.is_in_building(p) => None,
            _ => Some(found),
        }
    }

    pub(super) async fn go_to_yard(self: &Rc<Self>, yard: &Yard) -> bool {
        let [x, y, z] = yard.at;
        let there = pos(x, 0, z);
        // While we're looking for a place its height isn't known yet.
        let height = Some(y).filter(|&y| y != 0);
        self.travel(Goal { reached: Rc::new(move |f| apart(f, there) <= 8.0), guess: guess_to(x, height, z) }, 8).await
    }

    /// Where the chests of a site are, or are to go: outside of it, on open ground, as close to us as can be.
    pub(super) async fn yard_of(self: &Rc<Self>, site: &Building) -> Option<Yard> {
        let known = || self.life.buildings.latest(site).and_then(|b| b.yard);
        if let Some(yard) = known() {
            return Some(yard);
        }
        let here = self.feet();
        let mut all = places(site.area());
        all.sort_by(|a, b| apart(a.pos(), here).total_cmp(&apart(b.pos(), here)));
        if apart(all.first()?.pos(), here) > 24.0 {
            self.go_to_yard(&all[0]).await;
        }
        if let Some(yard) = self.choose_land(site).await {
            return self.settle_yard(site, yard);
        }
        for mut yard in all.into_iter().take(PLACES) {
            wait(1).await;
            let ground = ground_at(&self.world.borrow(), yard.at[0], yard.at[2]);
            let Some(ground) = ground else { continue };
            yard.at[1] = ground + 1;
            if is_too_low(site, yard.at[1]) {
                continue;
            }
            let spots: Vec<Spot> = rows(&yard).into_iter().take(NEAR_ROWS).flat_map(|row| (0..NEAR).map(move |n| (row, n))).filter_map(|(row, n)| self.look_at_spot(&yard, row, n)).collect();
            // A chest that's there already is somebody's.
            if spots.len() < ENOUGH || spots.iter().any(|s| matches!(s, Spot::Chest(_))) {
                continue;
            }
            return self.settle_yard(site, yard);
        }
        None
    }

    /// Writes down where the chests of a site go, unless another bot already has.
    fn settle_yard(&self, site: &Building, yard: Yard) -> Option<Yard> {
        if let Some(yard) = self.life.buildings.latest(site).and_then(|b| b.yard) {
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
        Some(yard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::stores::Pile;
    use crate::game::world::World;

    const YARD: Yard = Yard { at: [10, 64, 0], out: [1, 0], walls: false };

    fn chest(row: i32, n: i32, item: &str, slots: usize) -> Chest {
        let (x, z) = column(&YARD, row, n);
        let items = BTreeMap::from([(item.to_string(), Pile { count: slots as i32 * 64, slots })]);
        Chest { at: [x, 64, z], dimension: 0, other: None, name: "chest".into(), size: 27, items, seen: 0 }
    }

    #[test]
    fn a_builder_keeps_its_best_tools_and_puts_the_others_away() {
        // Two of diamond, one of them put by for repairs, and two of stone.
        let picks = vec![(3, 2, 90, false), (5, 4, 5, true), (7, 4, 1500, false), (9, 2, 131, false)];
        assert_eq!(spare_tools(picks.clone(), 4), [5], "it's of no use here");
        assert_eq!(spare_tools(picks, 2), [3, 5], "the more worn one of stone goes");
    }

    #[test]
    fn chests_dont_go_to_the_foot_of_a_cliff() {
        let site = |ground: Option<i32>| -> Building {
            let site = serde_json::json!({ "plan": "cellar.schem", "server": "a.test", "dimension": 0, "at": [0, 144, 0], "size": [9, 6, 9], "done": false, "ground": ground });
            serde_json::from_value(site).unwrap()
        };
        let known = site(Some(150));
        assert!(is_too_low(&known, 70), "80 blocks down");
        assert!(is_too_low(&known, 149 - LOWEST) && !is_too_low(&known, 150 - LOWEST));
        assert!(!is_too_low(&known, 170), "it's only about what's below");
        // Of a shape only the lowest corner is known.
        assert!(is_too_low(&site(None), 70) && !is_too_low(&site(None), 144));
    }

    #[test]
    fn nobody_walks_to_the_chests_with_a_handful() {
        assert!(!is_worth_the_way(8, 1, FILLING_UP));
        assert!(is_worth_the_way(8, 4, FILLING_UP));
        assert!(is_worth_the_way(2, 1, FILLING_UP), "there's hardly any room left");
        assert!(!is_worth_the_way(0, 0, FILLING_UP), "nothing to put away");
        assert!(!is_worth_the_way(9, 20, FILLING_UP));
    }

    #[test]
    fn each_kind_gets_a_row() {
        let chests = [chest(0, 0, "cobblestone", 27), chest(1, 0, "dirt", 3)];
        let here = pos(0, 64, 0);
        assert_eq!(chest_for("gravel", &chests, here).map(Chest::pos), Some(chests[1].pos()));
        assert!(chest_for("granite", &chests, here).is_none(), "the one for stone is full");
        assert!(chest_for("diamond", &chests, here).is_none(), "nothing goes in with another kind");
        let look = |row: i32, n: i32| {
            let (x, z) = column(&YARD, row, n);
            let p = pos(x, 64, z);
            Some(if chests.iter().any(|c| c.covers(p)) { Spot::Chest(p) } else { Spot::Free(p) })
        };
        let at = |row, n| {
            let (x, z) = column(&YARD, row, n);
            Some(Spot::Free(pos(x, 64, z)))
        };
        assert_eq!(next_spot(&YARD, &chests, Family::Stone, look), at(0, 1), "on in its own row");
        assert_eq!(next_spot(&YARD, &chests, Family::Ore, look), at(-1, 0), "a row nobody uses");
        // As at a pit once, where bones, seeds and books had a row each and there was none left for stone.
        let small = ["bone", "wheat_seeds", "enchanted_book", "stick", "redstone"];
        let full: Vec<Chest> = rows(&YARD).into_iter().zip(small.iter().cycle()).skip(1).map(|(row, item)| chest(row, 0, item, 1)).chain([chest(0, 0, "cobblestone", 27)]).collect();
        let look = |row: i32, n: i32| {
            let (x, z) = column(&YARD, row, n);
            let p = pos(x, 64, z);
            let is_chest = full.iter().any(|c| c.covers(p));
            (row != 0 || is_chest).then_some(if is_chest { Spot::Chest(p) } else { Spot::Free(p) })
        };
        assert_eq!(next_spot(&YARD, &full, Family::Stone, look), at(1, 1), "behind the bones");
        assert_eq!(next_spot(&YARD, &full[..3], Family::Ore, look), at(1, 1), "the small kinds share a row");
    }

    #[test]
    fn empty_chests_are_wanted_where_things_come_in() {
        let look = |chests: &[(i32, i32)]| {
            let chests = chests.to_vec();
            move |row: i32, n: i32| {
                let (x, z) = column(&YARD, row, n);
                let p = pos(x, 64, z);
                Some(if chests.contains(&(row, n)) { Spot::Chest(p) } else { Spot::Free(p) })
            }
        };
        let (stone, earth) = (Family::Stone, Family::Earth);
        assert_eq!(short_of(&YARD, &[], 6, look(&[])), [stone, earth, stone, earth], "two of each to begin with");
        let used = [chest(0, 0, "cobblestone", 27), chest(1, 0, "dirt", 3)];
        assert_eq!(short_of(&YARD, &used, 6, look(&[(0, 0), (1, 0), (0, 1), (0, 2), (1, 1)])), [earth]);
        assert_eq!(short_of(&YARD, &used, 6, look(&[(0, 0), (1, 0), (-1, 0), (-1, 1), (-1, 2), (-1, 3)])), [], "an unused row will do");
        assert_eq!(short_of(&YARD, &[], 86, look(&[(0, 0), (0, 1)])).len(), 18, "more builders fill them sooner");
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
            for (row, n) in rows(&yard).into_iter().flat_map(|row| (0..LONG).map(move |n| (row, n))) {
                let (x, z) = column(&yard, row, n);
                assert!(!area.grown(2).contains(pos(x, 62, z)));
                assert!(away(pos(x, UNEVEN, z), yard.pos()) <= crate::bot::stores::AROUND_SITE);
                assert_eq!(row_of(&yard, pos(x, 0, z)), Some(row));
            }
        }
    }

    #[test]
    fn chests_go_on_open_ground() {
        let mut w = World::new(0, true);
        w.add_empty(0, 0);
        for x in 0..6 {
            w.set_named(pos(x, 63, 0), "grass_block");
        }
        w.set_named(pos(1, 64, 0), "chest");
        w.set_named(pos(2, 64, 0), "water");
        w.set_named(pos(3, 65, 0), "oak_planks");
        w.set_named(pos(4, 64, 0), "stone");
        let look = |x: i32| spot(|p| w.at(p), x, 0, 64);
        assert_eq!(look(0), Some(Spot::Free(pos(0, 64, 0))));
        assert_eq!(look(1), Some(Spot::Chest(pos(1, 64, 0))));
        assert_eq!(look(2), None);
        assert_eq!(look(3), None, "on top of what somebody built");
        assert_eq!(look(4), Some(Spot::Free(pos(4, 65, 0))));
        assert_eq!(look(9), None, "a hole");
    }
}
