//! Where we've been told to be: walking to a place, staying with someone, guarding them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::Bot;
use super::entities::{LONG_AGO, Player};
use super::life::End;
use super::mover::{State, Trip};
use super::script::Step;
use super::seek::Search;
use super::walk::{distance, feet_of, flat, middle};
use crate::path::router::{Goal, STEP, step_into};
use crate::path::{goal_near, guess_to};
use crate::proto::{Pos, Vec3, pos};

/// On the level, how near a place counts as there.
const ARRIVED: f64 = 0.6;
/// How close to stay to someone.
const FOLLOW_DISTANCE: f64 = 2.0;
/// This near the end of the way to whoever we follow, we look twice as often where they are by now.
const NEAR_END: f64 = 6.0;
/// Bots with the same person stand in a ring this wide around them.
const RING: f64 = 2.8;
/// Gives up on getting somewhere after dying on the way more often than this.
const MOST_DEATHS: u32 = 3;

/// Where to go.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub x: f64,
    /// The height of the feet, if it was given.
    pub y: Option<i32>,
    pub z: f64,
    pub label: String,
    /// It's where someone stands: next to them will do.
    pub is_someone: bool,
    /// We've taken the last step, into the very place.
    stepping_in: bool,
}

impl Target {
    pub fn place(x: f64, y: Option<i32>, z: f64, label: impl Into<String>) -> Target {
        Target { x, y, z, label: label.into(), is_someone: false, stepping_in: false }
    }

    /// A block to stand next to.
    pub fn next_to(at: Pos, label: impl Into<String>) -> Target {
        Target { is_someone: true, ..Target::place(f64::from(at.x) + 0.5, Some(at.y), f64::from(at.z) + 0.5, label) }
    }

    pub fn beside(p: &Player) -> Target {
        let f = feet_of(p.pos);
        Target { is_someone: true, ..Target::place(f64::from(f.x) + 0.5, Some(f.y), f64::from(f.z) + 0.5, p.name.clone()) }
    }

    fn column(&self) -> (i32, i32) {
        (self.x.floor() as i32, self.z.floor() as i32)
    }
}

/// The orders themselves, without how far we've got.
#[derive(Clone, Debug, Default)]
pub struct Plans {
    pub target: Option<Target>,
    pub following: Option<String>,
    pub ward: Option<String>,
    /// Who we're showing the way to the target.
    pub leading: Option<String>,
}

#[derive(Default)]
pub struct Course {
    plans: RefCell<Plans>,
    /// Trips that came to nothing.
    misses: Cell<u32>,
    /// Close enough to whom we follow, so stay put until they've moved off a bit.
    settled: Cell<bool>,
    /// Where whoever we follow last was on the move, and when.
    moved: Cell<(Vec3, i64)>,
    /// Out of someone's way: the spot we're moving to, and until when.
    spot: Cell<Option<(Pos, i64)>>,
    planned: Cell<i64>,
    /// The order the target came with, and how often we've died on the way.
    pub(super) order: Cell<u64>,
    deaths: Cell<u32>,
    /// When we last said that there's no way.
    stuck: Cell<Option<i64>>,
    /// Showing someone the way: since when, since when we've stood waiting, and when we last said so.
    pub(super) led_since: Cell<i64>,
    pub(super) waiting: Cell<Option<i64>>,
    pub(super) said_wait: Cell<i64>,
    /// The way whoever we follow was going, and the search for them once they're out of sight.
    pub(super) heading: Cell<(f64, f64)>,
    pub(super) search: Cell<Option<Search>>,
}

impl Course {
    pub fn plans(&self) -> Plans {
        self.plans.borrow().clone()
    }

    pub fn following(&self) -> Option<String> {
        self.plans.borrow().following.clone()
    }

    pub fn target(&self) -> Option<Target> {
        self.plans.borrow().target.clone()
    }

    pub fn ward(&self) -> Option<String> {
        self.plans.borrow().ward.clone()
    }

    pub fn leading(&self) -> Option<String> {
        self.plans.borrow().leading.clone()
    }

    /// Shows someone the way to wherever we're walking.
    pub(super) fn lead(&self, name: String, tick: i64) {
        self.plans.borrow_mut().leading = Some(name);
        self.led_since.set(tick);
        self.waiting.set(None);
        self.said_wait.set(LONG_AGO);
    }

    /// Walks there next, whatever else the plans say.
    pub(super) fn head_for(&self, target: Target, tick: i64) {
        self.plans.borrow_mut().target = Some(target);
        self.planned.set(tick);
        self.misses.set(0);
    }

    pub(super) fn drop_target(&self) {
        self.plans.borrow_mut().target = None;
    }

    pub fn is_idle(&self) -> bool {
        let p = self.plans.borrow();
        p.target.is_none() && p.following.is_none()
    }
}

impl Bot {
    // ---- Orders ----

    pub fn go_to(&self, target: Target) {
        self.stop_job();
        self.work.watch.reset();
        self.log(format!("Walking to {} ({:.1}, {}, {:.1})", target.label, target.x, target.y.map_or("?".into(), |y| y.to_string()), target.z));
        *self.course.plans.borrow_mut() = Plans { target: Some(target), ..Default::default() };
        self.course.misses.set(0);
        self.course.order.set(self.life.order());
        self.course.deaths.set(0);
        self.set_out();
    }

    /// After dying we set out again, unless it keeps happening.
    pub(super) fn died_on_the_way(&self) {
        let deaths = self.course.deaths.get() + 1;
        self.course.deaths.set(deaths);
        if deaths > MOST_DEATHS && self.course.following().is_none() && self.course.target().is_some() {
            self.life.conclude(
                self.course.order.get(),
                End::Failed(format!("I died {deaths} times on the way. Clear the monsters, or take me another way.")),
            );
            self.stop_walking("I keep dying on the way");
        }
    }

    /// In the last minute we said that there's no way.
    pub fn is_stuck(&self) -> bool {
        self.course.stuck.get().is_some_and(|at| self.tick.get() - at < 1200)
    }

    pub fn follow(&self, name: String) {
        let mut plans = self.course.plans.borrow_mut();
        plans.target = None;
        plans.leading = None;
        plans.following = Some(name);
        drop(plans);
        self.mover.stop();
        self.course.misses.set(0);
        self.course.settled.set(false);
        self.course.search.set(None);
    }

    pub fn stop_walking(&self, reason: &str) {
        if self.course.is_idle() {
            return;
        }
        self.log(format!("Stopped walking: {reason}"));
        let mut plans = self.course.plans.borrow_mut();
        plans.target = None;
        plans.following = None;
        plans.leading = None;
        drop(plans);
        self.mover.stop();
    }

    /// Neither walks anywhere nor guards anyone any longer.
    pub fn stand_down(&self, reason: &str) {
        self.course.plans.borrow_mut().ward = None;
        self.stop_walking(reason);
    }

    /// Stays with someone and fights off whatever comes near them. Gears up first with nothing to fight with.
    pub fn guard(self: &Rc<Self>, name: String) {
        self.course.plans.borrow_mut().ward = Some(name);
        self.take_up_guard();
    }

    pub fn take_up_guard(self: &Rc<Self>) {
        let Some(ward) = self.course.ward() else { return };
        if self.has_at_least("iron", "sword") && self.has_at_least("iron", "chestplate") {
            return self.stand_guard();
        }
        self.start_job(format!("gearing up to guard {ward}"), true, |bot| async move {
            if let Err(why) = bot.gear("iron").await {
                bot.say(format!("I couldn't get all the gear I wanted: {why}. I'll stand guard as I am."));
            }
            bot.stand_guard();
            Ok(())
        });
    }

    /// Takes up earlier plans. Not `now`: later, when a job is done.
    pub fn pick_up(self: &Rc<Self>, plans: Plans, now: bool) {
        let is_guard = plans.ward.is_some();
        *self.course.plans.borrow_mut() = plans;
        self.course.order.set(self.life.order());
        match now {
            true if is_guard => self.take_up_guard(),
            true => self.set_out(),
            false => {}
        }
    }

    fn stand_guard(&self) {
        if let Some(ward) = self.course.ward() {
            self.log(format!("On guard by {ward}"));
            self.follow(ward);
        }
    }

    /// Where the player we're guarding is, once we're at our post.
    pub fn ward_at(&self) -> Option<Vec3> {
        let plans = self.course.plans.borrow();
        let ward = plans.ward.as_ref().filter(|w| plans.following.as_ref() == Some(w))?;
        self.find_player(ward).map(|p| p.pos)
    }

    /// Nobody needs us, so we're free to see to our own needs.
    pub fn is_free(&self) -> bool {
        self.course.is_idle() && self.course.ward().is_none()
    }

    // ---- Walking ----

    /// Looks for a way to the target, and walks on along the old one meanwhile. On a trip like this buildings are left
    /// alone, and a longer way is better than digging.
    pub fn set_out(&self) {
        let Some(t) = self.course.target() else { return };
        let (x, z) = t.column();
        // Something may be in the way at the very spot: next to it will do. Also when we don't know how high it is, and
        // `step_in` does the rest.
        let is_full =
            t.y.is_none_or(|y| self.kind(pos(x, y, z)).is_some_and(|k| !k.open && !k.climb && k.low == 0.0 && !k.water && k.door.is_none()));
        let goal = Goal { reached: goal_near(x, t.y, z, (t.is_someone || is_full).into()), guess: guess_to(x, t.y, z) };
        let mut trip = Trip::new(goal);
        trip.near = 2.2 * STEP;
        trip.options.careful = true;
        trip.options.dig_penalty = 12.0;
        trip.options.place_penalty = 12.0;
        trip.options.longest = Duration::from_millis(400);
        self.mover.go(self, trip);
    }

    pub(super) fn is_at(&self, t: &Target) -> bool {
        let f = self.feet();
        if t.y.is_some_and(|y| (f.y - y).abs() > 1) {
            return false;
        }
        let ((x, z), me) = (t.column(), self.position.get());
        if t.is_someone { (f.x - x).abs() <= 1 && (f.z - z).abs() <= 1 } else { (t.x - me.x).hypot(t.z - me.z) <= ARRIVED }
    }

    /// Next to a place that was given without a height: goes on into it if one plain step gets us there.
    fn step_in(&self, t: &Target) -> bool {
        if t.y.is_some() || t.is_someone || t.stepping_in {
            return false;
        }
        let (f, (x, z)) = (self.footing(), t.column());
        let Some(step) = step_into(&self.world.borrow(), &self.life.own.borrow(), f, x, z) else { return false };
        if let Some(target) = &mut self.course.plans.borrow_mut().target {
            target.stepping_in = true;
        }
        self.mover.take(self, f, vec![step], None);
        true
    }

    fn arrive(&self, t: &Target) {
        let arrived = if self.course.leading().is_some() { "Here we are:" } else { "Arrived at" };
        self.say(format!("{arrived} {}.", t.label));
        self.life.talk.stopped.replace(format!("I arrived at {}.", t.label));
        self.life.conclude(self.course.order.get(), End::Done("Arrived.".into()));
        self.stop_walking("arrived");
    }

    /// This tick's step to the target.
    pub fn walk_step(self: &Rc<Self>) -> Option<Step> {
        let t = self.course.target()?;
        if let Some(wait) = self.wait_for_them(&t) {
            return Some(wait);
        }
        let is_following = self.course.following().is_some();
        if !self.is_mid_jump() && self.is_at(&t) {
            if !is_following {
                self.arrive(&t);
            }
            return None;
        }
        if !is_following
            && !self.is_working()
            && let Some(step) = self.watch_walk()
        {
            return Some(step);
        }
        if self.mover.state() == State::Idle {
            self.set_out();
        }
        let step = self.mover.step(self);
        let state = self.mover.state();
        if state == State::Going {
            return step;
        }
        if is_following {
            // Look at where they are by now.
            if state == State::Failed {
                self.course.misses.set(self.course.misses.get() + 1);
                if self.course.misses.get() == 3 {
                    self.course.stuck.set(Some(self.tick.get()));
                    self.say(format!("I can't find a way to you, {}. Come closer or clear a way, and I'll keep trying.", t.label));
                }
            }
            self.mover.stop();
            self.course.plans.borrow_mut().target = None;
        } else if state == State::Arrived || t.stepping_in {
            if !self.step_in(&t) {
                self.arrive(&t);
            }
        } else if state == State::Failed {
            self.give_up_walk(None);
        }
        None
    }

    /// Stops trying to get where we were told to go, and says where we are. `why`: more than that there's no way.
    pub(super) fn give_up_walk(&self, why: Option<&str>) {
        let Some(t) = self.course.target() else { return };
        let p = self.position.get();
        self.course.stuck.set(Some(self.tick.get()));
        let why = why.map_or_else(
            || format!("and can't find a way to {}. Clear one, or send me somewhere else.", t.label),
            |why| format!("on the way to {}: {why}.", t.label),
        );
        self.say(format!("I'm stuck at {:.1}, {:.1}, {:.1} {why}", p.x, p.y, p.z));
        self.life.conclude(self.course.order.get(), End::Failed(self.life.last_reply.borrow().clone()));
        self.stop_walking("stuck");
    }

    // ---- Staying with someone ----

    /// This tick's step after whoever we follow.
    pub fn follow_step(self: &Rc<Self>) -> Option<Step> {
        let p = self.find_player(&self.course.following()?)?;
        if !p.gone {
            self.course.search.set(None);
        } else if let Some(step) = self.seek(&p) {
            return step;
        }
        let course = &self.course;
        let place = self.place_in_ring(&p);
        let want = place.clone().unwrap_or_else(|| Target::beside(&p));
        let me = self.position.get();
        let was_settled = course.settled.get();
        let was = course.moved.get().0;
        if flat(p.pos, was) > 0.5 {
            course.moved.set((p.pos, self.tick.get()));
            let (dx, dz, far) = (p.pos.x - was.x, p.pos.z - was.z, flat(p.pos, was));
            // A jump of many blocks is no walking.
            course.heading.set(if far < 8.0 { (dx / far, dz / far) } else { (0.0, 0.0) });
        }
        // They get a longer lead while they walk, so that we don't stop and start all the way.
        let lead = if self.tick.get() - course.moved.get().1 < 20 { 2.0 } else { 1.0 };
        let (off, near) = match &place {
            Some(place) => ((place.x - me.x).hypot(place.z - me.z), if was_settled { 1.8 } else { 0.5 }),
            None => (flat(p.pos, me), if was_settled { FOLLOW_DISTANCE + lead } else { FOLLOW_DISTANCE }),
        };
        // Close enough, and as high as they are. But finish a jump first, rather than letting go over the gap.
        if !self.is_mid_jump() && off <= near && want.y.is_none_or(|y| (self.feet().y - y).abs() <= 1) {
            course.settled.set(true);
            course.misses.set(0);
            if course.plans.borrow_mut().target.take().is_some() {
                self.mover.stop();
            }
            return if place.is_some() { None } else { self.make_room_for(&p) };
        }
        course.settled.set(false);
        // A new route if we have none. If they've moved, every second, twice as often near the end of it, and at once
        // at its end, so that we don't stand there until the second is over. Never in mid-jump: from over the gap it
        // would steer us into it.
        let old = course.target();
        let wait = match &old {
            Some(t) if self.is_at(t) => 2,
            Some(t) if (t.x - me.x).hypot(t.z - me.z) < NEAR_END => 10,
            _ => 20,
        };
        let has_moved = old.as_ref().is_none_or(|t| (want.x - t.x).abs() > 1.0 || (want.z - t.z).abs() > 1.0 || want.y != t.y);
        if old.is_none() || has_moved && self.tick.get() - course.planned.get() >= wait && !self.is_mid_jump() {
            course.plans.borrow_mut().target = Some(want);
            course.planned.set(self.tick.get());
            self.set_out();
        }
        self.walk_step()
    }

    /// The players in view, but not those who are far above or below.
    pub(super) fn company(&self, high: f64) -> Vec<Player> {
        let y = self.position.get().y;
        self.players.borrow().iter().filter(|p| !p.gone && (p.pos.y - y).abs() < high).cloned().collect()
    }

    /// Too close to somebody: moves to the freest spot nearby, so bots don't pile up on each other or on the player
    /// they're with.
    fn make_room_for(&self, leader: &Player) -> Option<Step> {
        let (tick, me) = (self.tick.get(), self.position.get());
        let is_done = |(spot, until): (Pos, i64)| tick > until || flat(middle(spot), me) < 0.3;
        let spot = self.course.spot.get().filter(|&s| !is_done(s));
        self.course.spot.set(spot);
        let f = self.feet();
        if let Some((spot, _)) = spot {
            return Some(self.walk_to(spot, f, None));
        }
        // Bots look at different moments, so that two don't dodge the same way together.
        let phase = self.life.settings.username.bytes().fold(0i64, |t, c| (t * 7 + i64::from(c)) % 20);
        if !self.on_ground() || (tick + phase) % 20 != 0 {
            return None;
        }
        let others = self.company(2.0);
        let room = |x: f64, z: f64| others.iter().map(|p| (p.pos.x - x).hypot(p.pos.z - z)).fold(3.0, f64::min);
        let here = room(me.x, me.z);
        if here >= 1.8 {
            return None;
        }
        let world = self.world.borrow();
        let mut best: Option<(Pos, f64)> = None;
        for dx in -3..=3i32 {
            for dz in -3..=3i32 {
                // Level ground all the way there.
                let n = dx.abs().max(dz.abs()) * 2;
                let along = |d: i32, i: i32| (f64::from(d * i) / f64::from(n)).round() as i32;
                if n == 0 || !(1..=n).all(|i| world.stand(f.x + along(dx, i), f.y, f.z + along(dz, i))) {
                    continue;
                }
                let at = pos(f.x + dx, f.y, f.z + dz);
                let c = middle(at);
                // Not so far from them that we'd have to come back.
                if flat(leader.pos, c) > FOLLOW_DISTANCE + 0.7 {
                    continue;
                }
                // A little chance in it, so that two bots don't keep choosing the same spot.
                let score = room(c.x, c.z) + rand::random::<f64>() * 0.4;
                if best.is_none_or(|b| score > b.1) {
                    best = Some((at, score));
                }
            }
        }
        if let Some((at, score)) = best
            && score > here + 0.4
        {
            self.course.spot.set(Some((at, tick + 30)));
        }
        None
    }

    /// The bots around someone, ourselves included, sorted by name: every one of them gets the same list.
    pub fn team_around(&self, at: Vec3, range: f64) -> Vec<(String, Vec3)> {
        let me = self.life.player();
        let friends = self.players.borrow();
        let friends = friends.iter().filter(|p| !p.gone && *p.name != *me && flat(p.pos, at) < range && self.life.friends.include(&p.name));
        let mut team: Vec<(String, Vec3)> = friends.map(|p| (p.name.clone(), p.pos)).collect();
        team.push((me.to_string(), self.position.get()));
        team.sort_by(|a, b| a.0.cmp(&b.0));
        team
    }

    /// Our own spot in a ring around someone when other bots are with them too, not counting them. Every bot goes
    /// through the same names in the same order, each taking the free block nearest to its place in the ring, so no two
    /// pick the same one.
    fn place_in_ring(&self, p: &Player) -> Option<Target> {
        let mut team = self.team_around(p.pos, 16.0);
        team.retain(|(name, _)| *name != p.name);
        if team.len() < 2 || distance(p.pos, self.position.get()) > 16.0 {
            return None;
        }
        let f = feet_of(p.pos);
        let world = self.world.borrow();
        let mut free: Vec<Pos> = Vec::new();
        for dx in -5..=5 {
            for dz in -5..=5 {
                let (x, z) = (f.x + dx, f.z + dz);
                let away = flat(middle(pos(x, f.y, z)), p.pos);
                if !(1.5..=5.0).contains(&away) {
                    continue;
                }
                free.extend([0, 1, -1, 2, -2].iter().find(|&&dy| world.stand(x, f.y + dy, z)).map(|dy| pos(x, f.y + dy, z)));
            }
        }
        for (i, (name, _)) in team.iter().enumerate() {
            let angle = i as f64 / team.len() as f64 * std::f64::consts::TAU + std::f64::consts::FRAC_PI_4;
            let ideal = Vec3 { x: p.pos.x + angle.cos() * RING, y: p.pos.y, z: p.pos.z + angle.sin() * RING };
            let best = *free.iter().min_by(|a, b| flat(middle(**a), ideal).total_cmp(&flat(middle(**b), ideal)))?;
            if **name == *self.life.player() {
                return Some(Target::place(f64::from(best.x) + 0.5, Some(best.y), f64::from(best.z) + 0.5, p.name.clone()));
            }
            free.retain(|c| flat(middle(*c), middle(best)) >= 1.9);
        }
        None
    }
}
