//! Offering a player what they run low on: food, a totem, or a new tool for one that's about to break. Only to a player
//! we're with or listen to who is close by, only what we can spare, and not again for a good while.

use std::cell::RefCell;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, is_spent, spaced};
use super::food::meal_points;
use super::handover::is_of;
use super::planner::tool_level;
use super::talk::Doubt;
use super::walk::distance;
use crate::game::physics::EYE;
use crate::proto::vec3;

/// How often we look them over, in ticks.
const EVERY: i64 = 40;
/// Offered once, we don't bring it up again for so long.
const NOT_AGAIN: i64 = 12000;
/// As close as they have to be.
const CLOSE: f64 = 8.0;

/// What we can tell about them.
pub struct Signs {
    pub health: f64,
    pub hunger: f64,
    pub has_totem: bool,
    /// The kind of tool in their hand that's about to break.
    pub worn_out: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    Totem,
    Food,
    Tool(&'static str),
}

impl Need {
    fn question(self) -> &'static str {
        match self {
            Need::Totem => "You're badly hurt. Want a totem?",
            Need::Food => "You look like you could eat. Want some food?",
            Need::Tool(_) => "That tool of yours is about to break. Want a spare?",
        }
    }
}

/// What they're short of, the most urgent first.
fn needs_of(signs: &Signs) -> Vec<Need> {
    let mut needs = Vec::new();
    if signs.health <= 6.0 && !signs.has_totem {
        needs.push(Need::Totem);
    }
    if signs.health <= 10.0 || signs.hunger <= 10.0 {
        needs.push(Need::Food);
    }
    needs.extend(signs.worn_out.map(Need::Tool));
    needs
}

/// One stack in our bag.
struct Stack {
    name: &'static str,
    count: i32,
    is_spent: bool,
}

/// What we'd hand over for a need, and how many, if we can do without it.
fn spare(need: Need, bag: &[Stack]) -> Option<(&'static str, i32)> {
    let total = |name| bag.iter().filter(|s| s.name == name).map(|s| s.count).sum::<i32>();
    match need {
        Need::Totem => (total("totem_of_undying") >= 2).then_some(("totem_of_undying", 1)),
        Need::Food => {
            let food = bag.iter().filter(|s| meal_points(s.name) > 0.0).map(|s| (s.name, total(s.name))).max_by_key(|f| f.1)?;
            (food.1 >= 6).then_some((food.0, (food.1 / 2).min(8)))
        }
        Need::Tool(kind) => {
            let mut tools: Vec<&Stack> = bag.iter().filter(|s| !s.is_spent && is_of(kind, s.name)).collect();
            tools.sort_by_key(|s| std::cmp::Reverse(tool_level(s.name, kind)));
            // The best one stays with us.
            tools.get(1).map(|s| (s.name, 1))
        }
    }
}

/// When we offered what to whom.
#[derive(Default)]
pub struct Offers(RefCell<FxHashMap<(String, Need), i64>>);

impl Offers {
    fn is_due(&self, player: &str, need: Need, tick: i64) -> bool {
        self.0.borrow().get(&(player.to_lowercase(), need)).is_none_or(|&at| tick - at >= NOT_AGAIN)
    }

    fn made(&self, player: &str, need: Need, tick: i64) {
        self.0.borrow_mut().insert((player.to_lowercase(), need), tick);
    }
}

impl Bot {
    /// Looks over the players with us, and offers one of them what they need.
    pub fn offer_help(self: &Rc<Self>) {
        let is_busy = self.is_working() || self.is_dead.get() || self.was_hurt(200);
        if self.tick.get() % EVERY != 0 || is_busy {
            return;
        }
        let close: Vec<_> = {
            let players = self.players.borrow();
            let near = |p: &&super::entities::Player| !p.gone && distance(p.pos, self.position.get()) <= CLOSE;
            players.iter().filter(near).map(|p| (p.name.clone(), p.id, p.pos)).collect()
        };
        for (name, id, pos) in close {
            let Some(signs) = id.and_then(|id| self.signs_of(id)) else { continue };
            if !self.is_with(&name) || !self.can_see(vec3(pos.x, pos.y - EYE, pos.z)) {
                continue;
            }
            let stacks = self.stacks();
            let wanted = needs_of(&signs).into_iter().filter(|&n| self.offers.is_due(&name, n, self.tick.get()));
            let Some((need, (item, count))) = wanted.filter_map(|n| spare(n, &stacks).map(|s| (n, s))).next() else { continue };
            let give = vec!["give".to_owned(), item.to_owned(), count.to_string(), name.clone()];
            if self.offer(&name, Doubt::offer(need.question(), give)) {
                self.log(format!("Offered {name} {count} {} for {need:?}", spaced(item)));
                self.offers.made(&name, need, self.tick.get());
            }
            return;
        }
    }

    /// Whether a player is one we look after: one we're with, or listen to, and not another bot.
    pub(super) fn is_with(&self, name: &str) -> bool {
        let is_beside = self.course.following().as_deref() == Some(name) || self.course.ward().as_deref() == Some(name);
        is_beside || self.life.listeners.include(name) && !self.life.friends.include(name)
    }

    fn signs_of(&self, id: u64) -> Option<Signs> {
        let other = self.senses.other(id)?;
        Some(Signs {
            health: other.health,
            hunger: other.hunger,
            has_totem: other.offhand == "totem_of_undying" || other.held == "totem_of_undying",
            worn_out: other.worn_out,
        })
    }

    fn stacks(&self) -> Vec<Stack> {
        let names = self.bag.slot_names();
        let stack = |slot: usize| {
            let item = self.bag.item(Slot::Bag(slot));
            let name = names[slot];
            (!item.is_empty() && !self.owed.holds(name)).then(|| Stack { name, count: item.count.into(), is_spent: is_spent(name, &item) })
        };
        (0..BAG_SIZE).filter_map(stack).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(health: f64, hunger: f64, has_totem: bool, worn_out: Option<&'static str>) -> Signs {
        Signs { health, hunger, has_totem, worn_out }
    }

    #[test]
    fn needs_are_read_from_how_they_are_doing() {
        assert_eq!(needs_of(&signs(20.0, 20.0, false, None)), []);
        assert_eq!(needs_of(&signs(20.0, 8.0, false, None)), [Need::Food]);
        assert_eq!(needs_of(&signs(5.0, 20.0, false, None)), [Need::Totem, Need::Food]);
        assert_eq!(needs_of(&signs(5.0, 20.0, true, Some("pickaxe"))), [Need::Food, Need::Tool("pickaxe")]);
    }

    #[test]
    fn only_what_we_can_do_without_is_offered() {
        let stack = |name, count| Stack { name, count, is_spent: false };
        assert_eq!(spare(Need::Food, &[stack("bread", 5)]), None, "too little to share");
        assert_eq!(spare(Need::Food, &[stack("bread", 4), stack("apple", 7), stack("bread", 20)]), Some(("bread", 8)));
        assert_eq!(spare(Need::Totem, &[stack("totem_of_undying", 1)]), None);
        assert_eq!(spare(Need::Totem, &[stack("totem_of_undying", 1), stack("totem_of_undying", 1)]), Some(("totem_of_undying", 1)));
        assert_eq!(spare(Need::Tool("pickaxe"), &[stack("iron_pickaxe", 1)]), None, "our only one");
        let two = [stack("stone_pickaxe", 1), stack("diamond_pickaxe", 1), stack("iron_pickaxe", 1)];
        assert_eq!(spare(Need::Tool("pickaxe"), &two), Some(("iron_pickaxe", 1)));
        let worn = [stack("iron_pickaxe", 1), Stack { name: "iron_pickaxe", count: 1, is_spent: true }];
        assert_eq!(spare(Need::Tool("pickaxe"), &worn), None, "a worn out spare is none");
    }

    #[test]
    fn an_offer_is_not_made_again_for_a_while() {
        let offers = Offers::default();
        assert!(offers.is_due("Alex", Need::Food, 100));
        offers.made("Alex", Need::Food, 100);
        assert!(!offers.is_due("alex", Need::Food, 100 + NOT_AGAIN - 1));
        assert!(offers.is_due("Alex", Need::Totem, 101) && offers.is_due("Alex", Need::Food, 100 + NOT_AGAIN));
    }
}
