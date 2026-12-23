//! Fighting with a mace, and against one. It hits harder the further whoever swings it has fallen. So a wind charge at our
//! own feet throws us up, we steer so as to come down on them, and strike at the last moment. When they come down on us, we
//! run beneath them: in the air nobody can turn round.

use std::cell::Cell;
use std::f64::consts::TAU;

use super::Bot;
use super::bag::{Slot, WEAPON_SLOT};
use super::duel::Duel;
use super::fight::Foe;
use super::script::{Look, Step};
use super::walk::flat;
use crate::game::physics::EYE;
use crate::proto::send::UseOn;
use crate::proto::{Vec3, pos, vec3};

/// Slots of the hotbar for our own mace and wind charges.
const MACE_SLOT: usize = 8;
const CHARGE_SLOT: usize = 7;

/// How far off they may be for us to take off, and how far above us.
const LEAP_FROM: f64 = 14.0;
const LEAP_UP: f64 = 3.0;
/// Free blocks needed above us.
const HEADROOM: i32 = 8;
/// Ticks between two leaps, and after one that came to nothing.
const REST: i64 = 8;
const NO_LIFT_REST: i64 = 10;
/// A charge has thrown us up once we rise this fast, in blocks a tick. It has so many ticks to do that.
const LIFT: f64 = 0.6;
const LIFT_TICKS: i64 = 12;
/// We aim for where they'll be once we're this far above their feet, but no more than so many ticks ahead.
const STRIKE_AT: f64 = 2.5;
const LEAD: i64 = 14;
/// How far down a mace reaches from our eyes, and how far we must have fallen for it to be worth it.
const REACH: f64 = 2.9;
const LEAST_FALL: f64 = 1.5;
/// Someone this far above us is about to come down on us, if they're no further off than that.
const THREAT_UP: f64 = 3.0;
const THREAT_FAR: f64 = 14.0;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Aiming,
    Rising,
    Flying,
}

/// A leap of ours, how long it has been at this stage, and the highest we've been since we last struck.
#[derive(Clone, Copy)]
struct Leap {
    stage: Stage,
    since: i64,
    top: f64,
}

/// Where someone is and how they move, up and down too.
#[derive(Clone, Copy)]
struct Drift {
    tick: i64,
    at: Vec3,
    pace: Vec3,
}

impl Drift {
    fn after(self, ticks: i64) -> Vec3 {
        let t = ticks as f64;
        vec3(self.at.x + self.pace.x * t, self.at.y, self.at.z + self.pace.z * t)
    }
}

#[derive(Default)]
pub(super) struct Mace {
    leap: Cell<Option<Leap>>,
    next: Cell<i64>,
    drift: Cell<Option<Drift>>,
    /// They have one too.
    is_feared: Cell<bool>,
}

impl Mace {
    pub(super) fn is_in_air(&self) -> bool {
        self.leap.get().is_some()
    }

    pub(super) fn is_feared(&self) -> bool {
        self.is_feared.get()
    }

    fn watch(&self, foe: &Foe, tick: i64) -> Drift {
        let last = self.drift.get().unwrap_or(Drift { tick, at: foe.at, pace: Vec3::default() });
        let ticks = tick - last.tick;
        let mix = if ticks > 5 { 1.0 } else { 0.5 };
        let ease = |was: f64, from: f64, to: f64| if ticks > 0 { was + ((to - from) / ticks as f64 - was) * mix } else { was };
        let (a, b, v) = (last.at, foe.at, last.pace);
        let now = Drift { tick, at: b, pace: vec3(ease(v.x, a.x, b.x), ease(v.y, a.y, b.y), ease(v.z, a.z, b.z)) };
        self.drift.set(Some(now));
        now
    }
}

impl Bot {
    /// A tick of fighting with or against a mace. None: carries on as usual.
    pub(super) fn mace_step(&self, duel: &Duel, foe: &Foe) -> Option<Step> {
        let mace = &duel.mace;
        if matches!(foe.held, "mace" | "wind_charge") {
            mace.is_feared.set(true);
        }
        let ours = self.bag.has("mace");
        if ours.is_none() && !mace.is_feared.get() {
            return None;
        }
        let them = mace.watch(foe, self.tick.get());
        if let Some(leap) = mace.leap.get() {
            return self.fly(duel, foe, them, leap);
        }
        if self.survival.throwing.get().is_some() || self.survival.is_eating() {
            return None;
        }
        self.run_beneath(duel, foe, them).or_else(|| if ours.is_some() { self.take_off(duel, foe, them) } else { None })
    }

    /// They're above and coming down on us: goes against the way they're drifting.
    fn run_beneath(&self, duel: &Duel, foe: &Foe, them: Drift) -> Option<Step> {
        let me = self.position.get();
        let (dx, dz, far) = (them.at.x - me.x, them.at.z - me.z, flat(them.at, me).max(0.01));
        if them.at.y - (me.y - EYE) < THREAT_UP || far > THREAT_FAR {
            return None;
        }
        self.survival.fight.lower_bow();
        self.hold_ready(Some(duel));
        self.tap(duel, foe, them);
        let pace = them.pace.x.hypot(them.pace.z);
        let (tx, tz) = if pace > 0.08 { (them.pace.x / pace, them.pace.z / pace) } else { (-dx / far, -dz / far) };
        // Away from the side they're on.
        let turn = if dz * tx - dx * tz > 0.0 { -1.0 } else { 1.0 };
        let way = [(-1.0, 0.0), (-1.0, 0.6), (-1.0, -0.6), (0.0, 1.0), (0.0, -1.0)]
            .map(|(on, aside)| (tx * on - tz * aside * turn, tz * on + tx * aside * turn))
            .into_iter()
            .find(|w| self.is_safe_way(w.0, w.1));
        self.used("dodge");
        let look = way.map_or_else(|| self.face(foe.chest()), |(x, z)| self.face(vec3(me.x + x * 4.0, me.y, me.z + z * 4.0)));
        Some(Step { push: way, sprint: true, ..Step::look(look) })
    }

    /// A wind charge at our feet, if they're near enough and there's nothing overhead.
    fn take_off(&self, duel: &Duel, foe: &Foe, them: Drift) -> Option<Step> {
        let (tick, me, mace) = (self.tick.get(), self.position.get(), &duel.mace);
        let slots = [("mace", MACE_SLOT), ("wind_charge", CHARGE_SLOT)].map(|(what, to)| (self.bag.has(what), what, to));
        for (slot, what, to) in slots {
            let slot = slot?;
            if slot >= 9 {
                self.move_item(Slot::Bag(slot), Slot::Bag(to), format!("{what} ready to use"));
                return None;
            }
        }
        let up = foe.at.y - (me.y - EYE);
        // Not beneath someone who is about to strike.
        let is_above = mace.is_feared() && up > 0.5 && them.pace.y.abs() > 0.05;
        let is_near = foe.far <= LEAP_FROM && up <= LEAP_UP && !is_above;
        let column = |up: i32| pos(me.x.floor() as i32, me.y.floor() as i32 + up, me.z.floor() as i32);
        if tick < mace.next.get() || !self.on_ground() || !is_near || !self.can_see(foe.at) || (1..=HEADROOM).any(|up| self.is_solid(column(up))) {
            return None;
        }
        self.survival.fight.lower_bow();
        mace.leap.set(Some(Leap { stage: Stage::Aiming, since: tick, top: me.y }));
        self.hold_slot(slots[1].0?);
        Some(Step::look(self.straight_down(foe)))
    }

    fn straight_down(&self, foe: &Foe) -> Look {
        Look { pitch: 89.9, ..self.face(foe.at) }
    }

    /// Ends a leap. The next one can't be sooner than that.
    fn come_down(&self, mace: &Mace, rest: i64) -> Option<Step> {
        mace.leap.set(None);
        mace.next.set(self.tick.get() + rest);
        None
    }

    fn fly(&self, duel: &Duel, foe: &Foe, them: Drift, mut leap: Leap) -> Option<Step> {
        let (tick, me, mace, fight) = (self.tick.get(), self.position.get(), &duel.mace, &self.survival.fight);
        let since = tick - leap.since;
        if leap.stage == Stage::Aiming {
            let look = Step::look(self.straight_down(foe));
            if since < 1 {
                return Some(look);
            }
            if self.bag.name_in(Slot::Bag(self.bag.held.get())) != "wind_charge" {
                return self.come_down(mace, NO_LIFT_REST);
            }
            self.use_held(UseOn::Air);
            self.used("launch");
            mace.leap.set(Some(Leap { stage: Stage::Rising, since: tick, ..leap }));
            // Jumping as well takes us higher, and so later down. Between two maces, whoever comes down first strikes first.
            return Some(Step { jump: !mace.is_feared(), ..look });
        }
        if leap.stage == Stage::Rising {
            if since > LIFT_TICKS {
                self.used("no lift");
                return self.come_down(mace, NO_LIFT_REST);
            }
            if self.velocity().y > LIFT {
                leap = Leap { stage: Stage::Flying, since: tick, top: me.y };
            }
        } else if self.on_ground() && since > 2 {
            return self.come_down(mace, REST);
        }
        leap.top = leap.top.max(me.y);
        let push = self.steer_over(them);
        let is_time = self.is_falling() && leap.top - me.y > LEAST_FALL && foe.far <= REACH;
        match self.bag.has("mace").filter(|&slot| slot < 9) {
            Some(slot) if is_time && foe.can_be_hurt(tick) && tick - fight.last_attack.get() >= 2 => {
                self.blow(foe, slot, Some(duel));
                self.used("smash");
                leap.top = me.y;
            }
            _ => {
                self.hold_ready(Some(duel));
                self.tap(duel, foe, them);
            }
        }
        mace.leap.set(Some(leap));
        Some(Step { push, sprint: push.is_some(), ..Step::look(self.face(foe.chest())) })
    }

    /// Someone coming down with their mace: a blow with the sword, as soon as they're in reach, throws them up and away again.
    fn tap(&self, duel: &Duel, foe: &Foe, them: Drift) {
        let tick = self.tick.get();
        let below = pos(them.at.x.floor() as i32, (them.at.y - 0.6).floor() as i32, them.at.z.floor() as i32);
        let is_threat = duel.mace.is_feared() && them.pace.y < 0.1 && !self.is_solid(below);
        if is_threat && foe.far <= REACH && foe.can_be_hurt(tick) && tick - self.survival.fight.last_attack.get() >= 2 {
            self.blow(foe, WEAPON_SLOT, Some(duel));
            self.used("tap");
        }
    }

    /// Which way to push in the air so as to come down on them, and not where there's nothing to stand on.
    fn steer_over(&self, them: Drift) -> Option<(f64, f64)> {
        const WAYS: u32 = 16;
        const DEEP: i32 = 12;
        let (me, world, body) = (self.position.get(), self.world.borrow(), self.body.borrow());
        let ways = (0..WAYS).map(|i| (f64::from(i) * TAU / f64::from(WAYS)).sin_cos()).map(|(z, x)| Some((x, z)));
        let miss = |push: Option<(f64, f64)>| {
            let (at, ticks) = body.landing(&*world, me, push, push.is_some(), them.at.y + STRIKE_AT);
            let (x, y, z) = (at.x.floor() as i32, (at.y - EYE).floor() as i32, at.z.floor() as i32);
            let has_ground = (0..DEEP).any(|down| world.kind(x, y - down, z).is_some_and(|k| k.solid));
            flat(at, them.after(ticks.min(LEAD))) + if has_ground { 0.0 } else { 100.0 }
        };
        std::iter::once(None).chain(ways).map(|w| (w, miss(w))).min_by(|a, b| a.1.total_cmp(&b.1))?.0
    }
}
