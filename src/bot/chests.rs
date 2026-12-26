//! Chests: choosing one to fill, putting things in and getting them out, and working for one until told to stop.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use super::Bot;
use super::bag::{Slot, food_points, is_put_by, open_place, spaced};
use super::craft::stack_size;
use super::food::{self, meal_points};
use super::planner::{Token, first_source, fits, is_coal, is_log, is_planks, tool_level};
use super::script::{until, wait};
use super::stores::away;
use super::work::{GiveUp, Outcome};
use crate::game::data::data;
use crate::path::router::{Goal, STEP};
use crate::proto::packets::{Item, screen};
use crate::proto::send::{Change, Place, container};
use crate::proto::{Pos, Vec3, pos};

/// How long we wait, in ticks, after the server refused to put something in a chest.
const AFTER_REFUSAL: u32 = 8;

/// A farm goes to the chest with so many stacks of what it's for, if the chest is no farther than this.
const LOAD: i32 = 2;
const SHORT_TRIP: f64 = 48.0;

/// How far a farm has got. It's kept when dying starts the job again.
#[derive(Default)]
pub struct Farm {
    trips: Cell<i32>,
    /// How many are in the chest.
    items: Cell<i32>,
    /// How many we had to begin with.
    start: Cell<Option<i32>>,
}

/// What came of filling a chest: stacks that went in, and those that didn't.
pub(super) struct Stored {
    pub stacks: i32,
    pub left: i32,
}

pub(super) fn is_chest(name: &str) -> bool {
    matches!(name, "chest" | "trapped_chest" | "barrel" | "copper_chest")
}

/// The file with everyone's chest. Bots in the same folder share it.
static HOMES: Mutex<()> = Mutex::new(());

pub fn read_home(file: &PathBuf, name: &str) -> Option<Pos> {
    let homes: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    let at = |c| homes[name][c].as_i64().map(|v| v as i32);
    Some(pos(at("x")?, at("y")?, at("z")?))
}

fn write_home(file: &PathBuf, name: &str, p: Pos) -> std::io::Result<()> {
    let _one_at_a_time = HOMES.lock().unwrap_or_else(|e| e.into_inner());
    let mut homes: Map<String, Value> = fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    homes.insert(name.into(), json!({ "x": p.x, "y": p.y, "z": p.z }));
    fs::write(file, Value::Object(homes).to_string())
}

impl Bot {
    /// The chest to fill: where we were told, kept between runs.
    pub fn home(&self) -> Option<Pos> {
        self.life.home.get()
    }

    /// Uses the chest nearest to a place from now on.
    pub fn choose_home(&self, near: Vec3) -> Option<Pos> {
        let chest = self.find_chest(near)?;
        self.set_home(chest);
        Some(chest)
    }

    pub(super) fn set_home(&self, chest: Pos) {
        self.life.home.set(Some(chest));
        if let Err(e) = write_home(&self.life.settings.homes_file(), &self.life.settings.username, chest) {
            self.log(format!("I can't write down where my chest is: {e}"));
        }
    }

    pub(super) fn find_chest(&self, near: Vec3) -> Option<Pos> {
        let found = self.world.borrow().find(|k| is_chest(k.name), near, 1);
        found.first().filter(|f| f.1 <= 10.0).map(|f| f.0)
    }

    /// Walks up to a chest and opens it. Returns what requests call its slots.
    pub(super) async fn open_chest(self: &Rc<Self>, chest: Pos) -> Outcome<u8> {
        let there = self.aisle_at(chest).unwrap_or_else(|| Goal::beside(chest));
        if !self.travel(there, 12).await {
            return GiveUp::because("I can't get to the chest. Clear the way, or show me another one");
        }
        self.look_inside(chest).await
    }

    /// Opens a chest we're standing at.
    pub(super) async fn look_inside(self: &Rc<Self>, chest: Pos) -> Outcome<u8> {
        let name = self.block_name(chest);
        if !is_chest(name) {
            return GiveUp::because("the chest is gone. Show me another and say this is home");
        }
        self.open(chest, screen::CONTAINER).await?;
        until(20, || !self.bag.container().is_empty()).await;
        Ok(if name == "barrel" { container::BARREL } else { container::CONTAINER })
    }

    /// Puts the contents of our slots into an open chest, except those to keep.
    pub(super) async fn store(&self, kind: u8, keep: impl Fn(usize) -> bool) -> Stored {
        let mut result = Stored { stacks: 0, left: 0 };
        for slot in (0..super::bag::BAG_SIZE).filter(|&s| !keep(s)) {
            let mut is_refused = false;
            for _ in 0..8 {
                let item = self.bag.item(Slot::Bag(slot));
                if item.is_empty() {
                    break;
                }
                let name = self.bag.name_of(&item);
                let most = stack_size(name);
                // Top up a matching pile first, then use an empty slot.
                let place = {
                    let there = self.bag.container();
                    let is_same = |i: &Item| i.id == item.id && i.meta == item.meta && i.count < most;
                    let to = there.iter().position(is_same).or_else(|| there.iter().position(Item::is_empty));
                    to.map(|to| (to, there[to].count, there[to].stack_id.unwrap_or(0)))
                };
                let Some((to, count, stack_id)) = place else {
                    result.left += 1;
                    is_refused = false;
                    break;
                };
                let n = item.count.min(most - count);
                let change = Change::Put { count: n as u8, from: open_place(&self.bag, slot), to: Place { kind, slot: to as u8, stack_id } };
                if !self.ask(vec![change], format!("stored {n} {name}"), Some(item)).await {
                    // Someone else at the same chest was quicker. We see what they did in a moment, and try again.
                    is_refused = true;
                    wait(AFTER_REFUSAL).await;
                    continue;
                }
                is_refused = false;
                result.stacks += 1;
            }
            result.left += i32::from(is_refused);
        }
        result
    }

    /// Gets things out of the chest nearest to someone, or else our own. Returns how many.
    pub async fn take(self: &Rc<Self>, token: Token, count: i32, near: Vec3) -> Outcome<i32> {
        let Some(chest) = self.find_chest(near).or(self.home()) else {
            return GiveUp::because("I can't see a chest near you. Stand by one and ask again");
        };
        let kind = self.open_chest(chest).await?;
        let mut got = 0;
        let slots = self.bag.container().len();
        for slot in 0..slots {
            if got < count && fits(token, self.name_in_chest(slot)) {
                got += self.take_out(kind, slot, count - got).await;
            }
        }
        self.leave_chest(chest);
        Ok(got)
    }

    pub(super) fn name_in_chest(&self, slot: usize) -> &'static str {
        self.bag.container().get(slot).map_or("", |i| self.bag.name_of(i))
    }

    /// Takes up to so many of what's in a slot of the open chest. Returns how many.
    pub(super) async fn take_out(&self, kind: u8, slot: usize, most: i32) -> i32 {
        let Some(item) = self.bag.container().get(slot).cloned() else { return 0 };
        let n = item.count.min(most.clamp(0, 64) as u16);
        let Some(to) = self.room_for(&item, n).filter(|_| n > 0) else { return 0 };
        let from = Place { kind, slot: slot as u8, stack_id: item.stack_id.unwrap_or(0) };
        let change = Change::Put { count: n as u8, from, to: open_place(&self.bag, to) };
        let what = format!("took {n} {}", self.bag.name_of(&item));
        if self.ask(vec![change], what, Some(item)).await { n.into() } else { 0 }
    }

    /// Gets something to eat out of a chest, worth so many points: what's ready first.
    pub(super) async fn take_meals(self: &Rc<Self>, chest: Pos, points: f64) -> Outcome {
        self.now("Getting food from the chest");
        let kind = self.open_chest(chest).await?;
        let slots = self.bag.container().len();
        let mut left = points;
        for worth in [meal_points, food_points] {
            for slot in 0..slots {
                let each = worth(self.name_in_chest(slot));
                if each > 0.0 && left > 0.0 {
                    left -= each * f64::from(self.take_out(kind, slot, (left / each).ceil() as i32).await);
                }
            }
        }
        self.leave_chest(chest);
        Ok(())
    }

    /// Closes a chest. We remember what's in it if it's one of those at home.
    pub(super) fn leave_chest(&self, chest: Pos) {
        self.note_chest(chest);
        self.close_screen();
    }

    /// Puts everything except our armour and best sword into the chest nearest to a player, or to us.
    pub async fn deposit(self: &Rc<Self>, near: Vec3) -> Outcome {
        let Some(chest) = self.find_chest(near).or_else(|| self.chest_meant()) else {
            return GiveUp::because("I can't see a chest near you. Stand by one and ask again");
        };
        let kind = self.open_chest(chest).await?;
        let sword = self.best_tool_of("sword");
        let Stored { stacks, left } = self.store(kind, |slot| Some(slot) == sword).await;
        self.leave_chest(chest);
        self.say(match (stacks, left) {
            (0, 0) => "I had nothing to put away.".into(),
            (_, 0) => "All in the chest.".into(),
            _ => format!("I put {stacks} stacks in the chest, but {left} didn't fit."),
        });
        if left > 0 { Err(GiveUp::Told) } else { Ok(()) }
    }

    fn best_tool_of(&self, kind: &str) -> Option<usize> {
        let items = self.bag.items();
        let level = |slot: usize| {
            let name = self.bag.name_of(&items[slot]);
            if is_put_by(name, &items[slot]) { 0 } else { tool_level(name, kind) }
        };
        (0..items.len()).filter(|&s| level(s) > 0).max_by_key(|&s| (level(s), std::cmp::Reverse(s)))
    }

    // ---- Farming ----

    /// Gets `count` of something, or carries on until told to stop (0). With a chest the bag is emptied into it whenever
    /// it's full. Without one we keep what we can carry.
    pub async fn farm(self: &Rc<Self>, token: Token, chest: Option<Pos>, count: i32, farm: Rc<Farm>) -> Outcome {
        self.work.gather.farming.set(true);
        let start = farm.start.get().unwrap_or_else(|| self.count(token));
        farm.start.set(Some(start));
        let left = || if count > 0 { count - (farm.items.get() + self.count(token) - start) } else { i32::MAX };
        let mut setbacks = 0;
        while left() > 0 {
            match self.farm_some(token, chest, left(), &farm).await {
                Ok(true) => setbacks = 0,
                Ok(false) => return Ok(()),
                Err(GiveUp::Full) if self.bag.free_slots() <= 2 => self.close_screen(),
                Err(why) => {
                    setbacks += 1;
                    if setbacks > if count > 0 { 2 } else { 5 } {
                        return Err(why);
                    }
                    self.log(format!("Farm setback {setbacks}: {why}"));
                    self.close_screen();
                    let _patient = self.work.watch.patiently();
                    wait(100 * setbacks).await;
                }
            }
        }
        Ok(())
    }

    /// The next few, or a trip to the chest. Returns whether to carry on.
    async fn farm_some(self: &Rc<Self>, token: Token, chest: Option<Pos>, left: i32, farm: &Farm) -> Outcome<bool> {
        for _ in 0..6 {
            if self.bag.free_slots() > 2 || self.drop_junk(&[token]).await.is_err() {
                break;
            }
        }
        // With the chest close by a trip costs little, and what's in it is safe if we die.
        let is_load = |c: Pos| self.count(token) >= LOAD * i32::from(stack_size(token)) && away(self.feet(), c) <= SHORT_TRIP;
        if self.bag.free_slots() <= 2 || chest.is_some_and(is_load) {
            let Some(chest) = chest else {
                self.say(format!("My bag is full: I have {} {}. Choose a chest with \"home\" and I can carry on.", self.count(token), spaced(token)));
                return Ok(false);
            };
            let has_room = self.unload(token, chest, farm).await?;
            if !has_room {
                self.say(format!("The chest is full. I brought {} {} in {} trips.", farm.items.get(), spaced(token), farm.trips.get()));
            } else if self.bag.free_slots() <= 2 {
                self.say("My bag is full of things I need, and emptying it into the chest made no room. Take some off me.");
                return Ok(false);
            }
            return Ok(has_room);
        }
        self.tool_up(token, left).await;
        let is_precious = ["diamond", "emerald", "gold"].iter().any(|w| token.contains(w));
        let some = i32::from(stack_size(token)).min(if is_precious { 8 } else { 32 }).min(left);
        self.obtain(token, self.count(token) + some).await?;
        // Without a number nobody is waiting for it, and there would be no trees left in the end.
        if left == i32::MAX {
            self.replant().await;
        }
        Ok(true)
    }

    /// Empties the bag into the chest. Returns false when that's full.
    async fn unload(self: &Rc<Self>, token: Token, chest: Pos, farm: &Farm) -> Outcome<bool> {
        let have = self.count(token);
        self.now(format!("Taking {have} {} to the chest", spaced(token)));
        self.pack_up().await;
        let kind = self.open_chest(chest).await?;
        let keep = self.slots_to_keep();
        let stored = self.store(kind, |slot| keep.contains(&slot) && !fits(token, self.bag.name_in(Slot::Bag(slot)))).await;
        self.leave_chest(chest);
        // The rest goes in the other chests at home, if there are any.
        let mut has_room = stored.left == 0;
        if !has_room {
            self.look_in_chests(0).await;
            self.put_away(Some(token)).await;
            has_room = self.loot(Some(token)).is_empty();
        }
        self.refresh_bag();
        wait(22).await;
        farm.trips.set(farm.trips.get() + 1);
        farm.items.set(farm.items.get() + have - self.count(token));
        self.log(format!("Farm: trip {}, {} {} in the chest so far", farm.trips.get(), farm.items.get(), spaced(token)));
        Ok(has_room)
    }

    /// Puts what we've gathered into a chest, and keeps what we need.
    pub(super) async fn empty_into(self: &Rc<Self>, chest: Pos) -> Outcome {
        self.now("Emptying my bag into the chest");
        self.pack_up().await;
        let kind = self.open_chest(chest).await?;
        let keep = self.slots_to_keep();
        self.store(kind, |slot| keep.contains(&slot)).await;
        self.leave_chest(chest);
        self.refresh_bag();
        wait(22).await;
        Ok(())
    }

    /// An axe for a lot of wood, or a shovel for a lot of sand: it pays for itself. (The planner sees to pickaxes.)
    async fn tool_up(self: &Rc<Self>, token: Token, count: i32) {
        // Wool without killing the sheep, and they grow it again.
        if (token == "wool" || token.ends_with("_wool")) && self.count("shears") == 0 && (count > 8 || self.prey(Some(&["sheep"]), false).is_empty())
        {
            return self.try_for("shears", 1).await;
        }
        let Some(block) = first_source(token).and_then(|b| data().block(b)) else { return };
        let (tool, worth) = match () {
            () if data().speed(block, "stone_axe") > 1.0 => ("axe", 12),
            () if data().speed(block, "stone_shovel") > 1.0 => ("shovel", 32),
            () => return,
        };
        if count < worth || self.uses_left(tool, 1) >= count.min(12) {
            return;
        }
        let is_stone = count >= 48 || self.count("rock") >= 3;
        let name = match (tool, is_stone) {
            ("axe", true) => "stone_axe",
            ("axe", false) => "wooden_axe",
            (_, true) => "stone_shovel",
            (_, false) => "wooden_shovel",
        };
        self.try_for(name, self.count(name) + 1).await;
    }

    /// What to hang on to when emptying the bag: the best of each tool, our food, and what it takes to replace a tool on
    /// the spot.
    pub(super) fn slots_to_keep(&self) -> Vec<usize> {
        let mut keep: Vec<Option<usize>> = ["sword", "pickaxe", "axe", "shovel", "hoe"].iter().map(|k| self.best_tool_of(k)).collect();
        let points = |slot: usize| meal_points(self.bag.name_in(Slot::Bag(slot))) * f64::from(self.bag.item(Slot::Bag(slot)).count);
        let mut meals: Vec<(usize, f64)> = (0..super::bag::BAG_SIZE).map(|slot| (slot, points(slot))).filter(|m| m.1 > 0.0).collect();
        meals.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut kept = 0.0;
        for (slot, points) in meals {
            if kept < food::JOB {
                keep.push(Some(slot));
                kept += points;
            }
        }
        if kept == 0.0 {
            keep.push(self.bag.meal().map(|b| b.slot));
        }
        keep.extend(["crafting_table", "furnace", "smoker", "shears", "bow", "arrow"].iter().map(|n| self.bag.has(n)));
        keep.push(self.bag.find(is_log).or_else(|| self.bag.find(is_planks)));
        keep.push(self.bag.find(is_coal));
        let items = self.bag.items();
        let put_by = (0..items.len()).filter(|&s| is_put_by(self.bag.name_of(&items[s]), &items[s]));
        keep.into_iter().flatten().chain(put_by).collect()
    }

    /// Puts down a chest of our own, out in the open, and makes it the home one.
    pub async fn make_own_chest(self: &Rc<Self>) -> Outcome {
        self.now("Setting up a chest");
        self.obtain("chest", 1).await?;
        let bot = self.clone();
        // Clear of the places we're to leave alone, with a few blocks to spare.
        let out = move |p: Pos| {
            bot.life.settings.keep_away.iter().map(|k| k.r + 4.0 - (f64::from(p.x) - k.x).hypot(f64::from(p.z) - k.z)).fold(0.0, f64::max)
        };
        if out(self.feet()) > 0.0 {
            let far = out.clone();
            let goal = Goal { reached: Rc::new(move |p| out(p) == 0.0), guess: Rc::new(move |p| far(p) * STEP) };
            if !self.travel(goal, 6).await {
                return GiveUp::because("I can't get away from here to put a chest down. Take me to open ground");
            }
        }
        if self.feet().y < 60 {
            self.surface().await?;
        }
        self.pack_up().await;
        let p = self.place("chest").await?;
        self.set_home(p);
        self.say(format!("My chest is at {}, {}, {}.", p.x, p.y, p.z));
        Ok(())
    }
}
