//! Getting about at a big dig: the stairs that everybody shares, and taking away the pillars and bridges nobody needs any more.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use super::order::away;
use super::{Making, share};
use crate::bot::Bot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::hands::beyond;
use crate::bot::script::wait;
use crate::bot::travel::ground_at;
use crate::bot::walk::{distance, middle};
use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::{is_filler, kind_of};
use crate::path::ladders::{Ladder, spare};
use crate::path::router::{Goal, STEP};
use crate::path::stairs::{self, Stairs};
use crate::proto::{Pos, Vec3, pos};

/// A pit has to be this deep for stairs.
pub(super) const DEEP: i32 = 10;
/// How much higher or lower than elsewhere around the site the ground by the stairs may be.
const UNEVEN: i32 = 16;
/// Layers of the stairs dug at a time.
const AT_ONCE: i32 = 4;
/// Rounds that may come to nothing before we leave the stairs for later.
const VAIN: u32 = 5;
/// So much higher or lower, and it's worth going by the stairs. Ticks it takes for each block of height on our own.
const HIGH: i32 = 7;
const ON_OUR_OWN: f64 = 18.0;
/// Ticks to a place that's surely out of the pit: some 40 blocks.
const FAR_OFF: f64 = 150.0;
/// Ticks for a block of height on the stairs.
const ON_STAIRS: f64 = 7.0;
/// Ticks before we try the stairs again after we couldn't get there.
const NOT_NOW: i64 = 1200;
/// The same when the stairs are the only way.
const SOON: i64 = 100;
/// A site counts as closed over when at most one in so many columns still goes down deep.
const OPENINGS: usize = 10;
/// How far around a site we clear away what bots left.
const AROUND: i32 = 48;
/// Blocks taken away before we look again, and with fewer than this it can wait.
const LOOKED_AT: usize = 64;
const WORTH_IT: usize = 6;
/// Ladders to take down in one go.
const LADDERS: usize = 6;
const LOOKS: usize = 6;
/// Nobody may be this close to what we take away.
const CLEAR_OF: f64 = 5.0;

impl Bot {
    /// The stairs at the sites here, for finding a way.
    pub(in crate::bot) fn shared_stairs(&self) -> Rc<[Stairs]> {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        let all = self.life.buildings.all();
        all.iter().filter(|b| b.server == server && b.dimension == dimension).filter_map(|b| b.stairs.clone()).collect()
    }

    /// Digs the stairs of a site, or finishes them. Returns false if we can't.
    pub(super) async fn supply_stairs(self: &Rc<Self>, making: &Making<'_>, site: &Building, yard: &Yard) -> bool {
        let latest = self.life.buildings.latest(site).and_then(|b| b.stairs);
        if latest.as_ref().is_some_and(|s| s.done) {
            return true;
        }
        self.log("My job for now: stairs down into the pit");
        self.now("Looking for a place for the stairs");
        let stairs = match latest {
            Some(stairs) => stairs,
            None => match self.place_stairs(making, site, yard).await {
                Some(stairs) => stairs,
                None => return false,
            },
        };
        let Some(state) = data().block("cobblestone").map(|b| b.state) else { return false };
        let (open, firm) = stairs.cells();
        // Cells of the doors that the plan wants something else in are opened only while it isn't there yet.
        let planned = |p: Pos| making.plan.at(pos(p.x - site.at[0], p.y - site.at[1], p.z - site.at[2]));
        let is_built = |p: Pos| planned(p).is_some_and(|w| kind_of(w).name != "air" && self.state_at(p).is_some_and(|s| super::todo::is_done(w, s)));
        let doors: Vec<Pos> = stairs.door_cells().flat_map(|p| (0..3).map(move |up| pos(p.x, p.y + up, p.z))).collect();
        let under: Vec<Pos> = stairs.door_cells().map(|p| pos(p.x, p.y - 1, p.z)).filter(|&p| planned(p).is_none()).collect();
        let (mut vain, mut fewest) = (0, usize::MAX);
        let mut no_tool = FxHashSet::default();
        loop {
            wait(1).await;
            if !self.is_mapped(stairs.area()) {
                let c = stairs.area().middle();
                self.travel_far(Goal::near(c, 12.0, stairs.high), c).await;
                if !self.is_mapped(stairs.area()) {
                    return false;
                }
            }
            let is_shut = |p: &Pos| !self.world.borrow().passable_at(*p);
            let to_dig: Vec<Pos> = open.iter().copied().filter(is_shut).chain(doors.iter().copied().filter(|&p| is_shut(&p) && !is_built(p))).collect();
            let to_put: Vec<Pos> = firm.iter().chain(&under).copied().filter(|&p| !self.is_solid(p)).collect();
            let left = to_dig.len() + to_put.len();
            let Some(top) = to_dig.iter().chain(&to_put).map(|p| p.y).max() else { break };
            vain = if left < fewest { 0 } else { vain + 1 };
            fewest = fewest.min(left);
            if vain > VAIN {
                self.log(format!("The stairs still lack {left} blocks, such as around height {top}"));
                return false;
            }
            self.now(format!("Making stairs that everybody can use: {left} blocks to go"));
            // From the top down, so that we stand on what's finished.
            let near = |p: &Pos| p.y > top - AT_ONCE;
            let (dig, put): (Vec<Pos>, Vec<Pos>) = (to_dig.into_iter().filter(near).collect(), to_put.into_iter().filter(near).collect());
            let filler = self.bag.slot_names().into_iter().find(|n| is_filler(n) && !n.ends_with("terracotta"));
            let state = filler.and_then(|n| data().block(n)).map_or(state, |b| b.state);
            if !put.is_empty() {
                let cells: Vec<(Pos, u16)> = put.into_iter().map(|p| (p, state)).collect();
                self.place_cells(&cells, &FxHashSet::default()).await;
            }
            self.clear_site(&dig, &mut no_tool, true, &|| false, &|_| false).await;
            if self.has_a_load(super::yard::FILLING_UP) {
                self.go_to_yard(yard).await;
                self.fill_chests(yard).await;
            }
        }
        if let Err(why) = self.life.buildings.open_stairs(site) {
            self.log(format!("I can't write down that the stairs are done: {why}"));
        }
        let c = stairs.corner();
        self.say(format!("There are stairs for everybody now, from the top at {}, {}, {} down to height {}.", c.x, c.y + stairs.high, c.z, c.y));
        true
    }

    /// Chooses where the stairs go and writes it down.
    async fn place_stairs(self: &Rc<Self>, making: &Making<'_>, site: &Building, yard: &Yard) -> Option<Stairs> {
        let (plan, origin): (Arc<Blueprint>, Pos) = (making.plan.clone(), making.origin);
        let ground = site.ground? - origin.y;
        let area = site.area();
        let others: Vec<Cuboid> = self.kept().iter().copied().filter(|&b| b != area).collect();
        let ([x, _, z], [out_x, out_z]) = (yard.at, yard.out);
        let near = (x - origin.x, z - origin.z);
        let avoid = move |x: i32, z: i32| {
            let is_yard = (x - near.0) * out_x + (z - near.1) * out_z >= -1;
            is_yard || others.iter().any(|b| b.contains(pos(x + origin.x, b.min.y, z + origin.z)))
        };
        let found = away(move || stairs::choose(&plan, ground, avoid, Some(near)).ok_or_else(|| "there's no room beside the pit".to_string())).await;
        let mut stairs = match found {
            Ok(stairs) => stairs,
            Err(why) => {
                self.log(format!("No stairs: {why}"));
                return None;
            }
        };
        let (cx, cz) = (stairs.at[0], stairs.at[2]);
        let is_clear_above = making.plan.at(pos(cx, ground, cz)).is_some();
        stairs.at = [origin.x + cx, origin.y + stairs.at[1], origin.z + cz];
        stairs.doors.iter_mut().for_each(|d| *d = [d[0] + origin.x, d[1] + origin.y, d[2] + origin.z]);
        let c = stairs.area().middle();
        self.travel_far(Goal::near(c, 10.0, stairs.high), c).await;
        // They come out on the ground as it is right there.
        if !is_clear_above {
            let mut heights: Vec<i32> = {
                let world = self.world.borrow();
                let spots = (-1..=stairs::WIDE).flat_map(|dx| (-1..=stairs::WIDE).map(move |dz| (dx, dz)));
                spots.filter_map(|(dx, dz)| ground_at(&world, stairs.at[0] + dx, stairs.at[2] + dz)).collect()
            };
            heights.sort_unstable();
            if let Some(&h) = heights.get(heights.len() / 2) {
                let usual = origin.y + ground;
                stairs.high = (h + 1).clamp(usual - UNEVEN, usual + UNEVEN) - stairs.at[1];
            }
        }
        match self.life.buildings.settle_stairs(site, stairs) {
            Ok(stairs) => {
                self.log(format!("The stairs go at {:?}, {} high, with {} blocks of tunnels to the pit", stairs.at, stairs.high, stairs.doors.len()));
                Some(stairs)
            }
            Err(why) => {
                self.log(format!("I can't write down where the stairs are: {why}"));
                None
            }
        }
    }

    /// Takes the shared stairs to the height of a goal, if they're worth the way.
    pub(in crate::bot) async fn ride_stairs(self: &Rc<Self>, goal: &Goal) {
        let f = self.feet();
        if self.work.stairs_next.get() > self.tick.get() {
            return;
        }
        let all = self.shared_stairs();
        let ride = |s| Some((s, way_by(s, goal, f, &|level| self.is_only_way(s, goal, level))?));
        let ride = all.iter().filter(|s| s.done).filter_map(ride).min_by(|a, b| a.1.cost.total_cmp(&b.1.cost));
        let Some((stairs, Ride { level, is_only_way, .. })) = ride else { return };
        // When we're called off on the way there, we may take them again next time.
        let on_the_way = OnTheWay(&self.work.stairs_next);
        on_the_way.0.set(i64::MAX);
        let mut went_well = true;
        for height in [f.y, level] {
            let height = height.clamp(stairs.at[1], stairs.at[1] + stairs.high);
            let (on, corner) = (stairs.clone(), stairs.area().middle());
            let to = pos(corner.x, height, corner.z);
            let goal = Goal { reached: Rc::new(move |p| (p.y - height).abs() <= 1 && on.is_step(p)), guess: crate::path::guess_to(to.x, Some(to.y), to.z) };
            // There's no use in trying it over the closed roof, so we go there from however far off.
            went_well = went_well && if is_only_way { self.travel_far(goal, to).await } else { self.travel(goal, 2).await };
        }
        self.log(format!("{} the stairs to height {level}", if went_well { "Took" } else { "Couldn't take" }));
        drop(on_the_way);
        self.work.stairs_next.set(if went_well { 0 } else { self.tick.get() + if is_only_way { SOON } else { NOT_NOW } });
    }

    /// Goes to the height we build at, if we're a storey or more away from it. There may be only one way up or down, which
    /// we wouldn't find while looking for a spot from where to put down a block.
    pub(super) async fn go_to_level(self: &Rc<Self>, layers: Cuboid) {
        const NEXT: i64 = 600;
        let is_there = move |p: Pos| (layers.min.y - 3..=layers.max.y + 3).contains(&p.y);
        if is_there(self.feet()) || self.work.level_next.get() > self.tick.get() {
            return;
        }
        self.work.level_next.set(self.tick.get() + NEXT);
        let (inside, c) = (layers.grown(4), layers.middle());
        let goal = Goal { reached: Rc::new(move |p| is_there(p) && inside.contains(p)), guess: crate::path::guess_to(c.x, Some(c.y), c.z) };
        // On foot first: with digging and building there's so much to look at that we'd miss the way that's there.
        if self.tread(goal.clone()).await || self.travel(goal, 2).await {
            self.work.level_next.set(0);
        }
    }

    /// Whether a site is closed over, so that it's only by its stairs that we get in to a goal at a height, or out to it.
    fn is_only_way(&self, stairs: &Stairs, goal: &Goal, level: i32) -> bool {
        const APART: usize = 8;
        const AROUND_US: i32 = 48;
        let f = self.feet();
        let top = stairs.at[1] + stairs.high;
        let is_down = |y: i32| y <= top - HIGH;
        if is_down(f.y) == is_down(level) {
            return false;
        }
        let Some(site) = self.life.buildings.all().iter().find(|b| b.stairs.as_ref() == Some(stairs)).map(Building::area) else { return false };
        let columns = |around: Cuboid| (around.min.x..=around.max.x).step_by(APART).flat_map(move |x| (around.min.z..=around.max.z).step_by(APART).map(move |z| (x, z)));
        // What's down there has to be in the site, and not in a valley or a cave beside it.
        let is_in_site = if is_down(level) {
            let nearest = |all: &mut dyn Iterator<Item = (i32, i32)>| all.map(|(x, z)| (goal.guess)(pos(x, level, z))).fold(f64::INFINITY, f64::min);
            let beyond = site.grown(APART as i32 * 2);
            nearest(&mut columns(site)) <= nearest(&mut columns(beyond).filter(|&(x, z)| !site.contains(pos(x, site.min.y, z))))
        } else {
            site.grown(2).contains(f)
        };
        if !is_in_site {
            return false;
        }
        let near = Cuboid { min: pos(site.min.x.max(f.x - AROUND_US), 0, site.min.z.max(f.z - AROUND_US)), max: pos(site.max.x.min(f.x + AROUND_US), 0, site.max.z.min(f.z + AROUND_US)) };
        let world = self.world.borrow();
        let tops: Vec<i32> = columns(near).filter_map(|(x, z)| ground_at(&world, x, z)).collect();
        let open = tops.iter().filter(|&&y| is_down(y + 1)).count();
        !tops.is_empty() && open * OPENINGS <= tops.len()
    }

    /// Takes away what bots put down to get about around a site, where nobody is near it. Returns whether there's still some.
    pub(super) async fn supply_order(self: &Rc<Self>, making: &Making<'_>, site: &Building) -> bool {
        let mut no_tool = FxHashSet::default();
        let mut went = 0;
        for _ in 0..LOOKS {
            wait(1).await;
            let left = self.leftovers(making, site);
            // A tower goes by its lowest block, but it's all of it that's in the way.
            let blocks = left.len() + left.iter().map(|&p| self.tower_on(p).len()).sum::<usize>();
            if blocks < WORTH_IT || self.has_a_load(super::yard::FILLING_UP) {
                break;
            }
            if went == 0 {
                self.log("My job for now: taking away old pillars, bridges and ladders");
            }
            self.now("Taking away pillars and bridges nobody uses");
            let before = left.len();
            let rest = self.clear_site(&left, &mut no_tool, true, &|| self.has_a_load(super::yard::FILLING_UP), &|_| false).await;
            went += before - rest.len();
            self.log(format!("Took away {} of {before} old blocks", before - rest.len()));
        }
        if went > 0 {
            // What we put up ourselves for it.
            let here = Cuboid { min: self.feet(), max: self.feet() }.grown(24);
            let mut site = site.clone();
            self.tidy(&mut site, making.plan, here, false).await;
            self.log(format!("Took away {went} blocks of old pillars and bridges"));
        }
        went > 0
    }

    /// The nearest blocks of scaffolding that nobody needs, as far as we can see.
    fn leftovers(&self, making: &Making<'_>, site: &Building) -> Vec<Pos> {
        let around = site.area().grown(AROUND);
        let props = share::props();
        let others: Vec<_> = self.players.borrow().iter().filter(|p| !p.gone).map(|p| p.pos).collect();
        let stairs = self.shared_stairs();
        let kept: Vec<Cuboid> = self.kept().iter().copied().filter(|b| *b != site.area()).collect();
        let is_planned = |p: Pos| {
            let cell = pos(p.x - making.origin.x, p.y - making.origin.y, p.z - making.origin.z);
            making.plan.at(cell).is_some_and(|w| kind_of(w).name != "air")
        };
        // What somebody built, or hangs on it, stays.
        let is_let_be = |p: Pos| {
            (0..6).map(|side| beyond(p, side)).any(|q| {
                self.kind(q).is_none_or(|k| k.climb || k.water || k.lava || k.built && k.name != "torch") || is_planned(q) && self.is_solid(q)
            })
        };
        let will_do = |p: Pos| {
            around.contains(p)
                && props.get(&p).copied().unwrap_or(true)
                && self.stands_free(p)
                && !is_planned(p)
                && !self.is_skipped(p)
                && !is_let_be(p)
                && !stairs.iter().any(|s| s.area().contains(p))
                && !kept.iter().any(|b| b.contains(p))
                && !others.iter().any(|&o| distance(o, middle(p)) < CLEAR_OF)
        };
        // Bare rock is everywhere, and what's dug out of it is what gets put down.
        let wanted = |name: &str| is_filler(name) && !matches!(name, "stone" | "deepslate");
        let found = self.world.borrow().find_where(|k| wanted(k.name), will_do, self.position.get(), LOOKED_AT);
        let blocks = found.into_iter().map(|f| f.0);
        // Of ladders, those that are one too many, and those that nobody has used for long.
        let is_plans = |p: Pos| {
            let cell = pos(p.x - making.origin.x, p.y - making.origin.y, p.z - making.origin.z);
            making.plan.at(cell).is_some_and(|w| kind_of(w).climb)
        };
        let has_plans = |l: &Ladder| l.cells().any(is_plans);
        let all = self.climbs().to_vec();
        let mut extra = spare(all.clone(), has_plans);
        extra.extend(all.into_iter().filter(|l| share::is_unused(l.x, l.z) && !has_plans(l)));
        extra.sort_by_key(|l| (l.x, l.z, l.low));
        extra.dedup();
        let is_free = |l: &Ladder| {
            // What we put up on the way is ours, also where another plan goes. After a restart we don't know any more which
            // ones those are, and outside the building, or in another one, they may be somebody else's.
            let is_ours = |p: Pos| match props.get(&p) {
                Some(&may_go) => may_go && around.contains(p) && !self.is_skipped(p),
                None => site.area().contains(p) && !kept.iter().any(|b| b.contains(p)) && !self.is_skipped(p),
            };
            let is_on = |o: &Vec3| l.cells().any(|p| distance(*o, middle(p)) < CLEAR_OF);
            l.cells().all(is_ours) && !others.iter().any(is_on)
        };
        let ladders = extra.iter().filter(|l| is_free(l)).take(LADDERS).flat_map(|l| l.cells()).filter(|&p| !self.is_upper_frame(p));
        blocks.chain(ladders).collect()
    }
}

/// Nobody sets out for the stairs again while on the way to them.
struct OnTheWay<'a>(&'a Cell<i64>);

impl Drop for OnTheWay<'_> {
    fn drop(&mut self) {
        self.0.set(0);
    }
}

/// A way by the stairs: the height to leave them at, and the ticks it takes.
struct Ride {
    level: i32,
    cost: f64,
    is_only_way: bool,
}

/// The way from `f` to a goal by the stairs. None: it's quicker without them.
fn way_by(stairs: &Stairs, goal: &Goal, f: Pos, is_only_way: &dyn Fn(i32) -> bool) -> Option<Ride> {
    let (low, high) = (stairs.at[1], stairs.at[1] + stairs.high);
    let guess = |x: i32, y: i32, z: i32| (goal.guess)(pos(x, y, z));
    // The height of the goal is where the guess is lowest right over or under us.
    // Without a height of its own, one that's far off is likely out of the pit.
    let is_flat = (guess(f.x, low, f.z) - guess(f.x, high, f.z)).abs() < 1.0;
    let nearest = (low..=high + 8).min_by(|&a, &b| guess(f.x, a, f.z).total_cmp(&guess(f.x, b, f.z)).then((a - f.y).abs().cmp(&(b - f.y).abs())))?;
    let level = if is_flat && guess(f.x, f.y, f.z) > FAR_OFF { high } else { nearest };
    let climb = f64::from((level - f.y).abs());
    if (level - f.y).abs() < HIGH || f.y < low - HIGH {
        return None;
    }
    let c = stairs.area().middle();
    let there = f64::from(f.x - c.x).hypot(f64::from(f.z - c.z)) * STEP;
    let by_stairs = there + climb * ON_STAIRS + guess(c.x, level, c.z);
    let alone = guess(f.x, level, f.z) + climb * ON_OUR_OWN;
    if !guess(c.x, level, c.z).is_finite() {
        return None;
    }
    let is_only_way = is_only_way(level);
    (is_only_way || by_stairs < alone).then_some(Ride { level, cost: by_stairs, is_only_way })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::{goal_near, guess_to};

    #[test]
    fn the_stairs_are_for_big_differences_in_height_not_far_from_them() {
        let stairs = Stairs { at: [0, 0, 0], high: 60, doors: Vec::new(), done: true };
        let goal = |x, y| Goal { reached: goal_near(x, Some(y), 3, 1), guess: guess_to(x, Some(y), 3) };
        assert_eq!(way_by(&stairs, &goal(20, 40), pos(20, 4, 3), &|_| false).map(|w| w.level), Some(40), "up");
        assert_eq!(way_by(&stairs, &goal(20, 4), pos(20, 60, 3), &|_| false).map(|w| w.level), Some(4), "down");
        let anywhere = Goal { reached: goal_near(90, None, 3, 1), guess: guess_to(90, None, 3) };
        assert_eq!(way_by(&stairs, &anywhere, pos(20, 4, 3), &|_| false).map(|w| w.level), Some(60), "out for something");
        assert_eq!(way_by(&stairs, &goal(20, 8), pos(20, 4, 3), &|_| false).map(|w| w.level), None, "that's no height");
        assert_eq!(way_by(&stairs, &goal(300, 14), pos(300, 4, 3), &|_| false).map(|w| w.level), None, "too far off");
        assert_eq!(way_by(&stairs, &goal(300, 14), pos(300, 4, 3), &|_| true).map(|w| w.level), Some(14), "however far, when there's no other way");
    }
}
