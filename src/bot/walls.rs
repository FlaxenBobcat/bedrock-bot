//! Taking down the walls we put up around ourselves, once whatever they were for has gone.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::Bot;
use super::hands::REACH;
use super::script::{Step, turn, unless, wait};
use super::survive::{Errand, Passage};
use super::walk::{distance, flat, middle};
use crate::proto::{Pos, vec3};

/// Goes back for walls this near.
const NEAR: f64 = 24.0;
/// Nothing dangerous may be this close, or after us from further off.
const CLEAR: f64 = 8.0;
const AFTER_US: f64 = 17.0;
/// Ticks for the way there, till we look again, and how often we try at all.
const WALK: u32 = 300;
const AGAIN: i64 = 100;
const TRIES: u32 = 4;
/// More than this is never kept in mind.
const MOST: usize = 200;

/// One block of a wall.
#[derive(Clone, Debug, PartialEq)]
struct Brick {
    dimension: i32,
    at: Pos,
    name: &'static str,
    /// Where we stood when we put it up: from there all of them are in reach.
    stood: Pos,
    tries: u32,
}

/// The walls we've put up around ourselves and not taken down yet.
#[derive(Default)]
pub struct Walls {
    bricks: RefCell<Vec<Brick>>,
    /// The tick to look at them again.
    next: Cell<i64>,
}

impl Walls {
    pub(super) fn add(&self, dimension: i32, at: Pos, name: &'static str, stood: Pos) {
        let mut bricks = self.bricks.borrow_mut();
        bricks.retain(|b| (b.dimension, b.at) != (dimension, at));
        if bricks.len() == MOST {
            bricks.remove(0);
        }
        bricks.push(Brick { dimension, at, name, stood, tries: 0 });
    }

    /// Ticks start over with every connection.
    pub(super) fn reset_clock(&self) {
        self.next.set(0);
    }

    fn drop_at(&self, dimension: i32, at: Pos) {
        self.bricks.borrow_mut().retain(|b| (b.dimension, b.at) != (dimension, at));
    }

    /// Those that still stand. `name_at`: what's at a place, or nothing if we can't tell from here. Where there's something
    /// else by now, that isn't ours.
    fn standing(&self, dimension: i32, name_at: impl Fn(Pos) -> Option<&'static str>) -> Vec<Brick> {
        let mut bricks = self.bricks.borrow_mut();
        bricks.retain(|b| b.tries < TRIES && (b.dimension != dimension || name_at(b.at).is_none_or(|n| n == b.name)));
        bricks.iter().filter(|b| b.dimension == dimension && name_at(b.at).is_some()).cloned().collect()
    }

    fn tried(&self, dimension: i32, stood: Pos) {
        self.bricks.borrow_mut().iter_mut().filter(|b| b.dimension == dimension && b.stood == stood).for_each(|b| b.tries += 1);
    }
}

impl Bot {
    /// The walls around one of the places where we hid, if it's near.
    fn walls_near(&self) -> Option<(Pos, Vec<Pos>)> {
        let (dimension, me) = (self.world.borrow().dimension, self.position.get());
        let mut all = self.life.walls.standing(dimension, |p| self.kind(p).map(|k| k.name));
        all.retain(|b| distance(middle(b.stood), me) <= NEAR);
        let stood = all.iter().map(|b| b.stood).min_by(|&a, &b| distance(middle(a), me).total_cmp(&distance(middle(b), me)))?;
        Some((stood, all.into_iter().filter(|b| b.stood == stood).map(|b| b.at).collect()))
    }

    /// Whether it's safe to be out in the open. Behind walls we can't see what's out there, so there anything close counts.
    fn is_all_clear(&self) -> bool {
        let is_in = self.is_dug_in();
        let is_after_us = |id| self.entities.borrow().get(&id).is_some_and(|e| self.is_after_us(e));
        !self.crowd(AFTER_US).iter().any(|f| is_after_us(f.id) || f.far <= CLEAR && (is_in || self.can_see(f.at)))
    }

    /// Goes back to take down walls of ours that aren't needed any more.
    pub(super) fn clear_walls(self: &Rc<Self>) -> Option<Step> {
        let (walls, tick) = (&self.life.walls, self.tick.get());
        if tick < walls.next.get() || walls.bricks.borrow().is_empty() {
            return None;
        }
        walls.next.set(tick + AGAIN);
        let is_bound = self.life.stays_put.get() || self.survival.duel().is_some() || self.survival.passage.get() != Passage::No || self.is_riding();
        if is_bound || self.bag.screen.get().is_some() || !self.on_ground() || !self.is_all_clear() {
            return None;
        }
        let (stood, _) = self.walls_near()?;
        self.log("Taking down the walls I put up");
        let bot = self.clone();
        self.begin_escape(async move {
            let is_done = unless(|| !bot.is_all_clear(), bot.take_down(stood)).await;
            match is_done {
                Some(true) => bot.log("The walls are gone"),
                Some(false) => bot.life.walls.tried(bot.world.borrow().dimension, stood),
                None => bot.log("Something is coming: the walls can wait"),
            }
            bot.life.walls.next.set(bot.tick.get() + if is_done == Some(true) { 0 } else { AGAIN });
            bot.survival.drop_errand();
            // We may have moved, so the old route won't do.
            bot.set_out();
            true
        });
        self.go_on_escaping()
    }

    /// Takes down what we put up around a place. Returns whether all of it is gone.
    pub(super) async fn take_down(&self, stood: Pos) -> bool {
        let mut walked = 0;
        loop {
            let left = self.walls_near().filter(|w| w.0 == stood).map(|w| w.1).unwrap_or_default();
            if left.is_empty() {
                // Lets what fell come to us.
                wait(10).await;
                return true;
            }
            let me = self.position.get();
            let in_reach = |p: &&Pos| self.distance_to(**p) <= REACH && self.view(**p).is_ok();
            // From the top down.
            if let Some(&p) = left.iter().filter(in_reach).max_by_key(|p| p.y) {
                if !self.dig_one(p).await {
                    return false;
                }
                self.life.walls.drop_at(self.world.borrow().dimension, p);
                self.life.own.borrow_mut().remove(&p);
                continue;
            }
            if walked == WALK || flat(me, middle(stood)) < 0.3 && self.feet().y == stood.y {
                return false;
            }
            walked += 1;
            let to = vec3(f64::from(stood.x) + 0.5, f64::from(stood.y), f64::from(stood.z) + 0.5);
            turn(self.travel_to(Errand::Spot(stood), to).unwrap_or_default()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn only_what_we_put_up_is_taken_down() {
        let walls = Walls::default();
        let stood = pos(0, 64, 0);
        for x in 1..=4 {
            walls.add(0, pos(x, 64, 0), "dirt", stood);
        }
        walls.add(1, pos(1, 64, 0), "dirt", stood);
        let name_at = |p: Pos| match p.x {
            1 => Some("dirt"),
            2 => Some("air"),
            3 => Some("oak_planks"),
            _ => None,
        };
        let left: Vec<Pos> = walls.standing(0, name_at).into_iter().map(|b| b.at).collect();
        assert_eq!(left, [pos(1, 64, 0)], "gone, or somebody else's, or out of sight");
        assert_eq!(walls.bricks.borrow().len(), 3, "the one out of sight and the one in the Nether are kept in mind");
    }

    #[test]
    fn walls_we_cannot_get_at_are_given_up() {
        let walls = Walls::default();
        walls.add(0, pos(1, 64, 0), "dirt", pos(0, 64, 0));
        for _ in 0..TRIES {
            assert_eq!(walls.standing(0, |_| Some("dirt")).len(), 1);
            walls.tried(0, pos(0, 64, 0));
        }
        assert!(walls.standing(0, |_| Some("dirt")).is_empty());
    }
}
