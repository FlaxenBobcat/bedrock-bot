//! Getting around on a job, digging and building where that's quicker, and picking up what lies about.

use std::rc::Rc;
use std::time::Duration;

use rustc_hash::FxHashMap;

use super::Bot;
use super::hands::{REACH, opens};
use super::mover::{State, Trip};
use super::script::{Step, turn, until, wait};
use super::walk::{distance, feet_of, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::kind::kind_of;
use crate::game::physics::EYE;
use crate::game::world::{MIN_Y, World};
use crate::path::guess_to;
use crate::path::router::{Goal, STEP};
use crate::proto::{Pos, Vec3, pos, vec3};

/// How long to think about the way for a small errand.
const BRIEFLY: Duration = Duration::from_millis(60);
/// How long to think about the way to a spot about a building. It's close by, or there's none.
const NEARBY: Duration = Duration::from_millis(250);
/// How long to think about the way across somebody's home, where there may be only one.
const THOROUGHLY: Duration = Duration::from_millis(500);
/// Ticks that whoever is at a building with others would rather walk than put a block down.
const A_LAST_RESORT: f64 = 50.0;
/// How far a builder drops if there's no other way down from a roof. It costs a few points of health.
const OFF_A_ROOF: i32 = 7;

/// Whether we pick up what lies at `at` with our feet here: anything within a block of us, or half a block above or below.
pub(super) fn picks_up(feet: Vec3, at: Vec3) -> bool {
    (at.x - feet.x).abs() <= 1.3 && (at.z - feet.z).abs() <= 1.3 && (-0.6..=2.2).contains(&(at.y - feet.y))
}

/// How far apart two feet blocks are on the level.
pub fn apart(a: Pos, b: Pos) -> f64 {
    f64::from(a.x - b.x).hypot(f64::from(a.z - b.z))
}

impl Goal {
    /// Wherever `reached` says, which is somewhere around `p`.
    pub fn around(p: Pos, reached: impl Fn(Pos) -> bool + 'static) -> Goal {
        Goal { reached: Rc::new(reached), guess: guess_to(p.x, Some(p.y), p.z) }
    }

    /// Somewhere the eyes are within reach of a block.
    pub fn in_reach_of(p: Pos, reach: f64) -> Goal {
        Goal::around(p, move |f| distance(vec3(f.x.into(), f64::from(f.y) + EYE, f.z.into()), vec3(p.x.into(), p.y.into(), p.z.into())) <= reach)
    }

    /// Somewhere this far or less from a place, on the level, and about as high.
    pub fn near(p: Pos, range: f64, height: i32) -> Goal {
        Goal::around(p, move |f| apart(f, p) <= range && (f.y - p.y).abs() <= height)
    }

    /// As far away as this from a place.
    pub fn off(p: Pos, far: f64) -> Goal {
        Goal { reached: Rc::new(move |f| apart(f, p) >= far), guess: Rc::new(move |f| (far - apart(f, p)).max(0.0) * STEP) }
    }
}

/// So often, in ticks, we ask on the way whether we're still needed at the end of it.
const LOOKED_UP: i64 = 20;
/// Tries in a row that got us no nearer until we give up on a long way.
const IN_VAIN: u32 = 5;
/// After so many, whoever is walled in may break through what's built.
const WALLED_IN: u32 = 2;
/// The health we want to have left after a long fall.
const WELL_ENOUGH: f64 = 10.0;
/// Ticks we'd rather walk than break one block of it.
const BREAK_OUT: f64 = 300.0;
/// So many blocks nearer counts as getting on.
const NEARER: f64 = 8.0;

/// Counts the stops on a long way that weren't any nearer to its end than the ones before.
struct Vain {
    nearest: f64,
    stops: u32,
}

impl Vain {
    fn new(far: f64) -> Vain {
        Vain { nearest: far, stops: 0 }
    }

    /// We've stopped so far away. Returns how many stops in a row were in vain.
    fn stopped_at(&mut self, far: f64) -> u32 {
        if far <= self.nearest - NEARER {
            (self.nearest, self.stops) = (far, 0);
        } else {
            self.stops += 1;
        }
        self.stops
    }
}

/// Nothing that's finished is broken any more once this is dropped.
pub(super) struct Shut<'a>(&'a Bot);

impl Drop for Shut<'_> {
    fn drop(&mut self) {
        self.0.work.breaks.take();
    }
}

impl Bot {
    /// Goes to wherever the goal accepts. Returns whether it got there.
    pub async fn travel(self: &Rc<Self>, goal: Goal, tries: u32) -> bool {
        self.travel_with(goal, tries, |_| ()).await
    }

    /// Goes a long way. What stops us on it is mostly gone or behind us a little later, so we only give up after a few tries
    /// in a row that got us no nearer. Returns whether we got there.
    pub async fn travel_far(self: &Rc<Self>, goal: Goal, to: Pos) -> bool {
        self.travel_far_while(goal, to, &|| true).await
    }

    /// The same, but we turn round where we stop once we're no longer needed there.
    pub async fn travel_far_while(self: &Rc<Self>, goal: Goal, to: Pos, is_needed: &dyn Fn() -> bool) -> bool {
        let mut vain = Vain::new(apart(self.feet(), to));
        let _shut = Shut(self);
        let mut max_drop = 0;
        loop {
            if self.travel_with(goal.clone(), 8, |t| t.options.max_drop = t.options.max_drop.max(max_drop)).await {
                return true;
            }
            if !is_needed() {
                return false;
            }
            match vain.stopped_at(apart(self.feet(), to)) {
                0 => {
                    self.work.breaks.take();
                    max_drop = 0;
                }
                n if n >= IN_VAIN => return false,
                n => {
                    self.log(format!("There's no way on from here. Trying again another way ({n})"));
                    wait(40 * n).await;
                    // Out of a cave or a pit the way on is often over the top.
                    if !self.is_in_nether() {
                        self.go_up().await;
                    }
                    if n < WALLED_IN {
                        continue;
                    }
                    // Up on a block in the air there's only one way, and a fall costs a point of health for each block but three.
                    max_drop = (self.health.get() - WELL_ENOUGH) as i32 + 3;
                    // While others build, a room may be closed around us. The hole we make in it is built up again.
                    if self.work.opens.borrow().is_some() && self.is_in_building(self.feet()) {
                        self.log("I'm walled in here, so I break through");
                        self.may_break_out();
                    }
                }
            }
        }
    }

    fn may_break_out(&self) {
        let can_break = |_, state| (kind_of(state).solid && !opens(kind_of(state).name)).then_some(BREAK_OUT);
        self.work.breaks.replace(Some(Rc::new(can_break)));
    }

    /// Ways may go through what's built until the result is dropped, where they'd be much longer otherwise.
    pub(super) fn break_through(&self) -> Shut<'_> {
        self.may_break_out();
        Shut(self)
    }

    /// The same for a small errand: it isn't worth thinking about for long.
    pub async fn pop_over(self: &Rc<Self>, goal: Goal, tries: u32) -> bool {
        self.travel_with(goal, tries, |t| t.options.longest = BRIEFLY).await
    }

    /// The same for a spot about a building, and down from high up whichever way there is.
    pub async fn reach_spot(self: &Rc<Self>, goal: Goal) -> bool {
        // A longer way on foot leaves nothing behind that has to be cleared away.
        if self.is_building_wide() {
            if self.walk_there(goal.clone(), None).await || self.walk_there(goal.clone(), Some(OFF_A_ROOF)).await {
                return true;
            }
            let near = |t: &mut Trip| (t.options.longest, t.options.place_penalty) = (NEARBY, A_LAST_RESORT);
            if self.build_there(goal.clone(), 1, near).await {
                return true;
            }
            // Others may have closed a room around us. The hole we make in it is built up again.
            if !self.mover.is_shut_in() || self.work.breaks.borrow().is_some() || !self.is_in_building(self.feet()) {
                return false;
            }
            self.log("I'm walled in here, so I break through");
            let _shut = self.break_through();
            return self.build_there(goal, 1, near).await;
        }
        let near = |t: &mut Trip| t.options.longest = NEARBY;
        self.travel_with(goal.clone(), 1, near).await
            || self.travel_with(goal, 1, |t| (t.options.longest, t.options.max_drop) = (NEARBY, OFF_A_ROOF)).await
    }

    /// The same for one of several ways to do something: with others at work here we don't put anything up for it yet.
    pub(super) async fn spot_on_foot(self: &Rc<Self>, goal: Goal) -> bool {
        if self.is_building_wide() { self.walk_there(goal, None).await } else { self.reach_spot(goal).await }
    }

    /// A few steps on foot: no digging and no building, for where the ground is someone else's.
    pub async fn stroll(self: &Rc<Self>, goal: Goal) -> bool {
        let gently = |t: &mut Trip| {
            t.options.longest = BRIEFLY;
            t.options.dig = false;
            t.options.place_penalty = 1000.0;
        };
        self.travel_with(goal, 1, gently).await
    }

    /// On foot about somebody's home: nothing at all is dug or put down on the way.
    pub async fn tread(self: &Rc<Self>, goal: Goal) -> bool {
        let gently = |t: &mut Trip| {
            t.options.longest = THOROUGHLY;
            t.options.dig = false;
            t.build = false;
        };
        self.travel_with(goal, 1, gently).await
    }

    /// The same, but down into the water if need be.
    pub async fn dive(self: &Rc<Self>, goal: Goal) -> bool {
        self.travel_with(goal, 1, |t| t.options.dive = true).await
    }

    /// Whether we're at a building with others, who'd have to live with whatever we put up to get about.
    fn is_building_wide(&self) -> bool {
        self.work.opens.borrow().is_some() && self.work.plan.borrow().0.upgrade().is_some()
    }

    /// Goes to a goal by what's there already: floors, stairs, ladders, and what the others put up. Nothing if that doesn't
    /// lead all the way.
    pub(super) async fn walk_there(self: &Rc<Self>, goal: Goal, max_drop: Option<i32>) -> bool {
        let on_foot = |t: &mut Trip| {
            (t.build, t.whole) = (false, true);
            (t.options.longest, t.options.section) = (NEARBY, f64::INFINITY);
            t.options.max_drop = max_drop.unwrap_or(t.options.max_drop);
        };
        self.build_there(goal, 1, on_foot).await
    }

    pub(super) async fn travel_with(self: &Rc<Self>, goal: Goal, tries: u32, choose: impl Fn(&mut Trip)) -> bool {
        Box::pin(self.ride_stairs(&goal)).await;
        if self.is_building_wide() {
            let mut trip = Trip::new(goal.clone());
            choose(&mut trip);
            // On foot first, however far round it is.
            if trip.build && (trip.options.place_penalty < 1000.0) && self.walk_there(goal.clone(), Some(trip.options.max_drop)).await {
                return true;
            }
        }
        self.build_there(goal, tries, |t| {
            if self.is_building_wide() {
                t.options.place_penalty = A_LAST_RESORT;
            }
            choose(t);
        }).await
    }

    /// The same, but straight away with bridges and pillars where they help.
    async fn build_there(self: &Rc<Self>, goal: Goal, tries: u32, choose: impl Fn(&mut Trip)) -> bool {
        let mut left = tries;
        let mut has_pickaxe = self.pick_level() > 0;
        while left > 0 {
            left -= 1;
            let mut trip = Trip::new(goal.clone());
            trip.impatient = true;
            trip.options.place_penalty = 20.0;
            choose(&mut trip);
            trip.options.careful |= self.work.chores.is_careful();
            trip.options.land = self.work.gather.digs_out();
            if self.work.pens.is_gentle() || self.work.sentry.is_gentle() {
                (trip.options.dig, trip.build) = (false, false);
            }
            let (is_gentle, dig) = (!trip.build, trip.options.dig);
            self.mover.stop();
            self.mover.go(self, trip);
            let may_dig = !is_gentle && dig;
            let is_called_off = || self.work.turns_round.get() && self.tick.get() % LOOKED_UP == 0 && self.building_world().is_spare(&self.life.settings.username);
            while self.mover.is_going() && !(may_dig && has_pickaxe && self.pick_level() == 0) {
                if is_called_off() && self.on_ground() {
                    self.mover.stop();
                    return false;
                }
                turn(self.mover.step(self).unwrap_or_default()).await;
            }
            if self.mover.state() == State::Arrived {
                return true;
            }
            // The rest of the way through rock takes many times as long with bare hands.
            if self.mover.is_going() {
                self.mover.stop();
                has_pickaxe = matches!(Box::pin(self.make_from_bag("stone_pickaxe")).await, Ok(true));
                left += 1;
                continue;
            }
            // In a tree there may be no way on until we're down.
            if is_gentle || !self.climb_down().await {
                return false;
            }
        }
        false
    }

    /// Goes to a goal, but only to where our feet are dry. Returns whether it got there.
    pub async fn go_dry(self: &Rc<Self>, goal: Goal) -> bool {
        let (bot, reached) = (self.clone(), goal.reached);
        self.travel(Goal { reached: Rc::new(move |p| reached(p) && !bot.is_water(p)), guess: goal.guess }, 1).await
    }

    /// Goes to a goal, but only to where we stand on something, out of the water. Hanging on to a vine, digging takes five
    /// times as long. Returns whether it got there.
    pub async fn stand_firm(self: &Rc<Self>, goal: Goal, briefly: bool) -> bool {
        let (bot, reached) = (self.clone(), goal.reached);
        let is_firm = move |p: Pos| reached(p) && !bot.is_water(p) && bot.is_solid(pos(p.x, p.y - 1, p.z));
        let goal = Goal { reached: Rc::new(is_firm), guess: goal.guess };
        if briefly { self.pop_over(goal, 1).await } else { self.travel(goal, 1).await }
    }

    /// A few steps away from here, and out of the water if we're in it.
    pub async fn step_aside(self: &Rc<Self>) {
        let f = self.feet();
        if self.in_water() && self.go_dry(Goal::off(f, 1.0)).await {
            return;
        }
        let off = move |p: Pos| (p.x - f.x).abs() + (p.z - f.z).abs();
        let goal = Goal { reached: Rc::new(move |p| off(p) >= 3), guess: Rc::new(move |p| f64::from((3 - off(p)).max(0)) * STEP) };
        self.pop_over(goal, 1).await;
    }

    /// Up in a tree the planner sees nowhere to go: it won't stand on leaves. Takes out the block under us and drops, or
    /// steps off the edge if only the blocks beside us hold us up. Returns whether we got lower.
    async fn climb_down(self: &Rc<Self>) -> bool {
        let f = self.feet();
        let under = pos(f.x, f.y - 1, f.z);
        let is_leaf_beside = (-1..=1).any(|dx| (-1..=1).any(|dz| self.kind(pos(under.x + dx, under.y, under.z + dz)).is_some_and(|k| k.leaves)));
        let is_on_edge = is_leaf_beside && self.on_ground() && self.kind(under).is_some_and(|k| k.open && k.low == 0.0);
        let is_tree = self.kind(under).is_some_and(|k| k.leaves || k.name.ends_with("_log"));
        if !is_on_edge && (!is_tree || self.is_to_stay(under)) {
            return false;
        }
        let mut y = f.y - 2;
        while y > f.y - 12 && self.kind(pos(f.x, y, f.z)).is_some_and(|k| !k.bulk && !k.water) {
            y -= 1;
        }
        let deep = f64::from(f.y - 2 - y) > 2.0 + self.health.get() / 3.0;
        if deep || self.kind(pos(f.x, y, f.z)).is_none_or(|k| k.danger) {
            return false;
        }
        // Over its middle, or we'd catch on the blocks beside it.
        for _ in 0..15 {
            if flat(middle(f), self.position.get()) <= 0.15 {
                break;
            }
            turn(self.walk_to(f, f, None)).await;
        }
        if !is_on_edge && !self.dig(under).await {
            return false;
        }
        until(40, || self.on_ground() && self.feet().y < f.y).await
    }

    /// Digs towards someone until we're close, aiming again as they move.
    pub async fn catch_up(self: &Rc<Self>, whereabouts: &dyn Fn() -> Option<Vec3>) {
        let mut misses = 0;
        for _ in 0..40 {
            let Some(at) = whereabouts() else { return };
            let (p, f) = (feet_of(at), self.feet());
            if apart(f, p) <= 4.0 && (f.y - p.y).abs() <= 2 {
                return;
            }
            self.now("Digging a way through");
            if !self.travel(Goal::near(p, 3.0, 1), 2).await {
                // A slip on the way isn't the end of it: look again from here.
                misses += 1;
                if misses > 6 {
                    return;
                }
                wait(20).await;
            }
        }
    }

    /// Walks over nearby drops whose name will do.
    pub async fn collect(self: &Rc<Self>, wanted: &dyn Fn(&'static str) -> bool, range: f64) {
        self.collect_where(&|_, name| wanted(name), range).await;
    }

    /// The same, choosing by which entity it is as well.
    pub async fn collect_where(self: &Rc<Self>, wanted: &dyn Fn(u64, &'static str) -> bool, range: f64) {
        let t = self.tick.get();
        for _ in 0..24 {
            let me = self.position.get();
            let feet = vec3(me.x, me.y - EYE, me.z);
            let nearest = {
                let (entities, lost) = (self.entities.borrow(), self.work.lost.borrow());
                let around = entities.iter().filter(|(id, e)| {
                    e.item.as_ref().is_some_and(|i| wanted(**id, self.bag.name_of(i))) && lost.get(id).is_none_or(|&until| until <= t)
                });
                around.map(|(&id, e)| (id, e.pos, distance(e.pos, feet))).filter(|d| d.2 <= range).min_by(|a, b| a.2.total_cmp(&b.2))
            };
            let Some((id, at, _)) = nearest else { return };
            // It may still be falling: go to where it comes down.
            let mut p = pos(at.x.floor() as i32, (at.y + 0.1).floor() as i32, at.z.floor() as i32);
            let is_air = |p: Pos| self.kind(p).is_some_and(|k| !k.bulk && !k.water);
            let drop = (1..=12).take_while(|&d| is_air(pos(p.x, p.y - d, p.z))).count() as i32;
            p.y -= drop;
            let lands = vec3(at.x, at.y - f64::from(drop), at.z);
            let is_gone = || !self.entities.borrow().contains_key(&id);
            let miss = || {
                self.work.lost.borrow_mut().insert(id, t + 400);
            };
            let is_close = move |f: Pos| picks_up(vec3(f64::from(f.x) + 0.5, f.y.into(), f64::from(f.z) + 0.5), lands);
            let close_to = Goal::around(p, is_close);
            let is_there = picks_up(feet, lands) || if self.is_water(p) { self.dive(close_to).await } else { self.pop_over(close_to, 1).await };
            if !is_there {
                // Up on the leaves, as logs often are: take those away and it falls.
                let under = pos(p.x, p.y - 1, p.z);
                if self.kind(under).is_some_and(|k| k.leaves)
                    && !self.work.sentry.is_gentle()
                    && !self.is_in_building(under)
                    && self.distance_to(under) <= REACH
                    && self.dig(under).await
                {
                    wait(10).await;
                } else {
                    miss();
                }
                continue;
            }
            // Things lie about for half a second before they can be picked up.
            if until(14, is_gone).await {
                continue;
            }
            // Right onto it, then.
            self.pop_over(Goal::around(p, move |f| f.x == p.x && f.z == p.z && (f.y - p.y).abs() <= 1), 1).await;
            if !until(14, is_gone).await {
                miss();
            }
        }
    }

    /// Fetches what we dropped when we died. It vanishes after five minutes.
    pub async fn recover(self: &Rc<Self>, p: Pos) {
        self.now(format!("Going back for my things at {}, {}, {}", p.x, p.y, p.z));
        // About as high as where we fell, too: from the roof of a cave there's no way to what lies in it.
        if !self.travel(Goal::near(p, 3.0, 1), 3).await && !self.travel(Goal::near(p, 4.0, 4), 2).await {
            return;
        }
        // What we had may be more than one round of picking up can take, and may have drifted off or rolled down a slope.
        const SCATTERED: f64 = 18.0;
        const ROUNDS: usize = 10;
        for _ in 0..ROUNDS {
            self.collect(&|_| true, SCATTERED).await;
            let Some((id, at)) = self.dropped_near(p, SCATTERED) else { return };
            // There's something left that we couldn't stroll to, so we dig or climb our way there.
            self.work.lost.borrow_mut().remove(&id);
            if !self.travel(Goal::near(feet_of(vec3(at.x, at.y + EYE + 0.1, at.z)), 1.5, 1), 2).await {
                self.work.lost.borrow_mut().insert(id, self.tick.get() + 6000);
            }
        }
    }

    /// The nearest thing lying about within so many blocks of a place, unless we've given up on it for good.
    fn dropped_near(&self, p: Pos, range: f64) -> Option<(u64, Vec3)> {
        const GIVEN_UP: i64 = 1000;
        let (entities, lost, me) = (self.entities.borrow(), self.work.lost.borrow(), self.position.get());
        let is_open = |id: &u64| lost.get(id).is_none_or(|&until| until < self.tick.get() + GIVEN_UP);
        let around = entities.iter().filter(|(id, e)| e.item.is_some() && is_open(id) && distance(e.pos, middle(p)) <= range);
        around.min_by(|a, b| distance(a.1.pos, me).total_cmp(&distance(b.1.pos, me))).map(|(&id, e)| (id, e.pos))
    }

    /// Digs a staircase up to open sky, one that a player can walk up behind us.
    pub async fn surface(self: &Rc<Self>) -> Outcome {
        if self.is_in_nether() {
            return GiveUp::because("the Nether has a roof of bedrock and no surface. Tell me to go back to the Overworld");
        }
        self.now("Digging a way up to the surface");
        if !self.go_up().await {
            return GiveUp::because("I could not find a safe way up from here. Dig me a way, or ask again");
        }
        let f = self.feet();
        self.say(format!("The way up is open: it comes out at {}, {}, {}.", f.x, f.y, f.z));
        Ok(())
    }

    /// Up to open sky, digging a staircase if need be. Returns whether we got there.
    pub(super) async fn go_up(self: &Rc<Self>) -> bool {
        let tops: std::cell::RefCell<FxHashMap<(i32, i32), Option<i32>>> = Default::default();
        let bot = self.clone();
        // The height of the ground in a column. None: it's under water.
        let top = Rc::new(move |x: i32, z: i32| *tops.borrow_mut().entry((x, z)).or_insert_with(|| ground_at(&bot.world.borrow(), x, z)));
        let (there, above) = (top.clone(), top);
        let goal = Goal {
            reached: Rc::new(move |p| there(p.x, p.z).is_some_and(|y| p.y > y)),
            guess: Rc::new(move |p| f64::from((above(p.x, p.z).unwrap_or(90) + 1 - p.y).max(0)) * STEP * 1.5),
        };
        self.travel(goal, 3).await
    }

    /// Keeps away from someone for a while, so that we don't pick up what's theirs.
    pub async fn stand_back(self: &Rc<Self>, whereabouts: &dyn Fn() -> Option<Vec3>, ticks: i64) {
        let end = self.tick.get() + ticks;
        self.leave_items.set(end);
        if let Some(p) = whereabouts() {
            self.travel(Goal::off(feet_of(p), 6.0), 1).await;
        }
        let _patient = self.work.watch.patiently();
        while self.tick.get() < end {
            turn(Step::default()).await;
        }
    }
}

pub(super) fn ground_at(world: &World, x: i32, z: i32) -> Option<i32> {
    for y in (MIN_Y + 4..=200).rev() {
        let Some(k) = world.kind(x, y, z) else { continue };
        if k.water || k.lava {
            return None;
        }
        if k.bulk && !k.leaves && !k.name.ends_with("_log") {
            return Some(y);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stops_that_get_us_no_nearer_are_in_vain() {
        let mut vain = Vain::new(400.0);
        assert_eq!([395.0, 393.0].map(|far| vain.stopped_at(far)), [1, 2]);
        assert_eq!(vain.stopped_at(300.0), 0, "that got us on");
        assert_eq!([299.0, 320.0, 293.0].map(|far| vain.stopped_at(far)), [1, 2, 3]);
        assert_eq!(vain.stopped_at(290.0), 0, "a little at a time counts too");
    }
}
