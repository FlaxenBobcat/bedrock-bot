//! With nothing to do for a while, a bot works on its own gear: stone tools and then a set of iron gear first, and then
//! diamond. It keeps away from the place where it was left, which may be somebody's, and goes back there afterwards.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::script::within;
use super::travel::apart;
use crate::path::router::Goal;

/// Ticks with nothing to do before we start.
const LEFT_ALONE: i64 = 2400;
/// Ticks between two looks at whether there's anything to do, and after it came to nothing.
const OFTEN: i64 = 200;
const FRUITLESS: i64 = 36000;
/// The longest we're away for, in ticks. What we've got by then is still there the next time.
const LONGEST: u32 = 12000;
/// With less than this we look after ourselves first.
const HEALTHY: f64 = 14.0;
const FED: f64 = 10.0;
const ROOM: usize = 6;

#[derive(Default)]
pub struct Memory {
    /// The tick to look again whether there's anything to do.
    next: Cell<i64>,
}

impl Bot {
    /// The next set to work on. None: we have it all.
    fn next_tier(&self) -> Option<&'static str> {
        ["iron", "diamond"].into_iter().find(|tier| !self.gear_missing(tier, tier).is_empty())
    }

    /// With nothing to do, works on its gear. Called every tick that there's no job.
    pub(super) fn improve_gear(self: &Rc<Self>) {
        let (memory, tick) = (&self.work.upgrade, self.tick.get());
        if !self.life.settings.auto_gear || self.life.stays_put.get() || tick < memory.next.get() {
            return;
        }
        memory.next.set(tick + OFTEN);
        let is_idle = self.is_free() && self.duel_with().is_none() && self.idle_ticks() >= LEFT_ALONE;
        let is_fit = self.health.get() >= HEALTHY && self.hunger.get() >= FED && self.bag.free_slots() >= ROOM;
        if !is_idle || !is_fit || self.world.borrow().dimension != 0 || self.is_night() {
            return;
        }
        let Some(tier) = self.next_tier() else { return };
        let from = self.feet();
        self.start_job(format!("working on its {tier} gear"), true, move |bot| async move {
            let result = {
                let _away = bot.work.chores.keep_off(from);
                within(LONGEST, bot.gear(tier)).await
            };
            bot.mover.stop();
            bot.close_screen();
            match result {
                Some(Ok(())) => bot.log(format!("Made a full set of {tier} gear")),
                Some(Err(why)) => {
                    bot.log(format!("My {tier} gear will have to wait: {why}"));
                    bot.work.upgrade.next.set(bot.tick.get() + FRUITLESS);
                }
                None => bot.log(format!("That's long enough on {tier} gear for now")),
            }
            bot.pack_up().await;
            // Back to where we were left.
            if apart(bot.feet(), from) > 4.0 {
                bot.come_up().await;
                bot.travel(Goal::near(from, 2.0, 3), 4).await;
            }
            Ok(())
        });
    }
}
