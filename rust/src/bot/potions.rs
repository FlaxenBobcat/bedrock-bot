//! What we eat, drink and throw in a duel to the death.

use super::Bot;
use super::bag::Slot;
use super::duel::Duel;
use super::entities::LONG_AGO;
use super::fight::{Foe, USE_SLOW};
use super::script::{Look, Step};
use super::senses::effect;
use super::walk::{feet_of, flat, heading};
use crate::proto::packets::Item;
use crate::proto::send::UseOn;
use crate::proto::{Vec3, pos, vec3};

/// Blocks per tick, thrown 20 degrees higher than we look.
const SPLASH_SPEED: f64 = 0.5;
const SPLASH_LIFT: f64 = 20.0;
const SPLASH_RADIUS: f64 = 4.0;

const TOTEM: &str = "totem_of_undying";
const BEST_APPLE: &str = "enchanted_golden_apple";

/// What a potion does, from its number.
fn does(number: u32) -> &'static str {
    match number {
        21 | 22 => "heal",
        23 | 24 => "harm",
        25..=27 => "poison",
        28..=30 => "regen",
        31..=33 => "strength",
        14..=16 => "speed",
        34 | 35 => "weakness",
        17 | 18 | 42 => "slowness",
        _ => "",
    }
}

fn effect_of(what: &str) -> i32 {
    match what {
        "speed" => effect::SPEED,
        "strength" => effect::STRENGTH,
        "slowness" => effect::SLOWNESS,
        "weakness" => effect::WEAKNESS,
        _ => effect::POISON,
    }
}

/// A splash potion about to go: looks first, and throws on the next tick.
#[derive(Clone, Copy, Debug)]
pub(super) struct Throw {
    slot: usize,
    look: Look,
    at: i64,
    target: Option<Vec3>,
}

impl Bot {
    /// Whether we have something that makes a fight a different one.
    pub(super) fn is_strong(&self) -> bool {
        self.bag.find(|n| n.ends_with("potion") || n == BEST_APPLE).is_some()
    }

    /// Where we carry a potion that does this. Of two that do the same, the one with the higher number is stronger or lasts longer.
    fn potion(&self, what: &str, splash: bool) -> Option<usize> {
        let kind = if splash { "splash_potion" } else { "potion" };
        let items = self.bag.items();
        let those = items.iter().enumerate().filter(|(_, i)| does(i.meta) == what && self.bag.name_of(i) == kind);
        those.max_by_key(|(slot, i)| (i.meta, std::cmp::Reverse(*slot))).map(|(slot, _)| slot)
    }

    /// Gets a slot into the hand, by way of the hotbar. Returns whether it's held.
    fn hold_potion(&self, slot: usize) -> bool {
        let to = [7, 8, 5, 4, 3, 2].into_iter().find(|&n| self.bag.item(Slot::Bag(n)).is_empty()).unwrap_or(8);
        self.bring_to_hand(slot, to, || "potion ready to use".into())
    }

    /// Keeps one of each thing we might want in a hurry in the hotbar. Returns whether it has started a move.
    pub(super) fn ready_kit(&self) -> bool {
        const ORDER: [&str; 12] = [
            TOTEM,
            "splash_potion heal",
            "splash_potion harm",
            "potion strength",
            BEST_APPLE,
            "golden_apple",
            "potion speed",
            "potion regen",
            "splash_potion poison",
            "splash_potion slowness",
            "splash_potion weakness",
            "potion heal",
        ];
        const PLACES: [usize; 7] = [2, 3, 4, 5, 7, 8, 1];
        let rank = |item: &Item| {
            let name = self.bag.name_of(item);
            ORDER
                .iter()
                .position(|o| *o == name || o.strip_prefix(name).and_then(|o| o.strip_prefix(' ')).is_some_and(|what| what == does(item.meta)))
        };
        let ranks: Vec<Option<usize>> = self.bag.items().iter().map(rank).collect();
        let carried: Vec<usize> = (0..ORDER.len()).filter(|r| ranks.contains(&Some(*r))).take(PLACES.len()).collect();
        for r in &carried {
            if ranks[..9].contains(&Some(*r)) {
                continue;
            }
            let Some(from) = ranks.iter().position(|x| *x == Some(*r)) else { continue };
            // A place with nothing we want in it, or something we have in another one already.
            let is_spare = |n: &usize| ranks[*n].is_none_or(|there| !carried.contains(&there) || ranks[..*n].contains(&Some(there)));
            if let Some(to) = PLACES.into_iter().find(is_spare) {
                return self.move_item(Slot::Bag(from), Slot::Bag(to), format!("{} ready to use", ORDER[*r]));
            }
        }
        false
    }

    /// Whatever our health and our potions ask for, if this is the moment for it.
    pub(super) fn see_to_health(&self, duel: &Duel, foe: Foe) -> Option<Step> {
        let is_throwing = self.survival.throwing.get().is_some();
        // Against several the apple comes before anything to drink.
        let first = if duel.has_several() {
            self.prepare(duel).or_else(|| if is_throwing { None } else { self.duel_meal(duel, foe, foe.far) })
        } else {
            None
        };
        first.or_else(|| self.use_potion(duel, foe)).or_else(|| self.duel_meal(duel, foe, foe.far))
    }

    /// A golden apple in the middle of a duel, when they're far enough off.
    fn duel_meal(&self, duel: &Duel, foe: Foe, far: f64) -> Option<Step> {
        let (survival, tick, s) = (&self.survival, self.tick.get(), duel.tactics());
        let (health, extra) = (self.health.get(), self.absorption.get());
        let is_eating = survival.is_eating();
        let has_best = || self.bag.has(BEST_APPLE).is_some();
        // The enchanted one first of all, ordinary ones only once we need them. With several on us there's never any room,
        // so then it's worth being hit for.
        let is_time = health <= s.eat_at && far >= s.eat_gap
            || far >= s.first_bite && extra <= 0.0 && has_best()
            || duel.has_several() && (health + extra <= s.brave && has_best() || health + extra <= s.brave_plain);
        if !is_eating && !is_time || tick < survival.next_rescue.get() || !is_eating && self.bag.healing_food().is_none() {
            return None;
        }
        survival.fight.lower_bow();
        let step = self.eat(None, true)?;
        let me = self.position.get();
        Some(Step { push: self.safe_push(me.x - foe.at.x, me.z - foe.at.z), look: Some(self.face(foe.chest())), slow: USE_SLOW, ..step })
    }

    /// Before several of them get at us: keeps away, drinking whenever there's room, until we're ready or what they've
    /// drunk has worn off.
    fn prepare(&self, duel: &Duel) -> Option<Step> {
        let (tick, s) = (self.tick.get(), duel.tactics());
        if s.prep == 0 && s.outrun == 0 || duel.is_prepared.get() {
            return None;
        }
        let foes = self.rivals(duel);
        let near = *foes.first()?;
        let began = duel.began.get().unwrap_or(tick);
        duel.began.set(Some(began));
        let has_apple = self.absorption.get() <= 0.0 && self.bag.has(BEST_APPLE).is_some();
        let wanted: Vec<(&str, usize)> =
            ["speed", "strength"].into_iter().filter(|k| !self.has_effect(effect_of(k))).filter_map(|k| Some((k, self.potion(k, false)?))).collect();
        let is_boosted = |f: &Foe| self.is_under(f.id, effect::REGENERATION) || s.outrun_all && self.is_under(f.id, effect::STRENGTH);
        let waits = tick - began < s.outrun && (tick - began < 200 || foes.iter().any(is_boosted));
        let drinks = tick - began < s.prep && (!wanted.is_empty() || has_apple);
        let meal = self.survival.eating.borrow().clone();
        if let Some(meal) = meal {
            return if !meal.is_drink {
                self.duel_meal(duel, near, near.far)
            } else if tick <= meal.until() + 5 {
                self.drink_on(near)
            } else {
                None
            };
        }
        if !waits && !drinks {
            duel.is_prepared.set(true);
            return None;
        }
        if near.far >= s.prep_gap {
            // Speed at once. The rest only when the running is over, so that it lasts through the fight.
            if let Some(&(_, slot)) = wanted.iter().find(|w| !waits || drinks || w.0 == "speed") {
                return self.drink(slot, near);
            }
            if has_apple
                && !waits
                && let Some(bite) = self.duel_meal(duel, near, f64::INFINITY)
            {
                return Some(bite);
            }
        }
        let (x, z) = self.way_out(duel, &foes)?;
        self.survival.fight.lower_bow();
        let me = self.position.get();
        Some(Step { push: Some((x, z)), sprint: true, ..Step::look(self.face(vec3(me.x + x * 4.0, me.y, me.z + z * 4.0))) })
    }

    /// The direction that keeps us furthest from all of them without running into a wall or a corner.
    fn way_out(&self, duel: &Duel, foes: &[Foe]) -> Option<(f64, f64)> {
        let me = self.position.get();
        let y = feet_of(me).y;
        let is_wall = |x: f64, z: f64| (0..2).any(|up| self.is_solid(pos(x.floor() as i32, y + up, z.floor() as i32)));
        let last = duel.way_out.get();
        let ways =
            (0..24).map(|i| (f64::from(i) * std::f64::consts::TAU / 24.0).sin_cos()).map(|(z, x)| (x, z)).filter(|d| self.is_safe_way(d.0, d.1));
        let scored = ways.filter_map(|(x, z)| {
            let room = (1..=12).take_while(|&t| !is_wall(me.x + x * f64::from(t), me.z + z * f64::from(t))).count();
            if room < 2 {
                return None;
            }
            // How near they'd get to us along the way, them coming straight at us just as fast.
            let gap = |t: usize, f: &Foe| (me.x + x * t as f64 - f.at.x).hypot(me.z + z * t as f64 - f.at.z) - t as f64 * 0.6;
            let least = (1..=room.min(8)).flat_map(|t| foes.iter().map(move |f| gap(t, f))).fold(10.0, f64::min);
            let keeps_on = last.map_or(0.0, |l| x * l.0 + z * l.1);
            Some(((x, z), least + room as f64 * 0.5 + keeps_on))
        });
        let best = scored.max_by(|a, b| a.1.total_cmp(&b.1)).map(|b| b.0);
        duel.way_out.set(best);
        best
    }

    fn use_potion(&self, duel: &Duel, foe: Foe) -> Option<Step> {
        let (tick, s) = (self.tick.get(), duel.tactics());
        if self.survival.throwing.get().is_some() {
            return self.throw();
        }
        if self.survival.is_eating() {
            return None;
        }
        let health = self.health.get();
        if health + self.absorption.get() <= s.heal_at
            && health <= 14.0
            && let Some(slot) = self.potion("heal", true)
        {
            // At our own feet.
            return self.toss(slot, Look { pitch: 89.0, ..self.face(foe.chest()) }, None);
        }
        // Harm only for the one we're after, and only when it can finish them: whatever is done to someone with apples
        // left, they heal.
        let (mut mark, mut holds_harm) = (foe, false);
        if s.harm_at > 0.0 && duel.has_several() {
            let foes = self.rivals(duel);
            let weakest = foes.iter().min_by(|a, b| a.left.total_cmp(&b.left))?;
            let last = foes.iter().find(|f| Some(f.id) == duel.mark.get());
            let chosen = last.filter(|m| m.left <= s.harm_at || weakest.left >= m.left - 4.0).unwrap_or(weakest);
            duel.mark.set(Some(chosen.id));
            holds_harm = chosen.left > s.harm_at;
            if !holds_harm && chosen.far <= s.harm_max {
                mark = *chosen;
            }
        }
        // Not so close that we'd get a good part of it ourselves.
        let is_in_range = mark.far >= 3.5 && mark.far <= s.harm_max.max(s.curse_max);
        if is_in_range && self.can_see(mark.at) && self.is_clear_splash(mark.at) && self.is_clear_shot(mark.at) {
            let last = |what: &str| duel.thrown.borrow().get(what).copied().unwrap_or(LONG_AGO);
            let curses = mark.far <= s.curse_max;
            let is_weak_first = s.curse_first && curses && !self.is_under(mark.id, effect::WEAKNESS) && self.potion("weakness", true).is_some();
            let harm = !holds_harm && !is_weak_first && mark.far <= s.harm_max && tick - last("harm") >= 12;
            let is_new = |what: &str| curses && !self.is_under(mark.id, effect_of(what)) && tick - last(what) >= 40;
            let choice = harm.then_some("harm").into_iter().chain(["slowness", "weakness", "poison"].into_iter().filter(|w| is_new(w)));
            if let Some((what, slot)) = choice.filter_map(|w| Some((w, self.potion(w, true)?))).next() {
                if slot < 9 {
                    duel.thrown.borrow_mut().insert(what, tick);
                }
                return self.toss(slot, self.aim_splash(&mark), Some(mark.at));
            }
        }
        // Drinking takes 32 ticks, so only with room to spare.
        if foe.far >= s.buff_gap && foe.using.is_none() {
            let next = ["strength", "speed"].into_iter().filter(|k| !self.has_effect(effect_of(k))).find_map(|k| self.potion(k, false));
            if let Some(slot) = next {
                return self.drink(slot, foe);
            }
        }
        if health <= s.regen_at && foe.far >= s.eat_gap {
            let regen = if self.has_effect(effect::REGENERATION) { None } else { self.potion("regen", false) };
            return self.drink(regen.or_else(|| self.potion("heal", false))?, foe);
        }
        None
    }

    fn drink(&self, slot: usize, foe: Foe) -> Option<Step> {
        self.survival.fight.lower_bow();
        if !self.hold_potion(slot) {
            return None;
        }
        self.begin_drink(slot);
        Some(Step { using: true, slow: USE_SLOW, ..Step::look(self.face(foe.chest())) })
    }

    fn drink_on(&self, foe: Foe) -> Option<Step> {
        let step = self.eat(None, true)?;
        Some(Step { slow: USE_SLOW, look: Some(self.face(foe.chest())), ..step })
    }

    // ---- Splash potions ----

    fn toss(&self, slot: usize, look: Look, target: Option<Vec3>) -> Option<Step> {
        self.survival.fight.lower_bow();
        if !self.hold_potion(slot) {
            return None;
        }
        self.survival.throwing.set(Some(Throw { slot, look, at: self.tick.get() + 1, target }));
        Some(Step::look(look))
    }

    fn throw(&self) -> Option<Step> {
        let t = self.survival.throwing.get()?;
        if self.tick.get() >= t.at {
            self.survival.throwing.set(None);
            let item = self.bag.item(Slot::Bag(t.slot));
            let is_safe = t.target.is_none_or(|at| self.is_clear_splash(at));
            if is_safe && self.bag.held.get() == t.slot && self.bag.name_of(&item) == "splash_potion" {
                self.log(format!("Throwing potion {}", item.meta));
                self.use_held(UseOn::Air);
                self.used(format!("splash {}", item.meta));
            }
        }
        Some(Step::look(t.look))
    }

    /// Whether nobody friendly is where a splash would reach them. It can burst anywhere on the way, and friends can run
    /// towards it while it flies.
    fn is_clear_splash(&self, at: Vec3) -> bool {
        let me = self.position.get();
        let (dx, dz) = (at.x - me.x, at.z - me.z);
        let far = dx.hypot(dz).max(1e-9);
        !self.bystanders().iter().any(|p| {
            let along = (((p.x - me.x) * dx + (p.z - me.z) * dz) / far / far).clamp(0.0, 1.0);
            (p.x - me.x - dx * along).hypot(p.z - me.z - dz * along) < SPLASH_RADIUS + 1.5 + far / SPLASH_SPEED * 0.35
        })
    }

    /// Tries a fan of angles, and takes the one that lands nearest their chest.
    fn aim_splash(&self, foe: &Foe) -> Look {
        let (me, m) = (self.position.get(), self.survival.fight.motion_of(foe.id));
        let there = |t: i32| {
            let t = f64::from(t + 2);
            vec3(foe.at.x + m.0 * t, foe.at.y, foe.at.z + m.1 * t)
        };
        let (mut least, mut angle, mut ticks) = (f64::INFINITY, 0.0, 1);
        for up in (-30..=60).step_by(3).map(f64::from) {
            let (sin, cos) = up.to_radians().sin_cos();
            let (mut x, mut y, mut vx, mut vy) = (0.0, 0.0, cos * SPLASH_SPEED, sin * SPLASH_SPEED);
            for t in 1..50 {
                x += vx;
                y += vy;
                vx *= 0.99;
                vy = vy * 0.99 - 0.05;
                let miss = (flat(there(t), me) - x).hypot(foe.at.y + 0.7 - me.y - y);
                if miss < least {
                    (least, angle, ticks) = (miss, up, t);
                }
            }
        }
        let at = there(ticks);
        Look { yaw: heading(at.x - me.x, at.z - me.z), pitch: SPLASH_LIFT - angle }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn potions_are_told_from_their_number() {
        assert_eq!((does(22), does(42), does(7)), ("heal", "slowness", ""));
        assert!((14..=35).filter(|&n| n != 19 && n != 20).all(|n| !does(n).is_empty()));
    }
}
