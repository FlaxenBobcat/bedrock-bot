//! Homes that several bots share, so that they don't each build one. A home has a house with the chest and the furnaces,
//! a bunkhouse with a bed for each of them, and a row of chests. Who lives where is in a file that the bots of one
//! program share, for each server.

use std::cell::{Cell, Ref};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Bot;
use super::build::shapes::Shape;
use super::chests::{is_chest, read_home};
use super::hands::PLACE_SLOT;
use super::life::Watched;
use super::script::{Step, turn, until, wait, within};
use super::travel::{apart, ground_at};
use super::walk::middle;
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::path::router::{Goal, STEP};
use crate::proto::{Pos, pos, vec3};

/// So many bots more than a home is for squeeze in. One more than that, and some of them start a home of their own.
const SQUEEZE: usize = 4;
/// The beds there are: one in the house and the rest in the bunkhouse.
pub const MOST_IN_ONE: usize = 15;
/// The most bots a home can be for, with those who squeeze in.
pub const LARGEST: usize = MOST_IN_ONE - 1 - SQUEEZE;

/// How far from where the first bot came into the world a home should be, and how far from the next home.
const FROM_SPAWN: std::ops::RangeInclusive<f64> = 100.0..=250.0;
const BETWEEN_HOMES: f64 = 150.0;
/// The ground around a home that other homes keep off.
const OWN_LAND: f64 = 75.0;
/// A home farther off than this isn't one to move into.
const NEARBY: f64 = 500.0;
/// Places to go and look at before we give up on finding one for a home.
const TRIES: usize = 12;
/// One spot this close to another that wouldn't do won't either.
const SAME_SPOT: f64 = 40.0;
/// About as high as the sea.
const SEA: i32 = 62;
/// Ticks for the others to say that they're coming along too, so that we're shared out before anyone sets off.
const GATHERING: u32 = 100;
/// The longest to look for what a bed takes, in ticks.
const BED_TIME: u32 = 6000;
/// So many build the house first, and the others begin with the bunkhouse.
const AT_THE_HOUSE: usize = 3;
/// On our own account, one builds the house for so many.
const EACH_BUILDS_FOR: usize = 4;
/// The logs for what's in a house and for the tools to build it, and the least that one of us brings along.
const HOUSE_LOGS: i32 = 12;
const FEWEST_LOGS: i32 = 6;
/// Trees this near are worth felling before we set off, for no longer than so many ticks.
const TREES_NEARBY: f64 = 48.0;
const WOOD_TIME: u32 = 2400;
/// Double chests in the row, to begin with and at most. With fewer free slots than this in all of them, there's one more.
const PAIRS: i32 = 4;
const MOST_PAIRS: i32 = 6;
const NEARLY_FULL: usize = 27;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    /// The number of its bed.
    bed: usize,
    /// Somebody said that it lives here, so it isn't moved.
    #[serde(default)]
    assigned: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Household {
    pub(super) id: u32,
    /// Where it's going to be, before that's settled.
    #[serde(default)]
    aim: Option<[i32; 2]>,
    /// Whether it's settled where everything goes.
    #[serde(default)]
    laid_out: bool,
    /// The lowest corners of its buildings. A home that was there before has no house of ours.
    #[serde(default)]
    house: Option<[i32; 3]>,
    #[serde(default)]
    bunks: Option<[i32; 3]>,
    #[serde(default)]
    stores: Option<[i32; 3]>,
    #[serde(default)]
    chest: Option<[i32; 3]>,
    /// Who is to look after the food, if somebody has been picked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cook: Option<String>,
    /// Those who came first are first.
    pub members: Vec<Member>,
}

/// The homes on one server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settlement {
    /// Where the first bot was when it asked for a home.
    spawn: Option<[i32; 2]>,
    pub homes: Vec<Household>,
}

type Atlas = BTreeMap<String, Settlement>;

fn place_of(at: [i32; 3]) -> Pos {
    pos(at[0], at[1], at[2])
}

fn far(a: [i32; 2], b: [i32; 2]) -> f64 {
    f64::from(a[0] - b[0]).hypot(f64::from(a[1] - b[1]))
}

/// How many homes so many bots need, if none of them has one yet.
fn homes_for(bots: usize, size: usize) -> usize {
    bots.saturating_sub(SQUEEZE).div_ceil(size).max(1)
}

impl Household {
    /// Where it is, or is going to be.
    fn centre(&self) -> Option<[i32; 2]> {
        self.house.or(self.chest).map(|p| [p[0], p[2]]).or(self.aim)
    }

    /// For the console: where it is, whether any of it stands and who lives there.
    pub fn shown(&self) -> Value {
        let members: Vec<&str> = self.members.iter().map(|m| m.name.as_str()).collect();
        json!({ "at": self.centre(), "isBegun": self.is_begun(), "members": members })
    }

    /// Whether there's anything of it yet. Until then it doesn't matter who lives there.
    fn is_begun(&self) -> bool {
        self.house.is_some() || self.chest.is_some()
    }

    fn take_in(&mut self, name: String, assigned: bool) {
        let bed = (0..).find(|n| self.members.iter().all(|m| m.bed != *n)).unwrap_or(0);
        self.members.push(Member { name, bed, assigned });
    }

    /// The newest of those who may be moved goes.
    fn send_off(&mut self) -> Option<String> {
        let i = self.members.iter().rposition(|m| !m.assigned)?;
        Some(self.members.remove(i).name)
    }
}

impl Settlement {
    pub fn home_of(&self, name: &str) -> Option<&Household> {
        self.homes.iter().find(|h| h.members.iter().any(|m| m.name == name))
    }

    fn home_mut(&mut self, id: u32) -> Option<&mut Household> {
        self.homes.iter_mut().find(|h| h.id == id)
    }

    fn new_home(&mut self) -> &mut Household {
        let id = self.homes.iter().map(|h| h.id + 1).max().unwrap_or(1);
        self.homes.push(Household { id, ..Default::default() });
        self.homes.last_mut().expect("one was just added")
    }

    pub fn leave(&mut self, name: &str) {
        self.homes.iter_mut().for_each(|h| h.members.retain(|m| m.name != name));
        // Nothing of it stands, and nobody is about to build it.
        self.homes.retain(|h| h.is_begun() || !h.members.is_empty());
    }

    /// Finds a home for a bot that's at a place: of those nearby the one with the fewest bots, or a new one. `size`: how
    /// many bots a home is for. `own`: the chest of a home it has already, which will do if there's no other.
    pub(super) fn join(&mut self, name: &str, at: [i32; 2], size: usize, own: Option<[i32; 3]>) {
        self.spawn.get_or_insert(at);
        if self.home_of(name).is_some() {
            return;
        }
        let away = |h: &Household| h.centre().map_or(0.0, |c| far(c, at));
        let open = self.homes.iter_mut().filter(|h| h.members.len() < MOST_IN_ONE && away(h) <= NEARBY);
        match open.min_by(|a, b| a.members.len().cmp(&b.members.len()).then(away(a).total_cmp(&away(b)))) {
            Some(home) => home.take_in(name.into(), false),
            None => {
                let home = self.new_home();
                home.chest = own;
                home.take_in(name.into(), false);
            }
        }
        self.spread(size);
    }

    /// Shares the bots out again if a home has got too many.
    fn spread(&mut self, size: usize) {
        let is_fresh = |h: &Household| !h.is_begun();
        let fresh = self.homes.iter().filter(|h| is_fresh(h));
        let (homes, bots) = fresh.fold((0, 0), |sum, h| (sum.0 + 1, sum.1 + h.members.len()));
        if homes > 0 && homes_for(bots, size) > homes {
            self.new_home();
            // Nobody has begun on these, so they can all be made even.
            loop {
                let count = |h: &&mut Household| h.members.len();
                let least = self.homes.iter_mut().filter(|h| is_fresh(h)).min_by_key(count).map(|h| (h.id, h.members.len()));
                let most = self.homes.iter_mut().filter(|h| is_fresh(h)).max_by_key(count);
                let (Some((to, fewest)), Some(from)) = (least, most) else { break };
                if from.members.len() < fewest + 2 {
                    break;
                }
                let Some(name) = from.send_off() else { break };
                if let Some(home) = self.home_mut(to) {
                    home.take_in(name, false);
                }
            }
        }
        // Where people live already, only the newest move out.
        let full = self.homes.iter_mut().find(|h| h.is_begun() && h.members.len() > size + SQUEEZE);
        if let Some(full) = full {
            let mut out: Vec<String> = (0..=SQUEEZE).map_while(|_| full.send_off()).collect();
            if !out.is_empty() {
                out.reverse();
                let home = self.new_home();
                out.into_iter().for_each(|name| home.take_in(name, false));
            }
        }
    }

    /// Moves a bot in with another one, for good. `chest`: the home that the other has, if it isn't one of these.
    fn join_with(&mut self, name: &str, other: &str, at: [i32; 2], chest: Option<[i32; 3]>) -> Result<(), String> {
        self.spawn.get_or_insert(at);
        if self.home_of(other).is_none() {
            let home = self.new_home();
            home.chest = chest;
            home.take_in(other.into(), true);
        }
        let home = self.home_of(other).map_or(0, |h| h.id);
        if self.home_of(name).is_some_and(|h| h.id != home) {
            self.leave(name);
        }
        let Some(home) = self.home_mut(home) else { return Ok(()) };
        if let Some(member) = home.members.iter_mut().find(|m| m.name == name) {
            member.assigned = true;
        } else if home.members.len() >= MOST_IN_ONE {
            return Err(format!("{other}'s home is full: there are {MOST_IN_ONE} bots in it."));
        } else {
            home.take_in(name.into(), true);
        }
        Ok(())
    }

    /// The next place to look at for a home: neither too far from the spawn nor too close, and away from the other homes.
    /// Of those the nearest to where we are. `bad`: places that wouldn't do.
    fn next_spot(&self, id: u32, me: [i32; 2], bad: &[[i32; 2]]) -> Option<[i32; 2]> {
        let spawn = self.spawn.unwrap_or(me);
        let others: Vec<[i32; 2]> = self.homes.iter().filter(|h| h.id != id).filter_map(Household::centre).collect();
        let is_free = |s: &[i32; 2]| others.iter().all(|&o| far(o, *s) >= BETWEEN_HOMES) && bad.iter().all(|&b| far(b, *s) >= SAME_SPOT);
        let ring = |radius: i32| {
            (0..24).map(move |i| {
                let (sin, cos) = (f64::from(i) * 15.0).to_radians().sin_cos();
                [spawn[0] + (cos * f64::from(radius)).round() as i32, spawn[1] + (sin * f64::from(radius)).round() as i32]
            })
        };
        // Farther out only once there's no room left close by.
        let is_far = |s: [i32; 2]| far(s, spawn) > FROM_SPAWN.end() + 1.0;
        let here = Some(me).filter(|&m| FROM_SPAWN.contains(&far(m, spawn)));
        let spots = here.into_iter().chain((110..=250).step_by(35).flat_map(ring)).chain((300..=1000).step_by(50).flat_map(ring));
        spots.filter(is_free).min_by(|a, b| is_far(*a).cmp(&is_far(*b)).then(far(*a, me).total_cmp(&far(*b, me))))
    }
}

// ---- The file ----

/// One writer at a time, or one bot's news would undo another's.
static WRITING: Mutex<()> = Mutex::new(());

pub struct Households {
    file: PathBuf,
    server: String,
    watched: Watched<Settlement>,
}

impl Households {
    pub fn new(file: PathBuf, server: String) -> Households {
        Households { watched: Watched::new(Some(file.clone())), file, server }
    }

    pub fn all(&self) -> Ref<'_, Settlement> {
        self.watched.look(|text| {
            if text.trim().is_empty() { Some(Settlement::default()) } else { Some(serde_json::from_str::<Atlas>(text).ok()?.remove(&self.server).unwrap_or_default()) }
        })
    }

    pub(super) fn change<T>(&self, how: impl FnOnce(&mut Settlement) -> T) -> std::io::Result<T> {
        let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        // A file we can't make sense of isn't written over: that would forget every home in it.
        let mut all: Atlas = if text.trim().is_empty() { Atlas::new() } else { serde_json::from_str(&text)? };
        let done = how(all.entry(self.server.clone()).or_default());
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        crate::replace_file(&self.file, serde_json::to_string(&all)?)?;
        self.watched.forget();
        Ok(done)
    }
}

/// The homes that a bot is looking for a place for: the server and the number.
static FOUNDERS: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

/// The place for a home is ours to choose until this is dropped.
struct Founder(String, u32);

impl Founder {
    fn take(server: String, id: u32) -> Option<Founder> {
        let mut all = FOUNDERS.lock().unwrap_or_else(|e| e.into_inner());
        if all.iter().any(|f| f.0 == server && f.1 == id) {
            return None;
        }
        all.push((server.clone(), id));
        Some(Founder(server, id))
    }
}

impl Drop for Founder {
    fn drop(&mut self) {
        FOUNDERS.lock().unwrap_or_else(|e| e.into_inner()).retain(|f| !(f.0 == self.0 && f.1 == self.1));
    }
}

/// How many of so many build the house, when nobody told them to.
fn builders_of(members: usize) -> usize {
    members.div_ceil(EACH_BUILDS_FOR).clamp(1, AT_THE_HOUSE)
}

impl Bot {
    /// Goes to within so many blocks of a spot, on the ground there, however high that is. One that turns out to be in the
    /// water isn't worth the swim.
    async fn go_near(self: &Rc<Self>, spot: [i32; 2], within: f64, tries: u32) -> bool {
        let bot = self.clone();
        let off = move |p: Pos| far([p.x, p.z], spot);
        // Until we've seen the ground there, one could also get above it by climbing.
        let is_low = |bot: &Bot, p: Pos| ground_at(&bot.world.borrow(), p.x, p.z).is_some_and(|y| (p.y - y).abs() <= 3);
        // Looked at once a tick, as the planner asks this for thousands of places.
        let wet = Cell::new((-1, false));
        let is_wet = move |bot: &Bot| {
            let tick = bot.tick.get();
            if wet.get().0 != tick {
                wet.set((tick, bot.is_under_water(spot)));
            }
            wet.get().1
        };
        let reached = move |p: Pos| off(p) <= within && is_low(&bot, p) || is_wet(&bot);
        let goal = Goal { reached: Rc::new(reached), guess: Rc::new(move |p| (off(p) - within).max(0.0) * STEP) };
        if !self.travel(goal, tries).await || self.is_under_water(spot) {
            return false;
        }
        // The land around it may still be on its way to us.
        let is_seen = |x: i32, z: i32| self.kind(pos(spot[0] + x, self.feet().y, spot[1] + z)).is_some();
        until(200, || [(-24, -24), (-24, 24), (24, -24), (24, 24)].iter().all(|c| is_seen(c.0, c.1))).await;
        true
    }

    /// Whether we can see that there's water at a spot.
    fn is_under_water(&self, spot: [i32; 2]) -> bool {
        self.kind(pos(spot[0], SEA, spot[1])).is_some() && ground_at(&self.world.borrow(), spot[0], spot[1]).is_none()
    }

    fn ground_spot(&self) -> [i32; 2] {
        let f = self.feet();
        [f.x, f.z]
    }

    /// The home we share, if we do.
    pub(super) fn household(&self) -> Option<Household> {
        self.life.households.all().home_of(&self.life.player()).cloned()
    }

    fn change_homes<T>(&self, how: impl FnOnce(&mut Settlement) -> T) -> Outcome<T> {
        self.life.households.change(how).or_else(|e| GiveUp::because(format!("I can't write down who lives where: {e}")))
    }

    /// Whether a place is on the land around somebody else's home. That matters only to those who share a home themselves.
    pub(super) fn is_on_others_land(&self, p: Pos) -> bool {
        let all = self.life.households.all();
        if all.homes.len() < 2 || self.world.borrow().dimension != 0 {
            return false;
        }
        let Some(ours) = all.home_of(&self.life.player()) else { return false };
        let away = |h: &Household| h.centre().filter(|_| h.is_begun()).map_or(f64::MAX, |c| far(c, [p.x, p.z]));
        let near = away(ours);
        all.homes.iter().any(|h| h.id != ours.id && away(h) < near.min(OWN_LAND))
    }

    /// Where the foot of a bed goes, its head, and where to stand to lay it down.
    fn bed_cells(&self, home: &Household, bed: usize) -> Option<[Pos; 3]> {
        match (home.house, bed) {
            (Some(house), 0) => self.bed_in(Shape::Base, place_of(house), 0),
            (house, n) => self.bed_in(Shape::Bunkhouse, place_of(home.bunks?), n - usize::from(house.is_some())),
        }
    }

    /// Our own bed in the home we share, if it's there as far as we can see.
    pub(super) fn own_bed(&self) -> Option<Pos> {
        let home = self.household()?;
        let me = self.life.player();
        let bed = home.members.iter().find(|m| *m.name == *me)?.bed;
        self.bed_cells(&home, bed).map(|c| c[0]).filter(|&foot| self.block_name(foot) == "bed")
    }

    /// Whether a bed is that of another bot we live with.
    pub(super) fn is_anothers_bed(&self, p: Pos) -> bool {
        let Some(home) = self.household() else { return false };
        let me = self.life.player();
        home.members.iter().filter(|m| *m.name != *me).filter_map(|m| self.bed_cells(&home, m.bed)).any(|c| c[..2].contains(&p))
    }

    // ---- The order ----

    /// `settle`, `settle with <bot>`, `settle leave` and `settle list`.
    pub(super) fn order_settle(self: &Rc<Self>, args: &[&str]) {
        let me = self.life.player();
        match args {
            ["list"] => return self.say(self.homes_text()),
            ["leave"] => {
                return match self.life.households.change(|all| all.leave(&me)) {
                    Ok(()) => self.say("I don't share a home any more."),
                    Err(e) => self.refuse(format!("I can't write down who lives where: {e}")),
                };
            }
            [] | ["with", _, ..] => {}
            _ => return self.usage("settle [with <bot>]"),
        }
        if self.world.borrow().dimension != 0 {
            return self.refuse("Homes are in the Overworld. Tell me to go back there first.");
        }
        let at = self.ground_spot();
        let joined = if let ["with", other @ ..] = args {
            let other = other.join(" ");
            let known = self.life.households.all().homes.iter().flat_map(|h| &h.members).map(|m| m.name.clone()).find(|n| n.eq_ignore_ascii_case(&other));
            let other = known.unwrap_or(other);
            if other != *me && !self.life.friends.include(&other) {
                return self.refuse(format!("I don't know a bot called {other}."));
            }
            let chest = if other == *me { self.home_in_sight() } else { read_home(&self.life.settings.homes_file(), &other).filter(|&c| apart(c, self.feet()) <= NEARBY) };
            self.life.households.change(|all| all.join_with(&me, &other, at, chest.map(|c| [c.x, c.y, c.z])))
        } else {
            let (size, own) = (self.life.settings.home_size.clamp(1, LARGEST), self.home_in_sight());
            self.life.households.change(|all| all.join(&me, at, size, own.map(|c| [c.x, c.y, c.z]))).map(Ok)
        };
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(why)) => return self.refuse(why),
            Err(e) => return self.refuse(format!("I can't write down who lives where: {e}")),
        }
        self.stand_down("starting a job");
        self.say("I'll settle in a home with the others.");
        self.start_task("settling in", |bot| async move { bot.settle().await });
    }

    /// Our home chest, if we can see that it's really there.
    fn home_in_sight(&self) -> Option<Pos> {
        self.home().filter(|&c| is_chest(self.block_name(c)))
    }

    fn homes_text(&self) -> String {
        let all = self.life.households.all();
        if all.homes.is_empty() {
            return "No bots share a home here yet.".into();
        }
        let home = |h: &Household| {
            let place = h.centre().map_or("not chosen yet".into(), |c| format!("at {}, {}", c[0], c[1]));
            let names: Vec<&str> = h.members.iter().map(|m| m.name.as_str()).collect();
            format!("Home {} {place}: {}.", h.id, if names.is_empty() { "nobody".into() } else { names.join(", ") })
        };
        all.homes.iter().map(home).collect::<Vec<_>>().join(" ")
    }

    // ---- The job ----

    /// Whether we have a home, and a bed of our own there unless it's too far off to see.
    pub(super) fn has_place_at_home(&self) -> bool {
        let Some(home) = self.household().filter(|h| h.laid_out) else { return false };
        let me = self.life.player();
        let bed = home.members.iter().find(|m| *m.name == *me).and_then(|m| self.bed_cells(&home, m.bed));
        bed.is_none_or(|c| self.kind(c[0]).is_none_or(|k| k.name == "bed"))
    }

    /// Settles in a home without being told to. `is_house_only`: a few of us build the house, the rest is for later.
    pub(super) async fn settle_in(self: &Rc<Self>, is_house_only: bool) -> Outcome {
        if self.household().is_none() {
            let (me, at) = (self.life.player(), self.ground_spot());
            let (size, own) = (self.life.settings.home_size.clamp(1, LARGEST), self.home_in_sight());
            self.change_homes(|all| all.join(&me, at, size, own.map(|c| [c.x, c.y, c.z])))?;
        }
        if is_house_only { self.begin_home().await } else { self.settle().await }
    }

    /// The house of a new home, with its chest, table and furnaces. It's small, so more than a few of us would mostly wait for
    /// each other: the others go on with their own goals, and move in when it stands.
    async fn begin_home(self: &Rc<Self>) -> Outcome {
        wait(GATHERING).await;
        let Some(home) = self.household() else { return GiveUp::because("I have no home with the others any more") };
        let (me, members) = (self.life.player(), &home.members);
        let is_builder = members.iter().take(builders_of(members.len())).any(|m| *m.name == *me);
        let stands = home.house.map(place_of).is_some_and(|h| self.chest_in(h).is_some_and(|c| self.block_name(c) == "chest"));
        if !is_builder && !stands && home.chest.is_none() {
            return GiveUp::because("the others are building our house");
        }
        let home = self.settled_home().await?;
        let Some(origin) = home.house.map(place_of) else { return self.settle().await };
        self.raise(Shape::Base, origin).await?;
        self.move_into(&home, origin)
    }

    async fn settle(self: &Rc<Self>) -> Outcome {
        wait(GATHERING).await;
        let home = self.settled_home().await?;
        let me = self.life.player();
        let number = home.members.iter().position(|m| *m.name == *me).unwrap_or(0);
        let mut buildings = [(Shape::Base, home.house), (Shape::Bunkhouse, home.bunks)];
        if number >= AT_THE_HOUSE {
            buildings.reverse();
        }
        let mut trouble = None;
        for (shape, origin) in buildings {
            let Some(origin) = origin.map(place_of) else { continue };
            // For one bot the bed in the house will do. The others help build, or do it when they move in.
            if shape == Shape::Bunkhouse && home.house.is_some() && self.household().is_some_and(|h| h.members.iter().all(|m| m.bed == 0)) {
                continue;
            }
            if let Err(why) = self.raise(shape, origin).await {
                self.log(format!("The {} isn't finished: {why}", shape.key()));
                trouble = Some(why);
            }
            if shape == Shape::Base {
                self.move_into(&home, origin)?;
            }
        }
        if home.house.is_none()
            && let Some(chest) = home.chest.map(place_of)
            && self.home() != Some(chest)
        {
            self.set_home(chest);
        }
        let bed = home.members.get(number).and_then(|m| self.bed_cells(&home, m.bed));
        // On our own, looking far and wide for wool or string comes last.
        if self.goal().is_none() || self.is_bed_at_hand() {
            self.see_to_bed(bed).await;
        }
        if let Some(origin) = home.stores.map(place_of)
            && let Err(why) = self.raise(Shape::Stores(self.pairs_wanted(origin)), origin).await
        {
            self.log(format!("The chests aren't all there: {why}"));
        }
        // What was in the way of it may be gone by now.
        self.see_to_bed(bed).await;
        if let Some(why) = trouble.filter(|_| self.home_in_sight().is_none()) {
            return Err(why);
        }
        let own = if self.own_bed().is_some() { "I have my own bed there" } else { "I still need a bed" };
        let place = home.centre().unwrap_or_default();
        self.say(format!("Our home is at {}, {}. {own}.", place[0], place[1]));
        Ok(())
    }

    /// Our home, once it's settled where everything goes. One of us finds the place, and the others come along.
    async fn settled_home(self: &Rc<Self>) -> Outcome<Household> {
        let mut has_wood = false;
        loop {
            let Some(home) = self.household() else { return GiveUp::because("I have no home with the others any more") };
            if home.laid_out {
                return Ok(home);
            }
            if !has_wood && home.chest.is_none() {
                has_wood = true;
                self.bring_wood(&home).await;
                continue;
            }
            if let Some(_founder) = Founder::take(self.life.settings.server(), home.id) {
                // The one before us may have been done just now.
                self.life.households.watched.forget();
                if !self.household().is_some_and(|h| h.laid_out) {
                    self.find_place(&home).await?;
                }
                continue;
            }
            self.now("Waiting for the others to find a place for our home");
            let _patient = self.work.watch.patiently();
            if let Some(aim) = home.aim.filter(|&a| far(a, self.ground_spot()) > 24.0 && !self.is_under_water(a)) {
                self.go_near(aim, 16.0, 1).await;
            }
            wait(40).await;
        }
    }

    /// Fells our share of the wood for a new home while there are trees about: where it's to stand there may be none, and
    /// going back for it takes minutes.
    async fn bring_wood(self: &Rc<Self>, home: &Household) {
        let builders = if self.goal().is_some() { builders_of(home.members.len()) } else { home.members.len().max(1) };
        let share = (HOUSE_LOGS / builders as i32).max(FEWEST_LOGS);
        let me = self.position.get();
        let is_wood = |name: &str| name.ends_with("_log") && !name.starts_with("stripped_");
        let Some(away) = self.world.borrow().find(|k| is_wood(k.name), me, 1).first().map(|f| f.1) else { return };
        let short = share - self.count("log") - self.count("planks") / 4;
        if away > TREES_NEARBY || short <= 0 || self.is_night() && self.is_poorly_equipped() {
            return;
        }
        let _ = within(WOOD_TIME, self.obtain("log", self.count("log") + short)).await;
        self.mover.stop();
        self.close_screen();
        self.pack_up().await;
    }

    async fn find_place(self: &Rc<Self>, home: &Household) -> Outcome {
        let id = home.id;
        if let Some(chest) = home.chest.map(place_of) {
            // A home that's there already gets what it lacks.
            self.go_near([chest.x, chest.z], 6.0, 6).await;
            let floor = vec3(f64::from(chest.x) + 0.5, f64::from(chest.y) + EYE, f64::from(chest.z) + 0.5);
            let bunks = self.site_for(Shape::Bunkhouse, floor, 90.0).await;
            let stores = self.site_for(Shape::Stores(PAIRS), floor, -90.0).await;
            for why in [&bunks, &stores].into_iter().filter_map(|s| s.as_ref().err()) {
                self.log(format!("No room for all of it: {why}"));
            }
            return self.lay_out(id, None, bunks.ok(), stores.ok());
        }
        let mut bad = Vec::new();
        while bad.len() < TRIES {
            let me = self.ground_spot();
            let Some(spot) = self.change_homes(|all| {
                let spot = all.next_spot(id, me, &bad);
                if let Some(home) = all.home_mut(id) {
                    home.aim = spot;
                }
                spot
            })?
            else {
                break;
            };
            self.now(format!("Looking at {}, {} for our home", spot[0], spot[1]));
            bad.push(spot);
            if !self.go_near(spot, 6.0, 6).await {
                self.log(format!("I can't get to {}, {}, or it's in the water", spot[0], spot[1]));
                continue;
            }
            match self.plan_home().await {
                Ok([house, bunks, stores]) => return self.lay_out(id, Some(house), Some(bunks), Some(stores)),
                Err(why) => self.log(format!("Not here: {why}")),
            }
        }
        GiveUp::because("I can't find a good place for our home. Take us to open ground and ask again")
    }

    /// Finds room for the three buildings around here, all of it or nothing.
    async fn plan_home(self: &Rc<Self>) -> Outcome<[Pos; 3]> {
        let house = self.site_for(Shape::Base, self.position.get(), self.facing()).await?;
        // The other two to either side of it, by their doors.
        let floor = vec3(f64::from(house.x) + 3.5, f64::from(house.y) + 1.0 + EYE, f64::from(house.z) + 3.5);
        let bunks = match self.site_for(Shape::Bunkhouse, floor, 90.0).await {
            Ok(bunks) => bunks,
            Err(why) => {
                self.forget_site(house);
                return Err(why);
            }
        };
        match self.site_for(Shape::Stores(PAIRS), floor, -90.0).await {
            Ok(stores) => Ok([house, bunks, stores]),
            Err(why) => {
                self.forget_site(house);
                self.forget_site(bunks);
                Err(why)
            }
        }
    }

    fn lay_out(&self, id: u32, house: Option<Pos>, bunks: Option<Pos>, stores: Option<Pos>) -> Outcome {
        let list = |p: Pos| [p.x, p.y, p.z];
        self.change_homes(|all| {
            if let Some(home) = all.home_mut(id) {
                (home.house, home.bunks, home.stores) = (house.map(list), bunks.map(list), stores.map(list));
                home.laid_out = true;
            }
        })
    }

    /// The chest in our house is where we keep things from now on.
    fn move_into(&self, home: &Household, house: Pos) -> Outcome {
        let Some(chest) = self.chest_in(house).filter(|&c| self.block_name(c) == "chest") else { return Ok(()) };
        if self.home() != Some(chest) {
            self.set_home(chest);
        }
        if home.chest.is_none() {
            self.change_homes(|all| {
                if let Some(home) = all.home_mut(home.id) {
                    home.chest = Some([chest.x, chest.y, chest.z]);
                }
            })?;
        }
        Ok(())
    }

    /// How many double chests the row should have: one more than there are, once those are nearly full.
    fn pairs_wanted(&self, origin: Pos) -> i32 {
        let there = (0..MOST_PAIRS).take_while(|&n| self.pair_at(origin, n).is_some_and(|p| self.block_name(p) == "chest")).count() as i32;
        let known = self.chests_at_home();
        let free: usize = known.iter().map(super::stores::Chest::free_slots).sum();
        let more = i32::from(there >= PAIRS && !known.is_empty() && free < NEARLY_FULL);
        (there + more).clamp(PAIRS, MOST_PAIRS)
    }

    /// Whether we have a bed or what it takes, or see enough sheep for it.
    fn is_bed_at_hand(&self) -> bool {
        self.count("bed") > 0 || self.count("wool") >= 3 || self.count("string") >= 12 || self.prey(Some(&["sheep"]), true).len() >= 3
    }

    async fn see_to_bed(self: &Rc<Self>, cells: Option<[Pos; 3]>) {
        if let Some([foot, head, stand]) = cells
            && let Err(why) = self.lay_bed(foot, head, stand).await
        {
            self.log(format!("No bed for me yet: {why}"));
        }
    }

    /// Makes a bed and lays it down in its place, if there's none.
    async fn lay_bed(self: &Rc<Self>, foot: Pos, head: Pos, stand: Pos) -> Outcome {
        if apart(self.feet(), stand) > 6.0 && !self.travel(Goal::near(stand, 6.0, 3), 6).await {
            return GiveUp::because("I can't get to the place for my bed");
        }
        if self.block_name(foot) == "bed" {
            return Ok(());
        }
        if self.count("bed") == 0 {
            // Without sheep nearby it takes a dozen pieces of string, and that can wait for a better day.
            match within(BED_TIME, self.obtain("bed", 1)).await {
                Some(result) => result?,
                None => {
                    self.mover.stop();
                    self.close_screen();
                    return GiveUp::because("it takes too long to find wool or string");
                }
            }
        }
        for _ in 0..3 {
            if !self.travel(Goal::near(stand, 0.5, 0), 6).await {
                return GiveUp::because("I can't get to the place for my bed");
            }
            for p in [foot, head] {
                if !self.world.borrow().passable_at(p) && self.block_name(p) != "bed" {
                    self.dig(p).await;
                }
            }
            let Some(slot) = self.slot_of("bed") else { return GiveUp::because("I've lost my bed") };
            if self.hold(slot, PLACE_SLOT).await {
                // Its head points the way we look.
                turn(Step::look(self.face(middle(head)))).await;
                self.click(pos(foot.x, foot.y - 1, foot.z), 1);
                if until(20, || self.block_name(foot) == "bed").await {
                    self.refresh_bag();
                    return Ok(());
                }
            }
            wait(20).await;
        }
        GiveUp::because("my bed won't go where it should")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(all: &Settlement) -> Vec<usize> {
        all.homes.iter().map(|h| h.members.len()).collect()
    }

    /// So many bots that all ask for a home at the spawn.
    fn start(bots: usize) -> Settlement {
        let mut all = Settlement::default();
        (0..bots).for_each(|n| all.join(&format!("Bot{n}"), [0, 0], 10, None));
        all
    }

    fn build(all: &mut Settlement) {
        for (home, x) in all.homes.iter_mut().zip([100, 300]) {
            (home.house, home.laid_out) = (Some([x, 64, 0]), true);
        }
    }

    #[test]
    fn those_who_start_together_are_shared_out_evenly() {
        for (bots, homes) in [(1, vec![1]), (9, vec![9]), (14, vec![14]), (15, vec![8, 7]), (20, vec![10, 10]), (48, vec![10, 10, 10, 9, 9])] {
            let mut got = sizes(&start(bots));
            got.sort_unstable_by(|a, b| b.cmp(a));
            assert_eq!(got, homes, "{bots} bots");
        }
    }

    #[test]
    fn everyone_has_a_bed_of_their_own() {
        for home in start(48).homes {
            let mut beds: Vec<usize> = home.members.iter().map(|m| m.bed).collect();
            beds.sort_unstable();
            assert_eq!(beds, (0..home.members.len()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn only_the_five_newest_leave_a_home_that_stands() {
        let mut all = start(10);
        build(&mut all);
        (10..14).for_each(|n| all.join(&format!("Bot{n}"), [90, 0], 10, None));
        assert_eq!(sizes(&all), [14]);
        all.join("Bot14", [90, 0], 10, None);
        assert_eq!(sizes(&all), [10, 5]);
        let names: Vec<&str> = all.homes[1].members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Bot10", "Bot11", "Bot12", "Bot13", "Bot14"]);
        // Whoever comes next goes where there are the fewest, and one far away from both starts anew.
        all.join("Bot15", [90, 0], 10, None);
        build(&mut all);
        all.join("Bot16", [5000, 0], 10, None);
        assert_eq!(sizes(&all), [10, 6, 1]);
    }

    #[test]
    fn those_told_to_live_together_stay_together() {
        let mut all = Settlement::default();
        for n in 0..15 {
            all.join_with(&format!("Bot{n}"), "Bot0", [0, 0], None).unwrap();
        }
        assert_eq!(sizes(&all), [15]);
        assert!(all.join_with("Late", "Bot3", [0, 0], None).unwrap_err().contains("full"));
        all.leave("Bot3");
        all.join_with("Late", "Bot0", [0, 0], None).unwrap();
        assert_eq!(all.home_of("Late").unwrap().members.last().unwrap().bed, 3, "the bed that's free");
    }

    #[test]
    fn homes_keep_their_distance() {
        let mut all = start(48);
        for i in 0..all.homes.len() {
            let id = all.homes[i].id;
            let spot = all.next_spot(id, [0, 0], &[]).unwrap();
            all.homes[i].aim = Some(spot);
        }
        let spots: Vec<[i32; 2]> = all.homes.iter().filter_map(Household::centre).collect();
        for (i, &a) in spots.iter().enumerate() {
            assert!((99.0..=251.0).contains(&far(a, [0, 0])), "{a:?}");
            assert!(spots[..i].iter().all(|&b| far(a, b) >= BETWEEN_HOMES), "{spots:?}");
        }
        let first = all.homes[0].id;
        let next = all.next_spot(first, [0, 0], &[spots[0]]).unwrap();
        assert!(far(next, spots[0]) >= SAME_SPOT);
    }

    #[test]
    fn are_kept_in_a_file_that_others_share() {
        let folder = std::env::temp_dir().join(format!("households-{}", std::process::id()));
        let file = folder.join("households.json");
        let (a, b) = (Households::new(file.clone(), "a:1".into()), Households::new(file, "b:1".into()));
        a.change(|all| all.join("Rex", [3, 4], 10, None)).unwrap();
        b.change(|all| all.join("Max", [3, 4], 10, None)).unwrap();
        assert!(a.all().home_of("Rex").is_some() && a.all().home_of("Max").is_none() && b.all().home_of("Max").is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
