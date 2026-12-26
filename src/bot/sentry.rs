//! Guarding a place, such as home: goes round it, fights off the mobs that come near, and players who attack us there.
//!
//! Nothing tells us who hurt whom, so that's worked out from who swung at them, or shot, at that very moment. One blow
//! may be a slip and only gets a warning. Visitors who do nothing are left alone.
//!
//! The bots of one program that guard the same place spread out around it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::lasting;
use super::entities::{LONG_AGO, Player};
use super::fight::{REACH, is_hostile, is_too_strong};
use super::housekeeping::FILLING_UP;
use super::orders::{HOME_ELSEWHERE, NO_HOME, coordinate};
use super::script::{Look, Step, turn, wait, within};
use super::survive::{Errand, Passage};
use super::travel::apart;
use super::walk::{distance, feet_of, flat, heading, middle};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::packets::{Event, entity_event};
use crate::proto::{Pos, Vec3, pos, vec3};

/// How far we guard each way.
const USUAL_RADIUS: i32 = 24;
pub const LEAST_RADIUS: i32 = 4;
pub const MOST_RADIUS: i32 = 48;
/// How far below and above its middle.
const DOWN: f64 = 6.0;
const UP: f64 = 12.0;
/// So much further off than that we go back before anything else.
const STRAYED: f64 = 12.0;

/// The round has so many stops, this far out as a share of the radius, but never further than so many blocks. Every so
/// many ticks it's on to the next, by the server's clock, so that several of us stay apart. We look about for this long at
/// the least.
const STOPS: i64 = 6;
const OUT: f64 = 0.6;
const FARTHEST: f64 = 20.0;
const EVERY: i64 = 240;
const LOOK_OUT: i64 = 60;
/// The longest walk from one stop to the next, in ticks.
const WALK: u32 = 600;
/// So many failed tries to get back before we give up.
const MOST_MISSES: u32 = 5;

/// Ticks between two looks for something to go after.
const OFTEN: i64 = 5;
/// Close enough to go at it as in any other fight, and to shoot at it.
const AT_IT: f64 = 7.0;
const IN_SHOT: f64 = 20.0;
/// Without getting any closer for so long, there's no way there. Then it's left alone for a while.
const NO_CLOSER: i64 = 100;
const REST: i64 = 400;
/// With less health than this we don't go after anything, and when we're at it already, with less than that.
const FIT: f64 = 12.0;
const HURT: f64 = 8.0;
/// So many of us go for one mob, and one that another is nearer to counts as this much further off.
const EACH: usize = 2;
const TAKEN: f64 = 10.0;

/// The event for somebody getting hurt.
const HURT_EVENT: u8 = 2;
/// Whoever swung within so many ticks of it, from this close and facing them, did it.
const MOMENT: i64 = 4;
const ARM: f64 = 4.5;
const FACING: f64 = 45.0;
/// The same for a shot, which takes a while to get there.
const FLIGHT: i64 = 40;
const AIMING: f64 = 20.0;
/// With a mob that's after them this near, it may as well have been that.
const MOB_NEAR: f64 = 4.0;
/// So many blows within so many ticks make an attacker.
const BLOWS: usize = 2;
const SPREE: i64 = 600;
/// Whoever was hit first may hit back for so long.
const GRUDGE: i64 = 600;
/// How long after we last saw an attacker about we still know them.
const REMEMBERED: i64 = 1200;
/// The longest a duel lasts that a bot has agreed to.
const TRUCE: i64 = 6000;

const NO_NUMBERS: &str = "Those coordinates aren't numbers. Say something like guard at 100 64 -200.";

/// The place we guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Post {
    pub at: Pos,
    pub radius: i32,
}

impl Post {
    fn is_level(&self, p: Vec3) -> bool {
        (-DOWN..=UP).contains(&(p.y - f64::from(self.at.y)))
    }

    /// Whether something with its feet there is on our ground.
    pub fn covers(&self, feet: Vec3) -> bool {
        self.is_level(feet) && flat(feet, middle(self.at)) <= f64::from(self.radius)
    }

    /// The same with room to follow someone a little way.
    pub fn is_about(&self, feet: Vec3) -> bool {
        flat(feet, middle(self.at)) <= f64::from(self.radius) + STRAYED
    }
}

/// A mob that we're on our way to.
#[derive(Clone, Copy)]
struct Chase {
    mob: u64,
    /// The closest we've got, and when.
    closest: f64,
    closer: i64,
}

/// Somebody hit somebody.
#[derive(Clone, Debug, PartialEq)]
struct Blow {
    by: String,
    on: String,
    tick: i64,
}

/// What a bot remembers about guarding a place.
#[derive(Default)]
pub struct Memory {
    post: Cell<Option<Post>>,
    /// On our round nothing is dug and nothing built.
    gently: Cell<bool>,
    chase: Cell<Option<Chase>>,
    /// Who has just been hurt, and when.
    hurts: RefCell<Vec<(String, i64)>>,
    /// When which player last shot something, by unique id.
    shots: RefCell<FxHashMap<i64, i64>>,
    /// Where all players were and which way they looked, over the last few ticks.
    seen: RefCell<VecDeque<(i64, Vec<Sighting>)>>,
    blows: RefCell<Vec<Blow>>,
    /// Players who attacked us, and until when we remember that.
    raiders: RefCell<FxHashMap<String, i64>>,
    /// Players in a duel that one of us agreed to, and until when at the latest.
    truces: RefCell<FxHashMap<String, i64>>,
}

impl Memory {
    pub(super) fn post(&self) -> Option<Post> {
        self.post.get()
    }

    pub(super) fn is_gentle(&self) -> bool {
        self.gently.get()
    }
}

// ---- Sharing it out ----

/// Who guards what: the server, the dimension, the middle of the place and the bot.
static ON_GUARD: Mutex<Vec<(String, i32, Pos, String)>> = Mutex::new(Vec::new());

fn on_guard() -> MutexGuard<'static, Vec<(String, i32, Pos, String)>> {
    ON_GUARD.lock().unwrap_or_else(|e| e.into_inner())
}

/// We're on guard until this is dropped.
struct Shift<'a> {
    bot: &'a Bot,
    entry: (String, i32, Pos, String),
}

impl Shift<'_> {
    fn begin(bot: &Bot, post: Post) -> Shift<'_> {
        let entry = (bot.life.settings.server(), bot.world.borrow().dimension, post.at, bot.life.player().to_string());
        on_guard().push(entry.clone());
        bot.work.sentry.post.set(Some(post));
        Shift { bot, entry }
    }

    /// Everyone who guards this place, by name. The bots of another program count if they're about: we can't tell what
    /// they're doing.
    fn team(&self, post: Post) -> Vec<String> {
        let (server, dimension, at, _) = &self.entry;
        let mut team: Vec<String> = on_guard().iter().filter(|e| e.0 == *server && e.1 == *dimension && e.2 == *at).map(|e| e.3.clone()).collect();
        let players = self.bot.players.borrow();
        team.extend(players.iter().filter(|p| !p.gone && post.covers(p.pos) && self.bot.life.friends.include(&p.name)).map(|p| p.name.clone()));
        team.sort();
        team.dedup();
        team
    }
}

impl Drop for Shift<'_> {
    fn drop(&mut self) {
        let mut all = on_guard();
        if let Some(i) = all.iter().position(|e| *e == self.entry) {
            all.swap_remove(i);
        }
        self.bot.work.sentry.post.set(None);
        self.bot.work.sentry.chase.set(None);
    }
}

/// While this is around, nothing is dug and nothing built on the way.
struct Gently<'a>(&'a Cell<bool>);

impl<'a> Gently<'a> {
    fn begin(gently: &'a Cell<bool>) -> Gently<'a> {
        gently.set(true);
        Gently(gently)
    }
}

impl Drop for Gently<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// The stops of the round: the direction of the next one, for one of so many bots.
fn direction(leg: i64, number: usize, bots: usize) -> f64 {
    ((leg % STOPS) as f64 / STOPS as f64 + number as f64 / bots.max(1) as f64) * std::f64::consts::TAU
}

// ---- Who did it ----

/// Where a player was at some moment, and which way they looked.
struct Sighting {
    unique: i64,
    at: Vec3,
    yaw: f64,
}

/// Somebody who may have hurt someone else.
struct Suspect {
    name: String,
    at: Vec3,
    yaw: f64,
    swung: i64,
    shot: i64,
}

/// Who hurt somebody at that moment. None: nobody we can tell.
fn culprit(victim: Vec3, tick: i64, suspects: &[Suspect]) -> Option<&str> {
    let off = |s: &Suspect| ((s.yaw - heading(victim.x - s.at.x, victim.z - s.at.z) + 540.0).rem_euclid(360.0) - 180.0).abs();
    // Right on top of each other the direction says nothing.
    let faces = |s: &Suspect, most: f64| flat(s.at, victim) < 0.7 || off(s) <= most;
    let hit = |s: &&Suspect| (s.swung - tick).abs() <= MOMENT && distance(s.at, victim) <= ARM && faces(s, FACING);
    let shot = |s: &&Suspect| (0..=FLIGHT).contains(&(tick - s.shot)) && faces(s, AIMING);
    let near = |a: &&Suspect, b: &&Suspect| distance(a.at, victim).total_cmp(&distance(b.at, victim));
    suspects.iter().filter(hit).min_by(near).or_else(|| suspects.iter().filter(shot).min_by(near)).map(|s| s.name.as_str())
}

/// How many blows someone has struck lately without having been hit by the same one first.
fn unprovoked(blows: &[Blow], by: &str, tick: i64) -> usize {
    let is_answer = |b: &Blow| blows.iter().any(|a| a.by == b.on && a.on == b.by && a.tick < b.tick && b.tick - a.tick <= GRUDGE);
    blows.iter().filter(|b| b.by == by && tick - b.tick <= SPREE && !is_answer(b)).count()
}

/// The names in "Duel with Alex and Sam: first to 7 health loses!".
fn duellists(message: &str) -> Option<Vec<String>> {
    let (names, _) = message.strip_prefix("Duel with ")?.split_once(": ")?;
    Some(names.split(" and ").map(str::to_owned).collect())
}

// ---- The order ----

#[derive(Debug, PartialEq)]
enum Where {
    Home,
    /// Where whoever asks is, or where the bot is.
    Here,
    At([String; 3]),
    Named(String),
}

/// `home|here|at x y z|place <name> [how far]`. None: it's not a place.
fn read(args: &[&str]) -> Option<(Where, i32)> {
    let far = |rest: &[&str]| match rest {
        [] => Some(USUAL_RADIUS),
        [n] => n.parse().ok().filter(|n| (LEAST_RADIUS..=MOST_RADIUS).contains(n)),
        _ => None,
    };
    match args {
        ["home", rest @ ..] => Some((Where::Home, far(rest)?)),
        ["here", rest @ ..] => Some((Where::Here, far(rest)?)),
        ["at", x, y, z, rest @ ..] => Some((Where::At([x, y, z].map(|a| (*a).to_owned())), far(rest)?)),
        ["place", name @ .., n] if !name.is_empty() && n.parse::<i32>().is_ok() => Some((Where::Named(name.join(" ")), far(&[n])?)),
        ["place", name @ ..] if !name.is_empty() => Some((Where::Named(name.join(" ")), USUAL_RADIUS)),
        _ => None,
    }
}

/// Whether the words after `guard` stand for a place, and not a player.
pub(super) fn is_place(args: &[&str]) -> bool {
    matches!(args, ["home" | "here" | "at" | "place", ..])
}

/// The same, and they're written as they should be.
pub(super) fn is_order(args: &[&str]) -> bool {
    read(args).is_some()
}

impl Bot {
    /// `guard home`, `guard here`, `guard at x y z` or `guard place <name>`, and how far around it.
    pub(super) fn order_guard_place(self: &Rc<Self>, args: &[&str], sender: &str) {
        let Some((place, radius)) = read(args) else {
            return self.usage(&format!("guard home|here|at <x> <y> <z>|place <name> [how far, {LEAST_RADIUS} to {MOST_RADIUS}]"));
        };
        let me = self.position.get();
        let at = |p: Pos| format!("{}, {}, {}", p.x, p.y, p.z);
        let (middle, label) = match place {
            Where::Home if self.is_home_elsewhere() => return self.refuse(HOME_ELSEWHERE),
            Where::Home => match self.home() {
                Some(chest) => (chest, "home".to_owned()),
                None => return self.refuse(NO_HOME),
            },
            Where::Here => {
                let asker = if self.life.quiet.get() { None } else { self.player_in_view(sender) };
                let p = asker.map_or(self.feet(), |p| feet_of(p.pos));
                (p, at(p))
            }
            Where::At([x, y, z]) => {
                let (Some(x), Some(y), Some(z)) = (coordinate(&x, me.x), coordinate(&y, self.feet().y.into()), coordinate(&z, me.z)) else {
                    return self.refuse(NO_NUMBERS);
                };
                let p = pos(x.floor() as i32, y.floor() as i32, z.floor() as i32);
                (p, at(p))
            }
            Where::Named(name) => match self.destination(&name) {
                Ok(t) => (pos(t.x.floor() as i32, t.y.unwrap_or(self.feet().y), t.z.floor() as i32), t.label),
                Err(why) => return self.refuse(why),
            },
        };
        if !self.life.settings.survival {
            return self.refuse("I can't fight: \"survival\" is off in my settings.");
        }
        let post = Post { at: middle, radius };
        let dimension = self.world.borrow().dimension;
        self.stand_down("starting guard duty");
        self.say(format!("Guarding {label} and {radius} blocks around it, until you say stop."));
        self.start_task(format!("guarding {label}"), move |bot| {
            let label = label.clone();
            async move { bot.guard_place(post, dimension, &label).await }
        });
    }

    // ---- On guard ----

    fn is_armed(&self) -> bool {
        self.has_at_least("iron", "sword") && self.has_at_least("iron", "chestplate")
    }

    /// Goes round the place until told to stop. What comes near is dealt with in between, by `defend` and `mind_raiders`.
    async fn guard_place(self: &Rc<Self>, post: Post, dimension: i32, label: &str) -> Outcome {
        if self.world.borrow().dimension != dimension {
            return GiveUp::because(format!("I'm in another dimension than {label} now"));
        }
        if !self.is_armed() {
            self.arm_from_chests().await;
        }
        if !self.is_armed() {
            self.now(format!("Gearing up to guard {label}"));
            if let Err(why) = self.gear("iron").await {
                self.say(format!("I couldn't get all the gear I wanted: {why}. I'll stand guard as I am."));
            }
        }
        let mut misses = 0;
        self.go_to_post(post, label, &mut misses).await?;
        let shift = Shift::begin(self, post);
        loop {
            if !post.is_about(self.position.get()) {
                self.go_to_post(post, label, &mut misses).await?;
            }
            self.see_to_supplies(post).await;
            self.now(format!("Guarding {label}"));
            let _gently = Gently::begin(&self.work.sentry.gently);
            let team = shift.team(post);
            let number = team.iter().position(|n| **n == *self.life.player()).unwrap_or(0);
            let leg = self.tick.get() / EVERY;
            if let Some(stop) = self.stop_at(post, direction(leg, number, team.len())) {
                within(WALK, self.tread(Goal::near(stop, 1.0, 2))).await;
            }
            self.collect(&|name| self.bag.wants(name), 8.0).await;
            self.look_out((leg + 1) * EVERY).await;
        }
    }

    /// Gets to the place, digging nothing that's built.
    async fn go_to_post(self: &Rc<Self>, post: Post, label: &str, misses: &mut u32) -> Outcome {
        let near = f64::from(post.radius).min(8.0);
        while !(apart(self.feet(), post.at) <= f64::from(post.radius) && post.is_level(middle(self.feet()))) {
            self.now(format!("Going to {label}"));
            if self.travel_with(Goal::near(post.at, near, DOWN as i32), 4, |trip| trip.options.careful = true).await {
                break;
            }
            *misses += 1;
            if *misses >= MOST_MISSES {
                return GiveUp::because(format!("I can't find a way to {label}. Clear one, or show me another place"));
            }
            wait(100).await;
        }
        *misses = 0;
        Ok(())
    }

    /// Somewhere to stand in that direction, on about the same height as the middle.
    fn stop_at(&self, post: Post, direction: f64) -> Option<Pos> {
        let out = (f64::from(post.radius) * OUT).min(FARTHEST);
        let world = self.world.borrow();
        // Nearer in where there's nothing to stand on, or it's a pen.
        [1.0, 0.8, 0.6, 0.4].into_iter().find_map(|share| {
            let (x, z) = (post.at.x + (direction.cos() * out * share).round() as i32, post.at.z + (direction.sin() * out * share).round() as i32);
            let y = (0..=DOWN as i32).flat_map(|d| [post.at.y + d, post.at.y - d]).find(|&y| world.stand(x, y, z))?;
            let p = pos(x, y, z);
            let is_field = world.at(pos(x, y - 1, z)).is_some_and(|k| k.name == "farmland");
            (!is_field && self.may_go(p) && !self.is_in_pen(middle(p))).then_some(p)
        })
    }

    /// Stands and looks all around until then, and sorts out its gear.
    async fn look_out(self: &Rc<Self>, till: i64) {
        let _patient = self.work.watch.patiently();
        let (began, from) = (self.tick.get(), self.look.get().yaw);
        while self.tick.get() < till.max(began + LOOK_OUT) {
            let since = self.tick.get() - began;
            if since % 10 == 0 && !(self.wear_best() || self.ready_weapon() || self.ready_shield() || self.ready_kit()) {
                self.hold_weapon();
            }
            turn(Step::look(Look { yaw: from + 60.0 * (since / 20) as f64, pitch: 0.0 })).await;
        }
    }

    /// Food, armour that's gone, and a bag that's filling up.
    async fn see_to_supplies(self: &Rc<Self>, post: Post) {
        self.feed().await;
        if !self.is_armed() {
            self.arm_from_chests().await;
        }
        let is_home = self.home().is_some_and(|h| apart(h, post.at) <= f64::from(post.radius)) && !self.is_home_elsewhere();
        if self.life.settings.auto_store && is_home && self.bag.free_slots() <= FILLING_UP && !self.loot(None).is_empty() {
            self.put_away(None).await;
        }
    }

    /// Takes the weapons and armour we lack out of the chests at home.
    async fn arm_from_chests(self: &Rc<Self>) {
        const NEAR: f64 = 100.0;
        if self.is_home_elsewhere() || self.home().is_none_or(|h| apart(self.feet(), h) > NEAR) {
            return;
        }
        let pieces = ["sword", "chestplate", "leggings", "helmet", "boots"].into_iter().filter(|kind| !self.has_at_least("iron", kind));
        let best = |kind: &str| ["netherite", "diamond", "iron"].iter().map(|m| lasting(&format!("{m}_{kind}"))).find(|n| self.in_stock(n) > 0);
        let mut wanted: Vec<(&'static str, i32)> = pieces.filter_map(best).map(|name| (name, 1)).collect();
        if !self.bag.has_shield() && self.count("shield") == 0 && self.in_stock("shield") > 0 {
            wanted.push(("shield", 1));
        }
        if wanted.is_empty() || self.go_to_chests().await.is_err() {
            return;
        }
        for (name, count) in wanted {
            self.take_from_stock(name, count).await;
        }
        self.dress().await;
    }

    // ---- Mobs ----

    /// The mob to go for: the nearest one on our ground that isn't hidden away in a cave.
    fn find_intruder(&self, post: Post) -> Option<Chase> {
        let (memory, tick, me) = (&self.work.sentry, self.tick.get(), self.position.get());
        let old = memory.chase.get();
        let mates: Vec<Vec3> = {
            let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
            let all = on_guard();
            let names = all.iter().filter(|e| e.0 == server && e.1 == dimension && e.2 == post.at && *e.3 != *self.life.player());
            names.filter_map(|e| self.player_in_view(&e.3)).map(|p| p.pos).collect()
        };
        let cost = |id: u64, at: Vec3| {
            let far = distance(at, me);
            let nearer = mates.iter().filter(|&&p| distance(at, p) < far).count();
            // Sees one through before the next.
            let is_same = old.is_some_and(|c| c.mob == id);
            (nearer < EACH || is_same).then_some(far + TAKEN * nearer as f64 - if is_same { TAKEN } else { 0.0 })
        };
        let entities = self.entities.borrow();
        let flies = |kind: &str| matches!(kind, "ghast" | "phantom" | "vex");
        let mobs = entities.iter().filter(|(_, e)| {
            is_hostile(e.kind) && !is_too_strong(e.kind) && tick >= e.dull && post.covers(e.pos) && (!flies(e.kind) || self.has_bow())
        });
        let mobs = mobs.filter(|(_, e)| self.can_see(e.pos) || self.is_under_sky(e.pos));
        let (mob, _) = mobs.filter_map(|(&id, e)| Some((id, cost(id, e.pos)?))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some(old.filter(|c| c.mob == mob).unwrap_or(Chase { mob, closest: f64::INFINITY, closer: tick }))
    }

    /// Whether there's nothing but leaves above.
    fn is_under_sky(&self, feet: Vec3) -> bool {
        const HIGH: i32 = 48;
        let (world, p) = (self.world.borrow(), feet_of(Vec3 { y: feet.y + crate::game::physics::EYE, ..feet }));
        (2..HIGH).all(|up| world.kind(p.x, p.y + up, p.z).is_none_or(|k| !k.bulk || k.leaves))
    }

    /// Goes after what has come onto the ground we guard. What's right by us is dealt with before this.
    pub(super) fn defend(self: &Rc<Self>) -> Option<Step> {
        let (memory, tick) = (&self.work.sentry, self.tick.get());
        let post = memory.post()?;
        let was = memory.chase.get();
        if tick % OFTEN == 0 || was.is_some_and(|c| !self.entities.borrow().contains_key(&c.mob)) {
            let is_busy = self.survival.duel().is_some()
                || self.survival.passage.get() != Passage::No
                || self.is_riding()
                || self.survival.is_eating()
                || was.is_none() && self.bag.screen.get().is_some();
            let is_fit = self.health.get() >= if was.is_some() { HURT } else { FIT } && !self.is_unarmed();
            let is_ready = !is_busy && is_fit && post.is_about(self.position.get());
            memory.chase.set(if is_ready { self.find_intruder(post) } else { None });
        }
        let Some(mut chase) = memory.chase.get() else {
            if was.is_some() && !self.survival.fight.is_on() {
                self.survival.drop_errand();
            }
            return None;
        };
        let foe = self.entities.borrow().get(&chase.mob).map(|e| self.mob(chase.mob, e))?;
        if was.is_none_or(|c| c.mob != chase.mob) {
            self.log(format!("Going after a {} {:.0} blocks away", super::bag::spaced(foe.kind), foe.far));
        }
        if (foe.far <= AT_IT || self.has_bow() && foe.far <= IN_SHOT) && self.can_see(foe.at) {
            (chase.closest, chase.closer) = (foe.far, tick);
            memory.chase.set(Some(chase));
            return Some(self.fight_mob(foe));
        }
        if foe.far < chase.closest - 1.0 {
            (chase.closest, chase.closer) = (foe.far, tick);
            memory.chase.set(Some(chase));
        } else if tick - chase.closer > NO_CLOSER {
            if let Some(e) = self.entities.borrow_mut().get_mut(&chase.mob) {
                e.dull = tick + REST;
            }
            memory.chase.set(None);
            self.survival.drop_errand();
            return None;
        }
        let step = self.travel_to(Errand::Mob(foe.id), foe.at).unwrap_or_default();
        let sprint = step.sprint || step.push.is_some() && !step.jump && foe.far > REACH && self.is_fresh();
        Some(Step { sprint, ..step })
    }

    // ---- Players ----

    /// One of us: a bot, or someone we take orders from.
    fn is_one_of_us(&self, name: &str) -> bool {
        *name == *self.life.player() || self.life.friends.include(name) || self.life.listeners.include(name)
    }

    /// Takes note of who gets hurt, who shoots and who dies.
    pub(super) fn watch_players(&self, event: &Event) {
        let (memory, tick) = (&self.work.sentry, self.tick.get());
        if memory.post().is_none() {
            // Off guard, only what's done to us matters: see `backoff`.
            if matches!(event, Event::EntityEvent { id, event: HURT_EVENT, .. } if *id == self.me.get()) && self.is_player_by() {
                memory.hurts.borrow_mut().push((self.life.player().to_string(), tick));
            }
            return;
        }
        match event {
            Event::EntityEvent { id, event: HURT_EVENT, .. } => {
                let name = if *id == self.me.get() { Some(self.life.player().to_string()) } else { self.name_by_id(*id) };
                memory.hurts.borrow_mut().extend(name.map(|n| (n, tick)));
            }
            Event::EntityEvent { id, event: entity_event::DEATH, .. } => {
                if let Some(name) = self.name_by_id(*id) {
                    memory.raiders.borrow_mut().remove(&name);
                    memory.blows.borrow_mut().retain(|b| b.by != name);
                }
            }
            _ => {}
        }
    }

    fn name_by_id(&self, id: u64) -> Option<String> {
        self.players.borrow().iter().find(|p| p.id == Some(id)).map(|p| p.name.clone())
    }

    /// Something was shot, by whoever has this unique id.
    pub(super) fn note_archer(&self, owner: Option<i64>) {
        if let Some(owner) = owner.filter(|_| self.work.sentry.post().is_some()) {
            self.work.sentry.shots.borrow_mut().insert(owner, self.tick.get());
        }
    }

    /// Other bots say with whom they duel, and when it's over. That's no attack.
    pub(super) fn hear_of_duel(&self, sender: &str, message: &str) {
        if !self.life.friends.include(sender) {
            return;
        }
        let mut truces = self.work.sentry.truces.borrow_mut();
        if let Some(names) = duellists(message) {
            truces.extend(names.into_iter().map(|n| (n, self.tick.get() + TRUCE)));
        } else if message.starts_with("Duel w") || message.starts_with("I yield to ") {
            truces.retain(|name, _| !message.contains(name.as_str()));
        }
    }

    /// Works out who is attacking us, and takes them on.
    pub(super) fn mind_raiders(self: &Rc<Self>) {
        let (memory, tick) = (&self.work.sentry, self.tick.get());
        if memory.post().is_some() || self.is_player_by() || !memory.hurts.borrow().is_empty() {
            self.note_sightings(tick);
            self.judge(tick);
        }
        let Some(post) = memory.post() else { return };
        let mut about: Vec<String> = Vec::new();
        {
            let players = self.players.borrow();
            let mut raiders = memory.raiders.borrow_mut();
            raiders.retain(|_, until| tick < *until);
            for p in players.iter().filter(|p| !p.gone && post.is_about(p.pos) && !self.is_one_of_us(&p.name)) {
                let is_alive = p.id.and_then(|id| self.senses.other(id)).is_none_or(|o| o.health > 0.0);
                if let Some(until) = raiders.get_mut(&p.name).filter(|_| is_alive) {
                    *until = tick + REMEMBERED;
                    about.push(p.name.clone());
                }
            }
        }
        let duel = self.survival.duel();
        // A duel we've agreed to comes first.
        if about.is_empty() || duel.is_some_and(|d| d.post.is_none() || about.iter().all(|n| d.is_against(n))) {
            return;
        }
        self.log(format!("Taking on {}", about.join(" and ")));
        self.take_on(about, post);
    }

    /// We've given up on them, or they on us.
    pub(super) fn forget_raiders(&self) {
        self.work.sentry.raiders.borrow_mut().clear();
        self.work.sentry.blows.borrow_mut().clear();
    }

    /// Looks into who did it, once we've heard of all that happened at that moment.
    fn judge(self: &Rc<Self>, tick: i64) {
        let memory = &self.work.sentry;
        let due: Vec<(String, i64)> = memory.hurts.borrow_mut().extract_if(.., |h| tick - h.1 >= MOMENT).collect();
        for (victim, when) in due {
            let Some(by) = self.who_hurt(&victim, when) else { continue };
            let is_agreed = self.survival.duel().is_some_and(|d| d.post.is_none() && d.is_against(&by))
                || memory.truces.borrow().get(&by).is_some_and(|&until| tick < until);
            // On guard, whoever we don't listen to is an attacker.
            let is_me = *victim == *self.life.player();
            let is_heard = memory.post().is_none() || self.life.listeners.include(&by);
            if is_me && is_heard && !is_agreed && !self.life.friends.include(&by) {
                self.back_off(&by);
            }
            if memory.post().is_none() {
                continue;
            }
            let blows = {
                let mut blows = memory.blows.borrow_mut();
                blows.retain(|b| tick - b.tick <= SPREE + GRUDGE);
                blows.push(Blow { by: by.clone(), on: victim.clone(), tick: when });
                // Only what's done to one of us is our business.
                let ours: Vec<Blow> = blows.iter().filter(|b| self.is_one_of_us(&b.on) || self.is_one_of_us(&b.by)).cloned().collect();
                unprovoked(&ours, &by, tick)
            };
            if is_agreed || self.is_one_of_us(&by) || !self.is_one_of_us(&victim) || memory.raiders.borrow().contains_key(&by) {
                continue;
            }
            if blows >= BLOWS {
                memory.raiders.borrow_mut().insert(by.clone(), tick + REMEMBERED);
                self.announce(format!("{by} is attacking us!"));
            } else if blows == 1 {
                self.announce(format!("Stop that, {by}. I'm guarding this place."));
            }
        }
    }

    /// Whoever hits someone may turn and run at once, so by the time we've sorted it out they look innocent.
    fn note_sightings(&self, tick: i64) {
        let me = Sighting { unique: self.unique.get(), at: self.position.get(), yaw: self.look.get().yaw };
        let others = self.players.borrow().iter().filter(|p| !p.gone).filter_map(|p| Some(Sighting { unique: p.unique, at: p.pos, yaw: p.yaw? })).collect::<Vec<_>>();
        let mut seen = self.work.sentry.seen.borrow_mut();
        seen.push_back((tick, others.into_iter().chain([me]).collect()));
        while seen.front().is_some_and(|s| tick - s.0 > 2 * MOMENT) {
            seen.pop_front();
        }
    }

    fn who_hurt(&self, victim: &str, tick: i64) -> Option<String> {
        let is_me = *victim == *self.life.player();
        let players = self.players.borrow();
        let (at, unique) = if is_me {
            (self.position.get(), self.unique.get())
        } else {
            players.iter().find(|p| p.name == victim && !p.gone).map(|p| (p.pos, p.unique))?
        };
        let is_mob = |e: &super::entities::Entity| {
            let is_near = distance(e.pos, at) <= MOB_NEAR + crate::game::physics::EYE;
            e.mind.after.is_some_and(|a| a.0 == unique) && (is_near || super::fight::shoots(e.kind))
        };
        if self.entities.borrow().values().any(is_mob) {
            return None;
        }
        let shots = self.work.sentry.shots.borrow();
        let seen = self.work.sentry.seen.borrow();
        // As seen from the victim, at any moment around the blow.
        let sightings = |p: &Player| {
            let swung = p.id.and_then(|id| self.senses.other(id)).map_or(LONG_AGO, |o| o.swung);
            let shot = shots.get(&p.unique).copied().unwrap_or(LONG_AGO);
            let then = |s: &(i64, Vec<Sighting>)| {
                let of = |who: i64| s.1.iter().find(|s| s.unique == who);
                let (it, victim) = (of(p.unique)?, of(unique)?);
                Some(Suspect { name: p.name.clone(), at: vec3(it.at.x - victim.at.x, it.at.y - victim.at.y, it.at.z - victim.at.z), yaw: it.yaw, swung, shot })
            };
            seen.iter().filter(|s| (s.0 - tick).abs() <= MOMENT).filter_map(then).collect::<Vec<_>>()
        };
        let suspects: Vec<Suspect> = players.iter().filter(|p| !p.gone && p.name != victim).flat_map(sightings).collect();
        culprit(Vec3::default(), tick, &suspects).map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    #[test]
    fn reads_where_and_how_far() {
        assert_eq!(read(&["home"]), Some((Where::Home, USUAL_RADIUS)));
        assert_eq!(read(&["here", "10"]), Some((Where::Here, 10)));
        assert_eq!(read(&["at", "1", "64", "-3", "30"]), Some((Where::At(["1".into(), "64".into(), "-3".into()]), 30)));
        assert_eq!(read(&["place", "old", "village"]), Some((Where::Named("old village".into()), USUAL_RADIUS)));
        assert_eq!(read(&["place", "village", "12"]), Some((Where::Named("village".into()), 12)));
        for bad in [&["home", "500"][..], &["home", "x"], &["at", "1", "2"], &["place"], &["Alex"], &[]] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        assert!(is_place(&["at", "1"]) && !is_place(&["Alex"]) && !is_place(&[]));
    }

    #[test]
    fn guards_the_ground_around_it_and_not_the_caves_below() {
        let post = Post { at: pos(0, 64, 0), radius: 20 };
        assert!(post.covers(vec3(19.0, 64.0, 0.0)));
        assert!(!post.covers(vec3(22.0, 64.0, 0.0)) && post.is_about(vec3(22.0, 64.0, 0.0)));
        assert!(!post.covers(vec3(3.0, 40.0, 0.0)));
    }

    #[test]
    fn several_guards_stand_apart() {
        let half = direction(0, 1, 2) - direction(0, 0, 2);
        assert!((half - std::f64::consts::PI).abs() < 1e-9);
        assert!((direction(STOPS, 0, 1) - direction(0, 0, 1)).abs() < 1e-9, "all the way round");
    }

    fn suspect(name: &str, x: f64, yaw: f64, swung: i64, shot: i64) -> Suspect {
        Suspect { name: name.into(), at: vec3(x, 65.6, 0.0), yaw, swung, shot }
    }

    #[test]
    fn blames_whoever_swung_at_them() {
        let victim = vec3(0.0, 65.6, 0.0);
        // From +x, a yaw of 90 looks towards -x.
        let who = |s: Suspect| culprit(victim, 100, &[s]).is_some();
        assert!(who(suspect("Sam", 2.5, 90.0, 101, LONG_AGO)));
        assert!(who(suspect("Sam", 2.5, -270.0, 98, LONG_AGO)), "the same way, counted differently");
        assert!(!who(suspect("Sam", 2.5, -90.0, 101, LONG_AGO)), "looking away, such as digging");
        assert!(!who(suspect("Sam", 2.5, 90.0, 80, LONG_AGO)), "that was before");
        assert!(!who(suspect("Sam", 8.0, 90.0, 100, LONG_AGO)), "too far off");
        assert!(who(suspect("Sam", 15.0, 90.0, LONG_AGO, 85)), "an arrow");
        assert!(!who(suspect("Sam", 15.0, 0.0, LONG_AGO, 85)), "shot at something else");
    }

    #[test]
    fn whoever_only_hits_back_is_no_attacker() {
        let blow = |by: &str, on: &str, tick| Blow { by: by.into(), on: on.into(), tick };
        let attack = [blow("Sam", "Rex", 10), blow("Sam", "Rex", 40)];
        assert_eq!(unprovoked(&attack, "Sam", 50), 2);
        assert_eq!(unprovoked(&attack, "Sam", 630), 1, "the first was too long ago");
        let answer = [blow("Alex", "Sam", 5), blow("Sam", "Alex", 10), blow("Sam", "Alex", 40)];
        assert_eq!(unprovoked(&answer, "Sam", 50), 0);
    }

    #[test]
    fn a_duel_that_was_agreed_on_is_known_from_chat() {
        assert_eq!(duellists("Duel with Alex and Sam: first to 7 health loses! Get ready."), Some(vec!["Alex".into(), "Sam".into()]));
        assert_eq!(duellists("Duel with Alex over: time is up. (health 9)"), Some(vec!["Alex over".into()]));
        assert_eq!(duellists("Hello"), None);
    }
}
