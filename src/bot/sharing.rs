//! Bots give each other what they can spare: armour, a sword or a pickaxe that they have better of, and food. Each writes
//! down how it's doing, and one with nothing to do looks who nearby is worst off. Those it shares a home with come first.
//! Only between the bots of one program.

use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, armour_of, is_spent};
use super::food::meal_points;
use super::handover::{Wanted, listed};
use super::planner::tool_level;
use super::script::within;
use super::walk::{distance, flat, middle};
use crate::proto::{Pos, Vec3};

/// Ticks between two looks around.
const OFTEN: i64 = 40;
/// How far we go for one we share a home with, and for any other bot.
const HOUSEMATE: f64 = 48.0;
const OTHER: f64 = 24.0;
/// With less food than this, in points, a bot could do with some. We bring it up to `ENOUGH` and keep `OURS` ourselves.
const HUNGRY: f64 = 16.0;
const ENOUGH: f64 = 48.0;
const OURS: f64 = 48.0;
/// The most time that a hand-over may take, in ticks.
const LONGEST: u32 = 900;
/// Nobody else brings them something until they've had time to write down what they have now.
const SETTLED: Duration = Duration::from_secs(5);
/// After a hand-over that failed they're left alone for a while.
const FRUITLESS: Duration = Duration::from_secs(120);
/// What a bot wrote longer ago than this says nothing any more.
const STALE: Duration = Duration::from_secs(10);
/// It may be dead for a moment, or joining again, before we count it as gone.
const GONE: Duration = Duration::from_secs(60);

const TOOLS: [&str; 2] = ["sword", "pickaxe"];

/// What a bot has, as it writes it down itself.
#[derive(Clone, Default)]
struct Belongings {
    /// The points of the best piece for each part of the body, worn or in the bag.
    armour: [f64; 4],
    tools: [u8; 2],
    meals: f64,
}

struct Note {
    written: Instant,
    dimension: i32,
    at: Vec3,
    home: Option<u32>,
    has: Belongings,
    /// It works on goals of its own, and has no orders.
    is_on_its_own: bool,
    /// It's at work on a building.
    builds: bool,
    /// Somebody is bringing it something, or it's left alone, until then.
    seen_to: Option<Instant>,
}

/// A stack in our bag that could go.
struct Stack {
    name: &'static str,
    count: i32,
}

/// By server and name.
static NOTES: Mutex<Option<FxHashMap<(String, String), Note>>> = Mutex::new(None);

fn notes() -> MutexGuard<'static, Option<FxHashMap<(String, String), Note>>> {
    NOTES.lock().unwrap_or_else(|e| e.into_inner())
}

/// While we bring somebody something, nobody else does.
struct Errand {
    who: (String, String),
    rest: Duration,
}

impl Errand {
    fn take(who: (String, String)) -> Option<Errand> {
        let mut all = notes();
        let note = all.as_mut()?.get_mut(&who)?;
        if note.seen_to.is_some_and(|until| until > Instant::now()) {
            return None;
        }
        note.seen_to = Some(Instant::now() + Duration::from_secs(u64::from(LONGEST) / 20 + 5));
        Some(Errand { who, rest: FRUITLESS })
    }
}

impl Drop for Errand {
    fn drop(&mut self) {
        if let Some(note) = notes().as_mut().and_then(|all| all.get_mut(&self.who)) {
            note.seen_to = Some(Instant::now() + self.rest);
        }
    }
}

/// What we'd give a bot that has `theirs`: whatever is better than theirs and no better than what we keep ourselves, and
/// food if they have next to none.
fn gifts(ours: &Belongings, bag: &[Stack], theirs: &Belongings) -> Vec<(&'static str, i32)> {
    let mut gifts = Vec::new();
    for (part, &have) in theirs.armour.iter().enumerate() {
        let points = |s: &Stack| armour_of(s.name).filter(|a| a.0 == part && a.1 > have).map(|a| a.1);
        let best = bag.iter().filter_map(|s| Some((s.name, points(s)?))).max_by(|a, b| a.1.total_cmp(&b.1));
        gifts.extend(best.map(|b| (b.0, 1)));
    }
    for (i, kind) in TOOLS.into_iter().enumerate() {
        let level = |s: &Stack| tool_level(s.name, kind);
        // The best one stays with us, also if there are two of it.
        let has_two = bag.iter().filter(|s| level(s) == ours.tools[i]).map(|s| s.count).sum::<i32>() > 1;
        let may_go = |s: &&Stack| level(s) > theirs.tools[i] && (level(s) < ours.tools[i] || has_two);
        gifts.extend(bag.iter().filter(may_go).max_by_key(|s| level(s)).map(|s| (s.name, 1)));
    }
    let spare = (ours.meals - OURS).min(ENOUGH - theirs.meals);
    if theirs.meals < HUNGRY
        && let Some(food) = bag.iter().filter(|s| meal_points(s.name) > 0.0).max_by_key(|s| s.count)
    {
        let count = ((spare / meal_points(food.name)).floor() as i32).min(food.count);
        gifts.extend((count > 0).then_some((food.name, count)));
    }
    gifts
}

impl Bot {
    /// Writes down now and then how we're doing, for the others.
    pub(super) fn note_belongings(&self) {
        if self.tick.get() % OFTEN != 0 || self.is_dead.get() {
            return;
        }
        let who = (self.life.settings.server(), self.life.player().to_string());
        let home = self.life.households.all().home_of(&who.1).map(|h| h.id);
        let (dimension, has) = (self.world.borrow().dimension, self.belongings_to_note());
        let is_on_its_own = self.life.on_its_own.get() && !self.life.stays_put.get() && self.has_no_orders();
        let builds = self.work.opens.borrow().is_some();
        let mut all = notes();
        let all = all.get_or_insert_default();
        let seen_to = all.get(&who).and_then(|n| n.seen_to);
        all.insert(who, Note { written: Instant::now(), dimension, at: self.position.get(), home, has, is_on_its_own, builds, seen_to });
    }

    /// Whether a bot is there, works on goals of its own and has no orders.
    pub(super) fn is_on_its_own(&self, name: &str) -> bool {
        let who = (self.life.settings.server(), name.to_owned());
        notes().as_ref().and_then(|all| all.get(&who)).is_some_and(|n| n.is_on_its_own && n.written.elapsed() < GONE)
    }

    /// Whether another bot close by has something to eat that it could give us.
    pub(super) fn has_food_beside_us(&self) -> bool {
        let (server, me) = (self.life.settings.server(), self.life.player());
        let is_near = |n: &Note| n.written.elapsed() < STALE && distance(n.at, self.position.get()) <= HOUSEMATE && n.has.meals > OURS;
        notes().as_ref().is_some_and(|all| all.iter().any(|((on, name), n)| *on == server && **name != *me && is_near(n)))
    }

    /// Whether other bots are building within so many blocks of a place.
    pub(super) fn has_builders_near(&self, p: Pos, range: f64) -> bool {
        let (server, me, dimension) = (self.life.settings.server(), self.life.player(), self.world.borrow().dimension);
        let is_near = |n: &Note| n.builds && n.dimension == dimension && n.written.elapsed() < GONE && flat(n.at, middle(p)) <= range;
        notes().as_ref().is_some_and(|all| all.iter().any(|((on, name), n)| *on == server && **name != *me && is_near(n)))
    }

    fn belongings_to_note(&self) -> Belongings {
        let mut has = Belongings { meals: self.bag.meals(), ..Belongings::default() };
        for slot in (0..4).map(Slot::Armour).chain((0..BAG_SIZE).map(Slot::Bag)) {
            let (name, item) = (self.bag.name_in(slot), self.bag.item(slot));
            if item.is_empty() || is_spent(name, &item) || self.owed.holds(name) {
                continue;
            }
            if let Some((part, points)) = armour_of(name) {
                has.armour[part] = has.armour[part].max(points);
            }
            for (i, kind) in TOOLS.into_iter().enumerate() {
                has.tools[i] = has.tools[i].max(tool_level(name, kind));
            }
        }
        has
    }

    /// The things in our bag that are ours to give: nothing that belongs to a player, has a name or is nearly broken.
    fn stacks_to_give(&self) -> Vec<Stack> {
        let stack = |slot: usize| {
            let (name, item) = (self.bag.name_in(Slot::Bag(slot)), self.bag.item(Slot::Bag(slot)));
            let is_ours = !item.is_empty() && !self.owed.holds(name) && !is_spent(name, &item) && super::bag::own_name(&item).is_empty();
            is_ours.then(|| Stack { name, count: item.count.into() })
        };
        (0..BAG_SIZE).filter_map(stack).collect()
    }

    /// With nothing to do, brings another bot what it needs and we can spare. Returns whether we've set out.
    pub(super) fn share_with_bots(self: &Rc<Self>) -> bool {
        let is_time = (self.tick.get() + OFTEN / 2) % OFTEN == 0 && self.life.settings.auto_chores;
        if !is_time || self.life.stays_put.get() || !self.is_free() || self.duel_with().is_some() || self.was_hurt(200) {
            return false;
        }
        let ours = self.belongings_to_note();
        // Better armour than we wear is about to be put on.
        let worn: [f64; 4] = std::array::from_fn(|i| armour_of(self.bag.name_in(Slot::Armour(i))).map_or(0.0, |a| a.1));
        let mut bag = self.stacks_to_give();
        bag.retain(|s| armour_of(s.name).is_none_or(|(part, points)| points <= worn[part]));
        let Some((name, things)) = self.worst_off(&ours, &bag) else { return false };
        let who = (self.life.settings.server(), name.clone());
        let told = listed(things.iter().map(|&(n, c)| (n, c as u16)));
        self.start_job(format!("bringing {name} {told}"), true, move |bot| {
            let (who, things, name) = (who.clone(), things.clone(), name.clone());
            async move {
                let Some(mut errand) = Errand::take(who) else { return Ok(()) };
                match within(LONGEST, bot.hand_to_bot(Wanted::Listed(things), &name)).await {
                    Some(Ok(_)) => errand.rest = SETTLED,
                    Some(Err(why)) => bot.log(format!("Couldn't give {name} anything: {why}")),
                    None => bot.log(format!("Couldn't get to {name}")),
                }
                bot.mover.stop();
                bot.close_screen();
                Ok(())
            }
        });
        true
    }

    /// Whom to bring something, and what: first those of our own home, and of them the one with the least armour.
    fn worst_off(&self, ours: &Belongings, bag: &[Stack]) -> Option<(String, Vec<(&'static str, i32)>)> {
        let (server, me) = (self.life.settings.server(), self.life.player());
        let home = self.life.households.all().home_of(&me).map(|h| h.id);
        let (dimension, here, now) = (self.world.borrow().dimension, self.position.get(), Instant::now());
        let all = notes();
        let mut found = Vec::new();
        for ((on, name), note) in all.as_ref()? {
            let is_mate = home.is_some() && note.home == home;
            let is_near = distance(note.at, here) <= if is_mate { HOUSEMATE } else { OTHER };
            let is_there = *on == server && **name != *me && note.dimension == dimension && now - note.written < STALE;
            if !is_there || !is_near || note.seen_to.is_some_and(|until| until > now) || self.find_player(name).is_none_or(|p| p.gone) {
                continue;
            }
            let things = gifts(ours, bag, &note.has);
            if !things.is_empty() {
                found.push((!is_mate, note.has.armour.iter().sum::<f64>(), name.clone(), things));
            }
        }
        let first = found.into_iter().min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then_with(|| a.2.cmp(&b.2)))?;
        Some((first.2, first.3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bag(things: &[(&'static str, i32)]) -> Vec<Stack> {
        things.iter().map(|&(name, count)| Stack { name, count }).collect()
    }

    #[test]
    fn gives_what_is_better_than_theirs() {
        let ours = Belongings { armour: [3.0, 8.0, 6.0, 3.0], tools: [4, 3], meals: 0.0 };
        let spare = bag(&[("iron_helmet", 1), ("leather_helmet", 1), ("iron_boots", 1), ("diamond_sword", 1), ("iron_sword", 1), ("iron_pickaxe", 1)]);
        let bare = gifts(&ours, &spare, &Belongings::default());
        assert_eq!(bare, [("iron_helmet", 1), ("iron_boots", 1), ("iron_sword", 1)], "our best sword and only pickaxe stay");
        let equipped = Belongings { armour: [2.0; 4], tools: [3, 0], meals: 0.0 };
        assert!(gifts(&ours, &spare, &equipped).is_empty());
        let two = bag(&[("iron_pickaxe", 1), ("iron_pickaxe", 1)]);
        assert_eq!(gifts(&ours, &two, &equipped), [("iron_pickaxe", 1)]);
    }

    #[test]
    fn food_is_only_for_those_with_next_to_none() {
        let points = meal_points("bread");
        let ours = Belongings { meals: 20.0 * points, ..Belongings::default() };
        let bread = bag(&[("bread", 20)]);
        let given = gifts(&ours, &bread, &Belongings::default());
        assert_eq!(given.len(), 1);
        assert!(f64::from(20 - given[0].1) * points >= OURS && given[0].1 > 0);
        assert!(gifts(&ours, &bread, &Belongings { meals: HUNGRY, ..Belongings::default() }).is_empty());
        assert!(gifts(&Belongings { meals: OURS, ..Belongings::default() }, &bread, &Belongings::default()).is_empty());
    }
}
