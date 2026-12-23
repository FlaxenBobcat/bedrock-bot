//! Ender pearls: after someone who's running, eating or nearly beaten, and back to solid ground when there's none below us.

use std::cell::Cell;
use std::f64::consts::TAU;

use super::Bot;
use super::duel::Duel;
use super::fight::Foe;
use super::script::Step;
use super::walk::flat;
use crate::game::physics::EYE;
use crate::proto::send::UseOn;
use crate::proto::{Vec3, vec3};

const PEARL: &str = "ender_pearl";
/// Its place in the hotbar.
const PEARL_SLOT: usize = 6;
/// How fast one flies in blocks a tick, and what it loses to gravity each tick.
const SPEED: f64 = 1.5;
const DROP: f64 = 0.025;
/// Ticks between two of them.
const REST: i64 = 20;
/// Landing hurts by 5. After someone only with this much health, away from a fall with any.
const LIFE: f64 = 11.0;
/// From how far off it beats running, and how far one goes for certain.
const FROM: f64 = 8.0;
const FARTHEST: f64 = 40.0;
/// Nearly beaten: this much health left, or a totem used up so many ticks ago.
const WEAK: f64 = 10.0;
const SHAKEN: i64 = 60;
/// Getting away from us, in blocks a tick.
const RUNNING: f64 = 0.12;
/// We land so far short of them, facing them.
const SHORT: f64 = 1.5;
/// Nothing below us for so many blocks, for so many ticks of falling: this will kill us.
const DEEP: i32 = 20;
const FALLING: i64 = 3;
/// How far round we look for something to stand on.
const ROUND: i32 = 24;

/// Where the next one is to land, and what for.
#[derive(Clone, Copy)]
struct Aimed {
    at: Vec3,
    pace: (f64, f64),
    what: &'static str,
}

#[derive(Default)]
pub(super) struct Pearls {
    aimed: Cell<Option<Aimed>>,
    next: Cell<i64>,
    /// Where we last stood, and how long there's been nothing below us since.
    stood: Cell<Option<Vec3>>,
    falling: Cell<i64>,
}

impl Bot {
    /// The one in hand: thrown a tick after we've turned to where it goes.
    fn throw_pearl(&self, pearls: &Pearls) -> Option<Step> {
        let Aimed { at, pace, what } = pearls.aimed.get()?;
        let mut flight = 0.0;
        let mut look = self.look.get();
        for _ in 0..3 {
            (look, flight) = self.arc(vec3(at.x + pace.0 * flight, at.y, at.z + pace.1 * flight), SPEED, DROP);
        }
        if self.tick.get() >= pearls.next.get() {
            pearls.aimed.set(None);
            pearls.next.set(self.tick.get() + REST);
            self.use_held(UseOn::Air);
            self.used(what);
        }
        Some(Step::look(look))
    }

    fn aim_pearl(&self, pearls: &Pearls, aimed: Aimed) -> Option<Step> {
        let slot = self.bag.has(PEARL).filter(|_| self.tick.get() >= pearls.next.get())?;
        if !self.bring_to_hand(slot, PEARL_SLOT, || "pearl ready to throw".into()) {
            return None;
        }
        pearls.aimed.set(Some(aimed));
        pearls.next.set(self.tick.get() + 1);
        self.throw_pearl(pearls)
    }

    /// Falling with nothing below us: a pearl to the nearest ground round about, or at least that way.
    pub(super) fn pearl_back(&self, pearls: &Pearls) -> Option<Step> {
        let me = self.position.get();
        if self.on_ground() {
            pearls.stood.set(Some(me));
        }
        let is_lost = !self.on_ground() && self.is_falling() && !self.has_ground_below(me);
        pearls.falling.set(if is_lost { pearls.falling.get() + 1 } else { 0 });
        if pearls.falling.get() < FALLING {
            return None;
        }
        let stood = pearls.stood.get()?;
        let to = self.nearest_ground(me, stood.y - EYE).unwrap_or(vec3(stood.x, stood.y - EYE, stood.z));
        self.survival.eating.take();
        self.survival.throwing.set(None);
        self.survival.fight.lower_bow();
        let way = Step { push: Some((to.x - me.x, to.z - me.z)), sprint: true, ..Step::look(self.face(to)) };
        let aimed = Aimed { at: vec3(to.x, to.y + 0.5, to.z), pace: (0.0, 0.0), what: "pearl back" };
        let throw = if pearls.aimed.get().is_some() { self.throw_pearl(pearls) } else { self.aim_pearl(pearls, aimed) };
        Some(match throw {
            Some(throw) => Step { look: throw.look, ..way },
            None => way,
        })
    }

    fn has_ground_below(&self, at: Vec3) -> bool {
        let world = self.world.borrow();
        let (x, y, z) = (at.x.floor() as i32, (at.y - EYE).floor() as i32, at.z.floor() as i32);
        // Where we have no map we can't tell, so that counts as ground.
        (0..=DEEP).any(|down| world.kind(x, y - down, z).is_none_or(|k| k.solid || k.water))
    }

    /// The nearest place to stand at about that height, a step in from its edge.
    fn nearest_ground(&self, me: Vec3, y: f64) -> Option<Vec3> {
        let world = self.world.borrow();
        let ground = |x: f64, z: f64| {
            let (x, y, z) = (x.floor() as i32, (y + 0.05).floor() as i32, z.floor() as i32);
            [0, 1, -1, 2, -2].into_iter().map(|dy| y + dy).find(|&y| world.stand(x, y, z))
        };
        let ways = |far: i32| (0..16).map(move |i| (f64::from(i) * TAU / 16.0).sin_cos()).map(move |(z, x)| (x, z, f64::from(far)));
        (1..=ROUND).flat_map(ways).find_map(|(x, z, far)| {
            ground(me.x + x * far, me.z + z * far)?;
            let (x, z) = (me.x + x * (far + 1.5), me.z + z * (far + 1.5));
            Some(vec3(x, f64::from(ground(x, z)?), z))
        })
    }

    /// After them, if they're far off and now's the time: hurt, eating or running.
    pub(super) fn pearl_after(&self, pearls: &Pearls, duel: &Duel, foe: &Foe) -> Option<Step> {
        if pearls.aimed.get().is_some() {
            return self.throw_pearl(pearls);
        }
        let (tick, me) = (self.tick.get(), self.position.get());
        let is_far = (FROM..=FARTHEST).contains(&foe.far);
        if !is_far || duel.has_several() || !self.on_ground() || self.health.get() + self.absorption.get() < LIFE || self.bag.has(PEARL).is_none() {
            return None;
        }
        let pace = self.survival.fight.motion_of(foe.id);
        let away = (pace.0 * (foe.at.x - me.x) + pace.1 * (foe.at.z - me.z)) / flat(foe.at, me).max(0.1);
        let is_time = foe.left <= WEAK || tick - foe.popped < SHAKEN || away > RUNNING || self.is_eating_up(foe);
        if !is_time || !self.can_see(foe.at) {
            return None;
        }
        let part = 1.0 - SHORT / flat(foe.at, me).max(SHORT);
        let at = vec3(me.x + (foe.at.x - me.x) * part, foe.at.y, me.z + (foe.at.z - me.z) * part);
        self.survival.fight.lower_bow();
        self.aim_pearl(pearls, Aimed { at, pace, what: "pearl" })
    }
}
