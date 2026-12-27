//! Staying alive, which comes before everything we're told to do: fighting what's dangerous, eating, wearing the best we
//! have, and picking up what's useful when there's nothing else to do.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::aid::Aid;
use super::boss::Hunt;
use super::bag::{Best, Slot, spaced, weapon_score};
use super::duel::Duel;
use super::entities::LONG_AGO;
use super::escape::{Escapes, is_wet};
use super::fight::{Fight, REACH};
use super::planner::fits;
use super::potions::Throw;
use super::retreat::Retreat;
use super::script::{Look, Step};
use super::senses::effect;
use super::walk::{WALK_SPEED, distance, flat, heading};
use crate::game::physics::EYE;
use crate::path::router::Route;
use crate::proto::send::{UseOn, goodbye};
use crate::proto::{Pos, Vec3, pos, vec3};

/// Eating takes 32 ticks of the server's. This leaves a margin.
const EAT_TICKS: i64 = 40;
/// A crowded server falls behind, and then a meal takes longer by our own clock. We never chew for more than this.
const LONG_MEAL: i64 = 320;
/// A meal that's begun goes on with a mob this far off.
pub(super) const MEAL_ROOM: f64 = 5.0;
const PICKUP_RANGE: f64 = 8.0;
/// Something we couldn't get to in so many ticks isn't tried again for so many.
const PICKUP_PATIENCE: i64 = 160;
const PICKUP_PAUSE: i64 = 600;
/// So many mobs nearby make an early enchanted apple worth it. Its resistance lasts for so many ticks.
const BIG_FIGHT: usize = 5;
const RESISTANCE_TICKS: i64 = 5400;
/// Below this health a duel starts badly.
pub(super) const HURT_START: f64 = 15.0;

/// Ticks we can stay under water.
const BREATH: i64 = 300;
/// The first look for a way up comes this soon: with a lid on the water, digging takes most of our breath.
const FIRST_LOOK: i64 = 280;
/// Ticks it takes to swim one block, on the safe side, and what's to be left when we come up.
const SWIM_TICKS: i64 = 10;
const LAST_BREATH: i64 = 40;
/// How much of the water we look through for a way up.
const WATERS: usize = 12_000;
/// How long the server's word on our air counts, and the air left at which we take it that our map lacks the water.
const AIR_NEWS: i64 = 40;
const AIR_ALARM: i64 = 200;

/// What the server last said about our air: how many ticks are left, when it said so, and whether we're running out.
#[derive(Clone, Copy, Debug)]
struct Air {
    left: i64,
    at: i64,
    is_falling: bool,
}

impl Air {
    /// Once we're out of air the count goes a little below zero and back to zero, over and over, with a hit each time.
    fn next(self, left: i64, at: i64) -> Self {
        Air { left, at, is_falling: left < self.left || left <= 0 }
    }

    /// Whether we're under water, going by this.
    fn is_running_out(self, tick: i64) -> bool {
        self.is_falling && tick - self.at <= AIR_NEWS
    }
}

/// The server puts us back about once a second while something is in our way. After so many times in a row on the same spot
/// we try to get off it, each way for so many ticks, and after so many we join again.
const HELD_FAST: u32 = 40;
const HELD_FOR_GOOD: u32 = 100;
const WAY_TICKS: i64 = 15;

/// Something being eaten or drunk.
#[derive(Clone, Debug)]
pub(super) struct Meal {
    pub name: String,
    pub is_drink: bool,
    pub began: i64,
    /// How many ticks we give it.
    lasts: i64,
    /// How hungry we were, and how many of it there were in which slot.
    hunger: f64,
    count: u16,
    slot: usize,
    /// For the health it gives, not because we're hungry.
    urgent: bool,
}

impl Meal {
    pub fn until(&self) -> i64 {
        self.began + self.lasts
    }
}

/// How long to give the next meal after one that was over in `took` ticks, or that came to nothing in `given`: twice as long.
fn next_patience(given: i64, took: Option<i64>) -> i64 {
    took.map_or(given * 2, |t| t * 5 / 4).clamp(EAT_TICKS, LONG_MEAL)
}

/// What a short trip of our own is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Errand {
    Mob(u64),
    Item(u64),
    Water,
    /// Where we once stood.
    Spot(Pos),
}

/// On the way through a portal: fighting only gets in the way of that.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Passage {
    #[default]
    No,
    /// Walking there: only what comes close is worth a fight.
    Going,
    /// Standing in it: it only takes us if we don't step out.
    Waiting,
}

struct Trip {
    errand: Errand,
    began: i64,
    planned: i64,
    start: Pos,
    route: Option<Route>,
    next: usize,
}

pub struct Survival {
    pub(super) escapes: Escapes,
    pub(super) retreat: Retreat,
    pub(super) aid: Aid,
    pub(super) fight: Fight,
    pub(super) hunt: Hunt,
    pub(super) duel: RefCell<Option<Rc<Duel>>>,
    pub(super) eating: RefCell<Option<Meal>>,
    /// A splash potion about to go.
    pub(super) throwing: Cell<Option<Throw>>,
    /// Whether we're on our way through a portal.
    pub(super) passage: Cell<Passage>,
    /// Ticks to wait for before eating again, and before eating again to be healed.
    next_meal: Cell<i64>,
    /// How many ticks we give a meal, going by the last ones.
    patience: Cell<i64>,
    pub(super) next_rescue: Cell<i64>,
    resistance_until: Cell<i64>,
    trip: RefCell<Option<Trip>>,
    /// Ticks we can still stay under water, and whether we're on our way up for air.
    breath: Cell<i64>,
    is_gasping: Cell<bool>,
    air: Cell<Air>,
    /// When we last found that our map lacks the water we're in, and when we last found no way out of it.
    misled: Cell<i64>,
    trapped: Cell<i64>,
    /// Things we couldn't get to, and when to try again.
    skip: RefCell<FxHashMap<u64, i64>>,
}

impl Default for Survival {
    fn default() -> Self {
        Survival {
            escapes: Escapes::default(),
            retreat: Retreat::default(),
            aid: Aid::default(),
            fight: Fight::default(),
            hunt: Hunt::default(),
            duel: RefCell::default(),
            eating: RefCell::default(),
            throwing: Cell::default(),
            passage: Cell::default(),
            next_meal: Cell::default(),
            patience: Cell::new(EAT_TICKS),
            next_rescue: Cell::default(),
            resistance_until: Cell::new(LONG_AGO),
            trip: RefCell::default(),
            breath: Cell::new(BREATH),
            is_gasping: Cell::default(),
            air: Cell::new(Air { left: BREATH, at: LONG_AGO, is_falling: false }),
            misled: Cell::new(LONG_AGO),
            trapped: Cell::new(LONG_AGO),
            skip: RefCell::default(),
        }
    }
}

impl Survival {
    pub(super) fn duel(&self) -> Option<Rc<Duel>> {
        self.duel.borrow().clone()
    }

    pub(super) fn is_eating(&self) -> bool {
        self.eating.borrow().is_some()
    }

    pub(super) fn drop_errand(&self) {
        self.trip.take();
    }
}

impl Bot {
    /// What staying alive asks for in this tick, if anything.
    pub fn survive_step(self: &Rc<Self>) -> Option<Step> {
        if !self.life.settings.survival || self.is_dead.get() || !self.bag.ready.get() {
            return None;
        }
        if self.sleep.is_asleep.get() {
            // A hit would get us up too, but that's late.
            if self.is_working() && self.crowd(4.0).is_empty() {
                return None;
            }
            self.get_up();
        }
        self.count_breath();
        let survival = &self.survival;
        if let Some(step) = self.escape() {
            return Some(step);
        }
        if let Some(step) = self.shake_loose() {
            return Some(step);
        }
        self.mind_raiders();
        if let Some(foe) = self.rival() {
            return Some(self.fight_rival(foe));
        }
        if survival.passage.get() == Passage::Waiting && self.is_in_portal() {
            return self.stand_ground(self.needs_rescue());
        }
        if let Some(step) = self.breathe() {
            return Some(step);
        }
        if let Some(step) = self.take_cover() {
            return Some(step);
        }
        let needs_rescue = self.needs_rescue();
        if !needs_rescue && let Some(step) = self.retreat().or_else(|| self.lie_low()) {
            return Some(step);
        }
        if let Some(foe) = self.danger() {
            // Badly hurt: eats a golden apple while backing away.
            if needs_rescue && let Some(chew) = self.eat(None, true) {
                return Some(Step { using: chew.using, ..self.back_away() });
            }
            // A meal goes on while it's still a way off: chewing takes under two seconds, and starting over never ends.
            if survival.is_eating()
                && foe.far > MEAL_ROOM
                && let Some(chew) = self.eat(None, false)
            {
                return Some(chew);
            }
            return Some(self.fight_mob(foe));
        }
        if let Some(step) = self.cure() {
            return Some(step);
        }
        if let Some(step) = self.seek_rival().or_else(|| self.come_to_aid()).or_else(|| self.defend()) {
            return Some(step);
        }
        if survival.fight.is_on() {
            self.log(format!("Fight over (health {})", self.health.get().ceil()));
            survival.fight.stop();
            survival.drop_errand();
            // We may have moved, so the old route won't do.
            self.set_out();
        }
        // After a boss, the job itself sees to when there's time to eat.
        if survival.hunt.is_on() {
            return None;
        }
        let duel = survival.duel();
        let is_waiting = duel.as_ref().is_some_and(|d| d.is_counting_down(self.tick.get()));
        let top_up = if is_waiting { self.top_up() } else { None };
        if (duel.is_none() && (survival.is_eating() || self.should_eat()) || is_waiting && (survival.is_eating() || top_up.is_some()))
            && let Some(step) = self.eat(top_up, false)
        {
            return Some(step);
        }
        if let Some(step) = self.clear_walls() {
            return Some(step);
        }
        // Sorts out the gear twice a second. A job looks after its own hands, and so does a trip that may dig: swapping
        // the pickaxe for a sword in the middle of a block would leave the block standing.
        let is_busy = self.is_working() || self.mover.is_going();
        if self.tick.get() % 10 == 0 && !is_busy && !(self.wear_best() || self.ready_weapon() || self.ready_shield() || self.ready_kit()) {
            self.hold_weapon();
        }
        self.pick_up_step()
    }

    /// The server keeps putting us back on the same spot, whatever we try there, such as getting at a mob behind something
    /// that isn't on our map. Tries every way off it, and if there's none it leaves the game to join again.
    fn shake_loose(&self) -> Option<Step> {
        let (at, last, times) = self.held_up.get();
        let (me, tick) = (self.position.get(), self.tick.get());
        if times < HELD_FAST || tick - last > 40 || distance(at, me) > 0.8 {
            return None;
        }
        if times == HELD_FAST && tick == last {
            self.log("The server keeps putting me back here: trying every way off this spot");
        }
        if times >= HELD_FOR_GOOD {
            if !self.is_rejoining.replace(true) {
                self.log("There's no getting off this spot: joining again");
                self.send(goodbye("Stuck, joining again"));
            }
            return Some(Step::default());
        }
        let feet = self.feet();
        let ways = [(1, 0), (0, 1), (-1, 0), (0, -1)];
        let (dx, dz) = ways[(tick / WAY_TICKS % 4) as usize];
        // Not off an edge.
        let y = self.side_step(feet, feet.x + dx, feet.z + dz);
        let push = y.map(|_| (f64::from(dx) * WALK_SPEED, f64::from(dz) * WALK_SPEED));
        Some(Step { push, jump: y.is_none_or(|y| y > feet.y), look: Some(Look { yaw: heading(dx.into(), dz.into()), pitch: 0.0 }), ..Default::default() })
    }

    /// Stays where we are, eats if need be and hits what's in reach.
    fn stand_ground(self: &Rc<Self>, needs_rescue: bool) -> Option<Step> {
        if (needs_rescue || self.survival.is_eating() || self.should_eat())
            && let Some(chew) = self.eat(None, needs_rescue)
        {
            return Some(Step { using: chew.using, look: chew.look, ..Step::default() });
        }
        let foe = self.crowd(REACH).into_iter().find(|f| self.can_see(f.at))?;
        self.begin_fight(&foe);
        self.ready_weapon();
        self.hold_weapon();
        self.attack(&foe, None);
        Some(Step::look(self.face(foe.chest())))
    }

    /// What's more urgent than our orders right now, in words.
    pub fn urgent_task(&self) -> Option<String> {
        let survival = &self.survival;
        if let Some(meal) = &*survival.eating.borrow() {
            return Some(format!("Eating {}", spaced(&meal.name)));
        }
        if survival.retreat.is_hiding.get() {
            return Some("Recovering in a safe place".into());
        }
        if let Some(kind) = survival.fight.with() {
            return Some(format!("Fighting a {}", spaced(kind)));
        }
        if let Some(name) = self.helped() {
            return Some(format!("Helping {name}"));
        }
        let trip = survival.trip.borrow();
        trip.as_ref().is_some_and(|t| matches!(t.errand, Errand::Item(_))).then(|| "Picking up an item".into())
    }

    /// Forgets the fight we were in, after dying for one.
    pub fn forget_fight(&self) {
        let survival = &self.survival;
        survival.resistance_until.set(LONG_AGO);
        survival.eating.take();
        survival.throwing.set(None);
        survival.drop_errand();
        survival.fight.stop();
        survival.escapes.stop();
        survival.retreat.is_hiding.set(false);
        self.sleep.is_asleep.set(false);
        self.absorption.set(0.0);
        self.senses.forget_effects();
    }

    // ---- Breathing ----

    /// The server's own count of our air. It's the one that decides when we drown.
    pub(super) fn note_air(&self, left: i64) {
        let air = &self.survival.air;
        air.set(air.get().next(left, self.tick.get()));
    }

    /// Keeps count of our breath, whatever else we're doing.
    fn count_breath(&self) {
        let (breath, air) = (&self.survival.breath, self.survival.air.get());
        let is_running_out = air.is_running_out(self.tick.get());
        let left = if is_running_out || self.is_water(self.head()) { breath.get() - 1 } else { (breath.get() + 4).min(BREATH) };
        breath.set(if is_running_out { left.min(air.left.max(0)) } else { left });
    }

    /// Our air is running out, and there's no water on our map: it's behind, as after a teleport or when water has just run
    /// in. Has another look at it, and swims up meanwhile.
    fn surface_blind(&self) -> Option<Step> {
        let (survival, tick) = (&self.survival, self.tick.get());
        let air = survival.air.get();
        if !air.is_running_out(tick) || air.left > AIR_ALARM {
            return None;
        }
        if tick - survival.misled.get() > AIR_NEWS {
            self.log(format!("Running out of air ({} ticks left) with no water on my map: swimming up", air.left));
            survival.misled.set(tick);
            let head = self.head();
            [head, pos(head.x, head.y - 1, head.z), pos(head.x, head.y + 16, head.z)].into_iter().for_each(|p| self.doubt_map(p));
        }
        Some(Step { jump: true, ..Default::default() })
    }

    /// Up for air, in time to get there. None: there's no need, or no way.
    fn breathe(self: &Rc<Self>) -> Option<Step> {
        let survival = &self.survival;
        let (me, head) = (self.position.get(), self.head());
        // In lichen that stands in water, our map shows no water. The server's count of our air does.
        let air = survival.air.get();
        let is_in_wet_plant = || air.is_running_out(self.tick.get()) && air.left <= AIR_ALARM && is_wet(head, |p| self.kind(p));
        if !self.is_water(head) && !is_in_wet_plant() {
            if let Some(step) = self.surface_blind() {
                return Some(step);
            }
            survival.is_gasping.set(survival.is_gasping.get() && survival.breath.get() < BREATH && self.in_water());
            return survival.is_gasping.get().then(Step::default);
        }
        let left = survival.breath.get();
        if !survival.is_gasping.get() && left != FIRST_LOOK && (left > BREATH / 2 || left % 10 != 0) {
            return None;
        }
        let Some((far, next)) = self.way_to_air(head) else {
            survival.is_gasping.set(false);
            let step = self.break_lid();
            let tick = self.tick.get();
            if step.is_none() && left <= BREATH / 2 && tick - survival.trapped.get() > BREATH {
                survival.trapped.set(tick);
                self.log(format!("Under water at {}, {}, {} with no way to air", head.x, head.y, head.z));
            }
            return step;
        };
        if !survival.is_gasping.get() {
            if left > far * SWIM_TICKS + LAST_BREATH {
                return None;
            }
            self.log("Up for air");
            survival.is_gasping.set(true);
        }
        let (dx, dz) = (f64::from(next.x) + 0.5 - me.x, f64::from(next.z) + 0.5 - me.z);
        let speed = WALK_SPEED / dx.hypot(dz).max(WALK_SPEED);
        let dive = next.y <= head.y && me.y > f64::from(head.y) + 0.7;
        Some(Step { push: Some((dx * speed, dz * speed)), jump: next.y > head.y, dive, ..Default::default() })
    }

    /// How many blocks it is through the water to where our head is out of it, and the first of them.
    fn way_to_air(&self, head: Pos) -> Option<(i64, Pos)> {
        let world = self.world.borrow();
        let is_water = |p: Pos| is_wet(p, |p| world.at(p));
        let mut seen = FxHashSet::from_iter([head]);
        let mut queue = VecDeque::from([(head, 0, head)]);
        while let Some((at, far, first)) = queue.pop_front() {
            for (dx, dy, dz) in [(0, 1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)] {
                let p = pos(at.x + dx, at.y + dy, at.z + dz);
                let legs = pos(p.x, p.y - 1, p.z);
                if !(world.passable_at(p) || is_water(p)) || !(dy > 0 || world.passable_at(legs) || is_water(legs)) || !seen.insert(p) {
                    continue;
                }
                let first = if far == 0 { p } else { first };
                if !is_water(p) {
                    return Some((far + 1, first));
                }
                if seen.len() < WATERS {
                    queue.push_back((p, far + 1, first));
                }
            }
        }
        None
    }

    // ---- Eating ----

    pub(super) fn may_eat(&self) -> bool {
        self.tick.get() >= self.survival.next_meal.get()
    }

    pub(super) fn should_eat(&self) -> bool {
        let (health, hunger) = (self.health.get(), self.hunger.get());
        // Health only comes back by itself with hunger at 18 or more.
        self.may_eat() && hunger < 20.0 && (hunger <= 14.0 || health < 19.0 && hunger < 18.0 || health <= 8.0)
    }

    /// Golden apples work on a full stomach, and what they do lasts for a while.
    fn needs_rescue(&self) -> bool {
        if self.survival.eating.borrow().as_ref().is_some_and(|m| m.urgent) {
            return true;
        }
        let tick = self.tick.get();
        if tick < self.survival.next_rescue.get() {
            return false;
        }
        let Some(food) = self.bag.healing_food() else { return false };
        // The more mobs around, the sooner: a crowd can do a lot of damage while we chew.
        let crowd = self.crowd(6.0).len();
        self.health.get() + self.absorption.get() <= 10.0 + crowd.min(4) as f64
            || food.name == "enchanted_golden_apple" && crowd >= BIG_FIGHT && tick >= self.survival.resistance_until.get()
    }

    /// Counting down to a duel: what to eat so that we don't start it hurt.
    fn top_up(&self) -> Option<Best> {
        if self.tick.get() < self.survival.next_meal.get() || self.health.get() >= 20.0 {
            return None;
        }
        let needs_apple = self.health.get() < HURT_START && !self.has_effect(effect::REGENERATION);
        let apple = needs_apple.then(|| self.bag.best(|n| f64::from(u8::from(n == "golden_apple")))).flatten();
        apple.or_else(|| if self.hunger.get() < 20.0 { self.bag.food(self.hunger.get(), 20.0, |_| false) } else { None })
    }

    /// A tick of eating. `urgent`: for the health it gives. None: there's nothing to eat.
    pub(super) fn eat(&self, what: Option<Best>, urgent: bool) -> Option<Step> {
        let (survival, tick) = (&self.survival, self.tick.get());
        let (health, hunger) = (self.health.get(), self.hunger.get());
        let Some(meal) = survival.eating.borrow().clone() else {
            // What we've been told to bring, or hold for someone who died.
            let is_ordered = |n: &str| self.owed.holds(n) || self.work.gather.ordered.borrow().iter().any(|t| fits(t, n));
            let food = what.or_else(|| if urgent { self.bag.healing_food() } else { self.bag.food(hunger, health, is_ordered) });
            let Some(food) = food else {
                survival.next_meal.set(tick + 100);
                return None;
            };
            if self.hold_food(food) {
                let count = self.bag.held_item().count;
                self.log(format!("Eating {} (health {}, hunger {})", food.name, health.ceil(), hunger.ceil()));
                survival.eating.replace(Some(Meal { name: food.name.into(), is_drink: false, began: tick, lasts: survival.patience.get(), hunger, count, slot: food.slot, urgent }));
                self.use_held(UseOn::Air);
                return Some(Step { using: true, ..Default::default() });
            }
            return Some(Step::default());
        };
        let item = self.bag.item(Slot::Bag(meal.slot));
        let is_done = hunger > meal.hunger
            || item.count < meal.count
            || meal.is_drink && self.bag.name_of(&item) != meal.name.split(' ').next().unwrap_or_default();
        if !is_done && tick < meal.until() {
            return Some(Step::default()); // stands still and chews
        }
        survival.patience.set(next_patience(meal.lasts, is_done.then_some(tick - meal.began)));
        if is_done {
            self.log(format!("Ate {} (hunger now {})", meal.name, hunger.ceil()));
            self.used(meal.name.clone());
        } else {
            self.log(format!("Eating {} didn't work", meal.name));
        }
        survival.next_meal.set(tick + if is_done { 5 } else { 100 });
        let duel = survival.duel();
        if duel.is_some() {
            survival.next_rescue.set(tick + 5);
        } else if meal.urgent {
            survival.next_rescue.set(tick + if is_done { 60 } else { 20 });
        }
        if is_done && meal.name == "enchanted_golden_apple" {
            survival.resistance_until.set(tick + RESISTANCE_TICKS);
        }
        survival.eating.take();
        self.hold_ready(duel.as_deref());
        Some(Step::default())
    }

    /// Starts drinking what's in a slot of the hotbar, which is held already.
    pub(super) fn begin_drink(&self, slot: usize) {
        let item = self.bag.item(Slot::Bag(slot));
        let name = format!("{} {}", self.bag.name_of(&item), item.meta);
        let began = self.tick.get();
        self.survival.eating.replace(Some(Meal { name, is_drink: true, began, lasts: self.survival.patience.get(), hunger: 99.0, count: item.count, slot, urgent: true }));
        self.use_held(UseOn::Air);
    }

    // ---- Short trips of our own ----

    /// A step on the way to a mob or an item that may move. None: there's no way, or we're there.
    pub(super) fn travel_to(&self, errand: Errand, to: Vec3) -> Option<Step> {
        let tick = self.tick.get();
        let mut slot = self.survival.trip.borrow_mut();
        if slot.as_ref().is_none_or(|t| t.errand != errand) {
            *slot = Some(Trip { errand, began: tick, planned: LONG_AGO, start: self.feet(), route: None, next: 0 });
        }
        let trip = slot.as_mut()?;
        // Plans again as it moves, but not in the middle of a jump.
        let steps = trip.route.as_ref().map_or(&[][..], |r| &r.steps);
        let is_jumping = steps.get(trip.next).is_some_and(|s| s.more.gap.is_some()) && tick - trip.planned < 40;
        if !is_jumping && tick - trip.planned >= if steps.is_empty() { 20 } else { 10 } {
            trip.planned = tick;
            trip.start = self.feet();
            trip.route = self.short_route(trip.start, to.x.floor() as i32, Some((to.y + 0.1).floor() as i32), to.z.floor() as i32, 0);
            trip.next = 0;
        }
        let (steps, me) = (&trip.route.as_ref()?.steps, self.position.get());
        while steps.get(trip.next).is_some_and(|s| (f64::from(s.at.x) + 0.5 - me.x).hypot(f64::from(s.at.z) + 0.5 - me.z) < 0.3) {
            trip.next += 1;
        }
        let step = steps.get(trip.next)?;
        let from = trip.next.checked_sub(1).map_or(trip.start, |i| steps[i].at);
        Some(self.walk_to(step.at, from, step.more.gap))
    }

    /// Walks over to useful things nearby, when there's nothing else to do.
    fn pick_up_step(&self) -> Option<Step> {
        let (survival, tick) = (&self.survival, self.tick.get());
        let is_busy = self.course.target().is_some() || self.is_working() || self.is_mid_jump() || self.is_riding();
        let me = self.position.get();
        let feet = vec3(me.x, me.y - EYE, me.z);
        let nearest = || {
            let (entities, skip) = (self.entities.borrow(), survival.skip.borrow());
            let wanted = entities.iter().filter_map(|(&id, e)| Some((id, self.bag.name_of(e.item.as_ref()?), e.pos, distance(e.pos, feet))));
            wanted
                .filter(|&(id, name, _, far)| far <= PICKUP_RANGE && skip.get(&id).is_none_or(|&until| until <= tick) && self.bag.wants(name))
                .min_by(|a, b| a.3.total_cmp(&b.3))
        };
        let Some((id, name, at, _)) = (if is_busy || tick < self.leave_items.get() { None } else { nearest() }) else {
            survival.drop_errand();
            return None;
        };
        let errand = Errand::Item(id);
        if survival.trip.borrow().as_ref().is_none_or(|t| t.errand != errand) {
            self.log(format!("Picking up {name}"));
        }
        let step = self.travel_to(errand, at);
        let began = survival.trip.borrow().as_ref().map_or(tick, |t| t.began);
        if tick - began > PICKUP_PATIENCE {
            survival.skip.borrow_mut().insert(id, tick + PICKUP_PAUSE);
            survival.drop_errand();
        }
        step
    }

    /// One step towards the safest open ground nearby: away from mobs, not into a dead end, and towards other players if
    /// there are any.
    pub(super) fn back_away(&self) -> Step {
        const LOOK_AHEAD: i32 = 4;
        let f = self.feet();
        const TO_HELP: f64 = 0.025;
        let (mobs, friends, help) = (self.crowd(18.0), self.company(5.0), self.help_near());
        let danger = |x: i32, z: i32| {
            let at = vec3(f64::from(x) + 0.5, 0.0, f64::from(z) + 0.5);
            let close: f64 = mobs.iter().map(|m| if m.kind == "creeper" { 3.0 } else { 1.0 } / (flat(m.at, at).powi(2) + 1.0)).sum();
            close + friends.iter().map(|p| flat(p.pos, at)).fold(16.0, f64::min) * 0.015 + help.map_or(0.0, |h| flat(h, at) * TO_HELP)
        };
        let mut best: Option<(Pos, f64)> = None;
        for (dx, dz) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))).filter(|&d| d != (0, 0)) {
            let is_corner = dx != 0 && dz != 0;
            let (mut at, mut first, mut total) = (f, None, 0.0);
            for i in 1..=LOOK_AHEAD {
                let (x, z) = (at.x + dx, at.z + dz);
                // Corners need ground beside them too, or we could slip off an edge.
                let is_clear = !is_corner || {
                    let world = self.world.borrow();
                    world.stand(x, at.y, at.z) && world.stand(at.x, at.y, z)
                };
                let y = if is_clear { self.side_step(at, x, z) } else { None };
                let Some(y) = y.filter(|&y| y >= at.y - 1 && !(is_corner && y != at.y)) else {
                    // The way ends here, and we'd be stuck.
                    total += f64::from(LOOK_AHEAD + 1 - i) * (danger(at.x, at.z) + 0.15);
                    break;
                };
                at = pos(x, y, z);
                first.get_or_insert(at);
                total += danger(x, z);
            }
            if let Some(first) = first
                && best.is_none_or(|b| total < b.1)
            {
                best = Some((first, total));
            }
        }
        best.map_or_else(Step::default, |(to, _)| self.walk_to(to, f, None))
    }

    /// Whether we have nothing to fight with.
    pub(super) fn is_unarmed(&self) -> bool {
        self.bag.best(weapon_score).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_word_on_our_air_tells_that_were_under_water() {
        let dry = Air { left: BREATH, at: LONG_AGO, is_falling: false };
        assert!(!dry.is_running_out(0), "never heard");
        let under = dry.next(299, 100).next(250, 149);
        assert!(under.is_running_out(150));
        assert!(!under.is_running_out(149 + AIR_NEWS + 1), "old news");
        assert!(!under.next(254, 150).is_running_out(150), "we're up");
        assert!(under.next(-20, 420).next(0, 421).is_running_out(422), "drowning, it starts over from zero");
    }

    #[test]
    fn a_slow_server_gets_longer_for_a_meal() {
        assert_eq!(next_patience(EAT_TICKS, Some(32)), EAT_TICKS, "all's well");
        assert_eq!(next_patience(EAT_TICKS, None), 80, "at 12 ticks a second a meal takes 53 of ours");
        assert_eq!(next_patience(80, Some(53)), 66, "and the next one isn't given up too soon");
        assert_eq!(next_patience(LONG_MEAL, None), LONG_MEAL);
        assert_eq!(next_patience(LONG_MEAL, Some(32)), EAT_TICKS, "and back again");
    }
}
