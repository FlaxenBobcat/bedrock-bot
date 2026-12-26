//! Chores: with nothing to do, a bot makes itself useful about home. It harvests what's ripe and plants it again, puts
//! torches where monsters could come up, and gets more of the basics that the chests are low on.
//!
//! The bots of one program share the chores out: each is for one bot at a time, and is left for a while once it's done.
//! Nothing that anybody built is touched. About home nothing is dug at all, and what goes in the chests comes from
//! farther off.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustc_hash::FxHashSet;

use super::Bot;
use super::bag::spaced;
use super::chests::is_chest;
use super::planner::{Token, crop};
use super::script::within;
use super::stores::{away, best_for};
use super::travel::apart;
use super::work::Outcome;
use crate::game::cuboid::Cuboid;
use crate::path::router::Goal;
use crate::proto::Pos;

/// How far from home the crops are that we harvest.
const FIELDS: i32 = 32;
/// So close to home nothing is taken for the chests: no pits in the garden.
const GROUNDS: f64 = 40.0;
/// We do chores no farther from home than this, or we may have been sent there for something.
const CLOSE: f64 = 48.0;
/// Chests this close together are one home, so its chores are shared.
const SAME_HOME: f64 = 32.0;

/// Ticks with nothing to do before we start on chores, and between one chore and the next.
const LEFT_ALONE: i64 = 2400;
const BETWEEN: i64 = 100;
/// Ticks between two looks at whether there's a chore.
const OFTEN: i64 = 100;
/// So many ripe plants are worth going for.
const WORTH_IT: usize = 3;
/// Free slots in the bag to set out with.
const ROOM: usize = 6;
/// The longest a trip for the chests may take, in ticks.
const LONGEST: u32 = 12000;
/// With less than this we look after ourselves first.
const HEALTHY: f64 = 14.0;
const FED: f64 = 10.0;

/// How long a chore is left alone: broken off, done, and when nothing came of it.
const BROKEN_OFF: Duration = Duration::from_secs(60);
const DONE: Duration = Duration::from_secs(300);
const FRUITLESS: Duration = Duration::from_secs(1800);

/// What the chests should never be short of: with fewer than so many, we get so many more.
const BASICS: [(Token, i32, i32); 3] = [("log", 32, 32), ("cobblestone", 64, 64), ("torch", 16, 32)];
/// And for those who work on goals of their own.
const FOR_GEAR: [(Token, i32, i32); 2] = [("coal", 16, 32), ("iron_ingot", 32, 32)];
/// With so many torches there are, we go looking for dark spots.
const SOME_TORCHES: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Chore {
    /// Our own gear.
    Repair,
    Harvest,
    Light,
    /// What to get, and how many.
    Restock(Token, i32),
}

impl Chore {
    fn told(self) -> String {
        match self {
            Chore::Repair => "repairing its gear".to_owned(),
            Chore::Harvest => "harvesting the crops at home".to_owned(),
            Chore::Light => "looking for dark spots at home".to_owned(),
            Chore::Restock(token, _) => format!("getting more {} for the chests", spaced(token)),
        }
    }
}

/// What a bot remembers about its chores.
#[derive(Default)]
pub struct Chores {
    /// The tick to look again whether there's one.
    next: Cell<i64>,
    /// When we last finished one, and which order we'd had by then.
    last: Cell<Option<(i64, u64)>>,
    /// We're on one that leads away from home, and around it nothing is to be taken.
    home: Cell<Option<Pos>>,
}

impl Chores {
    /// On the way about a chore we keep our hands off whatever looks built.
    pub(super) fn is_careful(&self) -> bool {
        self.home.get().is_some()
    }

    /// Takes nothing from around that place until this is dropped.
    #[must_use = "it's over when this goes"]
    pub(super) fn keep_off(&self, place: Pos) -> Away<'_> {
        self.home.set(Some(place));
        Away(&self.home)
    }
}

/// Nothing is taken from around home until this is dropped.
pub(super) struct Away<'a>(&'a Cell<Option<Pos>>);

impl Drop for Away<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

// ---- Sharing them out ----

/// A chore at somebody's home.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    server: String,
    dimension: i32,
    home: Pos,
}

impl Place {
    fn is_same(&self, other: &Place) -> bool {
        self.server == other.server && self.dimension == other.dimension && away(self.home, other.home) <= SAME_HOME
    }
}

struct Entry {
    place: Place,
    chore: Chore,
    /// None: a bot is on it. Otherwise it's left alone until then.
    until: Option<Instant>,
}

/// The chores that a bot is on, or that have been done lately.
static BOARD: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
/// Torches we've put down unasked. Where one has gone since, somebody didn't want it.
static TORCHES: Mutex<Vec<(String, i32, Pos)>> = Mutex::new(Vec::new());
/// How far around a torch that somebody took we put no other.
const UNWANTED: i32 = 6;

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_open(place: &Place, chore: Chore) -> bool {
    let now = Instant::now();
    lock(&BOARD).iter().all(|e| e.chore != chore || !e.place.is_same(place) || e.until.is_some_and(|t| t <= now))
}

/// A chore is ours until this is dropped.
struct Claim {
    place: Place,
    chore: Chore,
    rest: Cell<Duration>,
}

impl Claim {
    /// None: another bot is on it, or it has been done just now.
    fn take(place: Place, chore: Chore) -> Option<Claim> {
        let now = Instant::now();
        let mut board = lock(&BOARD);
        board.retain(|e| e.until.is_none_or(|t| t > now));
        if board.iter().any(|e| e.chore == chore && e.place.is_same(&place)) {
            return None;
        }
        board.push(Entry { place: place.clone(), chore, until: None });
        Some(Claim { place, chore, rest: Cell::new(BROKEN_OFF) })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(e) = lock(&BOARD).iter_mut().find(|e| e.until.is_none() && e.chore == self.chore && e.place == self.place) {
            e.until = Some(Instant::now() + self.rest.get());
        }
    }
}

/// Whether we've been left alone for long enough. `idle`: ticks with nothing to do. `last`: when we finished a chore, and
/// the order we'd had by then.
fn is_time(idle: i64, tick: i64, last: Option<(i64, u64)>, order: u64) -> bool {
    let goes_on = last.is_some_and(|(at, then)| then == order && tick - at <= idle + 2 * BETWEEN);
    idle >= if goes_on { BETWEEN } else { LEFT_ALONE }
}

impl Bot {
    /// Whether a block may be gathered now: it's on the land we keep to, and not part of somebody's home.
    pub(super) fn may_gather(&self, p: Pos) -> bool {
        let is_free = |home: Pos| f64::from(p.x - home.x).hypot(f64::from(p.z - home.z)) >= GROUNDS && !self.block_name(p).ends_with("cobblestone");
        self.work.gather.is_in_field(p) && !self.is_on_others_land(p) && self.work.chores.home.get().is_none_or(is_free)
    }

    /// With nothing to do, starts on a chore about home. Called every tick that there's no job.
    pub(super) fn do_chores(self: &Rc<Self>) {
        let (chores, tick) = (&self.work.chores, self.tick.get());
        if !self.life.settings.auto_chores || self.life.stays_put.get() || tick < chores.next.get() {
            return;
        }
        chores.next.set(tick + OFTEN);
        if !self.is_free() || self.duel_with().is_some() || !is_time(self.idle_ticks(), tick, chores.last.get(), self.life.order()) {
            return;
        }
        let is_fit = self.health.get() >= HEALTHY && self.hunger.get() >= FED && self.bag.free_slots() >= ROOM;
        let Some(home) = self.home().filter(|&h| away(self.feet(), h) <= CLOSE && is_chest(self.block_name(h))) else { return };
        if !is_fit || self.is_night() {
            return;
        }
        let place = Place { server: self.life.settings.server(), dimension: self.world.borrow().dimension, home };
        let Some(chore) = self.next_chore(&place) else { return };
        let label = chore.told();
        let from = self.feet();
        self.start_job(label, true, move |bot| {
            let place = place.clone();
            async move {
                bot.do_chore(place, chore).await;
                // Back to where we were left.
                if apart(bot.feet(), from) > 4.0 {
                    bot.tread(Goal::near(from, 2.0, 3)).await;
                }
                bot.work.chores.last.set(Some((bot.tick.get(), bot.life.order())));
                Ok(())
            }
        });
    }

    async fn do_chore(self: &Rc<Self>, place: Place, chore: Chore) {
        let home = place.home;
        let Some(claim) = Claim::take(place, chore) else { return };
        let result = match chore {
            Chore::Repair => self.repair_unasked().await,
            Chore::Harvest => self.harvest_home(home).await,
            Chore::Light => self.light_home(&claim.place).await,
            Chore::Restock(token, count) => self.restock(home, token, count).await,
        };
        claim.rest.set(match result {
            // The next bot has gear of its own to see to.
            _ if chore == Chore::Repair => Duration::ZERO,
            Ok(true) => DONE,
            _ => FRUITLESS,
        });
        if let Err(why) = result {
            self.log(format!("That chore will have to wait: {why}"));
        }
    }

    /// Harvests what's ripe at home, if there's any and nobody else is on it.
    pub(super) async fn harvest_unasked(self: &Rc<Self>) {
        let Some(home) = self.home() else { return };
        let place = Place { server: self.life.settings.server(), dimension: self.world.borrow().dimension, home };
        if is_open(&place, Chore::Harvest) && self.ripe_at(home) >= WORTH_IT {
            self.do_chore(place, Chore::Harvest).await;
        }
    }

    /// The chore that's next at home, for a bot that works on goals of its own, wherever it is now.
    fn chore_at_home(&self) -> Option<(Place, Chore)> {
        let home = self.home().filter(|_| self.life.settings.auto_chores)?;
        let place = Place { server: self.life.settings.server(), dimension: self.world.borrow().dimension, home };
        self.next_chore(&place).map(|chore| (place, chore))
    }

    pub(super) fn has_chores(&self) -> bool {
        self.chore_at_home().is_some()
    }

    /// Goes home and does the next chore there.
    pub(super) async fn help_at_home(self: &Rc<Self>) -> Outcome {
        self.go_to_chests().await?;
        if let Some((place, chore)) = self.chore_at_home() {
            self.now(chore.told());
            self.do_chore(place, chore).await;
        }
        Ok(())
    }

    fn next_chore(&self, place: &Place) -> Option<Chore> {
        if is_open(place, Chore::Repair) && self.has_repairs() {
            return Some(Chore::Repair);
        }
        if is_open(place, Chore::Harvest) && self.ripe_at(place.home) >= WORTH_IT {
            return Some(Chore::Harvest);
        }
        let chests = if self.life.settings.auto_store { self.chests_at_home() } else { Vec::new() };
        let in_chests = |token: Token| chests.iter().map(|c| c.count(token)).sum::<i32>();
        if is_open(place, Chore::Light) && self.count("torch") + in_chests("torch") >= SOME_TORCHES {
            return Some(Chore::Light);
        }
        let is_wanted = |&(token, low, more): &(Token, i32, i32)| {
            let name = if token == "log" { "oak_log" } else { token };
            let chore = Chore::Restock(token, more);
            (in_chests(token) < low && best_for(name, &chests, place.home).is_some() && is_open(place, chore)).then_some(chore)
        };
        // One that's on its own gets what everyone's gear is made of as well.
        let metals = if self.life.on_its_own.get() { &FOR_GEAR[..] } else { &[] };
        BASICS.iter().chain(metals).find_map(is_wanted)
    }

    fn fields_of(home: Pos) -> Cuboid {
        Cuboid { min: home, max: home }.grown(FIELDS)
    }

    /// How many ripe plants there are in the fields at home. It doesn't count further than it has to.
    fn ripe_at(&self, home: Pos) -> usize {
        let fields = Self::fields_of(home);
        let is_ripe = |k: &crate::game::kind::Kind| crop(k.name).is_some() && super::gather::is_ripe(k);
        let will_do = |p: Pos| fields.contains(p) && self.may_go(p);
        self.world.borrow().find_where(is_ripe, will_do, super::walk::middle(home), WORTH_IT).len()
    }

    /// Harvests what's ripe at home, plants it again and puts it in the chests. Returns whether there was any.
    async fn harvest_home(self: &Rc<Self>, home: Pos) -> Outcome<bool> {
        let total = Cell::new(0);
        self.work.gather.trouble.take();
        let result = {
            let _field = self.work.gather.keep_to(Self::fields_of(home));
            let _gently = self.work.pens.gently();
            self.harvest_all(&total).await
        };
        if total.get() > 0 && self.life.settings.auto_store {
            self.put_away(None).await;
        }
        if total.get() > 0 {
            self.log(format!("Harvested {} at home", total.get()));
        }
        result.map(|()| total.get() > 0)
    }

    /// Puts torches in dark spots about home. Returns whether that's worth doing again soon.
    async fn light_home(self: &Rc<Self>, place: &Place) -> Outcome<bool> {
        let is_here = |t: &(String, i32, Pos)| t.0 == place.server && t.1 == place.dimension;
        let ours: Vec<Pos> = lock(&TORCHES).iter().filter(|t| is_here(t)).map(|t| t.2).collect();
        let is_gone = |p: &Pos| self.kind(*p).is_some_and(|k| k.name != "torch");
        let unwanted: FxHashSet<Pos> = ours.into_iter().filter(is_gone).flat_map(|p| Cuboid { min: p, max: p }.grown(UNWANTED).cells()).collect();
        let put = self.light_natural_ground(place.home, unwanted).await?;
        lock(&TORCHES).extend(put.iter().map(|&p| (place.server.clone(), place.dimension, p)));
        if !put.is_empty() {
            self.log(format!("Put {} torches in dark spots at home", put.len()));
        }
        Ok(!put.is_empty())
    }

    /// Gets something from away from home and puts it in the chests. Returns whether it did.
    pub(super) async fn restock(self: &Rc<Self>, home: Pos, token: Token, count: i32) -> Outcome<bool> {
        let before = self.count(token);
        let result = {
            let _away = self.work.chores.keep_off(home);
            self.now(format!("Looking for {} away from home", spaced(token)));
            self.travel(Goal::off(home, GROUNDS + 8.0), 2).await;
            let result = within(LONGEST, self.obtain(token, before + count)).await;
            if result.is_none() {
                self.log(format!("That's long enough for {}", spaced(token)));
                self.mover.stop();
                self.close_screen();
            }
            self.pack_up().await;
            self.come_up().await;
            self.go_to_chests().await?;
            result.unwrap_or(Ok(()))
        };
        let stored = self.count(token) > before && self.put_away(Some(token)).await.values().sum::<i32>() > 0;
        if stored { Ok(true) } else { result.map(|()| false) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    fn home(x: i32) -> Place {
        Place { server: "chores.test:1".into(), dimension: 0, home: pos(x, 64, 0) }
    }

    #[test]
    fn a_chore_is_for_one_bot_at_a_time() {
        let first = Claim::take(home(0), Chore::Harvest).expect("nobody is on it");
        assert!(!is_open(&home(10), Chore::Harvest) && Claim::take(home(10), Chore::Harvest).is_none(), "a neighbour's chest is the same home");
        assert!(is_open(&home(0), Chore::Light) && is_open(&home(500), Chore::Harvest), "other work, and another home");
        first.rest.set(Duration::ZERO);
        drop(first);
        assert!(is_open(&home(10), Chore::Harvest));
        drop(Claim::take(home(0), Chore::Harvest).expect("it's free again"));
        assert!(!is_open(&home(0), Chore::Harvest), "left alone for a while after it was broken off");
    }

    #[test]
    fn starts_only_when_left_alone() {
        assert!(!is_time(LEFT_ALONE - 1, 9000, None, 3) && is_time(LEFT_ALONE, 9000, None, 3));
        assert!(is_time(BETWEEN, 9000, Some((9000 - BETWEEN, 3)), 3), "one chore after another");
        assert!(!is_time(BETWEEN, 9000, Some((9000 - BETWEEN, 3)), 4), "there was an order in between");
        assert!(!is_time(BETWEEN, 9000, Some((2000, 3)), 3), "and that was long ago");
    }
}
