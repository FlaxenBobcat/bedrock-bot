//! Looking after itself: a weapon before dark, and a hole in the ground for a bad night.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::bag::{spaced, weapon_score};
use super::gather::is_on_sea_bed;
use super::planner::{Act, Blocked, PlanStep, Token, is_log, is_planks, level_of};
use super::script::{until, wait};
use super::work::Outcome;
use crate::game::data::data;
use crate::game::kind::is_filler;
use crate::proto::packets::Clock;
use crate::proto::{Pos, pos};

/// Whether something solid is on all four sides of a player at `at`, legs and head.
fn is_walled(at: Pos, is_solid: impl Fn(Pos) -> bool) -> bool {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(x, z)| (0..2).all(|up| is_solid(pos(at.x + x, at.y + up, at.z + z))))
}

/// Whether a sword can wait while we're out for wood: there's an axe with enough hits in it, it's light for a while yet, and
/// there are no monsters about.
fn can_sword_wait(axe_uses: i32, day_time: i64, foes: usize) -> bool {
    const PLENTY: i32 = 30;
    axe_uses >= PLENTY && !(11000..23000).contains(&day_time) && foes == 0
}

/// The ticks from when on to look into each need again.
#[derive(Default)]
pub struct Next {
    dark: Cell<i64>,
    arm: Cell<i64>,
    tool: Cell<i64>,
    pub(super) blocks: Cell<i64>,
    pub(super) feed: Cell<i64>,
    pub(super) larder: Cell<i64>,
    pub(super) pens: Cell<i64>,
    pub(super) visit: Cell<i64>,
    shelter: Cell<i64>,
}

impl Bot {
    /// The time of day: 0 is sunrise, 12000 sunset.
    pub fn day_time(&self) -> i64 {
        let since = |at| if self.work.is_time_still.get() { 0 } else { self.tick.get() - at };
        self.work.time.get().map_or(0, |(time, at)| (i64::from(time) + since(at)).rem_euclid(24000))
    }

    /// Sets our own clock by that of the Overworld, where the nights are.
    pub(super) fn on_clocks(&self, clocks: &[Clock]) {
        let ours = &self.work.clock;
        if let Some(c) = clocks.iter().find(|c| c.name.as_ref().is_some_and(|n| n.contains("overworld"))) {
            ours.set(Some(c.id));
        }
        if let Some(c) = clocks.iter().find(|c| ours.get() == Some(c.id)) {
            self.work.time.set(Some((c.time, self.tick.get())));
            self.work.is_time_still.set(c.is_paused);
        }
    }

    pub fn is_night(&self) -> bool {
        self.world.borrow().dimension == 0 && (13001..23000).contains(&self.day_time())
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
        if self.arm_up().await? || self.pay_for_tool(plan).await? {
            return Ok(true);
        }
        let memory = &self.work.gather;
        if memory.dressing.get() || self.is_armour_spent() {
            self.dress().await;
        }
        if memory.is_sparing() {
            return Ok(false);
        }
        if self.nap().await {
            return Ok(true);
        }
        // What's left to do at the table or the furnace is as safe as a hole.
        let goes_out = plan.iter().any(|s| matches!(s.act, Act::Gather { .. } | Act::Hunt { .. } | Act::Fish | Act::Fill(_) | Act::Obsidian));
        if self.before_dark().await? || goes_out && self.carry_blocks().await || goes_out && self.shelter(false).await? || self.feed().await {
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

    /// Bare hands take half a minute to beat a zombie, and seven seconds for a stone. As soon as the wood or stone for it is
    /// in the bag, makes a sword, and another pickaxe when the last one has worn out. Wood that was asked for isn't spent on
    /// a sword before we need one: getting it back can take a walk to the next trees.
    async fn arm_up(self: &Rc<Self>) -> Outcome<bool> {
        let next = &self.work.gather.next.arm;
        if next.get() > self.tick.get() || self.bag.find(|n| is_log(n) || is_planks(n)).is_none() {
            return Ok(false);
        }
        let mut wanted = Vec::new();
        if self.bag.find(|n| n.ends_with("_sword") || matches!(n, "mace" | "trident")).is_none() && !self.is_wood_spoken_for() {
            wanted.extend(["stone_sword", "wooden_sword"]);
        }
        if self.pick_level() == 0 && self.count("rock") >= 3 {
            wanted.push("stone_pickaxe");
        }
        for tool in wanted {
            next.set(self.tick.get() + 1200);
            let is_made = self.make_from_bag(tool).await?;
            next.set(self.tick.get() + 60);
            if is_made {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the wood in the bag is what we were sent for, and we can do without a sword for now.
    fn is_wood_spoken_for(&self) -> bool {
        let is_wood = |t: &Token| *t == "log" || *t == "planks" || is_log(t) || is_planks(t);
        self.work.gather.ordered.borrow().iter().any(is_wood) && can_sword_wait(self.uses_left("axe", 1), self.day_time(), self.crowd(24.0).len())
    }

    /// An axe for a lot of wood, or a shovel for a lot of earth, as soon as what's in the bag is enough to make one. With
    /// bare hands a log takes three seconds, and with a wooden axe half of that.
    async fn pay_for_tool(self: &Rc<Self>, plan: &[PlanStep]) -> Outcome<bool> {
        const TOOLS: [Token; 4] = ["stone_axe", "wooden_axe", "stone_shovel", "wooden_shovel"];
        const WORTH_IT: f64 = 240.0;
        let next = &self.work.gather.next.tool;
        if next.get() > self.tick.get() || self.bag.find(|n| is_log(n) || is_planks(n) || n == "stick").is_none() {
            return Ok(false);
        }
        let saves = |tool: Token| -> f64 {
            let per_step = |s: &PlanStep| {
                let Act::Gather { blocks, .. } = &s.act else { return 0.0 };
                let Some(block) = data().block(blocks[0]) else { return 0.0 };
                let now = self.best_tool(block).map_or(f64::INFINITY, |t| t.1);
                (now - self.ticks_with(block, tool)).max(0.0) * f64::from(s.count)
            };
            plan.iter().map(per_step).filter(|t| t.is_finite()).sum()
        };
        let mut wanted: Vec<(Token, f64)> = TOOLS.into_iter().map(|t| (t, saves(t))).filter(|t| t.1 >= WORTH_IT).collect();
        wanted.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (tool, _) in wanted {
            if self.make_from_bag(tool).await? {
                next.set(self.tick.get() + 60);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Makes something if that only takes crafting. Returns whether it did.
    async fn make_from_bag(self: &Rc<Self>, thing: Token) -> Outcome<bool> {
        let Ok(plan) = self.plan_for(&[(thing, self.count(thing) + 1)], &Blocked::default()) else { return Ok(false) };
        if !plan.iter().all(|s| matches!(s.act, Act::Craft(_))) {
            return Ok(false);
        }
        for s in &plan {
            if let Act::Craft(way) = &s.act {
                self.craft_step(s.token, s.count, way).await?;
            }
        }
        Ok(true)
    }

    /// A sword before dark, or first thing when caught out without one. Failing that, with monsters about, a hole in the
    /// ground.
    async fn before_dark(self: &Rc<Self>) -> Outcome<bool> {
        let next = &self.work.gather.next.dark;
        if !(11000..=22500).contains(&self.day_time()) || self.bag.best(weapon_score).is_some() || next.get() > self.tick.get() {
            return Ok(false);
        }
        next.set(self.tick.get() + 1200);
        if self.make_sword().await {
            return Ok(true);
        }
        if self.is_night() { self.shelter(true).await } else { Ok(false) }
    }

    /// Any sword, if we have none and there's wood at hand. Returns whether it tried.
    pub(super) async fn make_sword(self: &Rc<Self>) -> bool {
        let is_near = || self.world.borrow().find(|k| k.name.ends_with("_log"), self.position.get(), 1).first().is_some_and(|f| f.1 < 24.0);
        if self.bag.best(weapon_score).is_some() || self.bag.find(|n| is_log(n) || is_planks(n)).is_none() && !is_near() {
            return false;
        }
        self.log("Making a sword before anything else: it is dark");
        self.try_for(if self.count("rock") >= 2 && self.pick_level() > 0 { "stone_sword" } else { "wooden_sword" }, 1).await;
        true
    }

    // ---- Nights ----

    /// Some earth in the bag before dark, if there's any close by and no wood either. Walls are the quickest way out of a
    /// fight.
    async fn carry_blocks(self: &Rc<Self>) -> bool {
        const ENOUGH: i32 = 12;
        let next = &self.work.gather.next.blocks;
        if !(10500..=22500).contains(&self.day_time()) || self.wall_count() >= 10 || next.get() > self.tick.get() {
            return false;
        }
        next.set(self.tick.get() + 2400);
        // Not from under water: that takes five times as long, and walls aren't worth a dive.
        let has_dry_earth = {
            let world = self.world.borrow();
            let earth = world.find(|k| matches!(k.name, "dirt" | "grass_block"), self.position.get(), 24);
            earth.iter().any(|&(p, far)| far <= 8.0 && !is_on_sea_bed(&world, p))
        };
        if self.in_water() || !has_dry_earth {
            return false;
        }
        self.try_for("dirt", ENOUGH).await;
        true
    }

    /// Whether the block we're in has walls all around and a lid.
    pub(super) fn is_dug_in(&self) -> bool {
        let p = self.feet();
        self.is_solid(pos(p.x, p.y + 2, p.z)) && is_walled(p, |q| self.is_solid(q))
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
            if !self.can_dig_in() {
                return Ok(false);
            }
            self.now("Digging in for the night");
            if !self.dig_in().await {
                return Ok(true);
            }
        }
        self.now("Sheltering until it is safe");
        let heals = || self.hunger.get() >= 18.0 || self.bag.any_food().is_some();
        let _patient = self.work.watch.patiently();
        while self.is_night() && self.health.get() < 14.0 && heals() {
            wait(40).await;
        }
        Ok(true)
    }

    /// Solid ground under us, nothing that we mustn't dig, and ground all around where we'd end up: on a slope the hole
    /// would be open on one side.
    pub(super) fn can_dig_in(&self) -> bool {
        let f = self.feet();
        let down = |d: i32| pos(f.x, f.y - d, f.z);
        (1..=4).all(|d| self.is_solid(down(d)) && (d == 4 || self.may_dig(down(d)))) && is_walled(down(3), |q| self.is_solid(q))
    }

    /// Ticks it takes to dig those three blocks.
    pub(super) fn dig_in_ticks(&self) -> f64 {
        let f = self.feet();
        let ticks = |d: i32| self.kind(pos(f.x, f.y - d, f.z)).and_then(|k| self.best_tool(k.block)).map_or(f64::INFINITY, |t| t.1);
        (1..=3).map(ticks).sum()
    }

    /// Three blocks down, and a lid on top. Returns whether we're in there.
    pub(super) async fn dig_in(&self) -> bool {
        let f = self.feet();
        let down = |d: i32| pos(f.x, f.y - d, f.z);
        for d in 1..=3 {
            // Down there we couldn't get away from anything that comes in after us.
            if !self.crowd(3.0).is_empty() || !self.dig(down(d)).await {
                return false;
            }
            until(20, || self.feet().y <= f.y - d && self.on_ground()).await;
        }
        wait(6).await;
        self.put_lid_on(down(1)).await
    }

    async fn put_lid_on(&self, lid: Pos) -> bool {
        if let Some(slot) = self.bag.find(is_filler) {
            let name = self.bag.slot_names()[slot];
            self.place_against(lid, name).await;
        }
        self.is_solid(lid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sword_waits_only_while_an_axe_will_do() {
        assert!(can_sword_wait(131, 6000, 0));
        assert!(!can_sword_wait(0, 6000, 0), "nothing to fight with");
        assert!(!can_sword_wait(10, 6000, 0), "the axe is nearly worn out");
        assert!(!can_sword_wait(131, 11500, 0), "it's getting dark");
        assert!(!can_sword_wait(131, 18000, 0), "it's night");
        assert!(!can_sword_wait(131, 6000, 1), "there's a monster about");
    }

    #[test]
    fn a_hole_on_a_slope_is_open_on_one_side() {
        let at = pos(0, 60, 0);
        assert!(is_walled(at, |p| p.y < 64 && p != at), "flat ground all around");
        assert!(!is_walled(at, |p| p.y < 64 - 4 * i32::from(p.x > 0)), "the ground drops away towards +x");
    }
}
