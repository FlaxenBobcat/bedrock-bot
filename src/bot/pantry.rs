//! Food for those who build: bots told to gather food bring it to the chests by the site and go back for more, and the ones
//! at work there eat from those instead of each going out to hunt.

use std::rc::Rc;

use super::Bot;
use super::buildings::Yard;
use super::food::meals_in;
use super::planner::{Token, fits};
use super::stores::{Chest, away};
use super::travel::apart;
use crate::path::router::Goal;

/// How far off the chests of a site may be, along the ground: a big one is this wide.
const REACH: f64 = 400.0;
/// The same for bringing food there: a search for it can end a long way off.
const FAR: f64 = 2000.0;
/// What a builder takes at a time, in hunger points, so that there's some left for the next.
const SHARE: f64 = 40.0;
/// Below this much hunger, and with nothing to eat, a builder goes to see what there is.
const HUNGRY: f64 = 14.0;
/// Ticks between two looks for something to eat, and after one that came to nothing.
const OFTEN: i64 = 200;
const NOTHING: i64 = 1200;
/// The same for taking things to the chests, in case nothing went in.
const NO_ROOM: i64 = 1200;
/// How much stays with us of what the errand is for: two stacks. A bag full of cobblestone has no room for a pickaxe.
const KEPT: i32 = 128;

/// The chest to eat from: the nearest with a share in it, or else the one with the most.
fn chest_to_eat_from(chests: Vec<Chest>, far: impl Fn(&Chest) -> f64) -> Option<Chest> {
    let with_food = chests.into_iter().map(|c| (meals_in(&c), c)).filter(|c| c.0 > 0.0);
    with_food.min_by(|(a, c), (b, d)| SHARE.min(*b).total_cmp(&SHARE.min(*a)).then(far(c).total_cmp(&far(d)))).map(|c| c.1)
}

impl Bot {
    /// The chests of the nearest site that isn't finished.
    pub(super) fn yard_near(&self) -> Option<Yard> {
        self.yard_within(REACH)
    }

    fn yard_within(&self, range: f64) -> Option<Yard> {
        let (server, dimension, here) = (self.life.settings.server(), self.world.borrow().dimension, self.feet());
        let all = self.life.buildings.all();
        let yards = all.iter().filter(|b| !b.done && b.server == server && b.dimension == dimension).filter_map(|b| b.yard);
        let far = |y: &Yard| apart(y.pos(), here);
        yards.filter(|y| far(y) <= range).min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// With a full bag, on an errand for something we're building: takes what we don't need to the chests by the site, so
    /// that it isn't thrown on the ground. `wanted` stays with us. Returns whether there's room now.
    pub(super) async fn store_at_site(self: &Rc<Self>, wanted: &[Token]) -> bool {
        let next = &self.work.store_next;
        if self.work.opens.borrow().is_none() || !self.life.settings.auto_store || self.tick.get() < next.get() {
            return false;
        }
        let Some(yard) = self.yard_near() else { return false };
        // Making another chest there may take us here again, and then there's only the ground left.
        next.set(self.tick.get() + NO_ROOM);
        let before = self.work.needed.borrow().clone();
        let names = self.bag.slot_names();
        let ours = names.iter().filter(|n| !n.is_empty() && wanted.iter().any(|w| fits(w, n))).map(|&n| (n, KEPT));
        self.work.needed.borrow_mut().extend(ours);
        Box::pin(self.fill_chests(&yard)).await;
        self.work.needed.replace(before);
        let has_room = self.bag.free_slots() >= 2;
        if has_room {
            next.set(0);
        }
        has_room
    }

    /// In the middle of digging: gets something to eat when we're hungry and have nothing. First from the chests by the site,
    /// and only then from wherever else there is some.
    pub(super) async fn eat_at_site(self: &Rc<Self>) {
        let next = &self.work.gather.next.feed;
        if next.get() > self.tick.get() || self.hunger.get() > HUNGRY || self.bag.meals() > 0.0 || !self.life.settings.auto_food {
            return;
        }
        let here = self.feet();
        let yard = self.yard_near().map(|y| y.pos());
        let chest = yard.and_then(|y| chest_to_eat_from(self.chests_by_site(y), |c| away(c.pos(), here)));
        let Some(chest) = chest else {
            self.feed().await;
            return;
        };
        // So that what's left in it gets written down.
        self.work.yard.set(yard);
        if let Err(why) = self.take_meals(chest.pos(), SHARE).await {
            self.log(format!("Nothing from the chest: {why}"));
        }
        next.set(self.tick.get() + if self.bag.meals() > 0.0 { OFTEN } else { NOTHING });
    }

    /// Brings the food we've gathered to a site where others are at work. Returns whether there is one, and it's there.
    pub(super) async fn bring_to_builders(self: &Rc<Self>) -> bool {
        let Some(yard) = self.yard_within(FAR).filter(|y| self.has_builders_near(y.pos(), REACH)) else { return false };
        let [x, y, z] = yard.at;
        self.say(format!("Bringing the food to the chests by the site at {x}, {y}, {z}, for those who build there."));
        let before = self.bag.meals();
        if apart(self.feet(), yard.pos()) > 32.0 {
            self.travel_far(Goal::near(yard.pos(), 8.0, 64), yard.pos()).await;
        }
        self.fill_chests(&yard).await;
        self.bag.meals() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::stores::Pile;
    use crate::proto::pos;

    #[test]
    fn eats_from_the_nearest_chest_with_enough() {
        let chest = |x: i32, name: &str, count: i32| {
            let mut c = Chest::new(pos(x, 64, 0), 0, "chest", &[], |_| "");
            c.items.insert(name.into(), Pile { count, slots: 1 });
            c
        };
        let choose = |chests: Vec<Chest>| chest_to_eat_from(chests, |c| f64::from(c.pos().x)).map(|c| c.pos().x);
        assert_eq!(choose(vec![chest(1, "cobblestone", 64)]), None);
        assert_eq!(choose(vec![chest(1, "cobblestone", 64), chest(9, "bread", 64), chest(5, "bread", 64)]), Some(5));
        assert_eq!(choose(vec![chest(1, "bread", 1), chest(9, "bread", 64)]), Some(9), "a single loaf isn't worth it");
        assert_eq!(choose(vec![chest(1, "bread", 1)]), Some(1), "unless that's all there is");
    }
}
