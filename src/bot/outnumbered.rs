//! One against several.
//!
//! We can only be hurt twice a second however many there are, but can hit each of them twice a second. So: few angles to
//! cover, the shield up, and swinging at all of them in the moments it has to be down.

use std::rc::Rc;

use super::Bot;
use super::duel::Duel;
use super::fight::{Foe, SKILLED_REACH, SNEAK_SLOW, behind_shield};
use super::script::{Look, Step};
use super::tactics::Tactics;
use crate::proto::vec3;

/// How things stand in this tick.
struct Scene<'a> {
    duel: &'a Duel,
    s: &'a Tactics,
    tick: i64,
    /// Nearest first, and those of them in reach.
    foes: &'a [Foe],
    close: Vec<Foe>,
    /// Towards the middle of whoever can get at us.
    towards: (f64, f64),
    look: Look,
    has_shield: bool,
    /// Staying behind the shield until we've healed.
    is_hiding: bool,
    /// They all just stand there, and few enough are left for us to start it.
    is_stale: bool,
}

impl Scene<'_> {
    /// Has just swung, so can't block yet, and nobody else is about to hit us.
    fn is_spent(&self, f: &Foe, hurt: i64) -> bool {
        let is_safe = || {
            self.s.punish_safe == 0
                || hurt <= 8
                || self.foes.iter().all(|g| g.id == f.id || g.far >= 4.0 || g.has_swung_within(self.s.punish_safe, self.tick))
        };
        self.s.punish > 0 && f.has_swung_within(self.s.punish, self.tick) && is_safe()
    }

    fn near(&self) -> &Foe {
        &self.foes[0]
    }
}

impl Bot {
    pub(super) fn outnumbered(self: &Rc<Self>, duel: &Duel, foes: &[Foe]) -> Step {
        let (fight, tick, tactics) = (&self.survival.fight, self.tick.get(), duel.tactics());
        let s = &*tactics;
        self.survival.eating.take();
        // Up on a pillar or away over a bridge, if we've been told to.
        if let Some(step) = self.move_step() {
            fight.lower_bow();
            return step;
        }
        if let Some(step) = self.volley(duel, foes, s) {
            return step;
        }
        fight.lower_bow();
        self.ready_weapon();
        let me = self.position.get();
        // The middle of whoever can get at us: the closer, the more it counts.
        let (x, z) = foes.iter().fold((0.0, 0.0), |(x, z), f| {
            let weight = f.far.max(0.6).powi(-3) / f.far.max(1e-9);
            (x + (f.at.x - me.x) * weight, z + (f.at.z - me.z) * weight)
        });
        let len = x.hypot(z).max(1e-9);
        let near = foes[0];
        if near.far > 4.5 {
            duel.waiting.set(None);
        } else if duel.waiting.get().is_none() {
            duel.waiting.set(Some(tick));
        }
        let has_shield = self.bag.has_shield();
        let is_hiding = self.is_hiding(duel, s, has_shield);
        let has_waited = |ticks: i64| duel.waiting.get().is_some_and(|w| tick - w > ticks) && tick - fight.last_attack.get() > ticks;
        let scene = Scene {
            duel,
            s,
            tick,
            foes,
            close: foes.iter().filter(|f| f.far <= SKILLED_REACH).copied().collect(),
            towards: (x, z),
            look: self.face(vec3(me.x + x / len * 4.0, me.y - 0.5, me.z + z / len * 4.0)),
            has_shield,
            is_hiding,
            is_stale: s.step_in > 0 && self.rivals(duel).len() <= s.crowd && !is_hiding && has_waited(s.step_in) && !self.was_hurt(s.step_in),
        };
        // Nobody has got at us for a while: starts it, when as many are in reach as we can expect.
        let is_late = !is_hiding && !scene.close.is_empty() && scene.close.len() <= s.open_most && has_waited(s.wait_out);
        if is_late {
            duel.burst_until.set(tick + s.burst);
        }
        match self.swing_at_one(&scene, is_late) {
            Some(look) => self.hold_ground(&scene, look, true),
            None => {
                self.hold_ready(Some(duel));
                self.hold_ground(&scene, scene.look, false)
            }
        }
    }

    /// Nobody near yet: an arrow for one of them. It hurts, or they slow down behind their shield and don't all arrive
    /// together.
    fn volley(&self, duel: &Duel, foes: &[Foe], s: &Tactics) -> Option<Step> {
        let fight = &self.survival.fight;
        let is_drawing = fight.drawing_since().is_some();
        if s.volley == 0.0 || foes[0].far <= if is_drawing { s.volley_keep } else { s.volley } {
            return None;
        }
        let open = || foes.iter().filter(|f| !f.blocking);
        let chosen = foes.iter().find(|f| fight.is_drawing_at(f.id)).or_else(|| if s.volley_far { open().next_back() } else { open().next() });
        let target = chosen.unwrap_or(&foes[0]);
        fight.watch(target, self.tick.get());
        self.shoot(target, Some(duel), false)
    }

    /// Below some health: stays behind the shield until we've healed, or for so long without healing.
    fn is_hiding(&self, duel: &Duel, s: &Tactics, has_shield: bool) -> bool {
        let (tick, left) = (self.tick.get(), self.health.get() + self.absorption.get());
        let mut hide = duel.hide.get();
        if left <= s.hide_at && has_shield {
            hide = hide.or(Some((tick, left)));
        } else if left >= s.show_at {
            hide = None;
        }
        hide = match hide {
            Some((_, best)) if left > best => Some((tick, left)),
            Some((since, _)) if tick - since > s.hide_for => None,
            other => other,
        };
        duel.hide.set(hide);
        hide.is_some()
    }

    /// Strikes one of those in reach if this is the moment. Returns which way that makes us look.
    fn swing_at_one(&self, scene: &Scene, is_late: bool) -> Option<Look> {
        let Scene { duel, s, tick, foes, close, .. } = scene;
        let fight = &self.survival.fight;
        // A block protects us from nobody else, but being hurt does, for ten ticks: that's the time to swing.
        let (after, hurt) = (tick - self.senses.blocked.get(), tick - self.senses.hurt.get());
        let is_few = close.len() <= s.open_most;
        let is_open = !scene.has_shield
            || hurt <= s.open_hurt
            || !scene.is_hiding && is_few && (s.open_for > 0 && after <= s.open_for || *tick < duel.burst_until.get());
        // Being hurt throws us up in the air: hitting on the way down does half as much again, and nobody can hurt us yet.
        let is_rising = self.is_climbing(s) || s.fall_hit > 0 && hurt <= s.fall_hit && !self.on_ground() && !self.is_falling();
        let can_axe = |f: &Foe| s.axe && (self.axe_for(duel, f).is_some() || s.axe_press && self.is_broken(f));
        let has_chance = close
            .iter()
            .any(|f| f.can_be_hurt(*tick) && (scene.is_spent(f, hurt) || s.backstab && f.turned || !scene.is_hiding && is_few && can_axe(f)));
        if close.is_empty()
            || is_rising
            || !(is_open || is_late || scene.is_stale || has_chance)
            || self.is_too_risky(s, foes)
            || close.len() == 1 && self.is_baiting(duel, &close[0])
            || tick - fight.last_attack.get() < s.swing_gap
        {
            return None;
        }
        let near = scene.near().id;
        let is_worth_it = |f: &&Foe| {
            !s.skip_shield
                || !f.blocking
                || scene.is_spent(f, hurt)
                || s.backstab && f.turned
                || scene.is_stale
                || s.axe && (self.axe_for(duel, f).is_some() || self.is_broken(f))
                || f.id == near && after <= s.riposte
        };
        let rank = |f: &Foe| f.left + if f.blocking { 100.0 } else { 0.0 } - if s.backstab && f.turned { 50.0 } else { 0.0 };
        let ready = close.iter().filter(|f| f.can_be_hurt(*tick) && self.can_see(f.at)).filter(is_worth_it);
        let target = ready.min_by(|a, b| rank(a).total_cmp(&rank(b)))?;
        self.attack(target, Some(duel));
        Some(self.face(target.chest()))
    }

    /// Where to stand while they're around us.
    fn hold_ground(&self, scene: &Scene, look: Look, swung: bool) -> Step {
        let Scene { s, tick, foes, has_shield, is_hiding, .. } = *scene;
        let (me, near) = (self.position.get(), scene.near());
        let away = (-scene.towards.0, -scene.towards.1);
        let turned_round = || self.face(vec3(me.x + away.0, me.y, me.z + away.1));
        // The shield is no use for 11 ticks after a swing and takes 6 to rise: gives ground at full speed first.
        let is_backing_off = s.back_off > 0 && !is_hiding && tick - self.survival.fight.last_attack.get() < s.back_off && near.far < s.back_from;
        if is_backing_off && !self.was_hurt(3) && self.is_safe_way(away.0, away.1) {
            let runs = s.back_run && !swung;
            return Step { push: Some(away), sprint: runs, ..Step::look(if runs { turned_round() } else { look }) };
        }
        // In the open: gives ground so that they come one after another.
        if s.string_out > 0 && foes.iter().filter(|f| f.far < 5.0).count() > s.string_out && self.is_safe_way(away.0, away.1) {
            return Step { push: Some(away), sprint: true, ..Step::look(turned_round()) };
        }
        let guarded = |push| if has_shield { behind_shield(look, push) } else { Step { push, ..Step::look(look) } };
        let to = |f: &Foe| {
            let far = f.far.max(1e-9);
            ((f.at.x - me.x) / far, (f.at.z - me.z) / far)
        };
        // They're coming from two sides: backs off so that both are in front of us again.
        if s.front > 0.0
            && let Some(second) = foes.get(1).filter(|f| f.far < 6.0)
        {
            let (a, b) = (to(near), to(second));
            let (x, z) = (-(a.0 + b.0), -(a.1 + b.1));
            if a.0 * b.0 + a.1 * b.1 < s.front.to_radians().cos() && self.is_safe_way(x, z) {
                return guarded(Some((x, z)));
            }
        }
        // One facing someone else is open from here: goes and hits them. But not while another one has us in front of them,
        // as going in shows them our back.
        let is_prey = |f: &&Foe| f.turned && f.far < 7.0 && !foes.iter().any(|g| g.id != f.id && !g.turned && g.far < 6.0);
        let prey = foes.iter().find(|f| s.backstab && !is_hiding && is_prey(f));
        let (goal, keep) = (prey.unwrap_or(near), if prey.is_some() || scene.is_stale { 2.4 } else { s.hold });
        let push = (goal.far - keep).clamp(-1.0, 1.0);
        let len = (goal.at.x - me.x).hypot(goal.at.z - me.z).max(1e-9);
        let mut way = ((goal.at.x - me.x) / len * push, (goal.at.z - me.z) / len * push);
        // Round the nearest, away from the side the next one is on, until they're in line.
        if s.line_up > 0.0
            && prey.is_none()
            && let Some(next) = foes[1..].iter().find(|f| f.far < 9.0)
        {
            let (x, z) = ((near.at.x - me.x) / len, (near.at.z - me.z) / len);
            let side = (x * (next.at.z - me.z) - z * (next.at.x - me.x)).clamp(-1.0, 1.0) * s.line_up;
            let round = (way.0 + z * side, way.1 - x * side);
            if self.is_safe_way(round.0, round.1) {
                way = round;
            }
        }
        let hops = s.jump_hit && !has_shield && near.far < 3.6 || has_shield && near.far < s.hop2 && !self.has_low_ceiling();
        let sneak = has_shield && near.far < 6.0;
        Step {
            jump: hops && self.on_ground(),
            sneak,
            slow: if sneak { SNEAK_SLOW } else { 1.0 },
            sprint: near.far > 6.0,
            push: self.safe_push(way.0, way.1),
            ..Step::look(look)
        }
    }
}
