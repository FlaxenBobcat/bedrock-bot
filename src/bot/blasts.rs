//! Blowing people up with end crystals in a duel to the death. For TNT carts, see `carts`.
//!
//! What a real server does, as measured: the nearer to a blast, the more it hurts, and good armour only halves the big
//! ones, so a crystal in the open takes all of someone's health from five blocks away. But the block it stands on shields
//! whatever is below its top, which leaves two fifths for someone standing on the ground next to it, and all of it for
//! someone in the middle of a jump. A raised shield stops a blast from any side, once it has been up for six ticks. Each
//! swing opens it for eleven, and that goes for us too when we hit a crystal.

use std::cell::{Cell, RefCell};

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{Slot, armour_of, enchantment};
use super::duel::Duel;
use super::entities::LONG_AGO;
use super::fight::{Foe, behind_shield};
use super::script::{Look, Step};
use super::walk::flat;
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::proto::packets::Item;
use crate::proto::{Pos, Vec3, pos, vec3};

/// Blocks a blast reaches.
const CRYSTAL_RADIUS: f64 = 12.0;

/// How far we can put things down, from the eyes, and how far we can hit, to the nearest point of what we hit.
const BUILD_REACH: f64 = 5.0;
const HIT_REACH: f64 = 3.0;
/// A crystal is as wide and as high as this.
const CRYSTAL_SIZE: f64 = 2.0;

/// Ticks between blasts: whoever has just been hurt can't be hurt again before that.
const REST: i64 = 10;
/// A crystal we've put down shows up within so many ticks, or not at all. Then that place is no good for a while.
const SHOWS_UP: i64 = 8;
const NO_GOOD: i64 = 60;

/// Ticks until a raised shield stops anything.
const SHIELD_UP: i64 = 5;

/// Health that a blast has to cost them, less what it costs us. There are better and worse moments, so we ask for less
/// and less while we wait.
const WORTH_FIRST: f64 = 14.0;
const WORTH_LEAST: f64 = 3.0;
const PATIENCE: f64 = 40.0;
/// What a totem counts for, on top of the health that's gone with it.
const TOTEM_WORTH: f64 = 10.0;
/// Having to put obsidian down first costs time.
const BUILDING: f64 = 3.0;

/// Whoever has shown a crystal within so many ticks may have the next one ready.
const ARMED: i64 = 200;
/// How far from them we wait behind the shield: near enough to reach the crystals around them.
const STAND_OFF: f64 = 3.0;

pub(super) const TOTEM: &str = "totem_of_undying";

/// What someone wears.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Armour {
    points: f64,
    toughness: f64,
    /// Levels of protection against blasts.
    levels: f64,
}

impl Armour {
    pub fn of<'a>(worn: impl Iterator<Item = (&'static str, &'a Item)>) -> Armour {
        const PROTECTION: i64 = 0;
        const BLAST_PROTECTION: i64 = 3;
        let mut all = Armour::default();
        for (name, item) in worn {
            // (The fraction of the points is the toughness.)
            let points = armour_of(name).map_or(0.0, |a| a.1);
            all.points += points.floor();
            all.toughness += points.fract() * 10.0;
            all.levels += f64::from(enchantment(item, PROTECTION) + 2 * enchantment(item, BLAST_PROTECTION));
        }
        all
    }

    pub fn points(self) -> f64 {
        self.points
    }

    /// What gets through of a blow.
    fn after(self, harm: f64) -> f64 {
        let stops = (self.points - harm / (2.0 + self.toughness / 4.0)).clamp(self.points * 0.2, 20.0);
        harm * (1.0 - stops / 25.0) * (1.0 - self.levels.min(20.0) / 25.0)
    }
}

pub(super) struct Blasts {
    /// The last crystal we've put down: what it's on, and when.
    put: Cell<Option<(Pos, i64)>>,
    /// Places where nothing came of it, and until when we leave them alone.
    bad: RefCell<FxHashMap<Pos, i64>>,
    /// The tick we last set one off, and since when one has been standing ready.
    lit: Cell<i64>,
    ready: Cell<Option<i64>>,
    /// The tick from which we may put down the next thing.
    next: Cell<i64>,
    /// Where they were, and when.
    seen: Cell<Option<(i64, Vec3)>>,
    /// When they last had a crystal in their hand.
    armed: Cell<i64>,
}

impl Default for Blasts {
    fn default() -> Self {
        Blasts {
            put: Cell::default(),
            bad: RefCell::default(),
            lit: Cell::new(LONG_AGO),
            ready: Cell::default(),
            next: Cell::new(LONG_AGO),
            seen: Cell::default(),
            armed: Cell::new(LONG_AGO),
        }
    }
}

impl Blasts {
    /// They've had a crystal in their hand lately.
    pub(super) fn are_expected(&self, tick: i64) -> bool {
        tick - self.armed.get() <= ARMED
    }
}

/// Somewhere to put a crystal, or first the obsidian for one.
#[derive(Clone, Copy, Debug)]
struct Spot {
    on: Pos,
    is_base: bool,
    worth: f64,
}

/// What a blast does to someone in the open, before armour. `far`: from its middle to their feet.
fn harm(far: f64, exposed: f64, radius: f64) -> f64 {
    let force = (1.0 - far / radius).max(0.0) * exposed;
    if force <= 0.0 { 0.0 } else { (force * force + force) / 2.0 * 7.0 * radius + 1.0 }
}

/// The share of someone's body that a blast reaches, reckoned as the game does: how many of 45 points on it have nothing
/// solid between them and its middle. What it stands on is solid, whether it's there yet or not.
fn exposure(world: &World, blast: Vec3, feet: Vec3) -> f64 {
    let base = [blast.x, blast.y - 0.5, blast.z].map(|v| v.floor() as i32);
    let is_clear = |to: Vec3| {
        let (dx, dy, dz) = (blast.x - to.x, blast.y - to.y, blast.z - to.z);
        let steps = ((dx * dx + dy * dy + dz * dz).sqrt() * 5.0).ceil();
        (0..steps as i32).all(|i| {
            let t = f64::from(i) / steps;
            let at = |a: f64, d: f64| (a + d * t).floor() as i32;
            let cell = [at(to.x, dx), at(to.y, dy), at(to.z, dz)];
            cell != base && !world.kind(cell[0], cell[1], cell[2]).is_some_and(|k| k.bulk)
        })
    };
    let mut open = 0;
    for x in [-0.273, 0.0, 0.273] {
        for z in [-0.273, 0.0, 0.273] {
            open += [0.01, 0.391, 0.783, 1.174, 1.565].iter().filter(|&&up| is_clear(vec3(feet.x + x, feet.y + up, feet.z + z))).count();
        }
    }
    open as f64 / 45.0
}

fn apart(a: Vec3, b: Vec3) -> f64 {
    super::walk::distance(a, b)
}

/// Where a crystal stands on a block.
fn on_top(p: Pos) -> Vec3 {
    vec3(f64::from(p.x) + 0.5, f64::from(p.y) + 1.0, f64::from(p.z) + 0.5)
}

impl Bot {
    pub(super) fn our_armour(&self) -> Armour {
        let worn: Vec<Item> = (0..4).map(|i| self.bag.item(Slot::Armour(i))).collect();
        Armour::of(worn.iter().map(|i| (self.bag.name_of(i), i)))
    }

    /// Whether their shield would stop a blow or a blast now. A swing lowers it for six ticks, and we see that.
    pub(super) fn is_shielded(&self, foe: &Foe) -> bool {
        let tick = self.tick.get();
        self.senses.other(foe.id).is_some_and(|o| o.blocking && tick - o.raised >= SHIELD_UP) && !self.is_broken(foe)
    }

    /// Whether a totem would save us now.
    fn is_saved(&self) -> bool {
        self.bag.name_in(Slot::Offhand) == TOTEM || self.bag.has(TOTEM).is_some_and(|slot| slot < 9)
    }

    /// What losing so much health is to us. Nothing is worth dying for.
    pub(super) fn price(&self, ours: f64) -> f64 {
        let left = self.health.get() + self.absorption.get();
        match ours >= left - 1.0 {
            true if self.is_saved() => left + TOTEM_WORTH,
            true => f64::INFINITY,
            false => ours,
        }
    }

    /// Where our feet are, or will be once we've come down.
    pub(super) fn landed(&self) -> Vec3 {
        let me = self.position.get();
        let feet = vec3(me.x, me.y - EYE, me.z);
        let (x, y, z) = (feet.x.floor() as i32, (feet.y + 0.01).floor() as i32, feet.z.floor() as i32);
        let ground = (1..4).map(|down| y - down).find(|&y| self.is_solid(pos(x, y, z)));
        ground.map_or(feet, |y| vec3(feet.x, feet.y.min(f64::from(y) + 1.0), feet.z))
    }

    /// What a blast there does to us, in health, with our feet there.
    pub(super) fn costs_us(&self, feet: Vec3, blast: Vec3, radius: f64, armour: Armour) -> f64 {
        armour.after(harm(apart(blast, feet), exposure(&self.world.borrow(), blast, feet), radius))
    }

    /// And to them, with their feet there and no shield.
    pub(super) fn costs_them(&self, foe: &Foe, feet: Vec3, blast: Vec3, radius: f64) -> f64 {
        let armour = self.senses.other(foe.id).map(|o| o.armour).unwrap_or_default();
        let harm = armour.after(harm(apart(blast, feet), exposure(&self.world.borrow(), blast, feet), radius));
        if harm >= foe.left { foe.left + TOTEM_WORTH } else { harm }
    }

    /// Fights with crystals: puts one down or sets one off, if this is the tick for it. The rest of the fight goes on as
    /// usual meanwhile. Returns where to look.
    pub(super) fn mind_crystals(&self, blasts: &Blasts, foe: &Foe) -> Option<Look> {
        let (tick, me, armour) = (self.tick.get(), self.position.get(), self.our_armour());
        let (feet, landed) = (vec3(me.x, me.y - EYE, me.z), self.landed());
        // Where they'll be by the time it goes off.
        let last = blasts.seen.replace(Some((tick, foe.at))).filter(|s| tick - s.0 == 1).map_or(foe.at, |s| s.1);
        let soon = vec3(2.0 * foe.at.x - last.x, 2.0 * foe.at.y - last.y, 2.0 * foe.at.z - last.z);
        let standing: Vec<(u64, Vec3, i64)> =
            self.entities.borrow().iter().filter(|(_, e)| e.kind == "ender_crystal").map(|(&id, e)| (id, e.pos, e.born)).collect();
        if let Some((on, at)) = blasts.put.get() {
            if standing.iter().any(|c| flat(c.1, on_top(on)) < 0.6 && c.2 >= at) {
                blasts.put.set(None);
            } else if tick - at >= SHOWS_UP {
                blasts.bad.borrow_mut().insert(on, tick + NO_GOOD);
                blasts.put.set(None);
            }
        }
        // To the nearest point of it.
        let reach = |c: Vec3| {
            let off = |a: f64, b: f64| ((a - b).abs() - CRYSTAL_SIZE / 2.0).max(0.0);
            let up = (c.y - me.y).max(me.y - c.y - CRYSTAL_SIZE).max(0.0);
            (off(c.x, me.x).powi(2) + off(c.z, me.z).powi(2) + up * up).sqrt()
        };
        let weigh = |c: &(u64, Vec3, i64)| {
            let theirs = self.costs_them(foe, soon, c.1, CRYSTAL_RADIUS);
            (*c, self.costs_us(feet, c.1, CRYSTAL_RADIUS, armour), theirs, self.promise(foe, c.1, self.costs_us(landed, c.1, CRYSTAL_RADIUS, armour)))
        };
        let near: Vec<_> = standing.iter().filter(|c| reach(c.1) <= HIT_REACH).map(weigh).collect();
        if near.is_empty() {
            blasts.ready.set(None);
        } else if tick - blasts.lit.get() >= REST && !self.is_shielded(foe) {
            let since = blasts.ready.get().unwrap_or(tick);
            blasts.ready.set(Some(since));
            let asks = (WORTH_FIRST - (tick - since) as f64 * (WORTH_FIRST - WORTH_LEAST) / PATIENCE).max(WORTH_LEAST);
            let worth = |c: &(_, f64, f64, _)| c.2 - self.price(c.1);
            if let Some(best) = near.iter().max_by(|a, b| worth(a).total_cmp(&worth(b))).filter(|b| worth(b) >= asks) {
                let c = best.0;
                blasts.lit.set(tick);
                blasts.ready.set(None);
                self.strike(c.0);
                self.used("blast");
                return Some(self.face(c.1));
            }
        }
        // One that may come in useful still stands.
        if near.iter().any(|c| c.3 > 0.0) || tick < blasts.next.get() || self.bag.has("end_crystal").is_none() || foe.far > BUILD_REACH {
            return None;
        }
        let spot = self.crystal_spot(blasts, foe, armour, &standing)?;
        let what = if spot.is_base { "end_crystal" } else { "obsidian" };
        // (From the bag it takes a moment to get to the hotbar.)
        let slot = self.bag.has(what)?;
        if !self.bring_to_hand(slot, if spot.is_base { 6 } else { 5 }, || format!("{what} ready to use")) {
            return None;
        }
        self.click(spot.on, 1);
        self.used(what);
        blasts.next.set(tick + 2);
        if spot.is_base {
            blasts.put.set(Some((spot.on, tick)));
        }
        Some(self.face(on_top(spot.on)))
    }

    /// Behind a raised shield their crystals do nothing to us. So if they have any, it only comes down for blasts of our own,
    /// and for a blow when neither of us gets anywhere.
    pub(super) fn brace(&self, duel: &Duel, foe: &Foe) -> Option<Step> {
        let (tick, me, armed) = (self.tick.get(), self.position.get(), &duel.blasts.armed);
        if matches!(foe.held, "end_crystal" | "obsidian") {
            armed.set(tick);
        }
        if !duel.blasts.are_expected(tick) || !self.bag.has_shield() || self.is_restless(duel) {
            return None;
        }
        self.survival.fight.lower_bow();
        self.hold_ready(Some(duel));
        let (far, push) = (foe.far.max(0.1), ((foe.far - STAND_OFF) * 1.5).clamp(-1.0, 1.0));
        let (x, z) = ((foe.at.x - me.x) / far * push, (foe.at.z - me.z) / far * push);
        Some(behind_shield(self.face(foe.chest()), self.safe_push(x, z)))
    }

    /// What a crystal there promises once they're off the ground and we aren't, less what it costs us.
    fn promise(&self, foe: &Foe, blast: Vec3, ours: f64) -> f64 {
        let up = vec3(foe.at.x, foe.at.y.max(blast.y), foe.at.z);
        self.costs_them(foe, up, blast, CRYSTAL_RADIUS) - self.price(ours) - WORTH_LEAST
    }

    /// The best place in reach: something a crystal can stand on, or solid ground to put obsidian on.
    fn crystal_spot(&self, blasts: &Blasts, foe: &Foe, armour: Armour, standing: &[(u64, Vec3, i64)]) -> Option<Spot> {
        let (tick, eyes) = (self.tick.get(), self.position.get());
        let can_build = self.bag.has("obsidian").is_some();
        let bodies: Vec<Vec3> = [vec3(eyes.x, eyes.y - EYE, eyes.z)]
            .into_iter()
            .chain(self.players.borrow().iter().filter(|p| !p.gone).map(|p| vec3(p.pos.x, p.pos.y - EYE, p.pos.z)))
            .collect();
        let landed = self.landed();
        let c = pos(foe.at.x.floor() as i32, (foe.at.y + 0.1).floor() as i32, foe.at.z.floor() as i32);
        let mut spots: Vec<(Spot, Vec3)> = Vec::new();
        {
            let (world, bad) = (self.world.borrow(), blasts.bad.borrow());
            let is_free = |x, y, z| world.kind(x, y, z).is_some_and(|k| k.name == "air");
            for (x, y, z) in (-3..=3).flat_map(|x| (-3..=3).flat_map(move |z| (-3..=1).map(move |y| (c.x + x, c.y + y, c.z + z)))) {
                let Some(k) = world.kind(x, y, z).filter(|k| k.bulk) else { continue };
                let is_base = matches!(k.name, "obsidian" | "bedrock");
                let on = pos(x, y, z);
                if !is_base && !can_build || bad.get(&on).is_some_and(|&until| until > tick) || apart(on_top(on), eyes) > BUILD_REACH {
                    continue;
                }
                // The crystal needs two blocks of air, and nobody in them. The same for the obsidian under it.
                let base = if is_base { y } else { y + 1 };
                if !(y + 1..=base + 2).all(|y| is_free(x, y, z)) {
                    continue;
                }
                let top = on_top(pos(x, base, z));
                let is_in_way =
                    |p: &Vec3| (p.x - top.x).abs() < 0.82 && (p.z - top.z).abs() < 0.82 && p.y < top.y + 2.0 && p.y + 1.8 > f64::from(y) + 1.0;
                let is_taken = standing.iter().any(|s| (s.1.x - top.x).abs() < 1.5 && (s.1.z - top.z).abs() < 1.5 && (s.1.y - top.y).abs() < 2.0);
                if !is_taken && !bodies.iter().any(is_in_way) {
                    spots.push((Spot { on, is_base, worth: 0.0 }, top));
                }
            }
        }
        let weigh = |(s, top): (Spot, Vec3)| {
            let worth = self.promise(foe, top, self.costs_us(landed, top, CRYSTAL_RADIUS, armour))
                - apart(top, foe.at)
                - if s.is_base { 0.0 } else { BUILDING };
            Spot { worth, ..s }
        };
        spots.into_iter().map(weigh).filter(|s| s.worth > 0.0).max_by(|a, b| a.worth.total_cmp(&b.worth))
    }
}

impl Duel {
    /// One against one, and to the death: then everything goes.
    pub(super) fn is_all_out(&self) -> bool {
        self.to_death && !self.has_several()
    }
}

/// The same step with a crystal about: looks there if it's its turn, and stays on the ground, where the block under it
/// shields the most of us.
pub(super) fn glance(step: Step, look: Option<Look>, stays_low: bool) -> Step {
    Step { look: look.or(step.look), jump: step.jump && !stays_low, ..step }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blasts_hurt_less_from_further_away() {
        assert_eq!(harm(12.0, 1.0, 12.0), 0.0);
        assert_eq!(harm(0.0, 1.0, 12.0), 85.0);
        assert!(harm(3.0, 1.0, 12.0) > harm(3.0, 0.5, 12.0) && harm(3.0, 0.5, 12.0) > harm(6.0, 0.5, 12.0));
    }

    #[test]
    fn armour_does_less_against_big_blasts() {
        // Measured on a real server, in full diamond: from seven blocks away, and from one and two around a corner.
        let diamond = Armour { points: 20.0, toughness: 8.0, levels: 0.0 };
        let through = |far, exposed| (diamond.after(harm(far, exposed, 12.0)) * 10.0).round() / 10.0;
        assert_eq!((through(7.0, 1.0), through(2f64.sqrt(), 0.4), through(5f64.sqrt(), 0.4)), (11.8, 8.6, 7.5));
        assert!((harm(9.0, 1.0, 12.0) - 14.1).abs() < 0.05, "and this without armour");
    }
}
