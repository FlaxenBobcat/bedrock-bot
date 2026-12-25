//! Riding: a boat over water, a tame horse over land, and a minecart along its rails.
//!
//! The server moves what we ride. We only say which way we push, as a player does with the keys, and hear from it where that
//! has got us. As soon as anything else has us walk, we get off first.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use rustc_hash::FxHashMap;

use super::Bot;
use super::course::Target;
use super::entities::{LONG_AGO, detail};
use super::gather::block_of;
use super::hands::PLACE_SLOT;
use super::orders::coordinate;
use super::script::{Look, Step, turn, until, wait};
use super::walk::{distance, feet_of, flat, heading, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::{Body, EYE};
use crate::path::router::{Goal, STEP};
use crate::path::vehicle::{Search, Vehicle, floats, is_rail, lines};
use crate::path::{goal_near, guess_to};
use crate::proto::packets::{Event, Metadata, meta, meta::flag};
use crate::proto::send::{self, Touch};
use crate::proto::{Pos, Vec3, pos, vec3};

/// Our eyes are so far above what we sit in or on.
const IN_IT: f64 = 1.02;
const ON_HORSE: f64 = 2.32;
/// A boat's own front is this far round from where it goes.
const BOW: f64 = -90.0;

/// How far we look for something to ride.
const NEAR: f64 = 32.0;
/// How close we have to be to get on.
const REACH: f64 = 2.5;
/// Less than this gained, in blocks, isn't worth the ride.
const WORTH: f64 = 10.0;
/// With less health than this we no longer just sit there when something hits us.
const HURT: f64 = 6.0;
/// Ticks without getting further before we back off, and before we call it a day.
const HELD_UP: i64 = 50;
const STUCK: i64 = 160;
/// Thinking about the way, in one tick: other bots share the thread.
const SLICE: Duration = Duration::from_millis(2);
/// Places to start from by the water, and how far apart they are.
const LANDINGS: usize = 6;
const APART: f64 = 10.0;

/// Which way to push in this tick, as with the keys: left and forward.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Drive {
    pub left: f64,
    pub forward: f64,
    /// Where to look, which is where a horse and a minecart go.
    pub look: Option<Look>,
}

/// Something to ride that we've seen, by what isn't in the list of entities.
#[derive(Clone, Default)]
struct Known {
    yaw: f64,
    is_tame: bool,
    is_saddled: bool,
    /// Who's in it, by their unique ids.
    riders: Vec<i64>,
}

#[derive(Default)]
pub(super) struct Rides {
    /// By their unique ids.
    known: RefCell<FxHashMap<i64, Known>>,
    /// What we're on: its unique id.
    on: Cell<Option<i64>>,
    drive: Cell<Option<Drive>>,
    /// Where it last was somewhere else, and when.
    moved: Cell<Option<(Vec3, i64)>>,
    /// When we last asked to get off.
    asked: Cell<i64>,
}

fn vehicle_of(kind: &str) -> Option<Vehicle> {
    Some(match kind {
        "boat" => Vehicle::Boat,
        "horse" | "donkey" | "mule" => Vehicle::Horse,
        "minecart" => Vehicle::Minecart,
        _ => return None,
    })
}

/// "horses": a horse. None for what we can't ride.
pub(super) fn vehicle_named(word: &str) -> Option<Vehicle> {
    let word = word.to_lowercase();
    Some(match word.strip_suffix('s').unwrap_or(&word) {
        "boat" | "raft" => Vehicle::Boat,
        "horse" | "donkey" | "mule" => Vehicle::Horse,
        "minecart" | "cart" => Vehicle::Minecart,
        _ => return None,
    })
}

impl Vehicle {
    pub(super) fn name(self) -> &'static str {
        match self {
            Vehicle::Boat => "boat",
            Vehicle::Horse => "horse",
            Vehicle::Minecart => "minecart",
        }
    }
}

fn is_boat_item(name: &str) -> bool {
    (name.ends_with("_boat") || name.ends_with("_raft")) && !name.contains("chest")
}

/// How far to turn from one way to another: -180 to 180 degrees.
fn turn_to(from: f64, to: f64) -> f64 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}

/// The oars, for a boat that goes one way and should go another.
fn row(bow: f64, to: f64) -> Drive {
    let off = turn_to(bow, to);
    let left = if off.abs() < 6.0 { 0.0 } else { -off.signum() };
    // With a sharp turn ahead it goes round on the spot, or it would run ashore.
    Drive { left, forward: if off.abs() < 50.0 { 1.0 } else { 0.0 }, look: Some(Look { yaw: to, pitch: 0.0 }) }
}

/// How far along a way we are: the nearest of the next few places on it.
fn along(way: &[Pos], from: usize, at: Vec3) -> usize {
    let ahead = (from..way.len().min(from + 12)).min_by(|&a, &b| flat(middle(way[a]), at).total_cmp(&flat(middle(way[b]), at)));
    ahead.unwrap_or(from)
}

fn off(p: Pos, to: (f64, f64)) -> f64 {
    let c = middle(p);
    (c.x - to.0).hypot(c.z - to.1)
}

impl Bot {
    // ---- What the server tells us ----

    pub(super) fn watch_rides(&self, event: &Event) {
        let rides = &self.rides;
        let unique_of = |id: &u64| self.entities.borrow().get(id).filter(|e| vehicle_of(e.kind).is_some()).map(|e| e.unique);
        let note = |unique: i64, change: &dyn Fn(&mut Known)| change(rides.known.borrow_mut().entry(unique).or_default());
        let look_over = |unique: i64, metadata: &Metadata| {
            if let Some(flags) = detail(metadata, meta::FLAGS) {
                note(unique, &|k| (k.is_tame, k.is_saddled) = (flags & flag::TAMED != 0, flags & flag::SADDLED != 0));
            }
        };
        match event {
            Event::StartGame(_) | Event::ChangeDimension { .. } => {
                rides.known.borrow_mut().clear();
                rides.on.set(None);
            }
            Event::AddEntity { unique_id, id, yaw, metadata, .. } if unique_of(id).is_some() => {
                note(*unique_id, &|k| k.yaw = (*yaw).into());
                look_over(*unique_id, metadata);
            }
            Event::SetEntityData { id, metadata } => {
                if let Some(unique) = unique_of(id) {
                    look_over(unique, metadata);
                }
            }
            Event::MoveEntity { id, yaw, .. } | Event::MoveEntityDelta { id, yaw: Some(yaw), .. } => {
                if let Some(unique) = unique_of(id) {
                    note(unique, &|k| k.yaw = (*yaw).into());
                }
            }
            Event::RemoveEntity { unique_id } => {
                rides.known.borrow_mut().remove(unique_id);
                if rides.on.get() == Some(*unique_id) {
                    rides.on.set(None);
                }
            }
            Event::Link { ridden, rider, kind } => {
                note(*ridden, &|k| {
                    k.riders.retain(|r| r != rider);
                    if *kind != 0 {
                        k.riders.push(*rider);
                    }
                });
                if *rider == self.unique.get() {
                    // Our feet hang a little below the wheels. The server puts up with a small step up onto the floor.
                    if let Some((_, _, at, _)) = self.mount().filter(|_| *kind == 0) {
                        let me = self.position.get();
                        self.position.set(vec3(me.x, me.y.max(at.y.floor() + EYE), me.z));
                    }
                    rides.on.set((*kind != 0).then_some(*ridden));
                    rides.moved.set(None);
                }
            }
            _ => {}
        }
    }

    pub(super) fn is_riding(&self) -> bool {
        self.rides.on.get().is_some()
    }

    /// What we're on, where it is and which way it faces.
    fn mount(&self) -> Option<(u64, Option<Vehicle>, Vec3, f64)> {
        let on = self.rides.on.get()?;
        let yaw = self.rides.known.borrow().get(&on).map_or(0.0, |k| k.yaw);
        self.entities.borrow().iter().find(|(_, e)| e.unique == on).map(|(&id, e)| (id, vehicle_of(e.kind), e.pos, yaw))
    }

    /// It's taking us somewhere. Then we stay on, also when something shoots at us: that's the quickest way out of it, and
    /// there may be deep water all around.
    pub(super) fn is_carried(&self) -> bool {
        let is_moving = self.rides.moved.get().is_some_and(|(_, tick)| self.tick.get() - tick < 40);
        self.is_riding() && is_moving && self.health.get() > HURT
    }

    /// The part of a tick that has to do with what we're on. None: we're on our own feet.
    pub(super) fn ride_along(&self, step: &Step) -> Option<Drive> {
        let drive = self.rides.drive.take();
        let (id, vehicle, at, _) = self.mount()?;
        let tick = self.tick.get();
        // On any other animal, such as a llama, we sit up as on a horse. Any lower and we'd take ourselves for buried.
        let seat = if matches!(vehicle, Some(Vehicle::Boat | Vehicle::Minecart)) { IN_IT } else { ON_HORSE };
        self.position.set(vec3(at.x, at.y + seat, at.z));
        *self.body.borrow_mut() = Body::default();
        self.moved.borrow_mut().clear();
        if self.rides.moved.get().is_none_or(|(was, _)| distance(was, at) > 0.5) {
            let is_first = self.rides.moved.get().is_none();
            self.rides.moved.set(Some((at, if is_first { LONG_AGO } else { tick })));
        }
        let wants_off = drive.is_none() && (step.jump || step.dive || step.push.is_some_and(|(x, z)| x.hypot(z) > 1e-3));
        if wants_off && tick - self.rides.asked.get() > 10 {
            self.ask_off(id);
        }
        Some(drive.unwrap_or_default())
    }

    fn ask_off(&self, id: u64) {
        self.rides.asked.set(self.tick.get());
        self.send(send::get_off(id));
    }

    // ---- Orders ----

    /// `ride boat|horse|minecart [<x> [y] <z> | a place | a player]`, `ride off`.
    pub(super) fn order_ride(self: &Rc<Self>, args: &[&str], sender: &str) {
        const USAGE: &str = "ride boat|horse|minecart [<x> <z> or a place], or ride off";
        let (first, rest) = args.split_first().map_or(("", args), |(first, rest)| (*first, rest));
        if first == "off" && rest.is_empty() {
            let Some((id, ..)) = self.mount() else { return self.refuse("I'm not riding anything.") };
            self.stop_job();
            self.ask_off(id);
            return self.say("Getting off.");
        }
        let Some(vehicle) = vehicle_named(first) else { return self.usage(USAGE) };
        let me = self.position.get();
        let numbers = |x: &str, y: Option<&str>, z: &str| {
            let y = y.map(|y| coordinate(y, me.y - EYE)).map_or(Some(None), |y| y.map(|y| Some(y.floor() as i32)))?;
            let (x, z) = (coordinate(x, me.x)?, coordinate(z, me.z)?);
            Some(Target::place(x, y, z, format!("{x:.0}, {z:.0}")))
        };
        let to = match rest {
            [] => None,
            [x, z] if numbers(x, None, z).is_some() => numbers(x, None, z),
            [x, y, z] if numbers(x, Some(y), z).is_some() => numbers(x, Some(y), z),
            _ => match (self.find_player(&rest.join(" ")), self.destination(&rest.join(" "))) {
                (Some(p), _) => Some(Target::beside(&p)),
                (None, Ok(place)) => Some(place),
                (None, Err(why)) => return self.refuse(why),
            },
        };
        let near = self.player_in_view(sender).map_or(me, |p| p.pos);
        self.stand_down("going for a ride");
        let label = match &to {
            Some(t) => format!("going to {} by {}", t.label, vehicle.name()),
            None => format!("getting on a {}", vehicle.name()),
        };
        self.start_task(label, move |bot| {
            let to = to.clone();
            async move {
                match vehicle {
                    Vehicle::Boat => bot.ride_boat(to, near).await,
                    Vehicle::Horse => bot.ride_horse(to, near).await,
                    Vehicle::Minecart => bot.ride_cart(to, near).await,
                }
            }
        });
    }

    // ---- Getting on and off ----

    /// The nearest of a kind that will do, by its id. `near`: whoever asked is there.
    fn to_ride(&self, vehicle: Vehicle, near: Vec3, will_do: impl Fn(&dyn Fn() -> (bool, bool), usize, Vec3) -> bool) -> Option<u64> {
        let (entities, known, tick) = (self.entities.borrow(), self.rides.known.borrow(), self.tick.get());
        let lost = self.work.lost.borrow();
        let fits = entities.iter().filter(|(id, e)| {
            let k = known.get(&e.unique);
            vehicle_of(e.kind) == Some(vehicle)
                && flat(e.pos, near) <= NEAR
                && lost.get(id).is_none_or(|&until| until <= tick)
                && !self.work.young.borrow().contains(&e.unique)
                && will_do(&|| k.map_or((false, false), |k| (k.is_tame, k.is_saddled)), k.map_or(0, |k| k.riders.len()), e.pos)
        });
        fits.min_by(|a, b| distance(a.1.pos, near).total_cmp(&distance(b.1.pos, near))).map(|(&id, _)| id)
    }

    /// Clicks on something with what's in the hand, from close by.
    async fn touch_up_close(self: &Rc<Self>, id: u64) -> bool {
        let where_is = || self.entities.borrow().get(&id).map(|e| e.pos);
        for _ in 0..4 {
            let Some(at) = where_is() else { return false };
            if self.reach_to(at) > REACH {
                let goal = Goal::near(block_of(at), 2.0, 2);
                if !self.tread(goal.clone()).await && !self.travel(goal, 1).await {
                    return false;
                }
                continue;
            }
            turn(Step::look(self.face(vec3(at.x, at.y + 0.5, at.z)))).await;
            self.send(send::use_on_entity(id, Touch::Interact, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
            return true;
        }
        false
    }

    async fn get_on(self: &Rc<Self>, id: u64) -> bool {
        let Some(unique) = self.entities.borrow().get(&id).map(|e| e.unique) else { return false };
        if self.is_riding() && self.rides.on.get() != Some(unique) {
            self.get_off().await;
        }
        // Food or a saddle would go to the horse.
        self.hold_weapon();
        wait(2).await;
        for _ in 0..3 {
            if self.rides.on.get() == Some(unique) {
                return true;
            }
            if !self.touch_up_close(id).await {
                break;
            }
            if until(15, || self.rides.on.get() == Some(unique)).await {
                return true;
            }
        }
        self.work.lost.borrow_mut().insert(id, self.tick.get() + 1200);
        false
    }

    async fn get_off(&self) {
        for _ in 0..4 {
            let Some((id, ..)) = self.mount() else { return };
            self.ask_off(id);
            if until(15, || !self.is_riding()).await {
                wait(5).await; // to come down
                return;
            }
        }
    }

    /// Breaks what we put down ourselves, and takes it along again.
    async fn take_along(self: &Rc<Self>, id: u64) {
        let is_ours = |n: &'static str| is_boat_item(n) || n == "minecart";
        for _ in 0..16 {
            let Some(at) = self.entities.borrow().get(&id).map(|e| e.pos) else { break };
            if self.reach_to(at) > 3.0 {
                if !self.travel(Goal::near(block_of(at), 2.5, 2), 1).await {
                    return;
                }
                continue;
            }
            turn(Step::look(self.face(vec3(at.x, at.y + 0.3, at.z)))).await;
            self.strike(id);
            wait(6).await;
        }
        wait(10).await;
        self.collect(&is_ours, 6.0).await;
    }

    // ---- On the way ----

    /// Works out the way, a little in each tick.
    async fn plan_ride(&self, vehicle: Vehicle, from: Pos, to: (f64, f64)) -> Vec<Pos> {
        let mut search = Search::new(vehicle, from, (to.0.floor() as i32, to.1.floor() as i32));
        loop {
            let done = search.run(&self.world.borrow(), SLICE);
            if let Some(way) = done {
                return way;
            }
            turn(Step::default()).await;
        }
    }

    /// Rides along a way to its end. False: it got stuck, or we're no longer on it.
    async fn follow_way(&self, way: &[Pos]) -> bool {
        let Some(&end) = way.last() else { return true };
        let (mut i, mut since) = (0, self.tick.get());
        let mut nearest = f64::INFINITY;
        while let Some((_, vehicle, at, yaw)) = self.mount() {
            let (was, tick) = (i, self.tick.get());
            i = along(way, i, at);
            let left = flat(middle(end), at);
            if left < 1.5 || i + 1 >= way.len() && vehicle == Some(Vehicle::Minecart) {
                return true;
            }
            if i > was || left < nearest - 0.5 {
                (since, nearest) = (tick, left);
            }
            let held_up = tick - since;
            if held_up > STUCK {
                return false;
            }
            let ahead = match vehicle {
                Some(Vehicle::Boat) => 4,
                Some(Vehicle::Horse) => 2,
                _ => 1,
            };
            let to = middle(way[(i + ahead).min(way.len() - 1)]);
            let to = heading(to.x - at.x, to.z - at.z);
            let drive = match vehicle {
                // Up against something: back off for a second, and try again.
                Some(Vehicle::Boat) if held_up > HELD_UP && held_up / 25 % 2 == 0 => Drive { forward: -1.0, left: 0.0, ..row(yaw + BOW, to) },
                Some(Vehicle::Boat) => row(yaw + BOW, to),
                Some(Vehicle::Minecart) => {
                    let (a, b) = (way[i], way[(i + 1).min(way.len() - 1)]);
                    let along = heading(f64::from(b.x - a.x), f64::from(b.z - a.z));
                    Drive { forward: 1.0, look: Some(Look { yaw: along, pitch: 0.0 }), ..Default::default() }
                }
                _ => Drive { forward: 1.0, look: Some(Look { yaw: to, pitch: 0.0 }), ..Default::default() },
            };
            self.rides.drive.set(Some(drive));
            turn(Step::default()).await;
        }
        false
    }

    /// Where a boat or a horse is, as a place on its way.
    fn ridden_cell(&self) -> Option<Pos> {
        let (_, vehicle, at, _) = self.mount()?;
        let p = pos(at.x.floor() as i32, (at.y + 0.1).floor() as i32, at.z.floor() as i32);
        if vehicle != Some(Vehicle::Boat) {
            return Some(p);
        }
        (-1..=1).map(|up| pos(p.x, p.y - up, p.z)).find(|&p| self.is_water(p) && !self.is_water(pos(p.x, p.y + 1, p.z)))
    }

    /// Goes as near to a place as a boat or a horse gets. The map only goes so far, so this is done in stretches.
    async fn ride_towards(&self, vehicle: Vehicle, to: (f64, f64)) {
        let mut misses = 0;
        while let Some(from) = self.ridden_cell().filter(|_| misses < 3) {
            let way = self.plan_ride(vehicle, from, to).await;
            let gain = way.last().map_or(0.0, |&end| off(from, to) - off(end, to));
            if way.len() < 2 || gain < if off(from, to) < 2.0 * WORTH { 1.0 } else { WORTH / 2.0 } {
                return;
            }
            // One that ends right beside us is over before it began: that mustn't go on for ever.
            let is_nearer = |bot: &Bot| bot.ridden_cell().is_some_and(|at| off(from, to) - off(at, to) >= 1.0);
            if !self.follow_way(&way).await || !is_nearer(self) {
                misses += 1;
            }
        }
    }

    /// The rest on foot, and what we say at the end. `began`: where we got on.
    async fn arrive_from(self: &Rc<Self>, vehicle: Vehicle, to: &Target, began: Vec3, ours: Option<u64>) -> Outcome {
        let rode = flat(began, self.position.get());
        self.get_off().await;
        if let Some(id) = ours {
            self.take_along(id).await;
        }
        self.now(format!("Going the rest of the way to {} on foot", to.label));
        let (x, z) = (to.x.floor() as i32, to.z.floor() as i32);
        let goal = Goal { reached: goal_near(x, to.y, z, 1), guess: guess_to(x, to.y, z) };
        let is_there = self
            .travel_with(goal, 3, |t| {
                t.near = 2.2 * STEP;
                t.options.careful = true;
                t.options.dig_penalty = 12.0;
            })
            .await;
        if !is_there {
            let f = self.feet();
            return GiveUp::because(format!(
                "I came {rode:.0} blocks by {}, and can't find a way on foot from {}, {}, {}",
                vehicle.name(),
                f.x,
                f.y,
                f.z
            ));
        }
        self.say(format!("I'm at {}. I came {rode:.0} blocks by {}.", to.label, vehicle.name()));
        Ok(())
    }

    // ---- Boats ----

    /// Water by the shore, from where a boat gets nearer to a place. Without a place any water will do.
    async fn landing(&self, to: Option<(f64, f64)>) -> Option<Pos> {
        let me = self.position.get();
        let mut spots: Vec<Pos> = Vec::new();
        {
            let world = self.world.borrow();
            let found = world.find_where(|k| k.water, |p| !self.is_forbidden(p.x.into(), p.z.into()) && floats(&world, p), me, 1500);
            for (p, _) in found {
                if spots.len() < LANDINGS && spots.iter().all(|s| flat(middle(*s), middle(p)) >= APART) {
                    spots.push(p);
                }
            }
        }
        let Some(to) = to else { return spots.first().copied() };
        let far = (me.x - to.0).hypot(me.z - to.1);
        for spot in spots {
            let way = self.plan_ride(Vehicle::Boat, spot, to).await;
            if way.last().is_some_and(|&end| off(spot, to) - off(end, to) >= WORTH && far - off(end, to) >= WORTH) {
                return Some(spot);
            }
        }
        None
    }

    /// Puts a boat on the water, or a minecart on a rail. Returns its id.
    async fn launch(self: &Rc<Self>, vehicle: Vehicle, at: Pos) -> Outcome<u64> {
        let fits = |n: &str| if vehicle == Vehicle::Boat { is_boat_item(n) } else { n == "minecart" };
        let newest = || {
            let entities = self.entities.borrow();
            entities.iter().rev().find(|(_, e)| vehicle_of(e.kind) == Some(vehicle) && flat(e.pos, middle(at)) < 3.0).map(|(&id, _)| id)
        };
        let before = newest();
        for _ in 0..3 {
            if !self.stand_firm(Goal::in_reach_of(at, 3.5), false).await {
                break;
            }
            let Some(slot) = self.bag.find(fits) else { break };
            if !self.hold(slot, PLACE_SLOT).await {
                break;
            }
            turn(Step::look(self.face(middle(at)))).await;
            self.click(at, 1);
            if until(20, || newest() != before).await
                && let Some(id) = newest()
            {
                self.refresh_bag();
                return Ok(id);
            }
            self.refresh_bag();
            wait(20).await;
        }
        GiveUp::because(format!("I couldn't put the {} down at {}, {}, {}", vehicle.name(), at.x, at.y, at.z))
    }

    async fn ride_boat(self: &Rc<Self>, to: Option<Target>, near: Vec3) -> Outcome {
        let goal = to.as_ref().map(|t| (t.x, t.z));
        let on_boat = || self.mount().is_some_and(|m| m.1 == Some(Vehicle::Boat));
        let mut ours = None;
        if !on_boat() {
            // Somebody else's boat has a seat for us too, but goes where they want.
            let seats = if to.is_some() { 1 } else { 2 };
            let is_on_water = |at: Vec3| (0..=1).any(|d| self.is_water(pos(at.x.floor() as i32, at.y.floor() as i32 - d, at.z.floor() as i32)));
            let boat = self.to_ride(Vehicle::Boat, near, |_, riders, at| riders < seats && (goal.is_none() || is_on_water(at) || riders > 0));
            let boat = match (boat, goal) {
                (Some(id), Some(to)) => {
                    let at = self.entities.borrow().get(&id).map(|e| e.pos);
                    let from = at.map(|at| pos(at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32));
                    let way = if let Some(from) = from { self.plan_ride(Vehicle::Boat, from, to).await } else { Vec::new() };
                    let is_worth_it = way.first().zip(way.last()).is_some_and(|(&a, &b)| off(a, to) - off(b, to) >= WORTH);
                    is_worth_it.then_some(id)
                }
                (boat, _) => boat,
            };
            let is_in = if let Some(id) = boat {
                self.now("Getting in the boat");
                self.get_on(id).await
            } else {
                false
            };
            if !is_in {
                self.now("Looking for water that a boat can use");
                let Some(at) = self.landing(goal).await else {
                    return GiveUp::because(match &to {
                        Some(t) => format!(
                            "I see no water here that would bring me nearer to {}. Take me to the shore, or say \"go to\" and I'll walk",
                            t.label
                        ),
                        None => "I see no water here that's wide enough for a boat".into(),
                    });
                };
                if self.bag.find(is_boat_item).is_none() {
                    self.now("Making a boat");
                    self.obtain("oak_boat", 1).await?;
                }
                self.now("Putting the boat on the water");
                let id = self.launch(Vehicle::Boat, at).await?;
                if !self.get_on(id).await {
                    return GiveUp::because("I couldn't get in the boat");
                }
                ours = Some(id);
            }
        }
        let Some(to) = to else {
            self.say("I'm in the boat. Say \"get out\" when I should get out.");
            return Ok(());
        };
        self.now(format!("Going to {} by boat", to.label));
        let began = self.position.get();
        self.ride_towards(Vehicle::Boat, (to.x, to.z)).await;
        self.arrive_from(Vehicle::Boat, &to, began, ours).await
    }

    // ---- Horses ----

    async fn ride_horse(self: &Rc<Self>, to: Option<Target>, near: Vec3) -> Outcome {
        if !self.mount().is_some_and(|m| m.1 == Some(Vehicle::Horse)) {
            let ready = self.to_ride(Vehicle::Horse, near, |tame, riders, _| tame() == (true, true) && riders == 0);
            let id = match ready {
                Some(id) => id,
                None => self.saddle_up(near).await?,
            };
            self.now("Getting on the horse");
            if !self.get_on(id).await {
                return GiveUp::because("I couldn't get on the horse. Take it out of its pen, or bring it closer");
            }
        }
        let Some(to) = to else {
            self.say("I'm on the horse. Say \"get off\" when I should get off.");
            return Ok(());
        };
        self.now(format!("Going to {} on horseback", to.label));
        let began = self.position.get();
        self.ride_towards(Vehicle::Horse, (to.x, to.z)).await;
        if flat(began, self.position.get()) < WORTH / 2.0 && !self.is_at(&to) {
            self.get_off().await;
            return GiveUp::because("the horse can't get out of here, or not that way. It needs a way two blocks wide, without water or fences");
        }
        self.arrive_from(Vehicle::Horse, &to, began, None).await
    }

    /// Puts our saddle on a tame horse that has none.
    async fn saddle_up(self: &Rc<Self>, near: Vec3) -> Outcome<u64> {
        let Some(id) = self.to_ride(Vehicle::Horse, near, |tame, riders, _| tame().0 && riders == 0) else {
            return GiveUp::because("I see no tame horse here. Bring me to one, or tame one first");
        };
        let Some(slot) = self.bag.has("saddle") else {
            return GiveUp::because("the horse has no saddle, and neither have I. Give me one");
        };
        self.now("Saddling the horse");
        let is_saddled = || {
            let unique = self.entities.borrow().get(&id).map(|e| e.unique);
            unique.is_some_and(|u| self.rides.known.borrow().get(&u).is_some_and(|k| k.is_saddled))
        };
        for _ in 0..3 {
            if self.hold(slot, PLACE_SLOT).await && self.touch_up_close(id).await && until(20, is_saddled).await {
                self.refresh_bag();
                return Ok(id);
            }
        }
        GiveUp::because("I couldn't put the saddle on the horse")
    }

    // ---- Minecarts ----

    /// The rail under a cart.
    fn rail_at(&self, at: Vec3) -> Option<Pos> {
        let p = pos(at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32);
        [0, -1, 1].map(|up| pos(p.x, p.y + up, p.z)).into_iter().find(|&p| is_rail(self.block_name(p)))
    }

    /// The rails to follow from one on: those that come nearest to a place, or else the longer way.
    fn line_to(&self, from: Pos, to: Option<(f64, f64)>) -> Vec<Pos> {
        let mut both = lines(&self.world.borrow(), from);
        let Some(to) = to else {
            both.sort_by_key(Vec::len);
            let [_, longest] = both;
            return longest;
        };
        for line in &mut both {
            let nearest = (0..line.len()).min_by(|&a, &b| off(line[a], to).total_cmp(&off(line[b], to))).unwrap_or(0);
            line.truncate(nearest + 1);
        }
        let left = |line: &Vec<Pos>| line.last().map_or(f64::INFINITY, |&p| off(p, to));
        both.into_iter().min_by(|a, b| left(a).total_cmp(&left(b))).unwrap_or_default()
    }

    async fn ride_cart(self: &Rc<Self>, to: Option<Target>, near: Vec3) -> Outcome {
        let goal = to.as_ref().map(|t| (t.x, t.z));
        let is_worth_it = |line: &[Pos]| match (goal, line) {
            (Some(to), [first, .., last]) => off(*first, to) - off(*last, to) >= WORTH,
            (None, line) => line.len() > 3,
            _ => false,
        };
        let leads_nowhere = || {
            GiveUp::because(match &to {
                Some(t) => format!("the rails here don't lead towards {}", t.label),
                None => "these rails end right here".to_owned(),
            })
        };
        let mut ours = None;
        if !self.mount().is_some_and(|m| m.1 == Some(Vehicle::Minecart)) {
            let leads = |at: Vec3| self.rail_at(at).is_some_and(|p| is_worth_it(&self.line_to(p, goal)));
            if let Some(id) = self.to_ride(Vehicle::Minecart, near, |_, riders, at| riders == 0 && leads(at)) {
                self.now("Getting in the minecart");
                if !self.get_on(id).await {
                    return GiveUp::because("I couldn't get in the minecart");
                }
            } else {
                let rail = self.world.borrow().find(|k| is_rail(k.name), near, 1).first().map(|f| f.0);
                let Some(rail) = rail.filter(|&p| flat(middle(p), near) <= NEAR) else { return GiveUp::because("I see no rails here") };
                if !is_worth_it(&self.line_to(rail, goal)) {
                    return leads_nowhere();
                }
                if self.bag.has("minecart").is_none() {
                    return GiveUp::because("I see no empty minecart on these rails, and I have none. Give me one, or say \"make a minecart\"");
                }
                self.now("Putting the minecart on the rails");
                let id = self.launch(Vehicle::Minecart, rail).await?;
                if !self.get_on(id).await {
                    return GiveUp::because("I couldn't get in the minecart");
                }
                ours = Some(id);
            }
        }
        self.now("Riding the minecart");
        let began = self.position.get();
        let (mut behind, mut last): (Option<Pos>, Option<Pos>) = (None, None);
        // The rails may go on where the map had ended.
        while let Some(rail) = self.mount().and_then(|m| self.rail_at(m.2)) {
            let mut line = self.line_to(rail, goal);
            if let (None, Some(back)) = (goal, behind) {
                let on = lines(&self.world.borrow(), rail).into_iter().find(|l| !l.contains(&back));
                line = on.unwrap_or_default();
            }
            if line.len() < 3 || last.replace(rail) == Some(rail) || !self.follow_way(&line).await {
                break;
            }
            behind = line.len().checked_sub(3).map(|i| line[i]);
        }
        if let Some(to) = to {
            return self.arrive_from(Vehicle::Minecart, &to, began, ours).await;
        }
        let rode = flat(began, self.position.get());
        self.get_off().await;
        if let Some(id) = ours {
            self.take_along(id).await;
        }
        let f = feet_of(self.position.get());
        self.say(format!("I rode the minecart for {rode:.0} blocks, to {}, {}, {}.", f.x, f.y, f.z));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boat_turns_the_short_way_round() {
        assert_eq!(turn_to(170.0, -170.0), 20.0);
        assert_eq!(turn_to(-90.0, -100.0), -10.0);
        let left = |bow, to| (row(bow, to).left, row(bow, to).forward);
        assert_eq!(left(0.0, 0.0), (0.0, 1.0));
        assert_eq!(left(0.0, 20.0), (-1.0, 1.0), "a little to the right while going on");
        assert_eq!(left(0.0, -120.0), (1.0, 0.0), "far to the left on the spot");
    }

    #[test]
    fn we_are_at_the_nearest_place_ahead() {
        let way: Vec<Pos> = (0..30).map(|x| pos(x, 63, 0)).collect();
        assert_eq!(along(&way, 0, vec3(5.5, 64.0, 2.0)), 5);
        assert_eq!(along(&way, 8, vec3(5.5, 64.0, 2.0)), 8, "never back");
        assert_eq!(along(&way, 29, vec3(5.5, 64.0, 2.0)), 29);
    }

    #[test]
    fn what_there_is_to_ride() {
        assert_eq!(vehicle_named("Boats"), Some(Vehicle::Boat));
        assert_eq!(vehicle_named("donkey"), Some(Vehicle::Horse));
        assert_eq!(vehicle_named("cow"), None);
        assert!(is_boat_item("oak_boat") && is_boat_item("bamboo_raft") && !is_boat_item("oak_chest_boat"));
    }
}
