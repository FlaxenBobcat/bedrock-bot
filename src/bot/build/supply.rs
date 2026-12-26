//! Jobs beside the digging on a big build that several bots share. A few of them fetch wood and put chests down by the site
//! before they're needed, or bring food there, so that the rest needn't stop for it. Whoever comes by while a job is open
//! takes it, and goes back to building once there's enough. When that bot leaves, the job is open again.

use std::rc::Rc;

use super::{Making, share};
use crate::bot::Bot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::food::{FULL, meals_in};

/// Fewer bots than this do it all themselves.
const FEWEST: usize = 4;
/// With less than this left to dig or build it isn't worth it either.
const BIG: usize = 3000;
/// One bot for each job, and one more for every so many builders.
const PER_BOT: usize = 25;
const MOST: usize = 5;
/// Seconds until somebody looks again whether there's enough, and after it came to nothing.
const ENOUGH_FOR: u64 = 45;
const FAILED_FOR: u64 = 180;
/// Chests made in one go: that's sixteen logs.
const AT_ONCE: usize = 8;
/// Trips before a bot goes back to building, so that nobody is stuck with it.
const TRIPS: usize = 12;
/// Food to have in the chests for each builder, in hunger points.
const FOOD_EACH: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Chests,
    Food,
}

impl Job {
    pub const ALL: [Job; 2] = [Job::Chests, Job::Food];
}

/// How many bots a job is for, on a site with so many builders and so many blocks to go.
pub fn hands_for(builders: usize, left: usize) -> usize {
    if builders < FEWEST || left < BIG { 0 } else { (1 + builders / PER_BOT).min(MOST) }
}

impl Bot {
    /// The jobs we'd take: the settings may be against them.
    pub(super) fn jobs_for_us(&self, making: &Making<'_>) -> Vec<Job> {
        let settings = &self.life.settings;
        let is_on = |job: &Job| if *job == Job::Chests { settings.auto_store } else { settings.auto_food };
        if making.name == "base" { Vec::new() } else { Job::ALL.into_iter().filter(is_on).collect() }
    }

    /// Does whatever job is open at the site we're building. Returns whether we did any.
    pub(super) async fn help_out(self: &Rc<Self>, making: &Making<'_>, site: &Building, share: &share::Share) -> bool {
        let mut did_any = false;
        for job in self.jobs_for_us(making) {
            let Some(shift) = share.take_on(job) else { continue };
            did_any = true;
            let went_well = match (self.yard_of(site).await, job) {
                (None, _) => false,
                (Some(yard), Job::Chests) => self.supply_chests(&yard, share).await,
                (Some(yard), Job::Food) => self.supply_food(&yard, share).await,
            };
            shift.rest(if went_well { ENOUGH_FOR } else { FAILED_FOR });
        }
        did_any
    }

    /// Keeps a few empty chests ready in every row. Returns false if we can't.
    async fn supply_chests(self: &Rc<Self>, yard: &Yard, share: &share::Share) -> bool {
        let mut has_begun = false;
        for _ in 0..TRIPS {
            self.go_to_yard(yard).await;
            let lacking = self.rows_short_of_chests(yard);
            if lacking.is_empty() || share.is_all_done() {
                return true;
            }
            if !has_begun {
                has_begun = true;
                self.log("My job for now: wood and chests for those who build");
                self.fill_chests(yard).await;
            }
            self.now("Making chests for those who build");
            let wanted = lacking.len().min(AT_ONCE);
            if self.count("chest") < wanted as i32 {
                self.try_for("chest", wanted as i32).await;
                self.pack_up().await;
                self.go_to_yard(yard).await;
            }
            let mut placed = 0;
            // The others have filled some more by now, so we look again.
            for family in self.rows_short_of_chests(yard).into_iter().take(self.count("chest").max(0) as usize) {
                placed += usize::from(self.put_chest_ahead(yard, family).await);
            }
            self.log(format!("Put down {placed} empty chests by the site"));
            if placed == 0 {
                return false;
            }
        }
        true
    }

    /// Keeps food in the chests by the site. Returns false if we can't.
    async fn supply_food(self: &Rc<Self>, yard: &Yard, share: &share::Share) -> bool {
        for _ in 0..TRIPS {
            let there: f64 = self.chests_by_site(yard.pos()).iter().map(meals_in).sum();
            if there >= FOOD_EACH * share.builders() as f64 || share.is_all_done() {
                return true;
            }
            self.log("My job for now: food for those who build");
            let had = self.food_in_bag();
            if self.gather_food(had + FULL).await.is_err() && self.food_in_bag() <= had {
                return false;
            }
            if !self.bring_to_builders().await {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_builders_and_big_builds_get_more_help() {
        assert_eq!(hands_for(3, 700_000), 0, "a few do it all themselves");
        assert_eq!(hands_for(20, 500), 0, "a house needs no chests");
        assert_eq!(hands_for(5, 10_000), 1);
        assert_eq!(hands_for(95, 700_000), 4);
        assert_eq!(hands_for(400, 700_000), 5);
    }
}
