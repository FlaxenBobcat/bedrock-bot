//! Jobs beside the digging on a big build that several bots share. A few of them fetch wood and put chests down by the site
//! before they're needed, or bring food and tools there, so that the rest needn't stop for it. Whoever comes by while a job is open
//! takes it, and goes back to building once there's enough. When that bot leaves, the job is open again.

use std::cell::Cell;
use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::{Making, pit, share};
use crate::bot::Bot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::food::{FULL, meals_in};
use crate::bot::gather::is_ripe;
use crate::bot::planner::crop;
use crate::bot::walk::middle;
use crate::game::cuboid::Cuboid;
use crate::game::kind::Kind;
use crate::proto::Pos;

/// Fewer bots than this do it all themselves.
const FEWEST: usize = 4;
/// With less than this left to dig or build it isn't worth it either.
pub const BIG: usize = 3000;
/// Seconds until somebody looks again whether there's enough, and after it came to nothing.
const ENOUGH_FOR: u64 = 45;
const FAILED_FOR: u64 = 180;
/// The same for the floor before the chests: those who put new ones down level it themselves.
const LEVEL_FOR: u64 = 120;
const FOR_GOOD: u64 = 86_400;
/// Chests made in one go: that's 32 logs.
const AT_ONCE: usize = 16;
/// With this much hunger left, a builder looks for food itself, whoever else does.
const FAINT: f64 = 2.0;
/// Searches for food, each of up to some hundred blocks, before we come back with nothing.
const SEARCHES: usize = 3;
/// How far from the chests a site's field may be, plants in it for each builder and in all, and sown in one go: fewer if the
/// seeds have to come out of the grass first.
const FIELD: i32 = 56;
const PLANTS_EACH: usize = 12;
const MOST_PLANTS: usize = 600;
const SOWN_AT_ONCE: usize = 48;
const FROM_GRASS: i32 = 16;
const MOST_OF_IT: f64 = 0.6;
/// Free slots to begin a job with.
const ROOM: usize = 20;
/// Trips before a bot goes back to building, so that nobody is stuck with it.
const TRIPS: usize = 12;
/// Spare tools to have in the chests: one for every so many builders, within limits, and made so many at a time.
const SPARE: [(&str, i32); 2] = [("stone_pickaxe", 3), ("stone_shovel", 6)];
const FEWEST_SPARE: i32 = 2;
const MOST_SPARE: i32 = 24;
const TOOLS_AT_ONCE: i32 = 6;
/// Food to have in the chests for each builder, in hunger points.
const FOOD_EACH: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Chests,
    Food,
    Tools,
    /// The stairs that everybody uses.
    Stairs,
    /// Taking away old pillars and bridges.
    Order,
    /// Levelling the floor before the walls of chests.
    Floor,
}

impl Job {
    pub const ALL: [Job; 6] = [Job::Stairs, Job::Order, Job::Chests, Job::Food, Job::Tools, Job::Floor];
}

/// How many bots a job is for, with so many builders and so many blocks to go: one, and one more for every few builders.
pub fn hands_for(job: Job, builders: usize, left: usize) -> usize {
    let (per_bot, most) = match job {
        Job::Chests => (25, 5),
        // With 86 at one pit, four of them couldn't keep up.
        Job::Food => (12, 10),
        // Tools are quickly made.
        Job::Tools => (50, 5),
        Job::Stairs => (usize::MAX, 1),
        Job::Order => (20, 6),
        Job::Floor => (50, 3),
    };
    if builders < FEWEST || left < BIG { 0 } else { (1 + builders / per_bot).min(most) }
}

impl Bot {
    /// The jobs we'd take: the settings may be against them, and chests are for somebody who has some while there are any.
    pub(super) fn jobs_for_us(&self, making: &Making<'_>, share: &share::Share) -> Vec<Job> {
        self.note_spares(share);
        let settings = &self.life.settings;
        let is_on = |job: &Job| match job {
            Job::Food => settings.auto_food,
            Job::Chests => settings.auto_store && (self.count("chest") > 0 || !share.has_chests_to_hand()),
            Job::Tools => settings.auto_store,
            Job::Stairs => making.below >= pit::DEEP,
            Job::Order => !self.building_world().is_building(&settings.username),
            Job::Floor => settings.auto_store && self.yard_near().is_some_and(|y| y.walls),
        };
        if making.name == "base" { Vec::new() } else { Job::ALL.into_iter().filter(is_on).collect() }
    }

    /// Whether we stay at work hungry, because others at the site see to the food. Digging is as fast without any, and if
    /// everybody went hunting, nobody would dig.
    pub(in crate::bot) fn waits_for_food(&self) -> bool {
        self.life.settings.auto_food && self.hunger.get() > FAINT && self.building_world().has_food_brought(&self.life.settings.username)
    }

    /// Tells the others at a site what we have that saves them work.
    fn note_spares(&self, share: &share::Share) {
        let names = self.bag.slot_names();
        let picks = names.iter().filter(|n| n.ends_with("_pickaxe") && !matches!(**n, "stone_pickaxe" | "wooden_pickaxe" | "golden_pickaxe"));
        share.note_bag([self.count("chest"), picks.count() as i32]);
    }

    /// Does whatever job is open at the site we're building. Returns whether we did any.
    pub(super) async fn help_out(self: &Rc<Self>, making: &Making<'_>, site: &Building, share: &share::Share) -> bool {
        self.help_with(&Job::ALL, making, site, share).await
    }

    /// The same for some of the jobs.
    pub(super) async fn help_with(self: &Rc<Self>, jobs: &[Job], making: &Making<'_>, site: &Building, share: &share::Share) -> bool {
        if !share.is_job_open(jobs) {
            return false;
        }
        let mut did_any = false;
        for job in self.jobs_for_us(making, share).into_iter().filter(|j| jobs.contains(j)) {
            let Some(shift) = share.take_on(job) else { continue };
            did_any = true;
            let yard = self.yard_of(site).await;
            // What we've dug would leave no room for wood, food or tools, and get thrown away.
            if let Some(yard) = yard.filter(|_| self.bag.free_slots() < ROOM) {
                self.go_to_yard(&yard).await;
                self.fill_chests(&yard).await;
            }
            let went_well = match (yard, job) {
                (None, _) => false,
                (Some(yard), Job::Chests) => self.supply_chests(&yard, share).await,
                (Some(yard), Job::Food) => self.supply_food(&yard, share).await,
                (Some(yard), Job::Tools) => self.supply_tools(&yard, share).await,
                (Some(yard), Job::Stairs) => self.supply_stairs(making, site, &yard).await,
                (Some(_), Job::Order) => self.supply_order(making, site).await,
                (Some(yard), Job::Floor) => self.supply_floor(&yard).await,
            };
            shift.rest(match (went_well, job) {
                (true, Job::Stairs) => FOR_GOOD,
                (true, Job::Floor) => LEVEL_FOR,
                (true, _) => ENOUGH_FOR,
                (false, _) => FAILED_FOR,
            });
        }
        did_any
    }

    /// Keeps a few empty chests ready in every row. Returns false if we can't.
    async fn supply_chests(self: &Rc<Self>, yard: &Yard, share: &share::Share) -> bool {
        let mut has_begun = false;
        for trip in 0..TRIPS {
            self.go_to_yard(yard).await;
            let lacking = self.rows_short_of_chests(yard, share.builders());
            if lacking.is_empty() || share.is_all_done() {
                return true;
            }
            if !has_begun {
                has_begun = true;
                self.log("My job for now: wood and chests for those who build");
                self.fill_chests(yard).await;
            }
            self.now("Making chests for those who build");
            // The first few quickly, as somebody may be waiting.
            let wanted = lacking.len().min(if trip == 0 { AT_ONCE / 4 } else { AT_ONCE });
            if self.count("chest") == 0 && share.has_chests_to_hand() {
                return true; // whoever has some puts them down
            }
            if self.count("chest") < wanted as i32 && !share.has_chests_to_hand() {
                self.try_for("chest", wanted as i32).await;
                self.pack_up().await;
                self.go_to_yard(yard).await;
            }
            let mut placed = 0;
            // The others have filled some more by now, so we look again.
            for family in self.rows_short_of_chests(yard, share.builders()).into_iter().take(self.count("chest").max(0) as usize) {
                placed += usize::from(self.put_chest_ahead(yard, family).await.is_some());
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
            // What's left from an earlier trip goes there first.
            if self.bag.meals() >= FULL && self.bring_to_builders().await {
                continue;
            }
            let had = self.food_in_bag();
            self.tend_field(yard, share).await;
            if self.food_in_bag() > had {
                // What we've harvested only has to be cooked, and it isn't worth a trip for fuel to do the last few as well.
                let _ = self.gather_food(self.food_in_bag() * MOST_OF_IT).await;
                if self.bring_to_builders().await {
                    continue;
                }
            }
            // Having walked far for nothing, we look on from there: the next one to go would only see the same land again.
            for _ in 0..SEARCHES {
                if self.gather_food(had + FULL).await.is_ok() || self.food_in_bag() > had || share.is_all_done() {
                    break;
                }
            }
            if self.food_in_bag() <= had {
                return false;
            }
            if !self.bring_to_builders().await {
                return false;
            }
        }
        true
    }

    /// Harvests what's ripe on the land around the chests of a site, and sows more where there's water beside the soil. It
    /// takes half an hour to grow, so until then the food comes from elsewhere.
    async fn tend_field(self: &Rc<Self>, yard: &Yard, share: &share::Share) {
        self.go_to_yard(yard).await;
        let around = Cuboid { min: yard.pos(), max: yard.pos() }.grown(FIELD);
        let _field = self.work.gather.keep_to(around);
        let is_ours = |p: Pos| around.contains(p) && !self.is_in_building(p);
        let grows = |ripe: bool| {
            let is_crop = |k: &Kind| crop(k.name).is_some() && (!ripe || is_ripe(k));
            self.world.borrow().find_where(is_crop, is_ours, middle(yard.pos()), MOST_PLANTS).len()
        };
        if grows(true) > 0 {
            let total = Cell::new(0);
            if let Err(why) = self.harvest_all(&total).await {
                self.log(format!("The field by the site: {why}"));
            }
            self.log(format!("Harvested {} by the site", total.get()));
        }
        let short = (share.builders() * PLANTS_EACH).min(MOST_PLANTS).saturating_sub(grows(false));
        if short == 0 || self.find_plot(&FxHashSet::default()).is_none() {
            return;
        }
        let mut left = short.min(SOWN_AT_ONCE) as i32;
        let before = left;
        // What feeds the most first.
        for seed in ["potato", "carrot", "wheat_seeds"] {
            if left > 0 && self.count(seed) < left {
                self.take_at_site(yard, seed, left - self.count(seed)).await;
            }
            // With nothing else to sow, there are seeds in the grass.
            let count = match self.count(seed).min(left) {
                0 if seed == "wheat_seeds" && left == before => left.min(FROM_GRASS),
                n => n,
            };
            if count > 0 {
                if let Err(why) = self.plant(seed, count).await {
                    self.log(format!("No field by the site: {why}"));
                    break;
                }
                left -= count;
            }
        }
        self.pack_up().await;
    }

    /// Keeps a few new stone tools in the chests by the site. Returns false if we can't.
    async fn supply_tools(self: &Rc<Self>, yard: &Yard, share: &share::Share) -> bool {
        for _ in 0..TRIPS {
            let chests = self.chests_by_site(yard.pos());
            let there = |tool: &str| chests.iter().filter_map(|c| c.items.get(tool)).map(|pile| pile.count).sum::<i32>();
            let short = SPARE.map(|(tool, per)| {
                let wanted = (share.builders() as i32 / per).clamp(FEWEST_SPARE, MOST_SPARE);
                // Shovels are needed all the same: soil takes a pickaxe as long as a bare hand.
                let is_needless = tool == "stone_pickaxe" && share.has_picks_to_hand();
                (tool, if is_needless { 0 } else { (wanted - there(tool)).clamp(0, TOOLS_AT_ONCE) })
            });
            if short.iter().all(|s| s.1 == 0) || share.is_all_done() {
                return true;
            }
            self.log("My job for now: tools for those who build");
            for (tool, n) in short.into_iter().filter(|s| s.1 > 0) {
                self.try_for(tool, self.count(tool) + n).await;
            }
            self.pack_up().await;
            self.go_to_yard(yard).await;
            let put = self.put_tools_by(yard, &short).await;
            self.log(format!("Put {put} tools in the chests by the site"));
            if put == 0 {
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
        assert_eq!(hands_for(Job::Chests, 3, 700_000), 0, "a few do it all themselves");
        assert_eq!(hands_for(Job::Chests, 20, 500), 0, "a house needs no chests");
        assert_eq!(hands_for(Job::Food, 5, 10_000), 1);
        assert_eq!(hands_for(Job::Chests, 95, 700_000), 4);
        assert_eq!(hands_for(Job::Tools, 95, 700_000), 2);
        assert_eq!(hands_for(Job::Food, 86, 700_000), 8);
        assert_eq!(hands_for(Job::Chests, 400, 700_000), 5);
    }
}
