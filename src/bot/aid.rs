//! Bots look out for each other: one with good armour goes and fights what's after one without.
//!
//! Each works out for itself, from what all of them can see, who is in trouble and who is nearest to help. So they agree
//! without talking, also when they don't run in the same program.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::entities::{Entity, LONG_AGO, Player};
use super::fight::{Foe, REACH, is_hostile, is_too_strong};
use super::needs::is_walled;
use super::script::Step;
use super::survive::{Errand, Passage};
use super::walk::{distance, feet_of};
use crate::game::physics::EYE;
use crate::proto::{Vec3, vec3};

/// Points of armour from which a bot can take on somebody else's fight, and below which it may need help with its own. A
/// full set of iron has 15.
const STRONG: f64 = 12.0;
const WEAK: f64 = 10.0;
/// So badly hurt anyone needs help, and with less than this left nobody sets out to give it.
const HURT: f64 = 8.0;
const FIT: f64 = 12.0;

/// Helps others this close by.
const RANGE: f64 = 32.0;
/// Mobs that are after them count from this far off, and any others from this close.
const AFTER_THEM: f64 = 20.0;
const ON_THEM: f64 = 8.0;
/// Close enough to go at it as in any other fight.
const AT_IT: f64 = 7.0;

/// Ticks between two looks around.
const OFTEN: i64 = 5;
/// One more joins in for every so many ticks that it goes on.
const SLOW: i64 = 100;
const MOST: usize = 3;
/// Whoever is on the way already counts as this much nearer, so that two of them don't keep trading places.
const HEAD_START: f64 = 4.0;
/// Without getting any closer for so long, there's no way there. Then it's left alone for a while.
const NO_CLOSER: i64 = 100;
const REST: i64 = 400;

/// With help this near, we make for it.
const HELP_NEAR: f64 = 16.0;

/// Somebody else's fight that we're on our way to.
#[derive(Clone, Copy)]
struct Rescue {
    mob: u64,
    /// Whom it's for, by unique id.
    mate: i64,
    /// The closest we've got, and when.
    closest: f64,
    closer: i64,
}

pub(super) struct Aid {
    on: Cell<Option<Rescue>>,
    /// Since when there's been trouble, and when we last saw any.
    since: Cell<i64>,
    seen: Cell<i64>,
    /// Till when we don't set out again.
    rest: Cell<i64>,
}

impl Default for Aid {
    fn default() -> Self {
        let long_ago = || Cell::new(LONG_AGO);
        Aid { on: Cell::default(), since: long_ago(), seen: long_ago(), rest: long_ago() }
    }
}

/// How many should go, against so many mobs and after so many ticks of it.
fn helpers_for(mobs: usize, ticks: i64) -> usize {
    (mobs.div_ceil(2) + (ticks / SLOW) as usize).min(MOST)
}

/// Whether we're among the first `wanted` to go, when the others who could are so far off. Ties go by name.
fn is_our_turn(me: (f64, &str), others: &[(f64, String)], wanted: usize) -> bool {
    let is_before = |o: &&(f64, String)| o.0.total_cmp(&me.0).then_with(|| o.1.as_str().cmp(me.1)).is_lt();
    others.iter().filter(is_before).count() < wanted
}

impl Bot {
    /// The points of armour that another bot wears, and its health.
    fn shape_of(&self, p: &Player) -> Option<(f64, f64)> {
        p.id.and_then(|id| self.senses.other(id)).map(|o| (o.armour.points(), o.health))
    }

    /// The other bots in view.
    fn mates(&self) -> Vec<Player> {
        let me = self.life.player();
        self.players.borrow().iter().filter(|p| !p.gone && *p.name != *me && self.life.friends.include(&p.name)).cloned().collect()
    }

    /// The nearest bot in good armour, if we've got none ourselves and it's close enough to run to.
    pub(super) fn help_near(&self) -> Option<Vec3> {
        if self.our_armour().points() >= WEAK {
            return None;
        }
        let me = self.position.get();
        let is_strong = |p: &Player| self.shape_of(p).is_some_and(|(armour, health)| armour >= STRONG && health >= FIT);
        let near = self.mates().into_iter().filter(is_strong).map(|p| p.pos).filter(|&at| distance(at, me) <= HELP_NEAR);
        near.min_by(|&a, &b| distance(a, me).total_cmp(&distance(b, me)))
    }

    /// Whether we're free and fit to fight for someone else. `on`: we're at it already.
    fn can_help(&self, on: bool) -> bool {
        let is_bound = self.course.ward().is_some() || self.course.leading().is_some() || self.work.sentry.post().is_some() || self.life.stays_put.get();
        let is_busy = self.survival.duel().is_some() || self.survival.passage.get() != Passage::No || self.is_riding() || self.survival.is_eating();
        // What we're doing at a chest or a table is soon done.
        let is_at_screen = !on && self.bag.screen.get().is_some();
        !is_bound && !is_busy && !is_at_screen && self.our_armour().points() >= STRONG && self.health.get() >= if on { HURT } else { FIT }
    }

    /// Whether a mob is trouble for one of us.
    fn threatens(&self, e: &Entity, mate: &Player) -> bool {
        let far = distance(vec3(e.pos.x, e.pos.y + EYE, e.pos.z), mate.pos);
        let is_after = e.mind.after.is_some_and(|a| a.0 == mate.unique);
        // Whoever has walled itself in isn't in sight of them, and those walls may be in our way as well. It won't
        // come out while anything is this close, so all of that counts, unless it's in a cave below.
        let feet = feet_of(mate.pos);
        let is_at_walls = || (e.pos.y - f64::from(feet.y)).abs() <= 2.0 && is_walled(feet, |p| self.is_solid(p));
        let is_on = || is_hostile(e.kind) && far <= ON_THEM && (self.can_see_from(mate.pos, e.pos) || self.can_see(e.pos) || is_at_walls());
        !is_too_strong(e.kind) && (is_after && far <= AFTER_THEM || is_on())
    }

    /// The mob to go for: the one nearest to whichever bot is in trouble closest by, if that's for us to see to.
    fn find_rescue(&self) -> Option<Rescue> {
        let (aid, tick, me) = (&self.survival.aid, self.tick.get(), self.position.get());
        let mates = self.mates();
        let needs_help = |p: &&Player| self.shape_of(p).is_some_and(|(armour, health)| health > 0.0 && (armour < WEAK || health <= HURT));
        let mut weak: Vec<&Player> = mates.iter().filter(needs_help).filter(|p| distance(p.pos, me) <= RANGE).collect();
        weak.sort_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me)));
        let entities = self.entities.borrow();
        let name = self.life.player();
        let is_unarmed = self.is_unarmed();
        for mate in weak {
            let near = |e: &Entity| distance(vec3(e.pos.x, e.pos.y + EYE, e.pos.z), mate.pos);
            let mut mobs: Vec<(f64, u64)> = entities
                .iter()
                .filter(|(_, e)| tick >= e.dull && !(is_unarmed && e.kind == "creeper") && self.threatens(e, mate))
                .map(|(&id, e)| (near(e), id))
                .collect();
            mobs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let Some(&(_, mob)) = mobs.first() else { continue };
            if tick - aid.seen.replace(tick) > SLOW {
                aid.since.set(tick);
            }
            let old = aid.on.get().filter(|r| r.mate == mate.unique);
            let far = distance(mate.pos, me) - if old.is_some() { HEAD_START } else { 0.0 };
            let is_strong =
                |p: &&Player| p.unique != mate.unique && self.shape_of(p).is_some_and(|(armour, health)| armour >= STRONG && health >= FIT);
            let others: Vec<(f64, String)> = mates.iter().filter(is_strong).map(|p| (distance(p.pos, mate.pos), p.name.clone())).collect();
            if !is_our_turn((far, &name), &others, helpers_for(mobs.len(), tick - aid.since.get())) {
                continue;
            }
            // Sees one through before the next.
            let same = old.filter(|r| mobs.iter().any(|m| m.1 == r.mob));
            return Some(same.unwrap_or(Rescue { mob, mate: mate.unique, closest: f64::INFINITY, closer: tick }));
        }
        None
    }

    /// Goes to help another bot that's in trouble, and fights what's after it.
    pub(super) fn come_to_aid(self: &Rc<Self>) -> Option<Step> {
        let (aid, tick) = (&self.survival.aid, self.tick.get());
        let was = aid.on.get();
        if tick % OFTEN == 0 || was.is_some_and(|r| !self.entities.borrow().contains_key(&r.mob)) {
            let is_ready = tick >= aid.rest.get() && self.can_help(was.is_some());
            aid.on.set(if is_ready { self.find_rescue() } else { None });
            if let Some(r) = aid.on.get().filter(|r| was.is_none_or(|w| w.mate != r.mate)) {
                self.log(format!("Going to help {}", self.name_of_mate(r.mate)));
            }
        }
        let Some(mut rescue) = aid.on.get() else {
            // We've moved, so the old route won't do.
            if was.is_some() && !self.survival.fight.is_on() {
                self.survival.drop_errand();
                self.set_out();
            }
            return None;
        };
        let foe: Foe = self.entities.borrow().get(&rescue.mob).map(|e| self.mob(rescue.mob, e))?;
        let is_there = foe.far <= AT_IT || self.has_bow() && foe.far <= AFTER_THEM;
        if is_there && self.can_see(foe.at) {
            (rescue.closest, rescue.closer) = (foe.far, tick);
            aid.on.set(Some(rescue));
            return Some(self.fight_mob(foe));
        }
        if foe.far < rescue.closest - 1.0 {
            (rescue.closest, rescue.closer) = (foe.far, tick);
            aid.on.set(Some(rescue));
        } else if tick - rescue.closer > NO_CLOSER {
            self.log(format!("I can't get to {}", self.name_of_mate(rescue.mate)));
            aid.rest.set(tick + REST);
            aid.on.set(None);
            self.survival.drop_errand();
            self.set_out();
            return None;
        }
        let step = self.travel_to(Errand::Mob(foe.id), foe.at).unwrap_or_default();
        let sprint = step.sprint || step.push.is_some() && !step.jump && foe.far > REACH && self.is_fresh();
        Some(Step { sprint, ..step })
    }

    fn name_of_mate(&self, unique: i64) -> String {
        self.players.borrow().iter().find(|p| p.unique == unique).map_or_else(|| "another bot".into(), |p| p.name.clone())
    }

    /// Whom we're helping.
    pub(super) fn helped(&self) -> Option<String> {
        self.survival.aid.on.get().map(|r| self.name_of_mate(r.mate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_goes_and_more_join_when_it_drags_on() {
        assert_eq!(helpers_for(1, 0), 1);
        assert_eq!(helpers_for(4, 0), 2);
        assert_eq!(helpers_for(1, SLOW), 2, "the first may not be free to come");
        assert_eq!(helpers_for(20, 900), MOST);
    }

    #[test]
    fn they_agree_on_who_goes() {
        let others = [(5.0, "Ann".to_owned()), (9.0, "Cid".to_owned())];
        assert!(is_our_turn((4.0, "Bob"), &others, 1));
        assert!(!is_our_turn((6.0, "Bob"), &others, 1));
        assert!(is_our_turn((6.0, "Bob"), &others, 2));
        assert!(!is_our_turn((5.0, "Bob"), &others, 1) && is_our_turn((5.0, "Abe"), &others, 1), "as near: by name");
    }
}
