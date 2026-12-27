//! Keeping house: looking in the chests around home, putting things away in the one where they belong, and fetching them
//! again. The chests are somebody's home, so we walk up to them without digging or building.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, spaced};
use super::chests::is_chest;
use super::handover::Wanted;
use super::orders::NO_HOME;
use super::planner::{Token, fits};
use super::build::wall;
use super::stores::{DOUBLE, AROUND_HOME, AROUND_SITE, Chest, away, best_for, is_whole, now, stock_text};
use super::travel::apart;
use super::walk::middle;
use super::work::{GiveUp, Outcome};
use crate::game::data::data;
use crate::game::kind::is_filler;
use crate::path::router::Goal;
use crate::proto::{Pos, pos};

/// How far from home we may be and still see to it unasked.
const CLOSE: f64 = 48.0;
/// Ticks with nothing to do before we look in the chests, and before we put things away: whoever sent us for something
/// may be about to ask for it.
const SETTLED: i64 = 200;
const LEFT_ALONE: i64 = 2400;
/// With this few free slots we don't wait for that.
pub(super) const FILLING_UP: usize = 9;
/// Ticks between two looks at whether there's anything to do, and after something came of it.
const OFTEN: i64 = 100;
const LATER: i64 = 6000;
/// Seconds before we look in a chest again.
const STALE: u64 = 3600;
/// How long a chest that we couldn't get into is left alone, in ticks.
const SHUT: i64 = 72000;
/// The most chests to go to in one go.
const ROUND: usize = 64;

/// Worth having along, a stack of each.
const KIT: [&str; 14] = [
    "crossbow",
    "trident",
    "mace",
    "shield",
    "bucket",
    "water_bucket",
    "torch",
    "fishing_rod",
    "flint_and_steel",
    "obsidian",
    "rail",
    "golden_rail",
    "tnt_minecart",
    "wind_charge",
];
/// Worth having along, however many there are.
const LIFE_SAVERS: [&str; 5] = ["totem_of_undying", "golden_apple", "enchanted_golden_apple", "ender_pearl", "end_crystal"];

#[derive(Default)]
pub struct House {
    /// Since when we've had nothing to do, and the last tick that was so.
    idle: Cell<(i64, i64)>,
    /// The tick to look again whether there's anything to do.
    next: Cell<i64>,
    /// Chests that we couldn't get into, and until when we leave them alone.
    shut: RefCell<FxHashMap<Pos, i64>>,
}

/// "64 cobblestone, 3 diamond"
fn listed(things: &BTreeMap<&'static str, i32>) -> String {
    let mut all: Vec<_> = things.iter().collect();
    all.sort_by_key(|t| (std::cmp::Reverse(*t.1), *t.0));
    all.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect::<Vec<_>>().join(", ")
}

/// Which slots hold something to put away: not what we use ourselves, and not what belongs to somebody else. `kept`: the
/// slots that are to stay anyhow.
fn spare_slots(names: &[&'static str], kept: &[usize], is_owed: impl Fn(&str) -> bool) -> Vec<usize> {
    let first = |name: &str| names.iter().position(|n| *n == name);
    let blocks = names.iter().position(|n| is_filler(n));
    let is_ours = |slot: usize, name: &str| {
        kept.contains(&slot)
            || LIFE_SAVERS.contains(&name)
            || (KIT.contains(&name) || name.ends_with("_bed") || name == "bed") && first(name) == Some(slot)
            || blocks == Some(slot)
    };
    (0..names.len()).filter(|&s| !names[s].is_empty() && !is_ours(s, names[s]) && !is_owed(names[s])).collect()
}

impl Bot {
    // ---- What we know ----

    /// The chests we know at home. Those that are gone are forgotten.
    pub fn chests_at_home(&self) -> Vec<Chest> {
        self.home().map_or_else(Vec::new, |home| self.chests_around(home))
    }

    /// The same around another place where we keep things.
    pub(super) fn chests_around(&self, home: Pos) -> Vec<Chest> {
        self.chests_within(home, AROUND_HOME)
    }

    /// The same beside a building site.
    pub(super) fn chests_by_site(&self, yard: Pos) -> Vec<Chest> {
        let is_near = |c: &Chest| away(c.pos(), yard) <= AROUND_SITE;
        let Some(site) = self.yard_near().filter(|y| y.walls && y.pos() == yard) else { return self.chests_within(yard, AROUND_SITE) };
        let mut chests = self.chests_within(yard, wall::farthest());
        chests.retain(|c| is_near(c) || wall::wall_of(&site, c.pos()).is_some());
        chests
    }

    fn chests_within(&self, home: Pos, range: f64) -> Vec<Chest> {
        let (stores, server) = (&self.life.stores, self.life.settings.server());
        let world = self.world.borrow();
        let is_gone = |c: &Chest| c.dimension == world.dimension && c.blocks().any(|p| world.at(p).is_some_and(|k| !is_chest(k.name)));
        let (gone, there): (Vec<Chest>, Vec<Chest>) = stores.around(&server, home, range).into_iter().partition(is_gone);
        if !gone.is_empty() {
            let places: Vec<Pos> = gone.iter().map(Chest::pos).collect();
            if let Err(why) = stores.forget(&server, world.dimension, &places) {
                self.log(why);
            }
        }
        there
    }

    /// How many of something are in the chests at home.
    pub(super) fn in_stock(&self, token: &str) -> i32 {
        self.chests_at_home().iter().map(|c| c.count(token)).sum()
    }

    /// Writes down what's in the chest that's open.
    pub(super) fn note_chest(&self, p: Pos) {
        let places = [(self.home(), AROUND_HOME), (self.work.yard.get(), AROUND_SITE)];
        let is_in_wall = || self.yard_near().is_some_and(|y| y.walls && wall::wall_of(&y, p).is_some());
        let is_ours = places.iter().any(|&(at, range)| at.is_some_and(|c| away(c, p) <= range)) || is_in_wall();
        let name = self.block_name(p);
        let chest = {
            let contents = self.bag.container();
            if !is_ours || !is_chest(name) || !is_whole(contents.len()) {
                return;
            }
            let chest = Chest::new(p, self.world.borrow().dimension, name, &contents, |i| self.bag.name_of(i));
            let mate = self.mate_in_wall(p).filter(|_| contents.len() >= DOUBLE);
            Chest { other: mate.map(|m| [m.x, m.y, m.z]), ..chest }
        };
        if let Err(why) = self.life.stores.put(&self.life.settings.server(), chest, &self.row_of(p)) {
            self.log(why);
        }
    }

    /// The chests side by side with this one that face the same way, in order. Any two next to each other may be joined.
    fn row_of(&self, p: Pos) -> Vec<Pos> {
        let world = self.world.borrow();
        let facing = |p: Pos| {
            let kind = world.at(p).filter(|k| is_chest(k.name) && k.name != "barrel")?;
            Some((kind.name, data().property(kind.state, "minecraft:cardinal_direction")?.as_str()?))
        };
        let Some(ours) = facing(p) else { return Vec::new() };
        let (dx, dz) = if matches!(ours.1, "north" | "south") { (1, 0) } else { (0, 1) };
        let beside = |n: i32| pos(p.x + dx * n, p.y, p.z + dz * n);
        let reach = |way: i32| (1..32).take_while(|n| facing(beside(n * way)) == Some(ours)).count() as i32;
        (-reach(-1)..=reach(1)).map(beside).collect()
    }

    fn is_shut(&self, p: Pos) -> bool {
        self.work.house.shut.borrow().get(&p).is_some_and(|&until| until > self.tick.get())
    }

    /// Whether a hopper touches it. Then it's part of a machine, and what we put in could end up anywhere.
    fn is_fed(&self, chest: &Chest) -> bool {
        const SIDES: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
        chest.blocks().any(|p| SIDES.iter().any(|s| self.block_name(pos(p.x + s.0, p.y + s.1, p.z + s.2)) == "hopper"))
    }

    /// The nearest chest at home that we haven't looked into since then. A trapped chest would set something off.
    fn next_to_read(&self, since: u64) -> Option<Pos> {
        let home = self.home()?;
        let known = self.chests_at_home();
        let dimension = self.world.borrow().dimension;
        let is_read = |p: Pos| known.iter().any(|c| c.dimension == dimension && c.covers(p) && c.seen >= since);
        let will_do = |p: Pos| away(p, home) <= AROUND_HOME && !self.is_shut(p) && self.may_go(p) && !is_read(p);
        let found = self.world.borrow().find_where(|k| is_chest(k.name) && k.name != "trapped_chest", will_do, middle(home), ROUND);
        let here = self.feet();
        found.into_iter().map(|f| f.0).min_by(|&a, &b| away(a, here).total_cmp(&away(b, here)))
    }

    /// The slots with something to put away. `also`: what we've been collecting, so all of that.
    pub(super) fn loot(&self, also: Option<Token>) -> Vec<usize> {
        let names = self.bag.slot_names();
        let mut loot = spare_slots(&names, &self.slots_to_keep(), |name| self.owed.holds(name) || matches!(name, "ladder" | "scaffolding"));
        if let Some(token) = also {
            loot.extend((0..BAG_SIZE).filter(|&s| !names[s].is_empty() && fits(token, names[s])));
            loot.sort_unstable();
            loot.dedup();
        }
        loot
    }

    // ---- Going there ----

    /// Gets to where the chests at home are.
    pub(super) async fn go_to_chests(self: &Rc<Self>) -> Outcome {
        let Some(home) = self.home() else { return GiveUp::because(NO_HOME) };
        if self.is_home_elsewhere() {
            return GiveUp::because("home is in another dimension");
        }
        if away(self.feet(), home) > AROUND_HOME && !self.travel(Goal::near(home, 8.0, 4), 12).await {
            return GiveUp::because("I can't get home. Clear the way, or show me another chest");
        }
        Ok(())
    }

    /// Walks up to a chest and opens it. One we can't get into is left alone for a while.
    async fn visit(self: &Rc<Self>, chest: Pos) -> Outcome<u8> {
        let result = if self.stroll_into_view(chest).await { self.look_inside(chest).await } else { GiveUp::because("there's no way to it") };
        if let Err(why) = &result {
            self.log(format!("Can't use the {} at {}, {}, {}: {why}", spaced(self.block_name(chest)), chest.x, chest.y, chest.z));
            self.close_screen();
            self.work.house.shut.borrow_mut().insert(chest, self.tick.get() + SHUT);
        }
        result
    }

    /// The same for one we know, from whichever side there's a way.
    pub(super) async fn visit_known(self: &Rc<Self>, chest: &Chest) -> Outcome<(Pos, u8)> {
        let mut result = GiveUp::because("there's no way to it");
        for p in chest.blocks() {
            if result.is_err() && !self.is_shut(p) {
                result = self.visit(p).await.map(|kind| (p, kind));
            }
        }
        result
    }

    /// Whether we could go to it now.
    pub(super) fn is_open_to_us(&self, chest: &Chest) -> bool {
        chest.dimension == self.world.borrow().dimension && self.may_go(chest.pos()) && !chest.blocks().all(|p| self.is_shut(p))
    }

    // ---- Looking, storing, fetching ----

    /// Looks in every chest at home that we haven't seen inside of since then.
    pub(super) async fn look_in_chests(self: &Rc<Self>, since: u64) {
        for _ in 0..ROUND {
            let Some(chest) = self.next_to_read(since) else { return };
            self.now("Looking in the chests");
            if self.visit(chest).await.is_ok() {
                self.leave_chest(chest);
                // One that we can't write down would come up again and again.
                if self.next_to_read(since) == Some(chest) {
                    self.work.house.shut.borrow_mut().insert(chest, self.tick.get() + SHUT);
                }
            }
        }
    }

    /// Puts away what we don't need ourselves, each thing where it belongs. Returns what went in.
    pub(super) async fn put_away(self: &Rc<Self>, also: Option<Token>) -> BTreeMap<&'static str, i32> {
        let mut stored: BTreeMap<&'static str, i32> = BTreeMap::new();
        let mut full: Vec<Pos> = Vec::new();
        for _ in 0..ROUND {
            let loot = self.loot(also);
            let home = self.home();
            let is_good = |c: &Chest| {
                let is_home = home.is_some_and(|h| c.covers(h));
                self.is_open_to_us(c) && !full.contains(&c.pos()) && (is_home || c.name != "trapped_chest" && !self.is_fed(c))
            };
            let chests: Vec<Chest> = self.chests_at_home().into_iter().filter(is_good).collect();
            let (names, here) = (self.bag.slot_names(), self.feet());
            // Where each thing goes, and then to the nearest of those places first.
            let places: Vec<(usize, &Chest)> = loot.iter().filter_map(|&s| Some((s, best_for(names[s], &chests, here)?))).collect();
            let nearest = places.iter().map(|p| p.1).min_by(|a, b| away(a.pos(), here).total_cmp(&away(b.pos(), here)));
            let Some(chest) = nearest else { break };
            let going: Vec<&'static str> = places.iter().filter(|p| p.1.at == chest.at).map(|p| names[p.0]).collect();
            self.now("Putting things away");
            let Ok((p, kind)) = self.visit_known(chest).await else { continue };
            let before: BTreeMap<&'static str, i32> = going.iter().map(|&n| (n, self.count(n))).collect();
            // Things may have changed places in the bag on the way.
            let loot = self.loot(also);
            self.store(kind, |slot| !loot.contains(&slot) || !going.contains(&self.bag.name_in(Slot::Bag(slot)))).await;
            self.leave_chest(p);
            let mut went_in = 0;
            for (name, had) in before {
                let n = had - self.count(name);
                if n > 0 {
                    *stored.entry(name).or_default() += n;
                    went_in += n;
                }
            }
            if went_in == 0 {
                full.push(chest.pos());
            }
        }
        if !stored.is_empty() {
            self.log(format!("Put away {}", listed(&stored)));
        }
        stored
    }

    /// Gets things out of the chests at home. Returns how many.
    pub(super) async fn take_from_stock(self: &Rc<Self>, token: &str, count: i32) -> i32 {
        let mut got = 0;
        let mut done: Vec<Pos> = Vec::new();
        let mut has_made_room = false;
        for _ in 0..ROUND {
            if got >= count {
                break;
            }
            if self.bag.free_slots() == 0 && !has_made_room {
                has_made_room = true;
                self.put_away(None).await;
            }
            let here = self.feet();
            let is_good = |c: &Chest| c.count(token) > 0 && self.is_open_to_us(c) && !done.contains(&c.pos());
            let mut chests: Vec<Chest> = self.chests_at_home().into_iter().filter(is_good).collect();
            chests.sort_by(|a, b| away(a.pos(), here).total_cmp(&away(b.pos(), here)));
            let Some(chest) = chests.first() else { break };
            self.now(format!("Getting {} from the chests", spaced(token)));
            done.push(chest.pos());
            let Ok((p, kind)) = self.visit_known(chest).await else { continue };
            let slots = self.bag.container().len();
            for slot in 0..slots {
                if got < count && fits(token, self.name_in_chest(slot)) {
                    got += self.take_out(kind, slot, count - got).await;
                }
            }
            self.leave_chest(p);
        }
        got
    }

    // ---- With nothing to do ----

    /// For how many ticks we've had nothing to do.
    pub(super) fn idle_ticks(&self) -> i64 {
        let ((since, last), tick) = (self.work.house.idle.get(), self.tick.get());
        if tick - last <= 1 { tick - since } else { 0 }
    }

    /// At home with nothing to do: looks in chests we don't know yet, and puts things away. Returns whether it does.
    pub(super) fn keep_house(self: &Rc<Self>) -> bool {
        let (house, tick) = (&self.work.house, self.tick.get());
        let (since, last) = house.idle.get();
        // A fight or a meal in between is no matter.
        let since = if self.is_free() && tick - last <= 200 { since } else { tick };
        house.idle.set((since, tick));
        if !self.life.settings.auto_store || !self.is_free() || tick < house.next.get() || tick - since < SETTLED {
            return false;
        }
        house.next.set(tick + OFTEN);
        let is_home = |h: &Pos| away(self.feet(), *h) <= CLOSE && is_chest(self.block_name(*h));
        if self.home().filter(is_home).is_none() || self.is_night() && self.is_poorly_equipped() {
            return false;
        }
        let from = self.feet();
        let has_unread = self.next_to_read(now().saturating_sub(STALE)).is_some();
        let may_store = tick - since >= LEFT_ALONE || self.bag.free_slots() <= FILLING_UP;
        if !has_unread && (!may_store || self.loot(None).is_empty()) {
            return false;
        }
        house.next.set(tick + LATER);
        let label = if has_unread { "looking in the chests" } else { "putting things away" };
        self.start_job(label, true, move |bot| async move {
            if has_unread {
                bot.look_in_chests(now().saturating_sub(STALE)).await;
                bot.work.house.next.set(bot.tick.get() + OFTEN);
            } else if !bot.put_away(None).await.is_empty() {
                bot.work.house.next.set(bot.tick.get() + OFTEN);
            }
            // Back to where we were left.
            if apart(bot.feet(), from) > 4.0 {
                bot.stroll(Goal::near(from, 2.0, 3)).await;
            }
            Ok(())
        });
        true
    }

    // ---- Orders ----

    /// `stock [item]`
    pub(super) fn order_stock(&self, args: &[&str]) {
        let token = if args.is_empty() { None } else { self.planner().and_then(|p| p.token_for(&args.join("_"))) };
        if token.is_none() && !args.is_empty() {
            return self.say(format!("I don't know what \"{}\" is. Use the game's name, such as oak_log.", args.join(" ")));
        }
        self.say(if self.home().is_none() { NO_HOME.into() } else { super::converse::clipped(stock_text(&self.chests_at_home(), token)) });
    }

    /// `chests`: looks in all of them again.
    pub(super) fn order_chests(self: &Rc<Self>) {
        if self.home().is_none() {
            return self.refuse(NO_HOME);
        }
        self.stand_down("starting a job");
        self.say("Looking in the chests at home.");
        self.work.house.shut.borrow_mut().clear();
        let since = now();
        self.start_job("looking in the chests", true, move |bot| async move {
            bot.go_to_chests().await?;
            bot.look_in_chests(since).await;
            let known = bot.chests_at_home().len();
            let shut = bot.work.house.shut.borrow().len();
            let failed = if shut > 0 { format!(" I couldn't get into {shut}.") } else { String::new() };
            bot.say(format!("I know what's in {known} chest{} at home.{failed}", if known == 1 { "" } else { "s" }));
            Ok(())
        });
    }

    /// `store`: puts away what we don't need.
    pub(super) fn order_store(self: &Rc<Self>) {
        if self.home().is_none() {
            return self.refuse(NO_HOME);
        }
        self.stand_down("starting a job");
        self.start_job("putting things away", true, |bot| async move {
            if bot.loot(None).is_empty() {
                bot.say("I have nothing to put away.");
                return Ok(());
            }
            bot.go_to_chests().await?;
            bot.look_in_chests(0).await;
            let stored = bot.put_away(None).await;
            let left = bot.loot(None).len();
            let went = if stored.is_empty() { String::new() } else { format!("Put away {}.", listed(&stored)) };
            if left == 0 {
                bot.say(super::converse::clipped(went));
                return Ok(());
            }
            let stacks = if left == 1 { "1 stack" } else { &format!("{left} stacks") };
            bot.say(super::converse::clipped(format!("I found no room in the chests for {stacks}. {went}").trim_end().into()));
            Err(GiveUp::Told)
        });
    }

    /// Hands someone things out of the chests at home, and what we carry of them if that isn't enough.
    pub(super) fn bring(self: &Rc<Self>, token: Token, count: i32, to: String) {
        self.stand_down("starting a job");
        self.start_job(format!("bringing {to} {count} {}", spaced(token)), true, move |bot| {
            let to = to.clone();
            async move {
                if bot.home().is_none() {
                    let near = bot.find_player(&to).map_or(bot.position.get(), |p| p.pos);
                    bot.take(token, count, near).await?;
                } else {
                    if bot.chests_at_home().is_empty() {
                        bot.go_to_chests().await?;
                        bot.look_in_chests(0).await;
                    }
                    if bot.in_stock(token) > 0 {
                        bot.go_to_chests().await?;
                        bot.take_from_stock(token, count).await;
                    }
                }
                let have = bot.count(token);
                if have == 0 {
                    return GiveUp::because(format!("there's no {0} in the chests. Say get {0} and I'll find or make some", spaced(token)));
                }
                bot.give(Wanted::Token(token.into(), count.min(have)), &to).await.map(drop)
            }
        });
    }

    /// Gets so many more of something: out of the chests at home as far as they have it, and the rest from scratch.
    /// Returns false if there's none in the chests, or they're too far away.
    pub(super) fn fetch_from_stock(self: &Rc<Self>, token: Token, count: i32) -> bool {
        const WORTH_THE_WALK: f64 = 200.0;
        let dimension = self.world.borrow().dimension;
        let has_some = self.chests_at_home().iter().any(|c| c.dimension == dimension && c.count(token) > 0);
        if !has_some || self.home().is_none_or(|h| away(self.feet(), h) > WORTH_THE_WALK) {
            return false;
        }
        let what = spaced(token);
        self.stand_down("starting a job");
        self.say(format!("Getting {count} {what} from the chests."));
        let total = self.count(token) + count;
        self.start_job(format!("getting {count} {what}"), true, move |bot| async move {
            match bot.go_to_chests().await {
                Ok(()) => drop(bot.take_from_stock(token, total - bot.count(token)).await),
                Err(why) => bot.log(format!("Not from the chests: {why}")),
            }
            if bot.count(token) < total {
                bot.fetch_and_come_up(token, total).await?;
            }
            Ok(())
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_it_uses_and_puts_away_the_rest() {
        let names =
            ["iron_sword", "torch", "torch", "diamond", "totem_of_undying", "totem_of_undying", "cobblestone", "cobblestone", "", "white_bed"];
        assert_eq!(spare_slots(&names, &[0], |_| false), [2, 3, 7]);
        assert_eq!(spare_slots(&names, &[], |n| n == "diamond"), [0, 2, 7], "the diamond is somebody else's");
        assert!(spare_slots(&["", "bread"], &[1], |_| false).is_empty());
    }

    #[test]
    fn the_most_is_said_first() {
        assert_eq!(listed(&BTreeMap::from([("diamond", 3), ("iron_ingot", 64)])), "64 iron ingot, 3 diamond");
    }
}
