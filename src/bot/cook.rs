//! One bot of each shared home looks after the food for all of them: it harvests, hunts, cooks and keeps meals in the
//! chests. The others eat from those. Everyone works out for themselves who it is, so when it leaves or gets an order,
//! the next one takes over.

use std::rc::Rc;

use super::Bot;
use super::food::{meal_points, meals_in};
use super::household::Household;
use super::stores::Chest;
use super::work::Outcome;

/// So much food for everyone who lives there, in points, should be in the chests: about eight steaks.
const EACH: f64 = 64.0;
/// And at least this much.
const LARDER: f64 = 160.0;
/// From so many in a home on, the food for them comes before the iron gear of the one who sees to it.
const MANY: usize = 5;
/// The most that's gathered before it goes in the chests.
const AT_ONCE: f64 = 120.0;
/// With less than this in the bag it's time to get some, up to `FULL`, if there's as much as that in the chests.
const LOW: f64 = 24.0;
const FULL: f64 = 80.0;

/// Who looks after the food: whoever has been picked, or else the one who has lived there longest. `can`: whether a bot
/// is there and has nothing else to do.
fn choose(home: &Household, can: impl Fn(&str) -> bool) -> Option<&str> {
    let picked = home.cook.as_deref().filter(|name| home.members.iter().any(|m| m.name == *name));
    picked.into_iter().chain(home.members.iter().map(|m| &*m.name)).find(|name| can(name))
}

impl Bot {
    /// Who looks after the food in the home we share.
    fn cook_at_home(&self) -> Option<String> {
        let home = self.household()?;
        choose(&home, |name| self.is_on_its_own(name)).map(str::to_owned)
    }

    pub(super) fn is_cook(&self) -> bool {
        self.cook_at_home().is_some_and(|name| *name == *self.life.player())
    }

    /// Living alone, it's no more pressing than anything else.
    pub(super) fn cooks_for_others(&self) -> bool {
        self.is_cook() && self.household().is_some_and(|h| h.members.len() > 1)
    }

    /// Whether the food for the others can't wait for our own iron gear: there are many of them, or a player wants a cook.
    /// A few find enough on the way.
    pub(super) fn cooks_for_many(&self) -> bool {
        self.is_cook() && self.household().is_some_and(|h| h.members.len() >= MANY || h.cook.is_some())
    }

    /// Somebody else sees to the food.
    pub(super) fn has_cook(&self) -> bool {
        self.cook_at_home().is_some_and(|name| *name != *self.life.player())
    }

    /// `cook on`: this one is to look after the food at home. `cook off`: they work it out among themselves.
    pub(super) fn order_cook(&self, args: &[&str]) {
        let me = self.life.player().to_string();
        let Some(home) = self.household() else { return self.refuse("I don't share a home yet. Say settle first.") };
        let on = match args {
            [] => {
                return self.say(match self.cook_at_home() {
                    Some(name) if name == me => "I look after the food for our home.".into(),
                    Some(name) => format!("{name} looks after the food for our home."),
                    None => "Nobody looks after the food at the moment. Somebody will who has goals turned on and no other work.".to_owned(),
                });
            }
            ["on"] => true,
            ["off"] => false,
            _ => return self.usage("cook [on|off]"),
        };
        let changed = self.life.households.change(|all| {
            if let Some(home) = all.homes.iter_mut().find(|h| h.id == home.id) {
                if on {
                    home.cook = Some(me.clone());
                } else if home.cook.as_deref() == Some(&me) {
                    home.cook = None;
                }
            }
        });
        match changed {
            Err(e) => self.refuse(format!("I can't write down who looks after the food: {e}")),
            Ok(()) if !on => self.say("Then whoever has lived here longest looks after the food."),
            Ok(()) if self.life.on_its_own.get() => self.say("I'll look after the food for our home."),
            Ok(()) => self.say("I'll look after the food for our home once you say \"goals on\"."),
        }
    }

    fn food_at_home(&self) -> f64 {
        self.chests_at_home().iter().map(meals_in).sum()
    }

    /// The meals that are ready in the chests, the most filling first.
    fn meals_at_home(&self) -> Vec<(String, i32)> {
        let mut meals: Vec<(String, i32)> = Vec::new();
        for (name, count) in self.chests_at_home().iter().flat_map(|c: &Chest| c.items.iter().map(|(name, pile)| (name, pile.count))) {
            match meals.iter_mut().find(|m| m.0 == *name) {
                Some(m) => m.1 += count,
                None if meal_points(name) > 0.0 => meals.push((name.clone(), count)),
                None => {}
            }
        }
        meals.sort_by(|a, b| meal_points(&b.0).total_cmp(&meal_points(&a.0)));
        meals
    }

    /// Whether the chests at home have enough to eat for those who live there.
    pub(super) fn is_larder_full(&self) -> bool {
        let mouths = self.household().map_or(1, |h| h.members.len());
        self.food_at_home() >= (EACH * mouths as f64).max(LARDER)
    }

    /// Whether we're short of food and can get some at home.
    pub(super) fn should_eat_at_home(&self) -> bool {
        self.bag.meals() < LOW && self.has_meals_at_home()
    }

    pub(super) fn has_meals_at_home(&self) -> bool {
        self.meals_at_home().iter().map(|m| meal_points(&m.0) * f64::from(m.1)).sum::<f64>() >= LOW
    }

    /// Goes home and takes enough to eat for a while.
    pub(super) async fn eat_at_home(self: &Rc<Self>) -> Outcome {
        self.go_to_chests().await?;
        self.look_in_chests(0).await;
        self.take_meals_out(FULL).await;
        Ok(())
    }

    /// Takes meals out of the chests at home until we have so many points of them.
    async fn take_meals_out(self: &Rc<Self>, enough: f64) {
        for (name, _) in self.meals_at_home() {
            let missing = ((enough - self.bag.meals()) / meal_points(&name)).ceil() as i32;
            if missing > 0 {
                self.take_from_stock(&name, missing).await;
            }
        }
    }

    /// Harvests what's ripe at home, cooks what's raw, gets more, and puts it all in the chests.
    pub(super) async fn fill_larder(self: &Rc<Self>) -> Outcome {
        self.go_to_chests().await?;
        self.look_in_chests(0).await;
        self.harvest_unasked().await;
        for token in super::food::raw_kinds() {
            self.take_from_stock(token, 32).await;
        }
        let result = if self.is_larder_full() { Ok(()) } else { self.gather_for_home(self.bag.meals() + AT_ONCE).await };
        self.come_up().await;
        self.go_to_chests().await?;
        self.put_away(None).await;
        // A bag's own food stays in it otherwise, and this is for everyone. A few to eat on the way come out again.
        let mut meals: Vec<_> = self.bag.slot_names().into_iter().filter(|name| meal_points(name) > 0.0).collect();
        meals.sort_unstable();
        meals.dedup();
        for meal in meals {
            self.put_away(Some(meal)).await;
        }
        self.take_meals_out(LOW).await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::household::Settlement;

    #[test]
    fn the_next_one_takes_over() {
        let mut all = Settlement::default();
        for name in ["Ann", "Bob", "Cid"] {
            all.join(name, [0, 0], 10, None);
        }
        let home = &mut all.homes[0];
        assert_eq!(choose(home, |_| true), Some("Ann"));
        assert_eq!(choose(home, |n| n != "Ann"), Some("Bob"), "she left, or has other work");
        home.cook = Some("Cid".into());
        assert_eq!(choose(home, |_| true), Some("Cid"));
        assert_eq!(choose(home, |n| n != "Cid"), Some("Ann"));
        home.cook = Some("Gone".into());
        assert_eq!(choose(home, |_| true), Some("Ann"), "it doesn't live here any more");
        assert_eq!(choose(home, |_| false), None);
    }
}
