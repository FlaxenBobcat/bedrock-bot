//! What mobs are up to: when the next arrow comes, and when a creeper goes off. The server tells more than one can see: whom
//! they're after, what they've shot, and how far a creeper's fuse has burnt down.

use super::Bot;
use super::entities::{Entity, LONG_AGO, detail};
use super::fight::{behind_shield, is_hostile};
use super::script::Step;
use super::walk::{distance, flat};
use crate::game::physics::EYE;
use crate::proto::packets::{Metadata, meta, meta::flag};
use crate::proto::{Vec3, vec3};

/// Ticks a shield takes from when we raise it until it stops something, on the safe side.
const RAISE: i64 = 7;
/// The same when we've only just swung a sword.
const SWUNG: i64 = 12;
/// An arrow may come this much later than we think.
const LATE: i64 = 4;
/// Blocks a tick.
const ARROW: f64 = 1.5;
/// Mobs don't shoot from further off.
const SHOT_RANGE: f64 = 17.0;

/// Hits a ghast's fireball back from so close, and once in so many ticks.
const BAT_RANGE: f64 = 4.5;
const BAT_TICKS: i64 = 10;

/// A creeper's blast reaches this far.
const BLAST: f64 = 7.0;
/// Without a shield, runs from a creeper with so much of its fuse left. That's enough to get clear.
const RUN: i64 = 22;

/// Which detail counts down until a new wither can be hurt.
const GROWING: u32 = 48;

/// What a mob is up to.
#[derive(Clone, Copy, Debug)]
pub struct Mind {
    /// Whom it's after, by their unique id, and since when.
    pub after: Option<(i64, i64)>,
    /// When it last shot.
    shot: i64,
    /// When it last had a shot ready: a loaded crossbow, or a blaze that catches fire.
    loaded: i64,
    is_loaded: bool,
    /// When it goes off, if it's a creeper with a burning fuse.
    blast: Option<i64>,
    /// What's left of its health, if the server has told.
    pub health: Option<f64>,
    /// Ticks until a wither that has only just appeared can be hurt.
    pub growing: i64,
}

impl Default for Mind {
    fn default() -> Self {
        Mind { after: None, shot: LONG_AGO, loaded: LONG_AGO, is_loaded: false, blast: None, health: None, growing: 0 }
    }
}

impl Mind {
    pub fn read(&mut self, metadata: &Metadata, tick: i64) {
        if let Some(whom) = detail(metadata, meta::TARGET) {
            let since = self.after.filter(|a| a.0 == whom).map_or(tick, |a| a.1);
            self.after = (whom != 0).then_some((whom, since));
        }
        if let Some(ticks) = detail(metadata, GROWING) {
            self.growing = ticks;
        }
        if let Some(fuse) = detail(metadata, meta::FUSE) {
            self.blast = Some(tick + fuse + 1);
        }
        if let Some(flags) = detail(metadata, meta::FLAGS) {
            let is_loaded = flags & flag::CHARGED != 0;
            if is_loaded && !self.is_loaded {
                self.loaded = tick;
            }
            self.is_loaded = is_loaded;
            if flags & flag::IGNITED == 0 {
                self.blast = None;
            }
        }
    }

    /// A creeper whose fuse burns.
    pub(super) fn is_lit(&self) -> bool {
        self.blast.is_some()
    }

    /// When its next shot goes off, or the first and the last of several. All of this was measured on a real server.
    fn next_shots(&self, kind: &str) -> Option<(i64, i64)> {
        const PACE: i64 = 61;
        const AIM: i64 = 21;
        const GLOW: i64 = 81;
        const VOLLEY: i64 = 12;
        match kind {
            "skeleton" | "stray" | "bogged" | "parched" => {
                let next = self.shot.max(self.after?.1) + PACE;
                Some((next, next))
            }
            "pillager" => Some((self.loaded + AIM, self.loaded + AIM)),
            "blaze" => Some((self.loaded + GLOW, self.loaded + GLOW + VOLLEY)),
            _ => None,
        }
    }

    /// Whether something it shoots may arrive from now until so many ticks later.
    fn may_hit(&self, kind: &str, far: f64, tick: i64, within: i64) -> bool {
        let flight = (far / ARROW).ceil() as i64;
        self.next_shots(kind).is_some_and(|(first, last)| (first + flight - within..=last + flight + LATE).contains(&tick))
    }
}

/// Things that are shot, and that a shield stops.
pub fn is_shot(kind: &str) -> bool {
    matches!(kind, "arrow" | "small_fireball" | "fireball" | "shulker_bullet")
}

impl Bot {
    /// Something has been shot: by whom?
    pub(super) fn note_shot(&self, from: Vec3, owner: Option<i64>) {
        let tick = self.tick.get();
        let mut entities = self.entities.borrow_mut();
        let shooter = entities.values_mut().find(|e| Some(e.unique) == owner && distance(e.pos, from) < 6.0);
        if let Some(e) = shooter {
            e.mind.shot = tick;
        }
    }

    pub(super) fn is_after_us(&self, e: &Entity) -> bool {
        e.mind.after.is_some_and(|a| a.0 == self.unique.get())
    }

    /// Sends a ghast's fireball back to it. A hit makes it fly the way we look.
    fn bat_back(&self) -> Option<Step> {
        let (tick, me) = (self.tick.get(), self.position.get());
        let mut entities = self.entities.borrow_mut();
        let ghast = entities.values().filter(|e| e.kind == "ghast").map(|e| e.pos).min_by(|a, b| distance(*a, me).total_cmp(&distance(*b, me)));
        let (&id, ball) = entities.iter_mut().find(|(_, e)| e.kind == "fireball" && distance(e.pos, me) < BAT_RANGE && tick - e.hit > BAT_TICKS)?;
        ball.hit = tick;
        let at = ghast.map_or(ball.pos, |g| vec3(g.x, g.y + 2.0, g.z));
        drop(entities);
        self.survival.fight.lower_bow();
        self.strike(id);
        Some(Step::look(self.face(at)))
    }

    /// Behind the shield when an arrow or a blast is about to come, for just as long as it takes. Without one, out of its way.
    pub(super) fn take_cover(&self) -> Option<Step> {
        let (tick, me) = (self.tick.get(), self.position.get());
        if let Some(step) = self.bat_back() {
            return Some(step);
        }
        let has_shield = self.bag.has_shield();
        // In the middle of a fight we may just have swung, and then the shield takes longer.
        let is_close = |e: &Entity| flat(e.pos, me) < 4.0;
        let raise = if self.entities.borrow().values().any(|e| is_hostile(e.kind) && is_close(e)) { SWUNG } else { RAISE };
        let mut worst: Option<(f64, Threat, Vec3)> = None;
        for e in self.entities.borrow().values() {
            let far = distance(e.pos, vec3(me.x, me.y - EYE, me.z));
            let threat = match e.mind.blast {
                Some(blast) if far < BLAST => {
                    let is_due = blast - tick <= if has_shield { raise } else { RUN };
                    (is_due && tick - blast < 2).then_some(Threat::Blast)
                }
                _ => (far < SHOT_RANGE && self.is_after_us(e) && e.mind.may_hit(e.kind, far, tick, raise)).then_some(Threat::Shot),
            };
            // A blast is worse than an arrow, and the closest of either comes first.
            let order = if threat == Some(Threat::Blast) { far } else { 100.0 + far };
            // A creeper is heard hissing, also from where it can't be seen.
            if let Some(threat) = threat
                && worst.as_ref().is_none_or(|w| order < w.0)
                && (threat == Threat::Blast || self.can_see(e.pos))
            {
                worst = Some((order, threat, e.pos));
            }
        }
        let (_, threat, at) = worst?;
        let (dx, dz, far) = (at.x - me.x, at.z - me.z, flat(at, me).max(1e-6));
        let look = self.face(vec3(at.x, at.y + 1.2, at.z));
        if has_shield {
            self.survival.fight.lower_bow();
            // Goes on towards an archer behind it.
            let push = if threat == Threat::Shot && far > 2.5 { self.safe_push(dx / far, dz / far) } else { None };
            return Some(behind_shield(look, push));
        }
        let ways = match threat {
            Threat::Blast => [(-dx, -dz), (-dx - dz, -dz + dx), (-dx + dz, -dz - dx)],
            // Across its way, and a little closer.
            Threat::Shot => [(-dz + dx * 0.4, dx + dz * 0.4), (dz + dx * 0.4, -dx + dz * 0.4), (-dz, dx)],
        };
        let (x, z) = ways.into_iter().map(|(x, z)| (x / x.hypot(z).max(1e-6), z / x.hypot(z).max(1e-6))).find(|w| self.is_safe_way(w.0, w.1))?;
        let look = self.face(vec3(me.x + x * 9.0, me.y, me.z + z * 9.0));
        Some(Step { push: Some((x, z)), sprint: true, ..Step::look(look) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Threat {
    Blast,
    Shot,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::packets::MetaValue;

    fn data(key: u32, value: i64) -> Metadata {
        vec![(key, MetaValue::Int(value))]
    }

    #[test]
    fn a_skeleton_shoots_every_three_seconds() {
        let mut m = Mind::default();
        assert!(!m.may_hit("skeleton", 9.0, 1000, RAISE), "it isn't after anyone");
        m.read(&data(meta::TARGET, -5), 1000);
        // It shoots at 1061, and the arrow is here at 1067.
        let when = |m: &Mind| (1000..1200).filter(|&t| m.may_hit("skeleton", 9.0, t, RAISE)).fold((i64::MAX, 0), |(a, b), t| (a.min(t), b.max(t)));
        assert_eq!(when(&m), (1067 - RAISE, 1067 + LATE));
        m.read(&data(meta::TARGET, -5), 1050);
        assert_eq!(when(&m), (1067 - RAISE, 1067 + LATE), "still after the same one");
        m.shot = 1063;
        assert_eq!(when(&m), (1130 - RAISE, 1130 + LATE));
        m.read(&data(meta::TARGET, 0), 1070);
        assert!(!m.may_hit("skeleton", 9.0, 1130, RAISE), "it has given up");
    }

    #[test]
    fn a_creepers_fuse_tells_when_it_goes_off() {
        let mut m = Mind::default();
        m.read(&data(meta::FLAGS, flag::IGNITED), 500);
        m.read(&data(meta::FUSE, 29), 500);
        assert_eq!(m.blast, Some(530));
        m.read(&data(meta::FLAGS, 0), 510);
        assert_eq!(m.blast, None, "we got away from it");
    }

    #[test]
    fn a_blaze_shoots_a_while_after_it_catches_fire() {
        let mut m = Mind::default();
        m.read(&data(meta::FLAGS, flag::CHARGED), 100);
        m.read(&data(meta::FLAGS, flag::CHARGED | flag::ON_FIRE), 140);
        m.read(&data(meta::FLAGS, 0), 179);
        assert_eq!(m.next_shots("blaze"), Some((181, 193)));
    }
}
