//! Starting fresh: a bot that's starving, with nothing to eat anywhere near, dies next to its bed to come back with a full
//! stomach. That's a last resort. Its things go in the chests at home first, and it fetches them again afterwards.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, food_points};
use super::script::{until, wait, turn};
use super::stores::away;
use super::travel::apart;
use super::walk::WALK_SPEED;
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::{Pos, pos};

/// The bed has to be this close, and so do the chests to it.
const CLOSE: f64 = 48.0;
/// Not twice within so many ticks.
const REST: i64 = 24000;
/// A fall of three blocks does no harm, and each one more takes one point of health.
const HARMLESS: f64 = 3.0;
/// The highest we'll build. Hunger wears us down to less than this needs, and until then we wait.
const HIGHEST: f64 = 10.0;
/// Ticks to wait for that.
const PATIENCE: u32 = 3600;
/// Whoever has more levels than this saved up only does it once there's nothing left to lose from hunger.
const LEVELS: i32 = 5;

#[derive(Default)]
pub struct Memory {
    next: Cell<i64>,
    /// What we've put in the chests, to be fetched, and where our tower stands.
    left: RefCell<Option<Left>>,
}

struct Left {
    things: Vec<(&'static str, i32)>,
    tower: Option<(Pos, i32)>,
}

impl Bot {
    /// Whether it has come to that. It's never so while we work for somebody, fight, or hold on to a player's things.
    pub(super) fn is_past_help(&self) -> bool {
        let is_empty = |name: &str| food_points(name) == 0.0;
        let hunger = if self.senses.level.get() > LEVELS { 0.0 } else { 2.0 };
        if self.tick.get() < self.work.fresh.next.get() || self.hunger.get() > hunger || !self.bag.slot_names().iter().all(|n| is_empty(n)) || !self.owed.is_empty() {
            return false;
        }
        if !self.has_no_orders() || self.duel_with().is_some() || !self.crowd(8.0).is_empty() || self.world.borrow().dimension != 0 {
            return false;
        }
        // We come back at the bed we last slept in.
        let Some(bed) = self.sleep.last.get().filter(|&b| self.block_name(b) == "bed" && apart(b, self.feet()) <= CLOSE) else { return false };
        let Some(home) = self.home().filter(|&h| away(h, bed) <= CLOSE) else { return false };
        let has_food = self.chests_around(home).iter().any(|c| c.items.keys().any(|n| !is_empty(n)));
        !has_food && !self.has_food_beside_us()
    }

    /// Called with nothing to do, on our own. Returns whether we've begun on it.
    pub(super) fn start_fresh(self: &Rc<Self>) -> bool {
        let memory = &self.work.fresh;
        if memory.left.borrow().is_some() {
            self.start_job("getting my things out of the chests", true, |bot| async move { bot.get_things_back().await });
            return true;
        }
        if !self.is_past_help() {
            return false;
        }
        self.start_job("starting fresh", true, |bot| async move {
            // Jobs begin again after a death, and this one was over with it.
            if bot.work.fresh.left.borrow().is_some() {
                return Ok(());
            }
            bot.log("I'm starving and there's nothing to eat anywhere near, so I'll start fresh from my bed");
            let result = bot.let_go_of_life().await;
            if let Err(why) = &result {
                bot.log(format!("I'll live on after all: {why}"));
                bot.work.fresh.next.set(bot.tick.get() + REST);
            }
            Ok(())
        });
        true
    }

    async fn let_go_of_life(self: &Rc<Self>) -> Outcome {
        // We've looked for food long enough.
        let _errand = self.work.gather.spare();
        self.go_to_chests().await?;
        self.look_in_chests(0).await;
        if !self.is_past_help() {
            return GiveUp::because("there's something to eat after all");
        }
        self.work.fresh.next.set(self.tick.get() + REST);
        while self.unwear(|_| true).await.is_some() {}
        let things = self.totals();
        self.work.fresh.left.replace(Some(Left { things, tower: None }));
        self.put_all_away().await;
        if self.bag.free_slots() < BAG_SIZE {
            return GiveUp::because("the chests don't hold all of my things");
        }
        // Close to the chests and the bed, but not inside.
        let from = self.feet();
        let is_open = {
            let bot = self.clone();
            move |f: Pos| apart(f, from) >= 4.0 && (0..HIGHEST as i32 + 6).all(|up| bot.block_name(pos(f.x, f.y + up, f.z)) == "air")
        };
        if !self.tread(Goal::around(from, is_open)).await {
            return GiveUp::because("there's no open ground here");
        }
        self.now("Waiting for hunger to wear me down");
        {
            let _patient = self.work.watch.patiently();
            until(PATIENCE, || self.health.get() + HARMLESS + 1.0 <= HIGHEST).await;
        }
        let high = (self.health.get() + HARMLESS).ceil() + 1.0;
        if high > HIGHEST {
            return GiveUp::because("I'm still too healthy");
        }
        let high = high as i32;
        self.obtain("dirt", high).await?;
        self.now("Climbing up to fall down");
        let foot = self.feet();
        if let Some(left) = &mut *self.work.fresh.left.borrow_mut() {
            left.tower = Some((foot, high));
        }
        if !self.pillar_up(high as usize) {
            return GiveUp::because("I can't get up high enough here");
        }
        until(20 * high as u32 + 60, || !self.moves.is_going()).await;
        for _ in 0..60 {
            if self.feet().y <= foot.y && self.on_ground() {
                break;
            }
            turn(self.head_for(f64::from(foot.x) + 1.6, f64::from(foot.z) + 0.5, false, WALK_SPEED)).await;
        }
        wait(40).await;
        GiveUp::because("the fall didn't do it")
    }

    /// Back again, or it came to nothing: takes our tower down and gets everything out of the chests.
    async fn get_things_back(self: &Rc<Self>) -> Outcome {
        let Some(left) = self.work.fresh.left.take() else { return Ok(()) };
        self.go_to_chests().await?;
        for (name, count) in left.things {
            let missing = count - self.count(name);
            if missing > 0 {
                self.take_from_stock(name, missing).await;
            }
        }
        self.dress().await;
        if let Some((foot, high)) = left.tower {
            for up in (0..high).rev() {
                let p = pos(foot.x, foot.y + up, foot.z);
                if self.block_name(p) == "dirt" && self.travel(Goal::in_reach_of(p, 4.0), 1).await {
                    self.dig(p).await;
                }
            }
        }
        Ok(())
    }

    /// Everything in the bag goes in the chests at home, wherever there's room.
    async fn put_all_away(self: &Rc<Self>) {
        for chest in self.chests_at_home().into_iter().filter(|c| self.is_open_to_us(c)) {
            if self.bag.free_slots() == BAG_SIZE {
                break;
            }
            let Ok((p, kind)) = self.visit_known(&chest).await else { continue };
            self.store(kind, |slot| self.bag.item(Slot::Bag(slot)).is_empty()).await;
            self.leave_chest(p);
        }
    }
}
