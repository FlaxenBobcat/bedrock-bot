//! The ender dragon: through the End portal, over to the island, shooting the crystals that heal it off their towers, and
//! then the dragon, with arrows while it flies and with a sword when it comes down in the middle.
//!
//! Two of the towers have a cage around their crystal, which no arrow gets through. Those are left: they're too far from
//! the middle to heal it there.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::WEAPON_SLOT;
use super::boss::{After, DRAGON, MOST_TRIES, Mark};
use super::fight::Foe;
use super::script::{Look, Step, turn, until, wait};
use super::survive::Errand;
use super::travel::apart;
use super::walk::{distance, feet_of, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::{EYE, Push};
use crate::path::router::Goal;
use crate::proto::{Pos, Vec3, pos, vec3};

pub(super) const END: i32 = 2;

/// How far off an open End portal is noticed.
const PORTAL: f64 = 64.0;
/// The towers stand this far from the middle, and the island goes on for a good bit after that.
const TOWERS: f64 = 43.0;
/// We wait for it, and shoot, this far from the middle.
const POST: f64 = 14.0;
/// It's down in the middle when it's this near to it, on the level.
const DOWN: f64 = 7.0;
/// Blows only count from so close to its middle, though it's far bigger than that.
const REACH: f64 = 5.6;
/// We go round it at this distance.
const CLOSE: f64 = 4.0;
/// From further off than this we take a route to it.
const NEAR: f64 = 10.0;
/// Shoots at it from no further than this.
const SHOT: f64 = 60.0;
/// So many tries at one crystal, before we leave it. An arrow counts as two, and a shot that came to nothing as one.
const PER_CRYSTAL: u32 = 20;
/// Its breath stays about as a cloud this wide, and a bit of room.
const CLOUD: f64 = 5.0;
/// Ticks without seeing it before it's gone.
const GONE: i64 = 2400;

/// An enderman takes it badly if we look it in the eye from so close.
const EYE_CONTACT: f64 = 64.0;

/// What's kept when the job begins again.
#[derive(Default)]
struct Progress {
    tries: Cell<u32>,
    /// How often we've tried each crystal, by unique id.
    shots: RefCell<FxHashMap<i64, u32>>,
}

/// Whether someone looking this way looks at a head so far off, in degrees between the two. The game allows for less the
/// further off it is, and we stay well clear of that.
fn meets_eye(off: f64, far: f64) -> bool {
    off.to_radians().cos() > 1.0 - 0.025 / far.max(1.0) - 0.004
}

impl Bot {
    pub(super) fn is_in_end(&self) -> bool {
        self.world.borrow().dimension == END
    }

    /// Lowers our eyes where they'd meet an enderman's.
    pub(super) fn bashful(&self, look: Look) -> Look {
        const DOWNWARDS: f64 = 65.0;
        if !self.is_in_end() {
            return look;
        }
        let me = self.position.get();
        let is_met = self.entities.borrow().values().filter(|e| e.kind == "enderman").any(|e| {
            let head = vec3(e.pos.x, e.pos.y + 2.55, e.pos.z);
            let far = distance(head, me);
            let there = self.face(head);
            let (a, b) = (look.pitch.to_radians(), there.pitch.to_radians());
            let cos = a.sin() * b.sin() + a.cos() * b.cos() * (look.yaw - there.yaw).to_radians().cos();
            far < EYE_CONTACT && meets_eye(cos.clamp(-1.0, 1.0).acos().to_degrees(), far)
        });
        if is_met { Look { pitch: DOWNWARDS, ..look } } else { look }
    }

    pub(super) fn order_dragon(self: &Rc<Self>) {
        if !self.is_in_end() && self.end_portal().is_none() {
            return self.refuse("I see no open End portal here. Take me to one first.");
        }
        self.stand_down("starting a job");
        self.say("I'll fight the ender dragon.");
        let progress = Rc::new(Progress::default());
        self.start_task("fighting the ender dragon", move |bot| {
            let progress = progress.clone();
            async move { bot.fight_dragon(&progress).await }
        });
    }

    fn end_portal(&self) -> Option<Pos> {
        let found = self.world.borrow().find(|k| k.name == "end_portal", self.position.get(), 1);
        found.first().filter(|f| f.1 <= PORTAL).map(|f| f.0)
    }

    /// Into the End.
    async fn enter_end(self: &Rc<Self>) -> Outcome {
        for _ in 0..3 {
            let Some(at) = self.end_portal() else {
                return GiveUp::because("I'm not in the End any more and see no open portal to it. Take me to one and tell me again");
            };
            self.now("Going through the End portal");
            self.travel(Goal::near(at, 3.0, 3), 4).await;
            let c = middle(at);
            for _ in 0..80 {
                if self.is_in_end() {
                    break;
                }
                let me = self.position.get();
                // Over the frame around it.
                let jump = self.on_ground() && flat(c, me) > 0.6;
                turn(self.head_for(c.x, c.z, jump, super::walk::WALK_SPEED)).await;
            }
            if until(100, || self.is_in_end()).await {
                return Ok(());
            }
        }
        GiveUp::because("I couldn't get into the End portal")
    }

    /// From where we come out, which is off the coast, to the island.
    async fn cross_over(self: &Rc<Self>) -> Outcome {
        until(200, || self.kind(self.feet()).is_some()).await;
        wait(20).await;
        let heart = pos(0, 62, 0);
        for _ in 0..8 {
            if apart(self.feet(), heart) <= TOWERS - 8.0 {
                return Ok(());
            }
            self.now("Crossing over to the island");
            self.travel(Goal::near(heart, TOWERS - 10.0, 40), 2).await;
            turn(Step::default()).await;
        }
        GiveUp::because("I can't get over to the dragon's island. Give me a stack of cobblestone to build a way")
    }

    async fn fight_dragon(self: &Rc<Self>, progress: &Progress) -> Outcome {
        progress.tries.set(progress.tries.get() + 1);
        if progress.tries.get() > MOST_TRIES {
            return GiveUp::because("the dragon keeps killing me. I need better armour, or help");
        }
        if !self.is_in_end() {
            self.enter_end().await?;
        }
        let _patient = self.work.watch.patiently();
        self.cross_over().await?;
        let _after = After::begin(self, DRAGON);
        let mut seen = self.tick.get();
        loop {
            if self.survival.hunt.is_won() {
                self.say("The ender dragon is dead. The way home is the portal in the middle.");
                return Ok(());
            }
            let tick = self.tick.get();
            let dragon = self.quarry();
            if dragon.is_some() {
                seen = tick;
            } else if tick - seen > GONE {
                return GiveUp::because("I see no dragon here. It may be dead already");
            }
            if let Some(cloud) = self.breath_near() {
                turn(self.run_from(cloud)).await;
                continue;
            }
            let push = || self.circle(vec3(0.0, 0.0, 0.0), POST);
            if let Some(step) = self.snack(push()) {
                turn(step).await;
                continue;
            }
            if let Some(foe) = dragon {
                self.tell_progress(&foe);
                if self.is_down(&foe) {
                    turn(self.at_its_feet(foe)).await;
                    continue;
                }
            }
            if self.has_bow() {
                if self.shoot_a_crystal(progress).await {
                    continue;
                }
                if let Some(foe) = dragon.filter(|f| distance(f.at, self.position.get()) < SHOT)
                    && self.shoot_dragon(foe, &push).await
                {
                    continue;
                }
            }
            // Near the middle, where it comes down.
            if flat(self.position.get(), vec3(0.0, 0.0, 0.0)) > POST + 12.0 {
                self.travel(Goal::near(pos(0, self.feet().y, 0), POST + 4.0, 12), 1).await;
            }
            let look = dragon.map(|f| self.face(vec3(f.at.x, f.at.y + 2.0, f.at.z)));
            turn(Step { push: push(), look, ..Default::default() }).await;
        }
    }

    /// The middle of a cloud of its breath that we're in, or nearly.
    fn breath_near(&self) -> Option<Vec3> {
        let me = self.position.get();
        let entities = self.entities.borrow();
        let is_close = |at: Vec3| flat(at, me) < CLOUD && (at.y - me.y + EYE).abs() < 3.0;
        entities.values().find(|e| e.kind == "area_effect_cloud" && is_close(e.pos)).map(|e| e.pos)
    }

    /// It has come down in the middle, where a sword gets at it.
    fn is_down(&self, foe: &Foe) -> bool {
        flat(foe.at, vec3(0.0, 0.0, 0.0)) < DOWN && foe.at.y < f64::from(self.feet().y) + 8.0
    }

    /// It's down in the middle: goes up to it and hits it as often as it can be hurt.
    fn at_its_feet(self: &Rc<Self>, foe: Foe) -> Step {
        let (fight, tick, me) = (&self.survival.fight, self.tick.get(), self.position.get());
        self.ready_weapon();
        self.hold_weapon();
        let far = flat(foe.at, me);
        if far > NEAR {
            // By a proper way, since there are steps and holes on the island.
            let part = CLOSE / far;
            let beside = vec3(foe.at.x + (me.x - foe.at.x) * part, f64::from(self.feet().y), foe.at.z + (me.z - foe.at.z) * part);
            if let Some(step) = self.travel_to(Errand::Mob(foe.id), beside) {
                return step;
            }
        }
        let look = self.face(vec3(foe.at.x, foe.at.y + 2.0, foe.at.z));
        if far <= REACH && foe.can_be_hurt(tick) && (self.on_ground() || self.is_falling()) {
            self.blow(&foe, WEAPON_SLOT, None);
        }
        // A blow on the way down does half as much again.
        let jump = self.on_ground() && tick - fight.last_attack.get() >= 3 && !self.has_low_ceiling();
        Step { push: self.circle(foe.at, CLOSE), jump, sprint: far > REACH, ..Step::look(look) }
    }

    /// Whether it has iron bars round it.
    fn is_caged(&self, crystal: Vec3) -> bool {
        let p = feet_of(crystal);
        let is_bar = |x: i32, z: i32, up: i32| self.kind(pos(p.x + x, p.y + up, p.z + z)).is_some_and(|k| k.name == "iron_bars");
        (-1..3).any(|up| is_bar(2, 0, up) || is_bar(-2, 0, up) || is_bar(0, 2, up) || is_bar(0, -2, up))
    }

    /// Arrows at the nearest crystal. False: none is left that we could hit.
    async fn shoot_a_crystal(self: &Rc<Self>, progress: &Progress) -> bool {
        let me = self.position.get();
        let next = {
            let (entities, shots) = (self.entities.borrow(), progress.shots.borrow());
            let all = entities
                .iter()
                .filter(|(_, e)| e.kind == "ender_crystal" && !self.is_caged(e.pos) && shots.get(&e.unique).is_none_or(|&n| n < PER_CRYSTAL));
            all.min_by(|a, b| distance(a.1.pos, me).total_cmp(&distance(b.1.pos, me))).map(|(&id, e)| (id, e.unique, e.pos))
        };
        let Some((id, unique, at)) = next else { return false };
        let count = |by: u32| {
            let mut shots = progress.shots.borrow_mut();
            let n = shots.entry(unique).or_default();
            *n += by;
            if *n >= PER_CRYSTAL {
                self.log(format!("I can't hit the crystal at {:.0}, {:.0}, {:.0}, so I'm leaving it", at.x, at.y, at.z));
            }
            *n < PER_CRYSTAL
        };
        let is_there = || self.entities.borrow().contains_key(&id);
        let mark = Mark { at: vec3(at.x, at.y + 1.0, at.z), wide: 1.0, tall: 1.0, drift: Vec3::default() };
        self.now(format!("Shooting the crystal at {:.0}, {:.0}, {:.0}", at.x, at.y, at.z));
        // From where we stand, or from a spot nearer to it, on the side of the middle. Several bots don't take the same one.
        let len = at.x.hypot(at.z).max(1.0);
        let aside = f64::from((self.me.get() % 5) as u32) * 2.0 - 4.0;
        for back in [None, Some(24.0), Some(16.0), Some(32.0)] {
            if let Some(back) = back {
                let part = 1.0 - back / len;
                let spot = feet_of(vec3(at.x * part - at.z / len * aside, self.position.get().y, at.z * part + at.x / len * aside));
                self.travel(Goal::near(spot, 3.0, 12), 1).await;
            }
            if !is_there() {
                return true;
            }
            let Some(look) = self.aim_past(mark) else { continue };
            loop {
                let is_down = self.quarry().is_some_and(|f| self.is_down(&f));
                if is_down || self.breath_near().is_some() || self.survival.hunt.is_won() || !self.has_bow() {
                    return true;
                }
                if !self.loose(&|| Some(look), &|| None).await {
                    // Pushed off our spot, or something came in between.
                    count(1);
                    turn(Step::default()).await;
                    return true;
                }
                // Up and down again takes some seconds.
                if until(if look.pitch < -60.0 { 110 } else { 50 }, || !is_there()).await {
                    self.log("That crystal is gone");
                    return true;
                }
                if !count(2) {
                    return true;
                }
            }
        }
        // There's no way to it, past the bars of a cage for instance.
        count(PER_CRYSTAL);
        true
    }

    /// One arrow at the dragon in the air, ahead of where it is.
    async fn shoot_dragon(self: &Rc<Self>, foe: Foe, push: &dyn Fn() -> Option<Push>) -> bool {
        let last = Cell::new((self.tick.get(), foe.at));
        let drift = Cell::new(Vec3::default());
        let aim = || {
            let f = self.quarry()?;
            let (tick, (was, at)) = (self.tick.get(), last.get());
            if tick > was {
                let ticks = (tick - was) as f64;
                let ease = |old: f64, a: f64, b: f64| old + ((b - a) / ticks - old) * 0.3;
                let d = drift.get();
                drift.set(vec3(ease(d.x, at.x, f.at.x), ease(d.y, at.y, f.at.y), ease(d.z, at.z, f.at.z)));
                last.set((tick, f.at));
            }
            self.aim_past(Mark { at: vec3(f.at.x, f.at.y + 2.0, f.at.z), wide: 3.0, tall: 1.6, drift: drift.get() })
        };
        self.loose(&aim, push).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enderman_minds_being_looked_at_but_not_a_glance_past_it() {
        assert!(meets_eye(0.0, 40.0) && meets_eye(4.0, 40.0) && meets_eye(9.0, 3.0));
        assert!(!meets_eye(20.0, 3.0) && !meets_eye(10.0, 40.0));
    }
}
