//! Takes the bot along a route from `path::router`, one tick at a time: walking, jumping, digging, bridging,
//! pillaring, climbing. It keeps planning while it walks, so long trips are done in sections without stopping, and it
//! looks again as soon as the world no longer matches the route.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::hands::REACH;
use super::script::{Look, Next, Script, Step, turn, wait};
use super::walk::{WALK_SPEED, flat, heading, middle, to_edge};
use crate::game::kind::{Kind, boxes_at, kind_of};
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::path::ladders::{Ladder, ladders};
use crate::path::router::{Goal, Move, Options, Place, Route, RouteStep, STEP, Search, Turn, can_dig, is_risky, lands_well};
use crate::proto::{Pos, Vec3, pos, vec3};

/// How near a route point's centre counts as there.
const REACHED: f64 = 0.3;
/// How far from the middle of a ladder's block we go down it, away from the wall.
const CLEAR_OF_IT: f64 = 0.12;
/// The longest a jump out of a tub takes, in ticks.
const HOP: u32 = 20;
/// A step that has got this dear by failing again and again isn't tried any more.
const HOPELESS: f64 = 1000.0;
/// So many ticks after we last failed at a step, we still keep clear of it.
const REMEMBERED: i64 = 1200;
/// How long to think in one tick, while walking and while standing. Other bots share the thread, so not for long.
const WHILE_WALKING: Duration = Duration::from_micros(1500);
const WHILE_STANDING: Duration = Duration::from_micros(2500);

fn is_plain(kind: Move) -> bool {
    matches!(kind, Move::Walk | Move::Up | Move::Drop)
}

/// Where to look on a trip.
pub type Facing = Rc<dyn Fn(&Bot) -> Option<Look>>;

/// Where to go and how.
#[derive(Clone)]
pub struct Trip {
    pub goal: Goal,
    pub options: Options,
    /// How close, in ticks, is good enough if there's no way there.
    pub near: f64,
    /// Whether we may put blocks down.
    pub build: bool,
    /// Only all the way there or not at all.
    pub whole: bool,
    /// The steps were worked out by someone else: don't look for another way if they turn out to be impossible.
    fixed: bool,
    /// Don't wait long for a way to open up when there's none.
    pub impatient: bool,
    /// Where to look on the way, if not ahead.
    pub look: Option<Facing>,
}

impl Trip {
    pub fn new(goal: Goal) -> Trip {
        let options = Options { dig: true, section: 60.0 * STEP, ..Default::default() };
        Trip { goal, options, near: 0.0, build: true, whole: false, fixed: false, impatient: false, look: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Going,
    Arrived,
    Failed,
}

/// A search under way.
struct Planning {
    search: Search,
    /// The step of the present route that the new one goes on from. None: from where we stand.
    joint: Option<usize>,
    start: Pos,
}

/// Why a route has to change.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    WorldChanged,
    Other(&'static str),
}

pub struct Mover {
    state: Cell<State>,
    trip: RefCell<Option<Rc<Trip>>>,
    path: RefCell<Vec<RouteStep>>,
    start: Cell<Pos>,
    index: Cell<usize>,
    planning: RefCell<Option<Planning>>,
    run: RefCell<Option<Script<()>>>,
    leaping: Cell<bool>,
    last_tick: Cell<i64>,
    /// The present route only goes part of the way.
    partial: Cell<bool>,
    /// How many steps ahead of us the next search starts.
    ahead: Cell<usize>,
    /// Tries that came to nothing, and changes of the world, on this trip.
    misses: Cell<u32>,
    changes: Cell<u32>,
    nearest: Cell<f64>,
    rest: Cell<u32>,
    /// We're shut in with water, so on this trip we dig beside it too.
    flood: Cell<bool>,
    /// Somebody else is at the ladder here and gets nowhere, so we go some other way.
    is_held_up: Cell<bool>,
    bad: RefCell<FxHashMap<Pos, f64>>,
    /// Whether there was next to nowhere to go when we last looked for a way.
    shut_in: Cell<bool>,
    /// When we last failed at one.
    failed_at: Cell<i64>,
    avoid: RefCell<Vec<Pos>>,
    /// The door we've opened, and whether it's open now.
    opened: Cell<Option<(Pos, bool)>>,
    slowest: Cell<Duration>,
}

impl Default for Mover {
    fn default() -> Self {
        Mover {
            state: Cell::new(State::Idle),
            trip: RefCell::default(),
            path: RefCell::default(),
            start: Cell::default(),
            index: Cell::default(),
            planning: RefCell::default(),
            run: RefCell::default(),
            leaping: Cell::default(),
            last_tick: Cell::new(-1000),
            partial: Cell::default(),
            ahead: Cell::new(2),
            misses: Cell::default(),
            changes: Cell::default(),
            nearest: Cell::new(f64::INFINITY),
            rest: Cell::default(),
            flood: Cell::default(),
            is_held_up: Cell::default(),
            bad: RefCell::default(),
            shut_in: Cell::default(),
            failed_at: Cell::new(i64::MIN / 2),
            avoid: RefCell::default(),
            opened: Cell::default(),
            slowest: Cell::default(),
        }
    }
}

impl Mover {
    pub fn state(&self) -> State {
        self.state.get()
    }

    pub fn is_going(&self) -> bool {
        self.state.get() == State::Going
    }

    fn clear(&self) {
        self.trip.take();
        self.path.borrow_mut().clear();
        self.index.set(0);
        self.planning.take();
        self.run.take();
        self.leaping.set(false);
    }

    pub fn stop(&self) {
        self.finish(State::Idle);
    }

    fn finish(&self, state: State) {
        self.clear();
        self.state.set(state);
    }

    /// Heads for the goal of a trip. While already under way it keeps walking until the new route is ready.
    pub fn go(&self, bot: &Bot, mut trip: Trip) {
        trip.options.keep = bot.kept();
        trip.options.opens = bot.work.opens.borrow().clone();
        // A way on foot is one that leaves everything as it is.
        trip.options.breaks = if trip.whole { None } else { bot.work.breaks.borrow().clone() };
        trip.options.wary = true;
        trip.options.stairs = bot.shared_stairs();
        trip.options.loose = bot.left_by_bots();
        let tick = bot.tick.get();
        let moving = self.is_going() && tick - self.last_tick.get() < 5;
        if !moving {
            self.clear();
        }
        self.trip.replace(Some(Rc::new(trip)));
        self.state.set(State::Going);
        self.planning.take();
        self.misses.set(0);
        self.changes.set(0);
        // The next trip often leads past the same spot, and it's no use trying that all over again.
        if tick - self.failed_at.get() > REMEMBERED {
            self.bad.borrow_mut().clear();
        }
        self.avoid.borrow_mut().clear();
        self.nearest.set(f64::INFINITY);
        self.rest.set(0);
        self.flood.set(false);
        self.is_held_up.set(false);
        self.last_tick.set(tick);
        self.partial.set(false);
        self.plan(bot, moving, false);
    }

    /// Follows steps worked out by someone else.
    pub fn take(&self, bot: &Bot, start: Pos, steps: Vec<RouteStep>, look: Option<Facing>) {
        let end = steps.last().map_or(start, |s| s.at);
        self.clear();
        let goal = Goal { reached: Rc::new(move |p| p == end), guess: Rc::new(|_| 0.0) };
        let options = Options { dig: false, ..Default::default() };
        self.trip.replace(Some(Rc::new(Trip { goal, options, near: 0.0, build: true, whole: false, fixed: true, impatient: false, look })));
        self.state.set(State::Going);
        self.misses.set(0);
        self.changes.set(0);
        self.last_tick.set(bot.tick.get());
        self.partial.set(false);
        self.path.replace(steps);
        self.start.set(start);
    }

    /// Partway through a jump over a gap.
    pub fn is_jumping(&self, tick: i64) -> bool {
        self.is_going() && self.leaping.get() && tick - self.last_tick.get() < 5
    }

    /// On a jump over a gap or the run-up to one.
    pub fn is_leaping(&self) -> bool {
        self.is_going() && self.current().is_some_and(|s| s.kind == Move::Gap)
    }

    /// The step we're on, for whoever is curious.
    pub fn current(&self) -> Option<RouteStep> {
        self.path.borrow().get(self.index.get()).cloned()
    }

    fn trip(&self) -> Rc<Trip> {
        self.trip.borrow().clone().expect("there's a trip while we're going")
    }

    /// What may be dug on this trip.
    fn digging_options(&self) -> Options {
        Options { flood: self.flood.get(), ..self.trip().options.clone() }
    }

    fn on_the_way(&self) -> bool {
        self.index.get() < self.path.borrow().len()
    }

    /// Starts looking for a route: from a little further along the one we're on, or from its end, or from where we are.
    fn plan(&self, bot: &Bot, moving: bool, from_end: bool) {
        let trip = self.trip();
        let mut joint = None;
        let start = if moving && self.on_the_way() {
            let path = self.path.borrow();
            let last = path.len() - 1;
            let ahead = (self.index.get() + self.ahead.get()..path.len()).find(|&i| is_plain(path[i].kind));
            let at = if from_end { last } else { ahead.unwrap_or(last) };
            joint = Some(at);
            path[at].at
        } else {
            self.path.borrow_mut().clear();
            bot.footing()
        };
        let mut options = trip.options.clone();
        options.bad = self.bad.borrow().clone();
        options.bad.extend(bot.foul_air());
        options.avoid = self.avoid.borrow().clone();
        options.underfoot = bot.under_others();
        options.flood = self.flood.get();
        options.blocks = if trip.build { bot.spare_filler().saturating_sub(2).min(u16::MAX.into()) as u16 } else { 0 };
        // Only where the others can use them too, and somebody clears them away in the end.
        let ladders = if trip.build && options.opens.is_some() { bot.count("ladder") } else { 0 };
        // With no way found like that, anything goes.
        let is_choosy = self.misses.get() == 0;
        options.ladders = if is_choosy && self.is_held_up.get() && options.blocks > 0 { 0 } else { ladders.clamp(0, u16::MAX.into()) as u16 };
        options.frames = if trip.build { bot.count("scaffolding").clamp(0, u16::MAX.into()) as u16 } else { 0 };
        if options.ladders + options.frames > 0 && is_choosy {
            options.climbs = bot.climbs();
        }
        let search = Search::new(start, trip.goal.clone(), options, bot.dig_table());
        self.planning.replace(Some(Planning { search, joint, start }));
    }

    /// Goes on thinking between ticks while we stand waiting for a route, so that the wait is short without holding up
    /// any one tick. Returns whether there's more to think about.
    pub fn ponder(&self, bot: &Bot) -> bool {
        if self.is_going() && self.planning.borrow().is_some() && bot.tick.get() - self.last_tick.get() < 2 {
            self.think(bot, WHILE_WALKING);
        }
        self.planning.borrow().is_some()
    }

    fn think(&self, bot: &Bot, slice: Duration) {
        let began = Instant::now();
        let Some(mut planning) = self.planning.take() else { return };
        let result = planning.search.run(&bot.world.borrow(), &bot.life.own.borrow(), slice);
        self.slowest.set(self.slowest.get().max(began.elapsed()));
        let Turn::Done(found) = result else {
            self.planning.replace(Some(planning));
            return;
        };
        let Planning { search, joint, start } = planning;
        if joint.is_some_and(|j| j < self.index.get()) {
            // We walked past the joint meanwhile.
            self.ahead.set((self.ahead.get() * 2).min(12));
            return self.plan(bot, self.on_the_way(), false);
        }
        self.ahead.set(2);
        self.shut_in.set(joint.is_none() && found.is_none() && search.is_shut_in());
        bot.log(format!(
            "Route to{}: {} ({}, at most {:.1} ms a tick)",
            found.as_ref().and_then(|r| r.steps.last()).map_or(String::new(), |s| format!(" {},{},{}", s.at.x, s.at.y, s.at.z)),
            describe(found.as_ref()),
            search.stats(),
            self.slowest.get().as_secs_f64() * 1000.0
        ));
        if self.trip().whole && joint.is_none() && found.as_ref().is_none_or(|r| r.partial) {
            let is_there = (self.trip().goal.reached)(bot.footing());
            return self.finish(if is_there { State::Arrived } else { State::Failed });
        }
        let Some(found) = found else {
            if joint.is_some() {
                self.partial.set(false);
                return; // carry on to the end of this one
            }
            let (f, trip) = (bot.footing(), self.trip());
            if (trip.goal.reached)(f) || (trip.goal.guess)(f) <= trip.near {
                return self.finish(State::Arrived);
            }
            if trip.options.dig && !self.flood.get() && search.is_shut_in() && bot.in_water() {
                bot.log("Shut in by water: digging beside it");
                self.flood.set(true);
                return self.plan(bot, false, false);
            }
            self.miss(if trip.impatient { 5 } else { 1 });
            self.rest.set(10);
            return;
        };
        if found.partial {
            self.avoid.borrow_mut().extend(found.steps.last().map(|s| s.at));
            // Sections that keep ending no nearer than before lead nowhere.
            if found.left > self.nearest.get() - 2.0 * STEP {
                self.miss(1);
            } else {
                self.nearest.set(found.left);
            }
            if !self.is_going() {
                return;
            }
        }
        self.partial.set(found.partial);
        let mut path = self.path.borrow_mut();
        if let Some(joint) = joint {
            path.truncate(joint + 1);
            path.extend(found.steps);
        } else {
            *path = found.steps;
            self.start.set(start);
            self.index.set(0);
            self.run.take();
        }
    }

    /// A try that came to nothing. Some count for several.
    fn miss(&self, n: u32) {
        self.misses.set(self.misses.get() + n);
        if self.misses.get() > 8 {
            self.finish(State::Failed);
        }
    }

    /// Whether we were walled in when we last looked for a way.
    pub fn is_shut_in(&self) -> bool {
        self.shut_in.get()
    }

    /// Something went wrong on the way to a step: make it dearer and look again.
    fn lost(&self, bot: &Bot, why: Why) {
        let (n, f) = (self.current(), bot.footing());
        bot.building_world().end_turn(&bot.life.settings.username);
        let text = if let Why::Other(text) = why { text } else { "the world changed" };
        let to = n.as_ref().map_or(String::new(), |n| format!(" going to {},{},{} ({:?})", n.at.x, n.at.y, n.at.z, n.kind));
        bot.log(format!("Route to change: {text} at {},{},{}{to}", f.x, f.y, f.z));
        if let Some(n) = n
            && why != Why::WorldChanged
        {
            bot.doubt_map(n.at);
            // What keeps failing gets dear enough for a long way round.
            let mut bad = self.bad.borrow_mut();
            let more = bad.entry(n.at).or_default();
            *more = 40.0 + 3.0 * *more;
            self.failed_at.set(bot.tick.get());
            // The fourth time at the same step there's clearly no other way.
            if *more > HOPELESS {
                drop(bad);
                return self.finish(State::Failed);
            }
        }
        if self.trip().fixed {
            return self.finish(State::Failed);
        }
        self.planning.take();
        self.leaping.set(false);
        self.path.borrow_mut().clear();
        self.index.set(0);
        // A changed world isn't a failed try, unless it keeps on changing.
        if why == Why::WorldChanged {
            self.changes.set(self.changes.get() + 1);
        }
        if why != Why::WorldChanged || self.changes.get().is_multiple_of(6) {
            self.miss(1);
        }
        if self.is_going() {
            self.plan(bot, false, false);
        }
    }

    /// What to do in this tick. None: there's no trip.
    pub fn step(self: &Rc<Self>, bot: &Rc<Bot>) -> Option<Step> {
        if !self.is_going() {
            return None;
        }
        let tick = bot.tick.get();
        if tick - self.last_tick.get() > 5 {
            self.take_up_again(bot);
        }
        self.last_tick.set(tick);
        if !self.on_the_way() && self.planning.borrow().is_none() {
            let f = bot.footing();
            let settled = bot.on_ground() || bot.in_water() || bot.kind(f).is_some_and(|k| k.climb);
            if !settled {
                return Some(Step::default());
            }
            let trip = self.trip();
            if (trip.goal.reached)(f) {
                self.finish(State::Arrived);
                return Some(Step::default());
            }
            if trip.fixed {
                self.finish(State::Failed);
                return Some(Step::default());
            }
            if self.rest.get() > 0 {
                self.rest.set(self.rest.get() - 1);
                return Some(Step::default());
            }
            self.plan(bot, false, false);
        }
        if self.planning.borrow().is_some() {
            self.think(bot, if self.on_the_way() { WHILE_WALKING } else { WHILE_STANDING });
            if !self.is_going() {
                return Some(Step::default());
            }
        } else if self.partial.get() && self.on_the_way() {
            // Near the end of a section: plan the next before we get there.
            let left: f64 = self.path.borrow()[self.index.get()..].iter().map(|s| s.cost).sum();
            if left < 80.0 {
                self.partial.set(false);
                self.plan(bot, true, true);
            }
        }
        if !self.on_the_way() {
            return Some(Step::default());
        }
        let mut run = self.run.take().unwrap_or_else(|| Script::new(self.clone().follow(bot.clone())));
        let step = match run.step() {
            Next::Step(step) => {
                if self.is_going() {
                    self.run.replace(Some(run));
                }
                step
            }
            Next::Done(()) => Step::default(),
        };
        Some(step)
    }

    /// Back from a fight or a meal: we're probably not where we were. Steps that were given to us are taken up again
    /// where we are on them.
    fn take_up_again(&self, bot: &Bot) {
        self.run.take();
        self.planning.take();
        self.leaping.set(false);
        let f = bot.footing();
        if self.trip().fixed {
            if let Some(on) = self.path.borrow().iter().rposition(|s| s.at == f) {
                return self.index.set(on + 1);
            }
            if self.start.get() == f {
                return self.index.set(0);
            }
        }
        self.path.borrow_mut().clear();
        self.index.set(0);
    }

    // ---- Following the route ----

    fn before(&self, index: usize) -> Pos {
        if index == 0 { self.start.get() } else { self.path.borrow()[index - 1].at }
    }

    async fn follow(self: Rc<Self>, bot: Rc<Bot>) {
        let mut since = 0; // ticks on this step
        let mut off = 0;
        let mut idle = 0; // ticks without getting nearer
        let mut nearest = f64::INFINITY;
        let mut last = None;
        let mut began = Vec3::default(); // where we were when we set out for it
        let mut ran_up = None;
        while let Some(n) = self.current() {
            let index = self.index.get();
            let from = self.before(index);
            let me = bot.position.get();
            if last != Some(index) {
                (since, off, idle, nearest, last, began) = (0, 0, 0, f64::INFINITY, Some(index), me);
            }
            let f = bot.footing();
            let (ground, wet) = (bot.on_ground(), bot.in_water());
            self.shut_behind(&bot, me);

            if ground && !wet && !self.leaping.get() && bot.wants_light() {
                let ahead: Vec<Pos> = self.path.borrow().iter().skip(index).take(6).flat_map(|s| s.need.iter()).collect();
                bot.light_up(&ahead).await;
                (since, idle) = (1, 0);
                continue;
            }

            if self.is_done(&bot, &n, from, f) {
                self.index.set(index + 1);
                self.leaping.set(false);
                if n.kind == Move::Climb && n.at.y < from.y && bot.is_done_with_tower(n.at) {
                    self.take_tower_down(&bot, n.at).await;
                }
                continue;
            }
            // Cut corners: go straight for the furthest step that's all level ground.
            if is_plain(n.kind) && ground && !wet {
                let furthest = self.furthest(&bot, f, me);
                if furthest > index {
                    self.index.set(furthest);
                    continue;
                }
            }
            // Not where this route expects us.
            if ground && !wet {
                let beside = away(me, middle(from), middle(n.at)).min(away(me, began, middle(n.at)));
                if (f.y != n.at.y && f.y != from.y) || beside > 1.3 {
                    off += 1;
                    if off > 2 {
                        return self.lost(&bot, Why::Other("off the route"));
                    }
                } else {
                    off = 0;
                }
            }
            since += 1;
            let left = super::walk::distance(vec3(me.x, me.y - EYE, me.z), vec3(f64::from(n.at.x) + 0.5, n.at.y.into(), f64::from(n.at.z) + 0.5));
            if left < nearest - 0.2 {
                (nearest, idle) = (left, 0);
            } else {
                idle += 1;
                if idle > 45 {
                    return self.lost(&bot, Why::Other("no progress"));
                }
            }
            let before = f == from || since == 1;

            // A roof over the water: open it while we still stand on the bottom, as afloat it takes five times as long.
            if ground
                && wet
                && n.kind == Move::Swim
                && let Some(p) = self.roof(&bot, f)
                && bot.dig(p).await
            {
                (since, idle) = (1, 0);
                continue;
            }

            // Empty the way first, looking again each time: gravel keeps coming down.
            if before && !n.need.is_empty() && (ground || wet || matches!(n.kind, Move::Climb | Move::Mount | Move::Rung | Move::Tower)) {
                let shut = {
                    let world = bot.world.borrow();
                    n.need.iter().find(|&p| !world.passable_at(p) && !passes(&world, &n, p))
                };
                if let Some(p) = shut {
                    let options = self.digging_options();
                    if bot.kind(p).is_none() || !options.dig || !can_dig(&bot.world.borrow(), &bot.life.own.borrow(), &options, &bot.dig_table(), p) {
                        return self.lost(&bot, Why::WorldChanged);
                    }
                    if bot.pick_level() < bot.work.gather.pick.get() {
                        bot.log("The pickaxe is worn out");
                        return self.finish(State::Failed);
                    }
                    if !bot.dig(p).await {
                        return self.lost(&bot, Why::Other("could not dig"));
                    }
                    for _ in 0..12 {
                        if !bot.kind(pos(p.x, p.y + 1, p.z)).is_some_and(|k| k.falling) {
                            break;
                        }
                        wait(1).await;
                    }
                    (since, idle) = (1, 0);
                    continue;
                }
            }
            // Every tick: a bridge may go from under our next step.
            if (ground || since & 3 == 1) && !self.leaping.get() && !self.holds(&bot) {
                return self.lost(&bot, Why::WorldChanged);
            }

            // Routes go over a composter as if it had a lid.
            if ground && !wet && bot.is_in_a_tub() {
                idle += 10;
                if idle > 45 {
                    return self.lost(&bot, Why::Other("can't get out of here"));
                }
                self.hop_out(&bot, n.at).await;
                continue;
            }

            // Drifted, or the straight way is no longer level: aim for an earlier step.
            if since & 3 == 2
                && n.kind == Move::Walk
                && ground
                && !wet
                && f.y == n.at.y
                && flat(me, middle(n.at)) > 1.6
                && !is_visible(&bot, me, n.at, f.y)
            {
                let earlier = {
                    let path = self.path.borrow();
                    (index.saturating_sub(11)..index).rev().find(|&j| is_visible(&bot, me, path[j].at, f.y))
                };
                if let Some(j) = earlier {
                    self.index.set(j);
                    (last, since, idle, nearest, began) = (Some(j), 0, 0, f64::INFINITY, me);
                } else if flat(me, middle(n.at)) > 2.5 {
                    return self.lost(&bot, Why::WorldChanged);
                }
                let Some(n) = self.current() else { return };
                turn(self.towards(&bot, &n, self.before(self.index.get()), f)).await;
                continue;
            }

            match n.kind {
                Move::Gap if n.more.gap.is_some_and(|g| g.far) && ran_up != Some(index) => {
                    ran_up = Some(index);
                    if !bot.is_fresh() {
                        return self.lost(&bot, Why::Other("too hungry to run"));
                    }
                    self.run_up(&bot, n.at, from).await;
                    (began, nearest, idle) = (bot.position.get(), f64::INFINITY, 0);
                    continue;
                }
                Move::Door => {
                    let want = n.more.want_open.unwrap_or(true);
                    let ready = || bot.kind(n.at).is_some_and(|k| k.is_open == want);
                    if !ready() {
                        let still = || self.settle(&bot, from, Step::default());
                        if want && !bot.wait_at_gate(n.at, still).await {
                            return self.lost(&bot, Why::Other("there are animals at the gate"));
                        }
                        // Wait between clicks: a second one would undo the first.
                        for i in 0..48 {
                            if ready() {
                                break;
                            }
                            if i % 16 == 0 {
                                bot.click_open(n.at);
                            }
                            let look = bot.face(vec3(f64::from(n.at.x) + 0.5, f64::from(n.at.y) + 1.0, f64::from(n.at.z) + 0.5));
                            turn(self.settle(&bot, from, Step::look(look))).await;
                        }
                        if !ready() {
                            return self.lost(&bot, Why::Other("could not open the door"));
                        }
                        self.opened.set(Some((n.at, want)));
                        idle = 0;
                    }
                    turn(self.through(&bot, n.at, from, f)).await;
                    continue;
                }
                Move::Pillar => {
                    self.pillar(&bot, &n).await;
                    continue;
                }
                Move::Climb => bot.building_world().note_climb(n.at),
                Move::Rung => {
                    bot.building_world().note_climb(n.at);
                    let went_well = self.put_ladders(&bot, &n, from).await;
                    if went_well != Some(true) || self.path.borrow().get(index + 1).is_none_or(|s| s.kind != Move::Rung) {
                        bot.building_world().end_ladder(&bot.life.settings.username);
                    }
                    match went_well {
                        Some(true) => {}
                        Some(false) => return self.lost(&bot, Why::Other("could not put up a ladder")),
                        None => return self.lost(&bot, Why::WorldChanged),
                    }
                }
                Move::Tower => {
                    bot.building_world().note_climb(n.at);
                    let went_well = self.put_scaffolding(&bot, index, from).await;
                    bot.building_world().end_ladder(&bot.life.settings.username);
                    match went_well {
                        Some(true) => {}
                        Some(false) => return self.lost(&bot, Why::Other("could not put up scaffolding")),
                        None => return self.lost(&bot, Why::WorldChanged),
                    }
                }
                Move::Bridge => {
                    if !self.lay(&bot, &n, from).await {
                        return;
                    }
                    // Lay the next ones while walking, so there's no need to stop.
                    let next = self.path.borrow().get(index + 1).filter(|s| s.kind == Move::Bridge).cloned();
                    if let Some(next) = next
                        && since % 6 == 1
                        && next.more.place.is_some_and(|p| !bot.opens_at(p.on))
                        && !holds_up(&bot, next.at)
                        && bot.hold_filler().await
                        && let Some(place) = next.more.place
                    {
                        bot.put_down(place);
                    }
                }
                _ => {}
            }
            let f = bot.footing();
            turn(self.towards(&bot, &n, from, f)).await;
        }
    }

    /// Jumps over the rim of a tub, towards a place.
    async fn hop_out(&self, bot: &Bot, to: Pos) {
        let (me, to) = (bot.position.get(), middle(to));
        let push = if flat(me, to) > 0.5 { (to.x - me.x, to.z - me.z) } else { (1.0, 0.0) };
        for tick in 0..HOP {
            turn(Step { push: Some(push), jump: tick == 0, ..Default::default() }).await;
            if tick > 0 && bot.on_ground() {
                break;
            }
        }
        // Under a low ceiling there's no room to jump. If it's one we've put there, we break it, and put it back later.
        let f = bot.position.get();
        let tub = pos(f.x.floor() as i32, (f.y - EYE).floor() as i32, f.z.floor() as i32);
        if bot.is_in_a_tub() && bot.is_solid(pos(tub.x, tub.y + 2, tub.z)) && bot.work.opens.borrow().is_some() && bot.is_in_building(tub) {
            bot.log("There's no room to jump out of here, so I break it");
            bot.dig_one(tub).await;
        }
    }

    /// Of several who want to go up around here one puts up the tower. The others wait for it and look again: None.
    async fn begin_tower(&self, bot: &Rc<Bot>, from: Pos) -> Option<()> {
        const THEIRS: u32 = 50;
        let name = &bot.life.settings.username;
        for tick in 0..THEIRS {
            if bot.building_world().begin_ladder(from, name) {
                if tick == 0 {
                    return Some(());
                }
                bot.work.climbs.borrow_mut().0 = i64::MIN;
                return None;
            }
            turn(self.settle(bot, from, Step::default())).await;
        }
        // Nothing has come of theirs.
        Some(())
    }

    /// Down at the bottom of our own tower: breaks it there, and waits for the rest of it to come down to us.
    async fn take_tower_down(&self, bot: &Rc<Bot>, p: Pos) {
        const DOWN_IN: u32 = 8;
        for _ in 0..DOWN_IN {
            if bot.on_ground() {
                break;
            }
            turn(self.settle(bot, p, Step { sneak: true, ..Default::default() })).await;
        }
        let mut tower = bot.tower_on(p);
        if bot.is_done_with_tower(p) && bot.dig_one(p).await {
            tower.push(p);
            for _ in 0..bot.forget_tower(&tower) {
                turn(self.settle(bot, p, Step::default())).await;
            }
            self.pick_up_around(bot, p).await;
        }
    }

    /// Picks up the scaffolding that came down a step or two away, as far as it's level ground, and comes back.
    async fn pick_up_around(&self, bot: &Rc<Bot>, p: Pos) {
        const MOST: u32 = 60;
        const NEAR: f64 = 4.0;
        for _ in 0..MOST {
            let me = bot.position.get();
            let lies = |at: Vec3| pos(at.x.floor() as i32, (at.y + 0.1).floor() as i32, at.z.floor() as i32);
            let (nearest, is_any_falling) = {
                let entities = bot.entities.borrow();
                let drops = entities.values().filter(|e| e.item.as_ref().is_some_and(|i| bot.bag.name_of(i) == "scaffolding")).map(|e| e.pos);
                let close: Vec<Vec3> = drops.filter(|&at| flat(at, middle(p)) < NEAR && lies(at).y >= p.y).collect();
                let there = close.iter().copied().filter(|&at| is_visible(bot, me, lies(at), p.y));
                // What's higher up may have come to rest on something there.
                let is_in_air = |&at: &Vec3| bot.world.borrow().kind(lies(at).x, lies(at).y - 1, lies(at).z).is_some_and(|k| k.open);
                (there.min_by(|&a, &b| flat(a, me).total_cmp(&flat(b, me))), close.iter().any(is_in_air))
            };
            let Some(at) = nearest else {
                if !is_any_falling {
                    break;
                }
                turn(self.settle(bot, p, Step::default())).await;
                continue;
            };
            turn(self.settle_at(bot, at.x, at.z, Step::default())).await;
        }
        for _ in 0..MOST {
            if flat(bot.position.get(), middle(p)) < REACHED {
                break;
            }
            turn(self.settle(bot, p, Step::default())).await;
        }
    }

    /// Puts up the scaffolding for this step and those that go on straight up from it, all from where we stand: clicking
    /// on scaffolding puts the next one on top.
    /// None: somebody else has put one up here meanwhile.
    async fn put_scaffolding(&self, bot: &Rc<Bot>, index: usize, from: Pos) -> Option<bool> {
        const TRIES: u32 = 3;
        const ANSWER: u32 = 12;
        /// One that's lower than this everybody puts up for themselves.
        const SHARED: usize = 4;
        const DOWN: Look = Look { yaw: 0.0, pitch: 89.0 };
        let is_up = |p: Pos| bot.kind(p).is_some_and(|k| k.frame);
        if is_up(from) {
            return Some(true);
        }
        let below = pos(from.x, from.y - 1, from.z);
        // As far as there's nothing to dig first.
        let cells: Vec<Pos> = {
            let (path, world) = (self.path.borrow(), bot.world.borrow());
            let up = path.iter().skip(index).take_while(|s| s.kind == Move::Tower && s.need.iter().all(|p| world.passable_at(p)));
            up.filter_map(|s| s.more.place).map(|p| p.at).collect()
        };
        if cells.is_empty() || !bot.is_solid(below) && !is_up(below) {
            return Some(false);
        }
        if cells.len() >= SHARED && !is_up(below) {
            self.begin_tower(bot, from).await?;
        }
        for _ in 0..TRIES {
            for (i, &at) in cells.iter().enumerate() {
                if is_up(at) {
                    continue;
                }
                if !bot.hold_scaffolding().await {
                    // Out of it: we go up as far as it reaches, and see from there.
                    return Some(is_up(from));
                }
                let on = if i == 0 { below } else { from };
                let sneak = bot.opens_at(on);
                turn(self.settle(bot, from, Step { sneak, ..Step::look(DOWN) })).await;
                bot.put_down(Place { on, at, side: 1 });
            }
            for _ in 0..ANSWER {
                if cells.iter().all(|&p| is_up(p)) {
                    return Some(true);
                }
                turn(self.settle(bot, from, Step::look(DOWN))).await;
            }
        }
        Some(is_up(from))
    }

    /// Puts up the ladders for one step up a wall: where we are, if there's none, and above. None: somebody else is
    /// putting one up here, and it's time to look for the way again.
    async fn put_ladders(&self, bot: &Rc<Bot>, n: &RouteStep, from: Pos) -> Option<bool> {
        const TRIES: u32 = 4;
        const ANSWER: u32 = 12;
        const THEIRS: u32 = 50;
        let Some(place) = n.more.place else { return Some(false) };
        let is_first = from == bot.footing() && bot.on_ground() && !bot.kind(from).is_some_and(|k| k.climb);
        if is_first {
            // Somebody may have put one up since we chose this way.
            bot.work.climbs.borrow_mut().0 = i64::MIN;
            if self.misses.get() == 0 && bot.climbs().iter().any(|l| l.serves(from)) {
                return None;
            }
        }
        // Somebody else may be at it here. As soon as theirs has begun we go up behind them. If nothing comes of it soon, we
        // go another way: with everybody waiting for the next one, nobody would get anywhere.
        let name = &bot.life.settings.username;
        if is_first && !bot.building_world().begin_ladder(from, name) {
            for _ in 0..THEIRS {
                turn(self.settle(bot, from, Step::default())).await;
                bot.work.climbs.borrow_mut().0 = i64::MIN;
                if bot.climbs().iter().any(|l| l.serves(from)) {
                    return None;
                }
                if bot.building_world().begin_ladder(from, name) {
                    break;
                }
            }
            if !bot.building_world().has_ladder_begun(name) {
                self.is_held_up.set(true);
                return None;
            }
        }
        for cell in [from, n.at] {
            let is_up = || bot.kind(cell).is_some_and(|k| k.climb);
            let place = Place { on: pos(place.on.x, cell.y, place.on.z), at: cell, ..place };
            for _ in 0..TRIES {
                if is_up() {
                    break;
                }
                if !bot.hold_ladder().await || !bot.is_solid(place.on) {
                    return Some(false);
                }
                // On the ladder below we hold on, and on the ground we stay clear of the wall.
                let sneak = !bot.on_ground();
                for _ in 0..4 {
                    turn(self.settle(bot, from, Step { sneak, ..Step::look(bot.face(middle_of(place.on))) })).await;
                }
                bot.put_down(place);
                for _ in 0..ANSWER {
                    if is_up() {
                        break;
                    }
                    turn(self.settle(bot, from, Step { sneak, ..Default::default() })).await;
                }
            }
            if !is_up() {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Puts down the block of a bridge that the next step stands on.
    async fn lay(&self, bot: &Rc<Bot>, n: &RouteStep, from: Pos) -> bool {
        if holds_up(bot, n.at) {
            return true;
        }
        if !bot.hold_filler().await {
            self.lost(bot, Why::Other("no blocks left"));
            return false;
        }
        let sneak = n.more.place.is_some_and(|p| bot.opens_at(p.on));
        if sneak {
            turn(self.settle(bot, from, Step { sneak, ..Default::default() })).await;
        }
        for tries in 0..24 {
            if holds_up(bot, n.at) {
                return true;
            }
            // Something else may have changed what we hold.
            if tries % 8 == 0
                && bot.hold_filler().await
                && let Some(place) = n.more.place
            {
                bot.put_down(place);
            }
            // Up to the edge, not over it.
            let look = bot.face(vec3(f64::from(n.at.x) + 0.5, f64::from(n.at.y) - 0.5, f64::from(n.at.z) + 0.5));
            turn(self.settle(bot, from, Step { sneak, ..Step::look(look) })).await;
        }
        if !holds_up(bot, n.at) {
            self.lost(bot, Why::Other("could not place"));
            return false;
        }
        true
    }

    /// Leaves a door as we found it once we're clear of it.
    fn shut_behind(&self, bot: &Bot, me: Vec3) {
        let Some((door, open)) = self.opened.get() else { return };
        let c = middle(door);
        let far = (me.x - c.x).abs().max((me.z - c.z).abs());
        if far < 0.85 || far < 1.6 && self.current().is_some_and(|n| n.kind == Move::Door && n.at == door) {
            return; // not through it yet
        }
        self.opened.set(None);
        if far < 4.0 && bot.kind(door).is_some_and(|k| k.is_open == open) {
            bot.click_open(door);
        }
    }

    /// Through an open door, keeping clear of the door itself at the side.
    fn through(&self, bot: &Bot, door: Pos, from: Pos, f: Pos) -> Step {
        let me = bot.position.get();
        let along_x = door.x != from.x;
        let side = if along_x { 2 } else { 0 };
        let (mut low, mut high): (f64, f64) = (0.0, 1.0);
        {
            let world = bot.world.borrow();
            if let Some(k) = world.at(door) {
                boxes_at(
                    |p| world.at(p),
                    k,
                    door,
                    |b| {
                        if b[side] > 0.5 {
                            high = high.min(b[side]);
                        } else {
                            low = low.max(b[side + 3]);
                        }
                    },
                );
            }
        }
        let (across_at, along_at, across_me, along_me) = if along_x { (door.z, door.x, me.z, me.x) } else { (door.x, door.z, me.x, me.z) };
        let off = f64::from(across_at) + f64::midpoint(low, high) - across_me;
        let on = f64::from(along_at) + 0.5 - along_me;
        let jump = door.y > f.y && bot.on_ground() && on.abs() < 1.4;
        let ahead = if on == 0.0 { 0.0 } else { on.signum() } * if off.abs() > 0.08 && on.abs() > 0.75 { 0.03 } else { 0.2 };
        let (dx, dz) = if along_x { (ahead, off) } else { (off, ahead) };
        self.push(bot, dx, dz, Step { jump, ..Default::default() })
    }

    /// Steps back for the longest jumps, unless we're already running that way.
    async fn run_up(&self, bot: &Bot, to: Pos, from: Pos) {
        let (dx, dz) = (f64::from(to.x - from.x), f64::from(to.z - from.z));
        let d = dx.hypot(dz);
        let (ux, uz) = (dx / d, dz / d);
        let v = bot.velocity();
        if v.x * ux + v.z * uz > 0.14 {
            return;
        }
        let c = middle(from);
        let (x, z) = (c.x - ux * 2.0, c.z - uz * 2.0);
        for _ in 0..40 {
            let me = bot.position.get();
            if (me.x - x).hypot(me.z - z) < 0.25 {
                break;
            }
            turn(self.settle_at(bot, x, z, Step::default())).await;
        }
    }

    /// What's in the way of swimming straight up from here, if we can reach it.
    fn roof(&self, bot: &Bot, f: Pos) -> Option<Pos> {
        let (world, path) = (bot.world.borrow(), self.path.borrow());
        let up = path.iter().skip(self.index.get()).take_while(|s| s.kind == Move::Swim && (s.at.x, s.at.z) == (f.x, f.z));
        let p = up.flat_map(|s| s.need.iter()).find(|&p| !world.passable_at(p))?;
        let options = self.digging_options();
        (options.dig && bot.distance_to(p) <= REACH && can_dig(&world, &bot.life.own.borrow(), &options, &bot.dig_table(), p)).then_some(p)
    }

    /// Whether a step and the few after it are still possible.
    fn holds(&self, bot: &Bot) -> bool {
        let world = bot.world.borrow();
        let (index, max_drop) = (self.index.get(), self.trip().options.max_drop);
        for (i, n) in self.path.borrow().iter().enumerate().skip(index).take(5) {
            if n.more.place.is_some() || n.dig > 0 || n.kind == Move::Down {
                return true; // the rest depends on what we change first
            }
            if n.need.iter().any(|p| !world.passable_at(p) && !passes(&world, n, p)) {
                return true; // dug when we get there
            }
            // The water may have run dry since. While we're falling there's no way back.
            if n.kind == Move::Drop && (i > index || bot.on_ground()) && !lands_well(&world, self.before(i), n.at, max_drop) {
                return false;
            }
            if n.kind != Move::Swim && !world.floor(n.at.x, n.at.y, n.at.z) && !world.at(n.at).is_some_and(|k| k.water) {
                return false;
            }
        }
        true
    }

    fn is_done(&self, bot: &Bot, n: &RouteStep, from: Pos, f: Pos) -> bool {
        let me = bot.position.get();
        let d = flat(me, middle(n.at));
        let feet = me.y - EYE;
        let at = f64::from(n.at.y);
        let ground = bot.on_ground();
        match n.kind {
            Move::Climb | Move::Rung | Move::Tower if n.at.y > from.y => return feet >= at - 0.05,
            Move::Climb => return f.y <= n.at.y && d < 0.45,
            Move::Swim => return d < 0.5 && feet > at - 0.6 && (n.at.y >= from.y || feet < at + 0.4),
            Move::Pillar | Move::Down => return ground && f.y == n.at.y,
            _ => {}
        }
        let there = bot.kind(n.at);
        if bot.in_water() && there.is_some_and(|k| k.water) {
            return d < 0.5;
        }
        if there.is_some_and(|k| k.climb) && f == n.at {
            return d < REACHED;
        }
        if !ground || f.y != n.at.y {
            return false;
        }
        if d < REACHED {
            return true;
        }
        if f != n.at {
            return false;
        }
        // Straight on through a staircase, without finding the middle of each step.
        let path = self.path.borrow();
        path.get(self.index.get() + 1).is_some_and(|next| {
            let world = bot.world.borrow();
            next.more.place.is_none()
                && is_plain(next.kind)
                && next.at.x - n.at.x == (n.at.x - from.x).signum()
                && next.at.z - n.at.z == (n.at.z - from.z).signum()
                && next.need.iter().all(|p| world.passable_at(p))
        })
    }

    fn furthest(&self, bot: &Bot, f: Pos, me: Vec3) -> usize {
        let index = self.index.get();
        let mut best = index;
        for (j, n) in self.path.borrow().iter().enumerate().skip(index).take(10) {
            // A step down or up may be the start of it, but not in between.
            if (n.kind != Move::Walk && j > index) || n.at.y != f.y || n.need.iter().any(|p| !bot.world.borrow().passable_at(p)) {
                break;
            }
            // A way round something isn't to be cut short past the edge of it.
            if is_visible(bot, me, n.at, f.y) && (j == index || !self.cuts_past_danger(bot, me, index, j)) {
                best = j;
            }
        }
        best
    }

    /// Whether going straight to step `j` leads closer to lava, fire or a long drop than the steps themselves do.
    fn cuts_past_danger(&self, bot: &Bot, me: Vec3, index: usize, j: usize) -> bool {
        let (path, world) = (self.path.borrow(), bot.world.borrow());
        let (to, y) = (middle(path[j].at), path[j].at.y);
        let far = flat(me, to).ceil().max(1.0);
        let along = (1..far as i32).map(|i| {
            let t = f64::from(i) / far;
            pos((me.x + (to.x - me.x) * t).floor() as i32, y, (me.z + (to.z - me.z) * t).floor() as i32)
        });
        let steps = &path[index..=j];
        along.filter(|p| steps.iter().all(|s| s.at != *p)).any(|p| is_risky(&world, p))
    }

    /// Pushes one way. Looks where it's going unless told otherwise.
    fn push(&self, bot: &Bot, dx: f64, dz: f64, mut step: Step) -> Step {
        let len = dx.hypot(dz);
        if len < 1e-4 {
            return step;
        }
        let ahead = heading(dx, dz);
        let told = || self.trip.borrow().as_ref()?.look.clone()?(bot);
        let look = step.look.or_else(told).unwrap_or(Look { yaw: ahead, pitch: 0.0 });
        // Nobody sprints sideways or backwards.
        step.sprint &= (look.yaw - ahead).to_radians().cos() >= 0.7;
        let speed = WALK_SPEED.min(len);
        step.push = Some((dx / len * speed, dz / len * speed));
        step.look = Some(look);
        step
    }

    /// Comes to rest over the middle of a block.
    pub fn settle(&self, bot: &Bot, at: Pos, step: Step) -> Step {
        let c = middle(at);
        self.settle_at(bot, c.x, c.z, step)
    }

    fn settle_at(&self, bot: &Bot, x: f64, z: f64, step: Step) -> Step {
        let (me, v) = (bot.position.get(), bot.velocity());
        let glide = if bot.on_ground() { 1.2 } else { 4.0 };
        let (dx, dz) = (x - me.x - v.x * glide, z - me.z - v.z * glide);
        if dx.hypot(dz) < 0.08 { step } else { self.push(bot, dx, dz, step) }
    }

    fn towards(&self, bot: &Bot, n: &RouteStep, from: Pos, f: Pos) -> Step {
        let me = bot.position.get();
        let (ground, wet) = (bot.on_ground(), bot.in_water());
        let c = middle(n.at);
        let (dx, dz) = (c.x - me.x, c.z - me.z);
        let d = dx.hypot(dz);
        match n.kind {
            Move::Gap => {
                let step = bot.walk_to(n.at, from, n.more.gap);
                if step.jump || !ground {
                    self.leaping.set(true);
                }
                return step;
            }
            // Down through scaffolding, which holds us up unless we sneak.
            Move::Climb if n.at.y < from.y && bot.kind(n.at).is_some_and(|k| k.frame) => {
                return self.settle(bot, n.at, Step { sneak: true, ..Default::default() });
            }
            // On top of a ladder we'd stand on its edge for ever if we were only a hair too close to the wall.
            Move::Climb if ground && n.at.y < from.y => {
                let mut to = c;
                let world = bot.world.borrow();
                if let Some(k) = world.kind(n.at.x, n.at.y, n.at.z) {
                    boxes_at(|p| world.kind(p.x, p.y, p.z), k, n.at, |b| {
                        let off = |low: f64, high: f64| if high - low > 0.5 { 0.0 } else if low + high < 1.0 { CLEAR_OF_IT } else { -CLEAR_OF_IT };
                        to.x += off(b[0], b[3]);
                        to.z += off(b[2], b[5]);
                    });
                }
                return self.settle_at(bot, to.x, to.z, Step::default());
            }
            Move::Climb | Move::Rung | Move::Tower => return self.settle(bot, n.at, Step { jump: n.at.y > from.y, ..Default::default() }),
            Move::Mount => return self.push(bot, dx, dz, Step { jump: true, ..Default::default() }),
            Move::Down => return self.settle(bot, n.at, Step::default()),
            _ => {}
        }
        if wet {
            // Along under a roof, not up against it.
            let dive = n.kind == Move::Swim && bot.is_water(pos(n.at.x, n.at.y + 1, n.at.z)) && me.y - EYE > f64::from(n.at.y) + 0.1;
            return self.push(bot, dx, dz, Step { jump: n.at.y > f.y, dive, ..Default::default() });
        }
        if !ground && bot.kind(f).is_some_and(|k| k.climb) {
            // Sideways along vines we slide down meanwhile, so we climb whenever we get too low.
            return self.push(bot, dx, dz, Step { jump: me.y - EYE < f64::from(n.at.y) + 0.1, ..Default::default() });
        }
        let fresh = bot.is_fresh();
        if n.at.y > f.y && n.kind == Move::Up {
            // Jump early enough to be over the edge when we get to it.
            let edge = to_edge(me, n.at);
            let v = bot.velocity();
            let fast = v.x.hypot(v.z) > 0.09; // what's left after a tick's drag
            let jump = ground && edge < if fast { 0.95 } else { 0.6 } && bot.world.borrow().passable(f.x, f.y + 2, f.z);
            return self.push(bot, dx, dz, Step { jump, sprint: fresh && !jump && edge > 0.95, ..Default::default() });
        }
        if !ground {
            // Steer to come down on the spot rather than beyond it.
            return self.settle(bot, n.at, Step::default());
        }
        let straight = self.path.borrow().get(self.index.get() + 1).is_some_and(|next| {
            let (nx, nz) = (f64::from(next.at.x - n.at.x), f64::from(next.at.z - n.at.z));
            is_plain(next.kind) && next.more.place.is_none() && nx * dx + nz * dz > 0.7 * d * nx.hypot(nz)
        });
        self.push(bot, dx, dz, Step { sprint: fresh && n.kind == Move::Walk && (d > 1.3 || straight), ..Default::default() })
    }

    /// No block goes where somebody else stands, so of several in one shaft nobody would ever get up. They go one after the
    /// other, and those who wait step aside. Returns why we can't, if it takes too long or the way isn't there any more.
    async fn take_turns(&self, bot: &Rc<Bot>, up: Pos) -> Option<Why> {
        const PATIENCE: u32 = 200;
        const FOR_OTHERS: u32 = 30;
        let foot = pos(up.x, up.y - 1, up.z);
        let name = &bot.life.settings.username;
        if !bot.building_world().is_our_turn(foot.x, foot.z, name) {
            let _patient = bot.work.watch.patiently();
            // Not all of them on the same spot.
            let turned = name.bytes().map(usize::from).sum::<usize>() % 4;
            let sides = (0..4).map(|i| [(1, 0), (0, 1), (-1, 0), (0, -1)][(i + turned) % 4]);
            let stand = |p: Pos| bot.world.borrow().stand(p.x, p.y, p.z);
            let aside = sides.map(|(dx, dz)| [1, 2].map(|far| pos(foot.x + dx * far, foot.y, foot.z + dz * far))).find(|c| stand(c[0]));
            let aside = aside.map_or(foot, |c| if stand(c[1]) { c[1] } else { c[0] });
            let mut waited = 0;
            while !bot.building_world().is_our_turn(foot.x, foot.z, name) {
                waited += 1;
                if waited > PATIENCE {
                    return Some(Why::Other("too many go up here"));
                }
                turn(self.settle(bot, aside, Step::default())).await;
            }
        }
        // Somebody may still be on their way out, and we go back to where the way up begins.
        let is_open = |p: Pos| bot.world.borrow().passable_at(p);
        for _ in 0..FOR_OTHERS {
            // Whoever went before us may have left what they stood on.
            if !is_open(foot) || !is_open(up) {
                return Some(Why::WorldChanged);
            }
            let is_free = !bot.players.borrow().iter().any(|p| {
                let (dx, dz, dy) = (p.pos.x - f64::from(foot.x) - 0.5, p.pos.z - f64::from(foot.z) - 0.5, p.pos.y - EYE - f64::from(foot.y));
                !p.gone && dx.abs() < 0.82 && dz.abs() < 0.82 && (-1.9..1.0).contains(&dy)
            });
            if is_free && flat(bot.position.get(), middle(foot)) < 0.3 {
                bot.building_world().is_our_turn(foot.x, foot.z, name);
                return None;
            }
            turn(self.settle(bot, foot, Step::default())).await;
        }
        Some(Why::Other("somebody is in the way"))
    }

    /// Jumps and puts a block where our feet were.
    async fn pillar(&self, bot: &Rc<Bot>, n: &RouteStep) {
        const DOWN: Look = Look { yaw: 0.0, pitch: 89.0 };
        if let Some(why) = self.take_turns(bot, n.at).await {
            return self.lost(bot, why);
        }
        if !bot.hold_filler().await {
            return self.lost(bot, Why::Other("no blocks left"));
        }
        for _ in 0..25 {
            let v = bot.velocity();
            if flat(bot.position.get(), middle(n.at)) < 0.2 && v.x.hypot(v.z) < 0.04 && bot.on_ground() {
                break;
            }
            turn(self.settle(bot, n.at, Step::look(DOWN))).await;
        }
        let sneak = n.more.place.is_some_and(|p| bot.opens_at(p.on));
        turn(Step { jump: true, sneak, ..Step::look(DOWN) }).await;
        let mut put = false;
        for _ in 0..14 {
            if !put && !bot.hold_filler().await {
                return self.lost(bot, Why::Other("no blocks left"));
            }
            if !put
                && bot.position.get().y - EYE >= f64::from(n.at.y) - 0.01
                && let Some(place) = n.more.place
            {
                bot.put_down(place);
                // Stand on it at once. The server corrects us if it isn't there.
                bot.world.borrow_mut().placed(place.at, bot.tick.get());
                put = true;
            }
            turn(self.settle(bot, n.at, Step { sneak, ..Step::look(DOWN) })).await;
            if put && bot.on_ground() {
                break;
            }
        }
        if bot.footing().y < n.at.y {
            return self.lost(bot, Why::Other("could not pillar"));
        }
        if self.path.borrow().get(self.index.get() + 1).is_none_or(|s| s.kind != Move::Pillar) {
            bot.building_world().end_turn(&bot.life.settings.username);
        }
    }
}

fn middle_of(p: Pos) -> Vec3 {
    vec3(f64::from(p.x) + 0.5, f64::from(p.y) + 0.5, f64::from(p.z) + 0.5)
}

fn holds_up(bot: &Bot, feet: Pos) -> bool {
    bot.kind(pos(feet.x, feet.y - 1, feet.z)).is_some_and(|k| k.solid)
}

/// A thin floor inside the cell we're going to is no obstacle.
fn passes(world: &World, n: &RouteStep, p: Pos) -> bool {
    p == n.at && world.at(p).is_some_and(|k| k.low > 0.0)
}

/// How far a place is from the line between two others, on the level.
fn away(me: Vec3, a: Vec3, b: Vec3) -> f64 {
    let (dx, dz) = (b.x - a.x, b.z - a.z);
    let long = dx * dx + dz * dz;
    let t = (((me.x - a.x) * dx + (me.z - a.z) * dz) / if long == 0.0 { 1.0 } else { long }).clamp(0.0, 1.0);
    (me.x - a.x - dx * t).hypot(me.z - a.z - dz * t)
}

/// Level ground for the whole width of the body, in a straight line.
fn is_visible(bot: &Bot, me: Vec3, to: Pos, y: i32) -> bool {
    if to.y != y {
        return false;
    }
    let c = middle(to);
    let (dx, dz) = (c.x - me.x, c.z - me.z);
    let steps = (dx.hypot(dz) / 0.3).ceil().max(1.0);
    let world = bot.world.borrow();
    let mut last = None;
    for i in 1..=steps as i32 {
        let t = f64::from(i) / steps;
        for (a, b) in [(-0.32, -0.32), (0.32, -0.32), (-0.32, 0.32), (0.32, 0.32)] {
            let cell = ((me.x + dx * t + a).floor() as i32, (me.z + dz * t + b).floor() as i32);
            if last != Some(cell) {
                last = Some(cell);
                if !world.stand(cell.0, y, cell.1) {
                    return false;
                }
            }
        }
    }
    true
}

/// "34 steps, 30 Walk, 4 Up", for the log.
fn describe(route: Option<&Route>) -> String {
    let Some(route) = route else { return "none".into() };
    let mut counts: Vec<(Move, u32)> = Vec::new();
    for s in &route.steps {
        match counts.iter_mut().find(|c| c.0 == s.kind) {
            Some(c) => c.1 += 1,
            None => counts.push((s.kind, 1)),
        }
    }
    let dug: usize = route.steps.iter().map(|s| s.dig).sum();
    let mut text = format!("{} steps{}", route.steps.len(), if route.partial { " part of the way" } else { "" });
    for (kind, count) in counts {
        text += &format!(", {count} {}", format!("{kind:?}").to_lowercase());
    }
    if dug > 0 {
        text += &format!(", {dug} dug");
    }
    text
}

impl Bot {
    /// Whether we're inside a hollow block, with a rim too high to walk over.
    fn is_in_a_tub(&self) -> bool {
        let p = self.position.get();
        let feet = p.y - EYE;
        let at = pos(p.x.floor() as i32, feet.floor() as i32, p.z.floor() as i32);
        feet - feet.floor() < 0.9 && matches!(self.block_name(at), "composter" | "cauldron" | "hopper")
    }

    /// The block our feet are in, for finding a way. Soul sand and paths are a little lower than a block, and on stairs
    /// the feet are inside the stairs' own block.
    pub fn footing(&self) -> Pos {
        let p = self.position.get();
        let mut f = pos(p.x.floor() as i32, (p.y - EYE + 0.15).floor() as i32, p.z.floor() as i32);
        let world = self.world.borrow();
        let k = world.at(f);
        if k.is_some_and(|k: &Kind| !k.open && !k.climb && k.low == 0.0 && !k.water && k.door.is_none()) {
            f.y += 1;
        }
        // Hanging over an edge: the block that holds us up.
        if self.on_ground() && !k.is_some_and(|k| k.water) && !world.floor(f.x, f.y, f.z) {
            let mut best: Option<(Pos, f64)> = None;
            for dx in [-0.3, 0.0, 0.3] {
                for dz in [-0.3, 0.0, 0.3] {
                    let at = pos((p.x + dx).floor() as i32, f.y, (p.z + dz).floor() as i32);
                    let d = flat(p, middle(at));
                    if best.is_none_or(|b| d < b.1) && world.stand(at.x, at.y, at.z) {
                        best = Some((at, d));
                    }
                }
            }
            if let Some((at, _)) = best {
                return at;
            }
        }
        f
    }

    /// The ladders and the scaffolding around us, as they were a moment ago.
    pub(super) fn climbs(&self) -> Rc<[Ladder]> {
        const AGAIN: i64 = 60;
        const MOST: usize = 4000;
        let tick = self.tick.get();
        let mut known = self.work.climbs.borrow_mut();
        if tick >= known.0.saturating_add(AGAIN) || tick < known.0 {
            let cells = self.world.borrow().find(|k| k.name == "ladder" || k.frame, self.position.get(), MOST);
            *known = (tick, ladders(cells.into_iter().map(|c| c.0)).into());
        }
        known.1.clone()
    }

    /// What the bots here put down to stand on, and the plan we're at doesn't want there, as it was a moment ago. One of those
    /// left in the only opening to the next floor would keep everybody else out.
    fn left_by_bots(&self) -> Rc<FxHashSet<Pos>> {
        const AGAIN: i64 = 60;
        let (plan, origin) = self.work.plan.borrow().clone();
        let Some(plan) = plan.upgrade() else { return Rc::default() };
        let tick = self.tick.get();
        let mut known = self.work.loose.borrow_mut();
        if tick >= known.0.saturating_add(AGAIN) || tick < known.0 {
            let is_unwanted = |p: &Pos| plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)).is_some_and(|w| kind_of(w).name == "air");
            *known = (tick, Rc::new(self.building_world().props().into_keys().filter(is_unwanted).collect()));
        }
        known.1.clone()
    }

    /// The blocks that other players stand on.
    pub(super) fn under_others(&self) -> FxHashSet<Pos> {
        self.players.borrow().iter().filter(|p| !p.gone).flat_map(|p| underfoot(p.pos)).collect()
    }

    /// Puts a block down, and remembers that it's ours.
    pub fn put_down(&self, place: Place) {
        self.work.watch.changed(place.at, self.block_name(place.at), self.tick.get());
        self.click_beside(place.on, place.side);
        self.life.own.borrow_mut().insert(place.at);
        self.building_world().note_prop(place.at, self.bag.held_name());
        self.note_step(place.at);
    }
}

/// The blocks someone with their eyes here stands on: taking one of those away drops them.
pub(super) fn underfoot(eyes: Vec3) -> impl Iterator<Item = Pos> {
    const HALF: f64 = 0.3;
    let y = (eyes.y - EYE - 0.1).floor() as i32;
    let across = |at: f64| (at - HALF).floor() as i32..=(at + HALF).floor() as i32;
    across(eyes.x).flat_map(move |x| across(eyes.z).map(move |z| pos(x, y, z)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blocks_under_a_player_are_the_ones_their_body_is_over() {
        let at = |x, z| underfoot(vec3(x, 65.0 + EYE, z)).collect::<Vec<_>>();
        assert_eq!(at(1.5, 1.5), [pos(1, 64, 1)]);
        assert_eq!(at(2.1, 1.5), [pos(1, 64, 1), pos(2, 64, 1)]);
    }
}
