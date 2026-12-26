//! A player who hits us wants us to stop: we stand back for a moment, and leave the tree, ore or mob we were at alone.
//! Then the job goes on with something else. In a duel, being hit is part of it.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::entities::{LONG_AGO, Player};
use super::script::{Step, turn, unless, within};
use super::travel::apart;
use super::walk::{distance, feet_of};
use super::work::Outcome;
use crate::path::router::Goal;
use crate::proto::Pos;

/// How long we leave it alone, in ticks: about an hour.
const LEFT_TO_THEM: i64 = 72000;
/// How far we step back, how long that may take, and how long we stand and look at them.
const BACK: i32 = 4;
const STEP_BACK: u32 = 40;
const PAUSE: i64 = 100;
/// We say sorry once in so many ticks.
const SORRY: i64 = 600;
/// We only look for who hit us while a player is this close.
const NEAR: f64 = 8.0;

pub struct Memory {
    /// What we leave alone, and until when. Unlike `skip`, a new job doesn't clear it.
    barred: RefCell<FxHashMap<Pos, i64>>,
    /// The last time we were hit, and said sorry.
    hit: Cell<i64>,
    sorry: Cell<i64>,
}

impl Default for Memory {
    fn default() -> Self {
        Memory { barred: RefCell::default(), hit: Cell::new(LONG_AGO), sorry: Cell::new(LONG_AGO) }
    }
}

impl Memory {
    pub fn is_barred(&self, p: Pos, tick: i64) -> bool {
        self.barred.borrow().get(&p).is_some_and(|&until| tick < until)
    }

    fn bar(&self, blocks: impl IntoIterator<Item = Pos>, tick: i64) {
        let mut barred = self.barred.borrow_mut();
        barred.retain(|_, until| tick < *until);
        barred.extend(blocks.into_iter().map(|p| (p, tick + LEFT_TO_THEM)));
    }

    /// These are places in the world we've left.
    pub fn forget(&self) {
        self.barred.borrow_mut().clear();
    }

    /// Whether we've been hit by a player in the last so many ticks.
    pub fn is_told_off(&self, tick: i64, ticks: i64) -> bool {
        tick - self.hit.get() <= ticks
    }
}

impl Bot {
    /// Whether a player who's no bot is close enough to hit us.
    pub(super) fn is_player_by(&self) -> bool {
        let me = self.position.get();
        let is_by = |p: &Player| !p.gone && distance(p.pos, me) <= NEAR && !self.life.friends.include(&p.name);
        self.players.borrow().iter().any(is_by)
    }

    /// `by` has just hit us, and it's no duel.
    pub(super) fn back_off(self: &Rc<Self>, by: &str) {
        let (memory, tick) = (&self.work.backoff, self.tick.get());
        self.log(format!("{by} hit me: backing off"));
        memory.hit.set(tick);
        memory.bar(self.claimed(), tick);
        if tick - memory.sorry.get() > SORRY {
            memory.sorry.set(tick);
            let promise = if self.is_working() { " I'll leave that to you." } else { "" };
            self.announce(format!("Sorry, {by}!{promise}"));
        }
        let (bot, by) = (self.clone(), by.to_owned());
        self.detour(async move {
            bot.let_go().await;
            if let Some(p) = bot.player_in_view(&by) {
                let from = feet_of(p.pos);
                let far = f64::from(BACK);
                let goal = Goal { reached: Rc::new(move |p| apart(p, from) >= far), guess: Rc::new(move |p| (far - apart(p, from)).max(0.0)) };
                within(STEP_BACK, bot.tread(goal)).await;
            }
            bot.mover.stop();
            while bot.work.backoff.is_told_off(bot.tick.get(), PAUSE) {
                let look = bot.player_in_view(&by).map(|p| bot.face(p.pos));
                turn(Step { look, gently: true, ..Step::default() }).await;
            }
        });
    }

    /// Goes for something until a player hits us over it. Then that's left alone, and it's on to the next.
    pub(super) async fn unless_told_off(&self, run: impl Future<Output = Outcome>) -> Outcome {
        let memory = &self.work.backoff;
        let before = memory.hit.get();
        if let Some(outcome) = unless(|| memory.hit.get() != before, run).await {
            return outcome;
        }
        self.mover.stop();
        let (tick, (blocks, mob)) = (self.tick.get(), self.work.watch.aimed());
        memory.bar(blocks, tick);
        if let Some(id) = mob {
            self.work.gather.skip_mob(id, tick + LEFT_TO_THEM);
        }
        self.work.gather.forget_census();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn leaves_it_alone_for_an_hour() {
        let (memory, p) = (Memory::default(), pos(1, 64, 1));
        memory.bar([p], 10);
        assert!(memory.is_barred(p, 11) && memory.is_barred(p, 72009) && !memory.is_barred(p, 72010));
        assert!(!memory.is_barred(pos(2, 64, 1), 11));
        memory.bar([pos(5, 64, 5)], 80000);
        assert_eq!(memory.barred.borrow().len(), 1, "what's over is dropped");
        assert!(!memory.is_told_off(0, 100), "nobody has hit us yet");
    }
}
