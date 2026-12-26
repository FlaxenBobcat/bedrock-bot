//! Clears out the bag when there's nothing to do and no chest at home to put things in: drops junk, and gear that we
//! have better of. Whatever is enchanted, has a name, belongs to someone or was asked for stays.

use std::rc::Rc;

use super::Bot;
use super::bag::{Slot, armour_of, enchantments, is_spent, own_name, spaced};
use super::chests::is_chest;
use super::hands::is_junk;
use super::housekeeping::FILLING_UP;
use super::planner::{fits, level_of};
use super::script::wait;
use super::stores::away;
use super::travel::apart;
use crate::path::router::Goal;
use crate::proto::packets::Item;

/// Ticks with nothing to do before we start, and with a bag that's filling up.
const LEFT_ALONE: i64 = 2400;
const SETTLED: i64 = 200;
/// Ticks between two looks.
const OFTEN: i64 = 200;
/// The same when we picked it all up again.
const LATER: i64 = 6000;
/// How far we walk away from what we've thrown.
const AWAY: f64 = 8.0;
/// Near a home with a chest, things go in there.
const CLOSE: f64 = 48.0;

/// What sort of gear it is, and how good. Gold is left out: piglins leave whoever wears it alone.
fn grade(name: &str) -> Option<(&str, f64)> {
    let (material, kind) = name.rsplit_once('_')?;
    if material == "golden" {
        return None;
    }
    if let Some((_, points)) = armour_of(name) {
        return Some((kind, points));
    }
    let level = level_of(material);
    (level > 0 && matches!(kind, "sword" | "pickaxe" | "axe" | "shovel" | "hoe")).then_some((kind, level.into()))
}

/// Which of the first `carried` things are plain gear that we have better of. The rest is what we wear.
fn outclassed(all: &[(&str, &Item)], carried: usize) -> Vec<usize> {
    let is_plain = |item: &Item| enchantments(item).is_empty() && own_name(item).is_empty();
    let better = |kind: &str, than: f64| all.iter().any(|(name, item)| !is_spent(name, item) && grade(name).is_some_and(|g| g.0 == kind && g.1 > than));
    let is_out = |&s: &usize| is_plain(all[s].1) && grade(all[s].0).is_some_and(|(kind, points)| better(kind, points));
    (0..carried).filter(is_out).collect()
}

impl Bot {
    /// The slots with gear in the bag that we have better of.
    pub(super) fn worse_gear(&self) -> Vec<usize> {
        let items = self.bag.items();
        let worn: Vec<Item> = (0..4).map(|i| self.bag.item(Slot::Armour(i)).clone()).collect();
        let all: Vec<(&str, &Item)> = items.iter().chain(&worn).map(|i| (self.bag.name_of(i), i)).collect();
        outclassed(&all, items.len())
    }

    /// What we can do without.
    fn clutter(&self) -> Vec<usize> {
        let names = self.bag.slot_names();
        let worse = self.worse_gear();
        let is_clutter = |s: &usize| worse.contains(s) || is_junk(names[*s]) && !names[*s].ends_with("_sapling");
        let is_asked_for = |s: &usize| self.life.asked.borrow().iter().any(|token| fits(token, names[*s]));
        let is_needed = |s: &usize| self.work.needed.borrow().iter().any(|n| fits(n.0, names[*s]));
        self.loot(None).into_iter().filter(|s| is_clutter(s) && !is_asked_for(s) && !is_needed(s)).collect()
    }

    /// With nothing to do, clears out the bag. Returns whether it does.
    pub(super) fn declutter(self: &Rc<Self>) -> bool {
        let (tick, idle) = (self.tick.get(), self.idle_ticks());
        if tick % OFTEN != 0 || tick < self.work.clutter_next.get() || idle < SETTLED || !self.is_free() || self.life.stays_put.get() || self.duel_with().is_some() {
            return false;
        }
        if idle < LEFT_ALONE && self.bag.free_slots() > FILLING_UP {
            return false;
        }
        let is_home = self.home().is_some_and(|h| away(self.feet(), h) <= CLOSE && is_chest(self.block_name(h)));
        if self.life.settings.auto_store && is_home && !self.is_home_elsewhere() || self.clutter().is_empty() {
            return false;
        }
        self.start_job("clearing out its bag", true, |bot| async move {
            // Where there's a site with chests, things go in there.
            if bot.life.settings.auto_store && let Some(yard) = bot.yard_near() {
                bot.now("Taking what I don't need to the chests by the site");
                if bot.fill_chests(&yard).await {
                    bot.work.clutter_next.set(bot.tick.get() + LATER);
                    return Ok(());
                }
            }
            let things: Vec<(usize, u16)> = bot.clutter().into_iter().map(|s| (s, bot.bag.items()[s].count)).collect();
            let names: Vec<&str> = things.iter().map(|t| bot.bag.name_in(Slot::Bag(t.0))).collect();
            let list = things.iter().zip(&names).map(|(t, name)| format!("{} {}", t.1, spaced(name))).collect::<Vec<_>>().join(", ");
            bot.now(format!("Throwing away {list}"));
            let from = bot.feet();
            bot.throw_all(&things).await;
            bot.leave_lying(&names);
            // It lands at our feet, and after two seconds we'd have it again.
            let goal = Goal { reached: Rc::new(move |p| apart(p, from) >= AWAY), guess: Rc::new(move |p| (AWAY - apart(p, from)).max(0.0)) };
            bot.tread(goal).await;
            wait(8).await;
            bot.leave_lying(&names);
            let is_back = !bot.clutter().is_empty();
            bot.work.clutter_next.set(bot.tick.get() + if is_back { LATER } else { OFTEN });
            Ok(())
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worse(carried: &[&str], worn: &[&str]) -> Vec<usize> {
        let item = Item { count: 1, ..Item::default() };
        let all: Vec<(&str, &Item)> = carried.iter().chain(worn).map(|&n| (n, &item)).collect();
        outclassed(&all, carried.len())
    }

    #[test]
    fn only_gear_that_we_have_better_of_goes() {
        assert_eq!(worse(&["stone_pickaxe", "iron_pickaxe", "iron_pickaxe", "stone_axe"], &[]), [0], "a spare one stays, and so does the only axe");
        assert_eq!(worse(&["iron_helmet", "leather_boots", "golden_helmet"], &["diamond_helmet", "iron_chestplate"]), [0]);
        assert_eq!(worse(&["diamond", "diamond_ore", "cooked_beef"], &["netherite_boots"]), [0usize; 0]);
    }
}
