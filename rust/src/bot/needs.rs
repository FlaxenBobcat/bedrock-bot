//! Looking after itself: a weapon before dark, something to eat, and a hole in the ground for a bad night.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::bag::{spaced, weapon_score};
use super::planner::{Act, Blocked, PlanStep, Token, is_log, is_planks, level_of};
use super::script::{until, wait};
use super::work::Outcome;
use crate::game::kind::is_filler;
use crate::proto::{Pos, pos};

/// Peaceful animals that are food.
const GAME: [&str; 6] = ["cow", "pig", "sheep", "chicken", "mooshroom", "rabbit"];

/// The ticks from when on to look into each need again.
#[derive(Default)]
pub struct Next {
    dark: Cell<i64>,
    arm: Cell<i64>,
    feed: Cell<i64>,
    larder: Cell<i64>,
    shelter: Cell<i64>,
}

impl Bot {
    /// The time of day: 0 is sunrise, 12000 sunset.
    pub fn day_time(&self) -> i64 {
        self.work.time.get().map_or(0, |(time, at)| (i64::from(time) + self.tick.get() - at).rem_euclid(24000))
    }

    pub fn is_night(&self) -> bool {
        (13001..23000).contains(&self.day_time())
    }

    pub fn is_poorly_equipped(&self) -> bool {
        let is_good = |n: &&str| ["iron_", "diamond_", "netherite_", "chainmail_"].iter().any(|m| n.starts_with(m));
        self.bag.armour_names().iter().filter(|n| is_good(n)).count() < 3 || !self.has_at_least("stone", "sword")
    }

    /// Whether we have or wear a piece of gear of at least this material.
    pub fn has_at_least(&self, material: &str, kind: &str) -> bool {
        let level = level_of(material);
        self.belongings().iter().any(|b| b.0.rsplit_once('_').is_some_and(|(m, k)| k == kind && level_of(m) >= level))
    }

    /// Sees to our own needs before going on with a plan. Returns whether that calls for a new plan.
    pub async fn look_after(self: &Rc<Self>, plan: &[PlanStep]) -> Outcome<bool> {
        if self.arm_up().await? {
            return Ok(true);
        }
        let memory = &self.work.gather;
        if memory.dressing.get() {
            self.dress().await;
        }
        if memory.is_sparing() {
            return Ok(false);
        }
        // What's left to do at the table or the furnace is as safe as a hole.
        let goes_out = plan.iter().any(|s| matches!(s.act, Act::Gather { .. } | Act::Hunt { .. }));
        if self.before_dark().await? || goes_out && self.shelter(false).await? || self.feed().await {
            return Ok(true);
        }
        let ours = self.pick_level();
        let level = plan
            .iter()
            .filter_map(|s| if let Act::Gather { pick, .. } = s.act { Some(pick) } else { None })
            .filter(|&p| p <= ours)
            .max()
            .unwrap_or(0);
        if level == 0 || self.uses_left("pickaxe", level) >= 12 {
            return Ok(false);
        }
        let spare = if level >= 3 { "iron_pickaxe" } else { "stone_pickaxe" };
        self.log(format!("Making a spare {}", spaced(spare)));
        let _errand = memory.spare();
        self.obtain(spare, self.count(spare) + 1).await?;
        Ok(true)
    }

    /// Gets something for our own use on the way. It's no matter if that fails.
    pub async fn try_for(self: &Rc<Self>, token: Token, count: i32) {
        let _errand = self.work.gather.spare();
        if let Err(why) = self.obtain(token, count).await {
            self.log(format!("No {}: {why}", spaced(token)));
        }
    }

    /// Bare hands take half a minute to beat a zombie. As soon as there's a spare moment at a table with the wood or
    /// stone in the bag, makes a sword.
    async fn arm_up(self: &Rc<Self>) -> Outcome<bool> {
        let next = &self.work.gather.next.arm;
        if self.bag.best(weapon_score).is_some() || next.get() > self.tick.get() {
            return Ok(false);
        }
        if self.bag.find(|n| is_log(n) || is_planks(n)).is_none() {
            return Ok(false);
        }
        for sword in ["stone_sword", "wooden_sword"] {
            let Ok(plan) = self.plan_for(&[(sword, 1)], &Blocked::default()) else { continue };
            if !plan.iter().all(|s| matches!(s.act, Act::Craft(_))) {
                continue;
            }
            next.set(self.tick.get() + 1200);
            for s in &plan {
                if let Act::Craft(way) = &s.act {
                    self.craft_step(s.token, s.count, way).await?;
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// A sword before dark, or first thing when caught out without one. Failing that, with monsters about, a hole in the
    /// ground.
    async fn before_dark(self: &Rc<Self>) -> Outcome<bool> {
        let next = &self.work.gather.next.dark;
        if !(11000..=22500).contains(&self.day_time()) || self.bag.best(weapon_score).is_some() || next.get() > self.tick.get() {
            return Ok(false);
        }
        next.set(self.tick.get() + 1200);
        let is_near = || self.world.borrow().find(|k| k.name.ends_with("_log"), self.position.get(), 1).first().is_some_and(|f| f.1 < 24.0);
        if self.bag.find(|n| is_log(n) || is_planks(n)).is_none() && !is_near() {
            return if self.is_night() { self.shelter(true).await } else { Ok(false) };
        }
        self.log("Making a sword before anything else: it is getting dark");
        self.try_for(if self.count("rock") >= 2 && self.pick_level() > 0 { "stone_sword" } else { "wooden_sword" }, 1).await;
        Ok(true)
    }

    // ---- Food ----

    fn has_game_within(&self, range: f64) -> bool {
        self.prey(Some(&GAME), false).iter().any(|q| q.away < range)
    }

    /// Nothing to eat and getting hungry: sees to that first, if there's any game about.
    async fn feed(self: &Rc<Self>) -> bool {
        let next = &self.work.gather.next.feed;
        let hunger = self.hunger.get();
        if hunger > 10.0 || self.bag.meals() > 0.0 || next.get() > self.tick.get() || hunger > 6.0 && !self.has_game_within(20.0) {
            return false;
        }
        next.set(self.tick.get() + 2400);
        self.stock_up(4).await
    }

    async fn stock_up(self: &Rc<Self>, count: i32) -> bool {
        if self.prey(Some(&GAME), false).is_empty() {
            return false;
        }
        self.log("Seeing to some food first");
        self.try_for("cooked_meat", self.count("cooked_meat") + count).await;
        true
    }

    /// With nothing to do, keeps the larder stocked. Called every tick that there's no job.
    pub fn look_after_needs(self: &Rc<Self>) {
        let next = &self.work.gather.next.larder;
        let t = self.tick.get();
        if !self.life.settings.auto_food || t < next.get() {
            return;
        }
        next.set(t + 200);
        let is_starving = self.hunger.get() <= 6.0 && self.bag.meals() == 0.0;
        if !(is_starving || self.is_free() && self.bag.meals() < 16.0) || !self.has_game_within(60.0) {
            return;
        }
        next.set(t + 6000); // not again for five minutes
        let count = if is_starving { 4 } else { 8 };
        self.start_job("stocking up on food", true, move |bot| async move {
            bot.stock_up(count).await;
            Ok(())
        });
    }

    // ---- Nights ----

    /// Whether the block we're in has walls all around and a lid.
    fn is_dug_in(&self) -> bool {
        let p = self.feet();
        let is_wall = |x, z| self.is_solid(pos(p.x + x, p.y, p.z + z)) && self.is_solid(pos(p.x + x, p.y + 1, p.z + z));
        self.is_solid(pos(p.x, p.y + 2, p.z)) && is_wall(1, 0) && is_wall(-1, 0) && is_wall(0, 1) && is_wall(0, -1)
    }

    /// Out at night, badly armed and badly hurt: digs in and covers the hole, until it's light or we've recovered. `now`:
    /// even when we're not hurt.
    async fn shelter(self: &Rc<Self>, now: bool) -> Outcome<bool> {
        let next = &self.work.gather.next.shelter;
        if !self.is_night() || !self.is_poorly_equipped() || (self.health.get() > 10.0 && !now) || next.get() > self.tick.get() {
            return Ok(false);
        }
        next.set(self.tick.get() + 1200);
        if !self.is_dug_in() {
            let f = self.feet();
            let down = |d: i32| pos(f.x, f.y - d, f.z);
            if !(1..=4).all(|d| self.is_solid(down(d)) && (d == 4 || self.may_dig(down(d)))) {
                return Ok(false);
            }
            self.now("Digging in for the night");
            for d in 1..=3 {
                if !self.dig(down(d)).await {
                    return Ok(true);
                }
                until(20, || self.feet().y <= f.y - d && self.on_ground()).await;
            }
            wait(6).await;
            if !self.put_lid_on(down(1)).await {
                return Ok(true);
            }
        }
        self.now("Sheltering until it is safe");
        while self.is_night() && self.health.get() < 18.0 {
            wait(400).await;
        }
        Ok(true)
    }

    async fn put_lid_on(&self, lid: Pos) -> bool {
        if let Some(slot) = self.bag.find(is_filler) {
            let name = self.bag.slot_names()[slot];
            self.place_against(lid, name).await;
        }
        self.is_solid(lid)
    }
}
