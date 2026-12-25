//! Turns the head the way a person does: it speeds up and slows down instead of jumping to the next thing, wanders a
//! little on a walk, and looks around when there's nothing to do. Aiming is left alone: a shot, a throw or a block to
//! place goes where the job says, in that very tick.

use std::cell::Cell;

use super::Bot;
use super::script::{Look, Step};
use super::walk::{distance, heading};

/// About how many ticks the head lags behind: on the way somewhere, at work on a block, and looking around.
const WALKING: f64 = 2.0;
const DIGGING: f64 = 1.5;
const RESTING: f64 = 5.0;
/// The most degrees the head turns in a tick.
const FASTEST: f64 = 50.0;
/// A shorter push than this is only to stand in the right place, which nobody turns their head for.
const SHUFFLE: f64 = 0.1;
/// Nobody sprints sideways or backwards: how far from the way we look it still goes, as a cosine.
const SPRINTS_WITHIN: f64 = 0.7;
/// Ticks without anything to look at before we look around.
const BORED_AFTER: i64 = 40;
/// How near players are worth a look.
const NOTICED: f64 = 10.0;

/// What we look at while there's nothing to do.
#[derive(Clone, Copy, PartialEq)]
enum Glance {
    Around(Look),
    Player(i64),
}

#[derive(Default)]
pub struct Gaze {
    /// Degrees a tick.
    speed: Cell<Look>,
    /// The last tick that something else decided where we look.
    busy: Cell<i64>,
    /// The way we faced before we started to look around.
    front: Cell<Option<f64>>,
    glance: Cell<Option<(Glance, i64)>>,
}

/// The shorter way round, from -180 to 180.
fn round(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// One tick of a spring that comes to rest without swinging past. `off`: how far there is to go. Returns how far to turn
/// now, and the speed afterwards.
fn ease(off: f64, speed: f64, lag: f64) -> (f64, f64) {
    let pull = 2.0 / lag;
    let fade = 1.0 / (1.0 + pull + 0.48 * pull * pull + 0.235 * pull.powi(3));
    let swing = speed - pull * off;
    let by = off - (off - swing) * fade;
    let speed = (speed - pull * swing) * fade;
    // Never past it, nor quicker than a hand moves a mouse.
    if off * (off - by) < 0.0 {
        (off, 0.0)
    } else if by.abs() > FASTEST {
        (FASTEST.copysign(by), FASTEST.copysign(by))
    } else {
        (by, speed)
    }
}

/// Whether a step looks the way it goes, and not at anything.
fn looks_ahead(step: &Step) -> bool {
    let (Some((x, z)), Some(look)) = (step.push, step.look) else { return false };
    look.pitch.abs() < 0.01 && round(look.yaw - heading(x, z)).abs() < 0.1
}

/// The small movements of a head on a walk.
fn sway(ahead: Look, tick: i64, seed: i64) -> Look {
    let t = (tick + seed.rem_euclid(1000)) as f64;
    Look { yaw: ahead.yaw + 2.0 * (t / 17.0).sin() + 1.5 * (t / 41.0).sin(), pitch: 6.0 + 2.5 * (t / 29.0).sin() }
}

impl Bot {
    /// The way we face, whatever we're glancing at right now.
    pub fn facing(&self) -> f64 {
        self.gaze.front.get().unwrap_or(self.look.get().yaw)
    }

    /// Where the head is after this tick. `urgent`: staying alive or fighting, where every look counts. Stops a sprint
    /// until we face the way we run.
    pub(super) fn turn_head(&self, step: &mut Step, urgent: bool) {
        let (gaze, tick, now) = (&self.gaze, self.tick.get(), self.look.get());
        let is_resting = step.look.is_none() && step.push.is_none() && !urgent && !self.is_working() && !self.is_dead.get();
        if !is_resting || step.using {
            gaze.busy.set(tick);
            gaze.front.set(None);
            gaze.glance.set(None);
        }
        let is_leap = || self.is_mid_jump() || self.mover.is_leaping() || self.moves.is_leaping();
        let (to, lag) = match step.look {
            Some(look) if step.gently && !urgent => (look, DIGGING),
            Some(look) if urgent || !looks_ahead(step) || is_leap() => {
                gaze.speed.set(Look::default());
                return self.look.set(self.bashful(look));
            }
            Some(_) if step.push.is_some_and(|(x, z)| x.hypot(z) < SHUFFLE) => (now, WALKING),
            Some(ahead) => (sway(ahead, tick, self.unique.get()), WALKING),
            None if urgent => (Look { pitch: 0.0, ..now }, WALKING),
            None if tick - gaze.busy.get() > BORED_AFTER => (self.look_around(), RESTING),
            None => (now, WALKING),
        };
        let speed = gaze.speed.get();
        let (yaw, turning) = ease(round(to.yaw - now.yaw), speed.yaw, lag);
        let (pitch, nodding) = ease(to.pitch - now.pitch, speed.pitch, lag);
        gaze.speed.set(Look { yaw: turning, pitch: nodding });
        let look = Look { yaw: round(now.yaw + yaw), pitch: (now.pitch + pitch).clamp(-90.0, 90.0) };
        if let Some((x, z)) = step.push {
            step.sprint &= (look.yaw - heading(x, z)).to_radians().cos() >= SPRINTS_WITHIN;
        }
        self.look.set(self.bashful(look));
    }

    /// At whoever is near, or just about, for a few seconds each.
    fn look_around(&self) -> Look {
        let (gaze, tick) = (&self.gaze, self.tick.get());
        let front = gaze.front.get().unwrap_or_else(|| {
            gaze.front.set(Some(self.look.get().yaw));
            self.look.get().yaw
        });
        let me = self.position.get();
        let see = |glance| match glance {
            Glance::Around(look) => Some(look),
            Glance::Player(unique) => {
                let players = self.players.borrow();
                players.iter().find(|p| p.unique == unique && !p.gone && distance(p.pos, me) < NOTICED).map(|p| self.face(p.pos))
            }
        };
        if let Some(look) = gaze.glance.get().filter(|g| g.1 > tick).and_then(|g| see(g.0)) {
            return look;
        }
        let near = {
            let players = self.players.borrow();
            let near = players.iter().filter(|p| !p.gone && distance(p.pos, me) < NOTICED);
            near.min_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me))).map(|p| p.unique)
        };
        let glance = match near {
            Some(unique) if rand::random::<f64>() < 0.6 => Glance::Player(unique),
            _ => Glance::Around(Look { yaw: front + 100.0 * (rand::random::<f64>() - 0.5), pitch: 18.0 * rand::random::<f64>() - 4.0 }),
        };
        gaze.glance.set(Some((glance, tick + 40 + (100.0 * rand::random::<f64>()) as i64)));
        see(glance).unwrap_or(self.look.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns(mut off: f64, lag: f64) -> Vec<f64> {
        let mut speed = 0.0;
        let mut all = Vec::new();
        while off.abs() > 1.0 && all.len() < 100 {
            let (by, after) = ease(off, speed, lag);
            (off, speed) = (off - by, after);
            all.push(by);
        }
        all
    }

    #[test]
    fn the_head_speeds_up_slows_down_and_never_swings_past() {
        for off in [20.0, 90.0, -180.0] {
            let all = turns(off, WALKING);
            assert!((4..=16).contains(&all.len()), "{off}: {all:?}");
            assert!(all.iter().all(|by| by * off > 0.0 && by.abs() <= FASTEST), "{off}: {all:?}");
            let most = all.iter().fold(0.0, |m: f64, by| m.max(by.abs()));
            assert!(all[0].abs() < most && all[all.len() - 1].abs() < most / 3.0, "{off}: {all:?}");
        }
    }

    #[test]
    fn it_turns_the_shorter_way() {
        assert_eq!(round(170.0 - -170.0), -20.0);
        assert_eq!(round(-170.0 - 170.0), 20.0);
    }

    #[test]
    fn only_a_look_along_the_way_is_not_aimed() {
        let along = Step { push: Some((0.0, 0.2)), ..Step::look(Look { yaw: 0.0, pitch: 0.0 }) };
        assert!(looks_ahead(&along));
        assert!(!looks_ahead(&Step { look: Some(Look { yaw: 0.0, pitch: 20.0 }), ..along.clone() }));
        assert!(!looks_ahead(&Step { look: Some(Look { yaw: 90.0, pitch: 0.0 }), ..along.clone() }));
        assert!(!looks_ahead(&Step { push: None, ..along }));
    }
}
