//! Sleeping: the quickest way through a night, and it's where we come back to after dying.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::hands::PLACE_SLOT;
use super::script::{Step, turn, until, wait};
use super::travel::apart;
use super::walk::{feet_of, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::send::{self, action};
use crate::proto::{Pos, pos, vec3};

/// The time of day at which one can go to bed.
const BEDTIME: std::ops::Range<i64> = 12600..23400;
/// Goes this far for a bed.
const NEAR: f64 = 24.0;
/// Goes this far home to sleep in a house we've built.
const HOMEWARD: f64 = 150.0;
/// The night is skipped once everyone has slept for 100 ticks. A bot with a job doesn't wait for the others much longer.
const NAP: i64 = 240;
/// The server won't let anyone sleep with a monster this close.
const TOO_CLOSE: f64 = 9.0;
const BED_HEIGHT: f64 = 0.5625;
pub(super) const ALL_NIGHT: i64 = 12000;
/// Looks for a bed this often, and tries again after this long.
const SOON: i64 = 200;
const LATER: i64 = 1200;

#[derive(Default)]
pub struct Sleep {
    /// Whether the server says that we're lying in a bed.
    pub(super) is_asleep: Cell<bool>,
    next: Cell<i64>,
    /// The bed we last lay in, where we come back after we've died.
    pub(super) last: Cell<Option<Pos>>,
    /// Where we've put down our own bed, till we take it along again.
    ours: Cell<Option<Pos>>,
}

impl Bot {
    fn is_bedtime(&self) -> bool {
        BEDTIME.contains(&self.day_time()) && self.world.borrow().dimension == 0
    }

    /// The bed to go to: one that stands here, or else the one in our bag.
    fn bed_nearby(&self) -> Option<Pos> {
        // Our own in a home we share comes first, and those of the others there are theirs.
        if let Some(own) = self.own_bed().filter(|&p| apart(self.feet(), p) <= NEAR) {
            return Some(own);
        }
        let near = self.world.borrow().find(|k| k.name == "bed", self.position.get(), 32);
        near.into_iter().find(|&(p, far)| far <= NEAR && !self.is_anothers_bed(p)).map(|f| f.0)
    }

    /// Our own house, if it's close enough to go back to for the night: the one with our chest in it.
    fn home_to_sleep(&self) -> Option<Pos> {
        // Without a bed there it's only for sitting the night out, which our own goals see to when there's nothing better.
        let is_of_use = !self.life.on_its_own.get() || self.own_bed().is_some();
        self.home().filter(|&chest| is_of_use && self.is_in_building(chest) && apart(self.feet(), chest) <= HOMEWARD)
    }

    /// Whether it's time for bed, and there is one.
    fn could_sleep(&self) -> bool {
        let tick = self.tick.get();
        if tick < self.sleep.next.get() || !self.is_bedtime() {
            return false;
        }
        self.sleep.next.set(tick + SOON);
        self.crowd(TOO_CLOSE).is_empty() && (self.count("bed") > 0 || self.bed_nearby().is_some() || self.home_to_sleep().is_some())
    }

    /// Our own bed, if it's still standing where we slept, close by.
    fn bed_left_behind(&self) -> Option<Pos> {
        let ours = self.sleep.ours.get()?;
        (!self.sleep.is_asleep.get() && self.block_name(ours) == "bed" && apart(self.feet(), ours) <= NEAR).then_some(ours)
    }

    /// Takes our own bed along again. An order may have got us up before we could.
    async fn pack_bed(self: &Rc<Self>, ours: Pos) {
        let had = self.count("bed");
        for _ in 0..3 {
            // Just up, the server doesn't let us dig yet.
            wait(10).await;
            if !self.travel(Goal::in_reach_of(ours, 2.5), 2).await || !self.dig(ours).await {
                break;
            }
            self.collect(&|n| n == "bed", 5.0).await;
            // If the server didn't accept that, the bed is soon back on our map.
            if self.count("bed") > had || !until(40, || self.block_name(ours) == "bed").await {
                break;
            }
        }
        // Only now: another order may come in between.
        self.sleep.ours.set(None);
    }

    /// With nothing to do: sleeps until morning, and goes back to where it was. Returns whether it has set out for that.
    pub(super) fn turn_in(self: &Rc<Self>) -> bool {
        if !self.is_free() {
            return false;
        }
        let from = self.feet();
        if !self.could_sleep() {
            let Some(ours) = self.bed_left_behind() else { return false };
            self.start_job("taking my bed along", true, move |bot| async move {
                bot.pack_bed(ours).await;
                Ok(())
            });
            return true;
        }
        self.sleep.next.set(self.tick.get() + LATER);
        // With the others up, there's no point in lying there while we could be mining.
        let stay = if self.works_at_night() { NAP } else { ALL_NIGHT };
        self.start_job("sleeping", true, move |bot| async move {
            let night = bot.go_to_bed(stay).await;
            if let Err(why) = &night {
                bot.log(format!("No sleep: {why}"));
            }
            // Indoors without a bed we stay: walking back would be into the night.
            if apart(bot.feet(), from) > 4.0 && (night.is_ok() || !bot.is_in_building(bot.feet())) {
                bot.travel(Goal::near(from, 2.0, 3), 2).await;
            }
            Ok(())
        });
        true
    }

    /// On a job: sleeps if there's a bed, and doesn't lie there for long if the others stay up. Returns whether we did.
    pub(super) async fn nap(self: &Rc<Self>) -> bool {
        if !self.could_sleep() {
            if let Some(ours) = self.bed_left_behind() {
                self.pack_bed(ours).await;
            }
            return false;
        }
        self.sleep.next.set(self.tick.get() + LATER);
        match self.go_to_bed(NAP).await {
            Ok(()) => true,
            Err(why) => {
                self.log(format!("No sleep: {why}"));
                false
            }
        }
    }

    /// Sleeps in a bed close by, or in our own, which we take along again. Stays for so many ticks at most.
    pub(super) async fn go_to_bed(self: &Rc<Self>, stay: i64) -> Outcome {
        if !self.is_bedtime() {
            return GiveUp::because("one can only sleep at night. Ask me again after dark");
        }
        if let Some(chest) = self.home_to_sleep().filter(|_| self.bed_nearby().is_none()) {
            self.now("Going home");
            self.travel(Goal::near(chest, 8.0, 4), 4).await;
        }
        let bed = match self.bed_nearby() {
            Some(bed) => bed,
            None if self.count("bed") > 0 => self.make_bed().await?,
            None => {
                // Without a bed our own four walls are still the place to be.
                if let Some(chest) = self.home_to_sleep() {
                    self.travel(Goal::near(chest, 1.5, 1), 4).await;
                }
                return GiveUp::because("there's no bed around here, and I have none with me. Give me one");
            }
        };
        self.now("Going to bed");
        let slept = self.sleep_in(bed, stay).await;
        if let Some(ours) = self.bed_left_behind().filter(|&p| apart(p, bed) < 2.0) {
            self.pack_bed(ours).await;
        }
        slept
    }

    async fn sleep_in(self: &Rc<Self>, bed: Pos, stay: i64) -> Outcome {
        if !self.travel(Goal::in_reach_of(bed, 2.5), 2).await {
            return GiveUp::because("I can't get to the bed. Clear the way to it");
        }
        turn(Step::look(self.face(middle(bed)))).await;
        self.click(bed, 1);
        if !until(20, || self.sleep.is_asleep.get()).await {
            return GiveUp::because("I can't sleep now. Get the monsters away and ask again");
        }
        self.sleep.last.set(Some(bed));
        self.now("Sleeping");
        let _patient = self.work.watch.patiently();
        let end = self.tick.get() + stay;
        while self.sleep.is_asleep.get() && self.tick.get() < end && self.is_bedtime() {
            turn(Step::default()).await;
        }
        self.get_up();
        let is_morning = !self.is_bedtime();
        // The others stay up tonight.
        self.sleep.next.set(self.tick.get() + if is_morning { SOON } else { ALL_NIGHT });
        self.log(if is_morning { "Good morning" } else { "Up again, and it's still dark" });
        wait(5).await;
        Ok(())
    }

    /// Out of bed, if we're in one.
    pub(super) fn get_up(&self) {
        if self.sleep.is_asleep.get() {
            self.note_sleep(false);
            self.send(send::player_action(self.me.get(), action::STOP_SLEEPING, 0));
        }
    }

    /// Lying down, our eyes are just above the bed, and our feet would be in the ground. Whoever gets up stands on the bed.
    pub(super) fn note_sleep(&self, is_asleep: bool) {
        let was_asleep = self.sleep.is_asleep.replace(is_asleep);
        let eyes = self.position.get();
        let bed = pos(eyes.x.floor() as i32, eyes.y.floor() as i32, eyes.z.floor() as i32);
        if was_asleep && !is_asleep && self.block_name(bed) == "bed" {
            self.position.set(vec3(eyes.x, f64::from(bed.y) + BED_HEIGHT + EYE, eyes.z));
            // The server may have us lying there for a few more ticks.
            self.survival.escapes.stuck.set(self.tick.get() + 20);
        }
    }

    /// Puts our bed down where there's room for both halves. Returns where its foot is.
    async fn make_bed(self: &Rc<Self>) -> Outcome<Pos> {
        for _ in 0..3 {
            let f = feet_of(self.position.get());
            let is_free = |p: Pos| {
                let below = pos(p.x, p.y - 1, p.z);
                self.world.borrow().passable_at(p) && !self.is_water(p) && self.is_solid(below) && !self.opens_at(below)
            };
            let way = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .into_iter()
                .map(|(x, z)| (pos(f.x + x, f.y, f.z + z), pos(f.x + 2 * x, f.y, f.z + 2 * z)))
                .find(|&(foot, head)| is_free(foot) && is_free(head));
            if let Some((foot, head)) = way
                && let Some(slot) = self.slot_of("bed")
                && self.hold(slot, PLACE_SLOT).await
            {
                // Its head points the way we look.
                turn(Step::look(self.face(middle(head)))).await;
                self.click(pos(foot.x, foot.y - 1, foot.z), 1);
                if until(20, || self.block_name(foot) == "bed").await {
                    self.refresh_bag();
                    self.sleep.ours.set(Some(foot));
                    return Ok(foot);
                }
            }
            self.step_aside().await;
        }
        GiveUp::because("there's no room for my bed here. Take me to open ground")
    }
}
