//! Fighting mobs, and what that has in common with fighting players: footwork, blows and the bow.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{WEAPON_SLOT, spaced};
use super::blasts::TOTEM;
use super::duel::Duel;
use super::entities::{Entity, LONG_AGO};
use super::script::{Look, Step};
use super::survive::{Errand, Passage};
use super::tactics::{Tactics, usual};
use super::walk::{feet_of, flat, heading};
use crate::game::physics::EYE;
use crate::proto::send::{self, UseOn};
use crate::proto::{Vec3, pos, vec3};

/// The game's full reach.
pub(super) const SKILLED_REACH: f64 = 3.0;
pub(super) const REACH: f64 = 2.9;
/// Goes after mobs this close, and further for those that shoot, above all when it's at us.
const FIGHT_RANGE: f64 = 7.0;
const UNNOTICED_RANGE: f64 = 4.5;
const RANGED_FIGHT_RANGE: f64 = 12.0;
const SHOT_AT_RANGE: f64 = 16.0;
/// Goes after a mob for so many ticks without reaching it, and then leaves it alone for so many.
const CHASE_TICKS: i64 = 120;
/// The same for one that shoots, which hits us all that time: counted from when we last got a block closer.
const SHOOTER_TICKS: i64 = 60;
/// After so long away from one, going at it again is a new try.
const NEW_TRY: i64 = 100;
const DULL_TICKS: i64 = 400;
/// Goes on after a mob for so many ticks once it's out of sight.
const LOSE_SIGHT_TICKS: i64 = 40;
/// A mob or a player can only be hurt twice a second, but different ones can be hit in between.
pub(super) const ATTACK_TICKS: i64 = 10;
pub(super) const SWING_TICKS: i64 = 3;
/// With so many up close, keep moving.
const SURROUNDED: usize = 3;

/// Attacks mobs this close to someone we're guarding.
const GUARD_RANGE: f64 = 10.0;
/// Whoever stays close only deals with mobs this near them, and nobody chases anything further from them than the leash.
const CLOSE_RANGE: f64 = 5.0;
const LEASH: f64 = 12.0;

/// How much slower sneaking is, and drawing a bow or eating.
pub(super) const SNEAK_SLOW: f64 = 0.3;
pub(super) const USE_SLOW: f64 = 0.2;

const BOW_RANGE: f64 = 28.0;
/// A full draw takes a second. With no clear shot for so long after it, the bow is put away, and left alone for a while.
pub(super) const DRAW_TICKS: i64 = 22;
const DRAW_LIMIT: i64 = 16;
const BOW_REST: i64 = 60;
/// Blocks per tick at full draw.
pub(super) const ARROW_SPEED: f64 = 3.0;
pub(super) const ARROW_DROP: f64 = 0.05;

pub(super) fn is_hostile(kind: &str) -> bool {
    matches!(
        kind,
        "zombie"
            | "husk"
            | "drowned"
            | "zombie_villager"
            | "zombie_villager_v2"
            | "skeleton"
            | "stray"
            | "bogged"
            | "parched"
            | "wither_skeleton"
            | "spider"
            | "cave_spider"
            | "creeper"
            | "silverfish"
            | "endermite"
            | "witch"
            | "slime"
            | "magma_cube"
            | "phantom"
            | "pillager"
            | "vindicator"
            | "evocation_illager"
            | "vex"
            | "ravager"
            | "hoglin"
            | "zoglin"
            | "piglin_brute"
            | "blaze"
            | "guardian"
            | "breeze"
            | "creaking"
            | "shulker"
            | "ghast"
            | "elder_guardian"
            | "warden"
            | "wither"
            | "ender_dragon"
    )
}

/// We only get away from these. (With a job to fight one of the bosses, `boss` sees to that.)
pub(super) fn is_too_strong(kind: &str) -> bool {
    matches!(kind, "warden" | "elder_guardian" | "iron_golem" | "wither" | "ender_dragon")
}

/// They leave players alone until one of them does something to them.
pub(super) fn is_neutral(kind: &str) -> bool {
    matches!(
        kind,
        "enderman"
            | "zombie_pigman"
            | "piglin"
            | "polar_bear"
            | "wolf"
            | "bee"
            | "goat"
            | "panda"
            | "llama"
            | "trader_llama"
            | "dolphin"
            | "iron_golem"
    )
}

/// For how long we've been after one that's out of reach, and how close we've got. With one that shoots, getting a block
/// closer starts the count again. A fight that breaks off for a moment, as when it's out of sight, goes on counting
/// where it was: `away` is for how long we haven't been at it. `is_open`: nothing is between us. One
/// below the floor can be near enough to hit and still not be got at.
fn chase(away: i64, chased: i64, closest: f64, far: f64, is_shooter: bool, is_open: bool) -> (i64, f64) {
    let closest = if away > NEW_TRY { f64::INFINITY } else { closest };
    if far <= REACH && is_open {
        (0, f64::INFINITY)
    } else if is_shooter && far < closest - 1.0 {
        (0, far)
    } else {
        (chased + 1, closest)
    }
}

pub(super) fn shoots(kind: &str) -> bool {
    matches!(kind, "skeleton" | "stray" | "bogged" | "parched" | "pillager" | "witch" | "blaze" | "shulker" | "ghast")
}

/// How high something thrown this fast gets by the time it's so far off, and the ticks that takes.
fn flight(angle: f64, far: f64, speed: f64, drop: f64) -> (f64, f64) {
    let (mut x, mut y, mut ticks) = (0.0, 0.0, 0.0);
    let (mut vx, mut vy) = (angle.cos() * speed, angle.sin() * speed);
    while x < far && ticks < 60.0 {
        let part = ((far - x) / vx).min(1.0);
        x += vx * part;
        y += vy * part;
        vx *= 0.99;
        vy = vy * 0.99 - drop;
        ticks += 1.0;
    }
    (y, ticks)
}

/// The angle to throw at so as to hit something so far off and so far up, and the ticks it takes.
fn throw_angle(far: f64, up: f64, speed: f64, drop: f64) -> (f64, f64) {
    let (mut low, mut high) = (-1.2f64, 0.8f64);
    for _ in 0..14 {
        let angle = f64::midpoint(low, high);
        if flight(angle, far, speed, drop).0 < up {
            low = angle;
        } else {
            high = angle;
        }
    }
    let angle = f64::midpoint(low, high);
    (angle, flight(angle, far, speed, drop).1)
}

/// Behind the raised shield, moving slowly.
pub(super) fn behind_shield(look: Look, push: Option<(f64, f64)>) -> Step {
    Step { sneak: true, slow: SNEAK_SLOW, push, ..Step::look(look) }
}

/// Someone or something to fight, as things stand in this tick.
#[derive(Clone, Copy, Debug)]
pub(super) struct Foe {
    pub id: u64,
    /// What it is, or "player".
    pub kind: &'static str,
    /// Where their feet are, and how far that is from us.
    pub at: Vec3,
    pub far: f64,
    /// The tick we last hit them.
    pub hit: i64,

    // Of players only:
    pub held: &'static str,
    pub using: Option<i64>,
    pub blocking: bool,
    pub swung: i64,
    /// The tick we last broke their shield's guard.
    pub broken: i64,
    pub popped: i64,
    /// Health and absorption.
    pub left: f64,
    /// Facing someone else: their shield covers nothing on our side.
    pub turned: bool,
}

impl Foe {
    pub fn chest(&self) -> Vec3 {
        vec3(self.at.x, self.at.y + 1.0, self.at.z)
    }

    pub fn is_drawing(&self) -> bool {
        self.held == "bow" && self.using.is_some()
    }

    pub fn has_swung_within(&self, ticks: i64, tick: i64) -> bool {
        tick - self.swung <= ticks
    }

    pub fn can_be_hurt(&self, tick: i64) -> bool {
        tick - self.hit >= ATTACK_TICKS
    }
}

#[derive(Clone, Copy)]
struct Draw {
    id: u64,
    at: i64,
}

/// How someone moves, in blocks per tick, to aim where they'll be.
#[derive(Clone, Copy)]
struct Motion {
    x: f64,
    z: f64,
    at: Vec3,
    tick: i64,
}

pub(super) struct Fight {
    with: Cell<Option<(u64, &'static str)>>,
    /// By id.
    motions: RefCell<FxHashMap<u64, Motion>>,
    /// Since when a creeper has been close, and until when to keep clear of it.
    /// We're the one who stays with whoever is guarded, and this mob is further off.
    holds_post: Cell<bool>,
    pub last_attack: Cell<i64>,
    last_target: Cell<u64>,
    /// Which way we circle.
    pub side: Cell<f64>,
    jumped: Cell<i64>,
    /// When we last looked how far off they were, how far that was, and how fast that shrinks.
    gap: Cell<(i64, f64)>,
    closing: Cell<f64>,
    /// At whom we're drawing the bow, and since when.
    draw: Cell<Option<Draw>>,
    /// The tick we last had them in sight for a shot.
    sighted: Cell<i64>,
    last_shot: Cell<i64>,
    /// The bow isn't working out: leave it until then.
    no_bow_until: Cell<i64>,
}

impl Default for Fight {
    fn default() -> Self {
        let long_ago = || Cell::new(LONG_AGO);
        Fight {
            with: Cell::default(),
            motions: RefCell::default(),
            holds_post: Cell::default(),
            last_attack: long_ago(),
            last_target: Cell::default(),
            side: Cell::new(1.0),
            jumped: long_ago(),
            gap: Cell::new((LONG_AGO, 0.0)),
            closing: Cell::default(),
            draw: Cell::default(),
            sighted: long_ago(),
            last_shot: long_ago(),
            no_bow_until: long_ago(),
        }
    }
}

impl Fight {
    pub fn is_on(&self) -> bool {
        self.with.get().is_some()
    }

    /// What we're fighting.
    pub fn with(&self) -> Option<&'static str> {
        self.with.get().map(|w| w.1)
    }

    pub fn stop(&self) {
        self.with.set(None);
        self.lower_bow();
    }

    /// Changing items lets the string down.
    pub fn lower_bow(&self) {
        self.draw.set(None);
    }

    /// Since when we've been drawing the bow.
    pub fn drawing_since(&self) -> Option<i64> {
        self.draw.get().map(|d| d.at)
    }

    pub fn is_drawing_at(&self, id: u64) -> bool {
        self.draw.get().is_some_and(|d| d.id == id)
    }

    pub fn turn_round(&self) {
        self.side.set(-self.side.get());
    }

    /// How someone moves per tick, along x and z.
    pub fn motion_of(&self, id: u64) -> (f64, f64) {
        self.motions.borrow().get(&id).map_or((0.0, 0.0), |m| (m.x, m.z))
    }

    /// Watches how someone moves. Whoever we haven't watched for a while starts afresh.
    pub fn watch(&self, foe: &Foe, tick: i64) {
        const EASE: f64 = 0.25;
        let mut motions = self.motions.borrow_mut();
        motions.retain(|_, m| tick - m.tick < 20);
        let m = motions.entry(foe.id).or_insert(Motion { x: 0.0, z: 0.0, at: foe.at, tick });
        if tick > m.tick {
            let ticks = (tick - m.tick) as f64;
            m.x += ((foe.at.x - m.at.x) / ticks - m.x) * EASE;
            m.z += ((foe.at.z - m.at.z) / ticks - m.z) * EASE;
            m.at = foe.at;
            m.tick = tick;
        }
    }
}

impl super::survive::Survival {
    /// Whether we struck someone just now.
    pub fn just_hit(&self, id: u64, tick: i64) -> bool {
        self.fight.last_target.get() == id && tick - self.fight.last_attack.get() < 8
    }
}

/// What we do when several of us guard the same person.
#[derive(Clone, Copy, Default)]
struct Duty {
    /// We're the one who stays with them.
    stays: bool,
    /// The mob that's ours to deal with.
    mine: Option<u64>,
}

impl Bot {
    // ---- What's dangerous ----

    pub(super) fn mob(&self, id: u64, e: &Entity) -> Foe {
        Foe {
            id,
            kind: e.kind,
            at: e.pos,
            far: self.reach_to(e.pos),
            hit: e.hit,
            held: self.senses.other(id).map_or("", |o| o.held),
            using: None,
            blocking: false,
            swung: LONG_AGO,
            broken: LONG_AGO,
            popped: LONG_AGO,
            left: 20.0,
            turned: false,
        }
    }

    /// Dangerous, or it has just taken against us.
    fn is_foe(&self, e: &Entity) -> bool {
        !self.survival.hunt.is_after(e.kind) && (is_hostile(e.kind) || is_neutral(e.kind) && self.is_after_us(e))
    }

    /// Dangerous mobs within a distance, closest first.
    pub(super) fn crowd(&self, range: f64) -> Vec<Foe> {
        let mut all: Vec<Foe> =
            self.entities.borrow().iter().filter(|(_, e)| self.is_foe(e)).map(|(&id, e)| self.mob(id, e)).filter(|m| m.far <= range).collect();
        all.sort_by(|a, b| a.far.total_cmp(&b.far));
        all
    }

    /// The mob to deal with now: the closest one that's dangerous and in sight.
    pub(super) fn danger(&self) -> Option<Foe> {
        let (fight, tick) = (&self.survival.fight, self.tick.get());
        let ward = self.ward_at();
        let duty = ward.map(|w| self.duty(w));
        let to_ward = |at: Vec3| ward.map_or(f64::INFINITY, |w| super::walk::distance(vec3(at.x, at.y + EYE, at.z), w));
        let mut near: Vec<(f64, Foe)> = Vec::new();
        for (&id, e) in &*self.entities.borrow() {
            if !self.is_foe(e) {
                continue;
            }
            let mob = self.mob(id, e);
            let is_after_us = self.is_after_us(e);
            let range = match shoots(e.kind) {
                // It stays up in the air, so it's only worth going for with a bow.
                _ if e.kind == "ghast" => {
                    if self.has_bow() {
                        BOW_RANGE
                    } else {
                        REACH
                    }
                }
                true if is_after_us => SHOT_AT_RANGE,
                true => RANGED_FIGHT_RANGE,
                false if is_after_us => FIGHT_RANGE,
                false => UNNOTICED_RANGE,
            };
            // Sees a fight through.
            let is_same = fight.with.get().is_some_and(|w| w.0 == id);
            let range = if is_same { range + 4.0 } else { range };
            // On the way through a portal, only what's close: going after the others keeps us in the Nether for good.
            let range = if self.survival.passage.get() == Passage::No { range } else { range.min(CLOSE_RANGE) };
            // Some can't be got at, and walking up and down in front of them takes all night. That goes for one just out of
            // reach too, as behind a ledge.
            if tick < e.dull && mob.far > REACH && !is_same && ward.is_none() {
                continue;
            }
            // Guarding someone: whatever comes near them is our business too.
            let from_ward = to_ward(e.pos);
            let threatens = from_ward <= GUARD_RANGE && mob.far <= GUARD_RANGE * 2.0;
            // On guard, only leaves their side for what's ours to deal with.
            if let Some(duty) = duty.filter(|_| mob.far > REACH + 0.5) {
                let leash = if duty.stays && !self.has_bow() { CLOSE_RANGE } else { LEASH };
                if from_ward > leash || !duty.stays && duty.mine.is_some_and(|m| m != id) && from_ward > CLOSE_RANGE {
                    continue;
                }
            }
            if mob.far > range && !threatens {
                continue;
            }
            // Anything on top of us comes first, then whatever is closest to them.
            let order = match duty.filter(|_| mob.far > REACH) {
                Some(duty) if duty.mine == Some(id) => 2.9,
                Some(_) => 3.0 + from_ward.min(mob.far),
                // Doesn't dither between two of them. A witch does the most harm, also through walls, and an evoker calls up more of them.
                None => mob.far - if is_same { 1.5 } else { 0.0 } - if matches!(e.kind, "witch" | "evocation_illager") { 4.0 } else { 0.0 },
            };
            near.push((order, mob));
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|n| n.1).find(|m| {
            let mut is_seen = self.can_see(m.at) || ward.is_some_and(|w| self.can_see_from(w, m.at));
            if let Some(e) = self.entities.borrow_mut().get_mut(&m.id) {
                if is_seen {
                    e.seen = tick;
                } else {
                    // One we're already fighting may duck behind something for a moment.
                    is_seen = fight.with.get().is_some_and(|w| w.0 == m.id) && tick - e.seen <= LOSE_SIGHT_TICKS;
                }
            }
            if is_seen {
                fight.holds_post.set(duty.is_some_and(|d| d.stays) && ward.is_some_and(|w| flat(m.at, w) > CLOSE_RANGE));
            }
            is_seen
        })
    }

    /// Who does what when several bots guard the same person. Each works this out for itself from what all of them can
    /// see, so they agree without talking: one stays close, and the others share out the mobs, nearest bot first.
    fn duty(&self, ward: Vec3) -> Duty {
        const TEAM_RANGE: f64 = 24.0;
        let me = self.life.player();
        let mut team = self.team_around(ward, TEAM_RANGE);
        if team.len() < 2 || flat(self.position.get(), ward) >= TEAM_RANGE {
            return Duty::default();
        }
        if team.remove(0).0 == *me {
            return Duty { stays: true, mine: None };
        }
        let entities = self.entities.borrow();
        let from_ward = |e: &Entity| super::walk::distance(vec3(e.pos.x, e.pos.y + EYE, e.pos.z), ward);
        let mut mobs: Vec<(f64, u64, Vec3)> =
            entities.iter().filter(|(_, e)| is_hostile(e.kind)).map(|(&id, e)| (from_ward(e), id, e.pos)).filter(|m| m.0 <= LEASH).collect();
        mobs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, id, at) in mobs {
            let Some(nearest) = (0..team.len()).min_by(|&a, &b| flat(team[a].1, at).total_cmp(&flat(team[b].1, at))) else { break };
            if team.swap_remove(nearest).0 == *me {
                return Duty { stays: false, mine: Some(id) };
            }
        }
        // More bots than mobs: helps out anywhere close by.
        Duty::default()
    }

    // ---- Mobs ----

    pub(super) fn begin_fight(&self, foe: &Foe) {
        let fight = &self.survival.fight;
        if fight.with.get().is_none_or(|w| w.0 != foe.id) {
            self.log(format!("Fighting a {} {:.1} blocks away", spaced(foe.kind), foe.far));
            fight.with.set(Some((foe.id, foe.kind)));
            self.survival.drop_errand();
        }
        fight.watch(foe, self.tick.get());
        // A shield or a piece of armour has worn out: the spare one on, without stopping.
        if self.survival.throwing.get().is_none() && !self.survival.is_eating() && !self.bag.is_waiting() && !self.ready_shield() {
            self.wear_best();
        }
    }

    pub(super) fn fight_mob(self: &Rc<Self>, foe: Foe) -> Step {
        let fight = &self.survival.fight;
        self.begin_fight(&foe);
        self.survival.eating.take();
        if let Some(step) = self.shoot(&foe, None, false) {
            return step;
        }
        self.ready_weapon();
        self.hold_weapon();
        let is_open = self.can_see(foe.at);
        if let Some(e) = self.entities.borrow_mut().get_mut(&foe.id) {
            let is_shooter = shoots(e.kind) || foe.held == "trident";
            let tick = self.tick.get();
            (e.chased, e.closest) = chase(tick - e.fought, e.chased, e.closest, foe.far, is_shooter, is_open);
            e.fought = tick;
            if e.chased > if is_shooter { SHOOTER_TICKS } else { CHASE_TICKS } {
                (e.chased, e.dull) = (0, self.tick.get() + DULL_TICKS);
                fight.with.set(None);
            }
        }
        // Whoever stays close shoots at what's further off, but doesn't chase it.
        if fight.holds_post.get() && foe.far > REACH {
            return Step::look(self.face(foe.chest()));
        }
        self.close_combat(foe, None)
    }

    /// Up close: hits whatever in reach is ready to be hurt again, and goes at them or gives ground.
    pub(super) fn close_combat(self: &Rc<Self>, foe: Foe, duel: Option<&Duel>) -> Step {
        let (fight, tick) = (&self.survival.fight, self.tick.get());
        let reach = if self.is_skilled.get() { SKILLED_REACH } else { REACH };
        let mut close = self.crowd(reach);
        // Animals and the boss we're after aren't in the crowd.
        if foe.far <= reach && !close.iter().any(|m| m.id == foe.id) {
            close.insert(0, foe);
        }
        let is_creeper = foe.kind == "creeper";
        let is_well = self.health.get() > 6.0 || duel.is_some_and(|d| d.tactics().steady);
        if self.is_skilled.get()
            && !is_creeper
            && close.len() < SURROUNDED
            && is_well
            && !shoots(foe.kind)
            && let Some(step) = self.footwork(&foe, &close, duel)
        {
            return step;
        }
        let mut look = self.face(foe.chest());
        if tick - fight.last_attack.get() >= SWING_TICKS
            && let Some(next) = close.iter().find(|m| m.can_be_hurt(tick) && self.can_see(m.at))
        {
            look = self.face(next.chest());
            self.attack(next, duel);
        }
        let is_low = self.health.get() <= 8.0;
        let flees = is_creeper && foe.far < 6.0 && (is_low || self.is_unarmed());
        // Outnumbered: keeps giving ground while swinging, so that they can't surround us.
        if flees || close.len() >= SURROUNDED || !close.is_empty() && is_low {
            return Step { look: (!close.is_empty()).then_some(look), ..self.back_away() };
        }
        if foe.far <= REACH - 0.6 {
            return Step::look(look);
        }
        if duel.is_some()
            && let Some(step) = self.charge(foe.at, look, false)
        {
            return step;
        }
        if let Some(step) = self.travel_to(Errand::Mob(foe.id), foe.at) {
            return Step { look: if foe.far < 4.0 { Some(look) } else { step.look }, ..step };
        }
        // No route: at least go their way, if the ground allows.
        duel.and_then(|_| self.charge(foe.at, look, true)).unwrap_or_else(|| Step::look(look))
    }

    /// One or two opponents: hits as we fall for half as much damage again, keeps at the edge of our reach, and circles so
    /// that we're hard to hit.
    fn footwork(self: &Rc<Self>, foe: &Foe, close: &[Foe], duel: Option<&Duel>) -> Option<Step> {
        let (fight, tick, s) = (&self.survival.fight, self.tick.get(), self.tactics(duel));
        // Straight at them from further out only over open ground.
        if foe.far > s.engage || foe.far > 4.5 && !self.can_see(foe.at) {
            return None;
        }
        let look = self.face(vec3(foe.at.x, foe.at.y + 1.1, foe.at.z));
        let target = close.iter().find(|m| m.id == foe.id).or(close.first());
        let ready = tick - target.unwrap_or(foe).hit;
        if let Some(duel) = duel
            && let Some(step) = self.counter(duel, foe, target, look)
        {
            return Some(step);
        }
        // Doesn't swing at a raised shield, unless they hide behind it for long.
        let hiding = duel.map_or(0, |d| d.note_hiding(foe.blocking));
        // One more hit finishes them: no more holding back.
        let finish = duel.is_some() && foe.left <= s.finish;
        let is_wall = !finish && hiding > 0 && hiding < s.respect;
        let in_air = !self.on_ground();
        // They can hurt us again ten ticks after a hit.
        let since = tick - self.senses.hurt.get();
        let me = self.position.get();
        let (dx, dz) = (foe.at.x - me.x, foe.at.z - me.z);
        if let (Some(duel), Some(target)) = (duel, target)
            && ready >= ATTACK_TICKS
            && self.is_baiting(duel, target)
        {
            self.hold_ready(Some(duel));
            let push = ((foe.far - s.near) * 1.5).clamp(-1.0, 1.0) / if foe.far == 0.0 { 1.0 } else { foe.far };
            return Some(behind_shield(look, self.safe_push(dx * push, dz * push)));
        }
        if let Some(target) = target {
            let is_open = duel.is_some() && s.bait > 0 && target.has_swung_within(s.bait_for, tick);
            // On the way down it's a critical. On the way up, waits a moment at most.
            let is_time = !in_air || is_open || self.is_falling() || tick - fight.jumped.get() >= 7 - s.wait;
            if (!is_wall || is_open) && ready >= ATTACK_TICKS && tick - fight.last_attack.get() >= SWING_TICKS && is_time && self.can_see(target.at) {
                self.attack(target, duel);
            }
        }
        // When will we meet? Jumps if that leaves time to be coming down by then.
        let (last, was) = fight.gap.replace((tick, foe.far));
        let closing = fight.closing.get() * 0.5 + if last == tick - 1 { was - foe.far } else { 0.0 } * 0.5;
        fight.closing.set(closing);
        let meet = ((foe.far - SKILLED_REACH) / closing.max(0.12)).max((ATTACK_TICKS - ready) as f64);
        let jump = !in_air && meet >= s.meet_min && meet <= s.meet_max && !self.has_low_ceiling();
        if jump {
            fight.jumped.set(tick);
        }
        if (tick % 23 == 0 || since == 1) && rand::random() {
            fight.turn_round();
        }
        let len = dx.hypot(dz).max(1e-9);
        let mut to = (dx / len, dz / len);
        // Closes in when we can hit, and hangs back when only they can.
        let is_going = finish || ready >= ATTACK_TICKS - s.in_lead;
        let want = if is_going {
            s.near
        } else if since >= ATTACK_TICKS - s.fear {
            s.far
        } else {
            s.mid
        };
        if s.surround
            && let Some(duel) = duel
        {
            to = self.round_from_friends(duel, foe.at, to);
        }
        let push = ((foe.far - want) * 1.5).clamp(-1.0, 1.0);
        // The shield up while only they can hit.
        let sneak = !is_going
            && self.bag.has_shield()
            && foe.far <= s.guard_gap
            && since >= ATTACK_TICKS - s.guard_lead
            && (s.guard_low == 0.0 || self.health.get() <= s.guard_low);
        let step = Step { jump, sneak, slow: if sneak { SNEAK_SLOW } else { 1.0 }, ..Step::look(look) };
        for side in [fight.side.get(), -fight.side.get()] {
            let (x, z) = (to.0 * push - to.1 * s.orbit * side, to.1 * push + to.0 * s.orbit * side);
            if self.is_safe_way(x, z) {
                fight.side.set(side);
                return Some(Step { sprint: !sneak && push > s.sprint_at, push: Some((x, z)), ..step });
            }
        }
        Some(Step { push: self.safe_push(to.0 * push, to.1 * push), ..step })
    }

    // ---- Moving ----

    pub(super) fn tactics(&self, duel: Option<&Duel>) -> Arc<Tactics> {
        duel.map_or_else(usual, Duel::tactics)
    }

    /// Whether pushing this way keeps us on solid ground.
    pub(super) fn is_safe_way(&self, x: f64, z: f64) -> bool {
        let len = x.hypot(z);
        if len < 0.05 {
            return true;
        }
        let (me, y, world) = (self.position.get(), self.feet().y, self.world.borrow());
        [0.7, 1.4].iter().all(|reach| {
            let (x, z) = ((me.x + x / len * reach).floor() as i32, (me.z + z / len * reach).floor() as i32);
            [0, -1, 1].iter().any(|dy| world.stand(x, y + dy, z))
        })
    }

    pub(super) fn safe_push(&self, x: f64, z: f64) -> Option<(f64, f64)> {
        self.is_safe_way(x, z).then_some((x, z))
    }

    /// No room to jump.
    pub(super) fn has_low_ceiling(&self) -> bool {
        let f = feet_of(self.position.get());
        self.is_solid(pos(f.x, f.y + 2, f.z))
    }

    /// Runs straight at someone when nothing is in between, or, `blind`, whatever is.
    pub(super) fn charge(&self, to: Vec3, look: Look, blind: bool) -> Option<Step> {
        if !self.is_skilled.get() || !blind && !self.can_see(to) {
            return None;
        }
        let me = self.position.get();
        let (dx, dz) = (to.x - me.x, to.z - me.z);
        let len = dx.hypot(dz).max(1e-9);
        let ways = [0.0f64, 0.6, -0.6, 1.2, -1.2].into_iter().map(|turn| {
            let (sin, cos) = turn.sin_cos();
            ((dx * cos - dz * sin) / len, (dx * sin + dz * cos) / len)
        });
        let (x, z) = ways.into_iter().find(|w| self.is_safe_way(w.0, w.1))?;
        // A step up needs a jump.
        let ahead = pos((me.x + x * 0.8).floor() as i32, self.feet().y, (me.z + z * 0.8).floor() as i32);
        Some(Step { push: Some((x, z)), sprint: true, jump: self.is_solid(ahead) && self.on_ground(), ..Step::look(look) })
    }

    // ---- Blows ----

    /// Strikes someone. A shield that's up is broken with an axe, if we have one in the hotbar.
    pub(super) fn attack(&self, foe: &Foe, duel: Option<&Duel>) {
        let Some(axe) = duel.and_then(|d| self.axe_for(d, foe)) else { return self.blow(foe, WEAPON_SLOT, duel) };
        self.blow(foe, axe, duel);
        self.used("axe");
        // A blocked hit leaves no time they can't be hurt: the sword follows at once.
        let tick = self.tick.get();
        self.senses.note(foe.id, |o| (o.hit, o.broken) = (tick - ATTACK_TICKS + 4, tick));
    }

    /// One blow with what's in that slot of the hotbar, and back to what we hold between blows.
    pub(super) fn blow(&self, foe: &Foe, slot: usize, duel: Option<&Duel>) {
        let (fight, tick) = (&self.survival.fight, self.tick.get());
        self.senses.tally.borrow_mut().hits += 1;
        fight.last_attack.set(tick);
        fight.last_target.set(foe.id);
        match self.entities.borrow_mut().get_mut(&foe.id) {
            Some(e) => e.hit = tick,
            None => self.senses.note(foe.id, |o| o.hit = tick),
        }
        if self.bag.held.get() != slot {
            self.hold_slot(slot);
        }
        self.strike(foe.id);
        self.hold_ready(duel);
    }

    /// Between swings we hold a totem if we have one and it's to the death: it works from either hand, and changing to the
    /// sword for just the tick we swing costs nothing. That leaves the other hand for the shield.
    pub(super) fn hold_ready(&self, duel: Option<&Duel>) {
        let totem = duel.filter(|d| d.to_death).and_then(|_| self.bag.has(TOTEM)).filter(|&slot| slot < 9);
        match totem {
            Some(slot) if self.bag.held.get() != slot => self.hold_slot(slot),
            Some(_) => {}
            None => self.hold_weapon(),
        }
    }

    // ---- Bow ----

    pub(super) fn has_bow(&self) -> bool {
        self.bag.has("bow").is_some() && self.bag.has("arrow").is_some()
    }

    /// Draws, aims and lets go. None when the bow isn't the right choice. `chasing`: they're running from us, so from
    /// closer by too.
    pub(super) fn shoot(&self, foe: &Foe, duel: Option<&Duel>, chasing: bool) -> Option<Step> {
        let (fight, tick, s) = (&self.survival.fight, self.tick.get(), self.tactics(duel));
        let drawn = fight.draw.get().filter(|d| d.id == foe.id).map(|d| tick - d.at);
        let nearest = if chasing {
            SKILLED_REACH + 0.2
        } else if drawn.is_some() {
            s.bow_keep
        } else {
            s.bow_from
        };
        let is_risky = duel.is_some_and(|d| d.to_death) && self.is_frail();
        let is_time = !is_risky && foe.far >= nearest && foe.far <= BOW_RANGE && tick >= fight.no_bow_until.get() && self.has_bow();
        let aim = if is_time && !(is_hostile(foe.kind) && !self.crowd(4.0).is_empty()) {
            if self.can_see(foe.at) {
                fight.sighted.set(tick);
            }
            // A drawn bow stays drawn while they're behind something for a moment. Doesn't start on a shot we couldn't take.
            let is_sighted = tick - fight.sighted.get() <= if drawn.is_some() { 8 } else { 0 };
            (is_sighted && (drawn.is_some() || self.is_clear_shot(foe.at))).then(|| self.aim(foe))
        } else {
            None
        };
        let Some(aim) = aim else {
            fight.lower_bow();
            return None;
        };
        if !self.hold_bow() {
            return Some(Step::look(aim));
        }
        // Fully drawn but no clear shot: stops waiting and goes at them instead.
        if drawn.is_some_and(|t| t > DRAW_TICKS + DRAW_LIMIT + s.hold_fire) {
            fight.lower_bow();
            fight.no_bow_until.set(tick + BOW_REST);
            return None;
        }
        // Keeps moving in a duel, so that we're no easy target ourselves.
        let push = duel.and_then(|_| {
            if tick % s.weave == 0 && rand::random() {
                fight.turn_round();
            }
            let (sin, cos) = aim.yaw.to_radians().sin_cos();
            let push = self.safe_push(cos * fight.side.get(), sin * fight.side.get());
            if push.is_none() {
                fight.turn_round();
            }
            push
        });
        let step = Step { push, ..Step::look(aim) };
        let Some(drawn) = drawn else {
            if tick - fight.last_shot.get() < s.rest {
                return Some(step);
            }
            fight.draw.set(Some(Draw { id: foe.id, at: tick }));
            self.use_held(UseOn::Air);
            return Some(Step { using: true, slow: USE_SLOW, ..step });
        };
        // It's no use shooting at a raised shield, for a while.
        let is_blocked = foe.blocking && drawn < DRAW_TICKS + s.hold_fire;
        if drawn >= DRAW_TICKS && !is_blocked && fight.sighted.get() == tick && self.is_clear_shot(foe.at) {
            fight.lower_bow();
            fight.last_shot.set(tick);
            self.senses.tally.borrow_mut().shots += 1;
            self.send(send::release_item(self.bag.held.get(), &self.bag.held_item(), self.position.get()));
        }
        Some(Step { slow: USE_SLOW, ..step })
    }

    /// Which way to look so that an arrow lands on them. Allows for its drop, and for where they'll have moved to.
    fn aim(&self, foe: &Foe) -> Look {
        let m = self.survival.fight.motion_of(foe.id);
        let (mut flight, mut look) = (5.0, Look::default());
        for _ in 0..3 {
            let at = vec3(foe.at.x + m.0 * (flight + 2.0), foe.at.y + 1.1, foe.at.z + m.1 * (flight + 2.0));
            (look, flight) = self.arc(at, ARROW_SPEED, ARROW_DROP);
        }
        look
    }

    /// Which way to look so that something this fast comes down there, and how many ticks it flies. It loses `drop` to gravity
    /// each tick.
    pub(super) fn arc(&self, at: Vec3, speed: f64, drop: f64) -> (Look, f64) {
        let me = self.position.get();
        // Arrows leave just below the eyes.
        let (angle, flight) = throw_angle(flat(at, me), at.y - me.y + 0.1, speed, drop);
        (Look { yaw: heading(at.x - me.x, at.z - me.z), pitch: -angle.to_degrees() }, flight)
    }

    /// Where everyone is that we don't fight.
    pub(super) fn bystanders(&self) -> Vec<Vec3> {
        let duel = self.survival.duel();
        self.players.borrow().iter().filter(|p| !p.gone && !duel.as_ref().is_some_and(|d| d.is_against(&p.name))).map(|p| p.pos).collect()
    }

    /// Whether nobody friendly is anywhere near an arrow's way, this side of the target or a little beyond it.
    pub(super) fn is_clear_shot(&self, at: Vec3) -> bool {
        let me = self.position.get();
        let (dx, dz) = (at.x - me.x, at.z - me.z);
        let len = dx.hypot(dz).max(1e-9);
        // An arrow in a villager or a golem turns the whole village against us.
        let is_local = |kind: &str| kind.starts_with("villager") || matches!(kind, "iron_golem" | "wandering_trader");
        let locals: Vec<Vec3> = self.entities.borrow().values().filter(|e| is_local(e.kind)).map(|e| e.pos).collect();
        !self.bystanders().iter().chain(&locals).any(|p| {
            let along = ((p.x - me.x) * dx + (p.z - me.z) * dz) / len;
            let beside = ((p.x - me.x) * dz - (p.z - me.z) * dx).abs() / len;
            // They may run into its way while it flies.
            (-1.0..=len + 12.0).contains(&along) && beside < 1.6 + along * 0.15
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shooter_we_get_no_closer_to_is_given_up_sooner() {
        assert_eq!(chase(1, 30, f64::INFINITY, 12.0, true, true), (0, 12.0), "the first look");
        assert_eq!(chase(1, 30, 12.0, 10.5, true, true), (0, 10.5), "a block closer");
        assert_eq!(chase(1, 30, 10.5, 10.0, true, true), (31, 10.5), "not a whole block");
        assert_eq!(chase(40, 30, 10.5, 10.0, true, true), (31, 10.5), "it was out of sight for two seconds");
        assert_eq!(chase(600, 30, 10.5, 10.0, true, true), (0, 10.0), "a new try");
        assert_eq!(chase(1, 30, 10.5, 2.0, true, true), (0, f64::INFINITY), "in reach");
        assert_eq!(chase(1, 30, 3.3, 2.5, true, false), (31, 3.3), "in reach, but with rock in between");
        assert_eq!(chase(1, 30, f64::INFINITY, 12.0, false, true).0, 31, "one that doesn't shoot costs nothing while it's out of reach");
    }

    #[test]
    fn throws_land_where_they_are_meant_to() {
        for (speed, drop) in [(ARROW_SPEED, ARROW_DROP), (1.5, 0.025)] {
            for (far, up) in [(3.0, 0.0), (10.0, -1.6), (25.0, 4.0), (28.0, -12.0)] {
                let (angle, ticks) = throw_angle(far, up, speed, drop);
                assert!((flight(angle, far, speed, drop).0 - up).abs() < 0.1, "{far} off and {up} up at {speed}");
                assert!((far / speed..far / speed * 2.0 + 1.0).contains(&ticks));
            }
        }
    }
}
