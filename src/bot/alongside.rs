//! Works alongside a player: when somebody we're with chops a tree or digs ore near us and we've nothing to do, we join
//! in. We stay near them, leave them the tree or the vein they're at, and stop when they do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::Bot;
use super::claims::Claim;
use super::entities::Player;
use super::planner::{Act, PlanStep, Token, source_of};
use super::script::{wait, within};
use super::talk::Doubt;
use super::walk::{distance, feet_of, flat, heading};
use super::work::Outcome;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::path::router::Goal;
use crate::proto::packets::Event;
use crate::proto::{Pos, pos};

/// How near they have to be for us to join in, and how far around them we work.
const JOIN: f64 = 24.0;
const AROUND: i32 = 16;
/// How far somebody reaches, from their eyes to the middle of a block.
const REACH: f64 = 7.0;
/// They face it, within so many degrees. (Digging doesn't always show as a swing.)
const FACING: f64 = 50.0;
/// So many logs in so many ticks are a tree being chopped, and not one block of a house.
const LOGS: usize = 2;
const SPELL: i64 = 400;
/// So long after the last block they dug we stop, in ticks. And after being hit we don't join in for so long.
const DONE: i64 = 1200;
const NOT_WANTED: i64 = 6000;
/// With less health than this we see to ourselves first.
const HEALTHY: f64 = 10.0;
/// What's theirs: this far around the block they dug, on the level, and this far up and down.
const THEIRS: i32 = 2;
const HIGH: i32 = 12;
/// How near to them we wait when there's nothing to dig.
const BESIDE: f64 = 4.0;
/// We say that we're helping once in so many ticks, and offer them what we got if it's this much.
const SAY: i64 = 6000;
const WORTH_IT: i32 = 4;

/// A block that somebody dug.
#[derive(Clone, Debug)]
struct Dug {
    at: Pos,
    block: &'static str,
    by: String,
    tick: i64,
}

#[derive(Default)]
pub struct Memory {
    /// What the server has just said is gone, and what was there.
    changed: RefCell<Vec<(Pos, &'static str)>>,
    /// The last blocks that players dug.
    dug: RefCell<Vec<Dug>>,
    /// Until when we don't say that we're helping.
    said: Cell<i64>,
    /// There's something new to look at.
    is_new: Cell<bool>,
}

/// Whether somebody is at it, and not just taking one log out of a wall.
fn is_at_it(dug: &[Dug], by: &str, tick: i64) -> Option<Dug> {
    let theirs = || dug.iter().filter(|d| d.by == by && tick - d.tick <= SPELL);
    let last = theirs().next_back()?;
    let is_ore = super::mine::is_buried(last.block);
    (is_ore || theirs().filter(|d| d.block == last.block).count() >= LOGS).then(|| last.clone())
}

/// The names of the same thing in stone and in deepslate. Redstone ore glows once it's touched.
fn both(block: &'static str) -> Vec<&'static str> {
    let plain = block.strip_prefix("lit_").unwrap_or(block);
    let plain = plain.strip_prefix("deepslate_").unwrap_or(plain);
    let all = [plain.to_owned(), format!("deepslate_{plain}")];
    all.iter().filter_map(|name| Some(data().blocks.iter().find(|b| b.name == *name)?.name.as_str())).collect()
}

impl Bot {
    /// Called before the world changes: takes note of ore and logs that may be about to go.
    pub(super) fn watch_digging(&self, event: &Event) {
        let note = |at: Pos| {
            let block = self.block_name(at);
            if super::claims::is_shared_out(block) {
                self.work.alongside.changed.borrow_mut().push((at, block));
            }
        };
        match event {
            Event::UpdateBlock { at, layer: 0, .. } => note(*at),
            Event::UpdateBlocks(changes) => changes.iter().for_each(|c| note(c.0)),
            _ => {}
        }
    }

    /// Works out who dug what, and joins in. Called every tick.
    pub(super) fn work_alongside(self: &Rc<Self>) {
        let (memory, tick) = (&self.work.alongside, self.tick.get());
        let changed = memory.changed.take();
        for (at, block) in changed.into_iter().filter(|c| self.block_name(c.0) == "air") {
            if let Some(by) = self.who_dug(at) {
                let mut dug = memory.dug.borrow_mut();
                dug.retain(|d| tick - d.tick <= DONE);
                dug.push(Dug { at, block, by, tick });
                memory.is_new.set(true);
            }
        }
        if !memory.is_new.replace(false) || self.is_working() || self.is_dead.get() {
            return;
        }
        let is_bound = self.life.stays_put.get() || self.course.ward().is_some() || self.course.target().is_some() && self.course.following().is_none();
        if is_bound || self.duel_with().is_some() || self.is_riding() || self.work.backoff.is_told_off(tick, NOT_WANTED) || self.health.get() < HEALTHY {
            return;
        }
        let Some(by) = memory.dug.borrow().last().map(|d| d.by.clone()) else { return };
        let is_other = self.course.following().is_some_and(|name| *name != *by);
        let is_near = self.player_in_view(&by).is_some_and(|p| distance(p.pos, self.position.get()) <= JOIN);
        if is_other || !is_near || !self.is_with(&by) {
            return;
        }
        let Some(last) = is_at_it(&memory.dug.borrow(), &by, tick) else { return };
        let Some((token, pick)) = source_of(last.block).filter(|s| s.1 <= self.pick_level()) else { return };
        self.log(format!("Joining {by}, who is after {}", super::bag::spaced(last.block)));
        if tick >= memory.said.get() {
            memory.said.set(tick + SAY);
            self.announce(format!("I'll help you with that, {by}."));
        }
        let had = self.count(token);
        self.start_job(format!("helping {by} get {}", super::bag::spaced(last.block)), true, move |bot| {
            let (by, block) = (by.clone(), last.block);
            async move {
                let result = bot.help_dig(&by, block, token, pick).await;
                let got = bot.count(token) - had;
                bot.log(format!("Done helping {by}, with {got} {}", super::bag::spaced(token)));
                if got >= WORTH_IT && bot.player_in_view(&by).is_some() {
                    let give = vec!["give".to_owned(), token.to_owned(), got.to_string(), by.clone()];
                    bot.offer(&by, Doubt::offer("Do you want what I dug up?", give));
                }
                result
            }
        });
    }

    /// The player who dug this block, if it was one.
    fn who_dug(&self, at: Pos) -> Option<String> {
        let middle = super::walk::middle(at);
        let players = self.players.borrow();
        let faces = |p: &&Player| {
            let off = |yaw: f64| ((yaw - heading(middle.x - p.pos.x, middle.z - p.pos.z) + 540.0).rem_euclid(360.0) - 180.0).abs();
            flat(p.pos, middle) < 1.0 || p.yaw.is_some_and(|yaw| off(yaw) <= FACING)
        };
        let near = players.iter().filter(|p| !p.gone && distance(p.pos, middle) <= REACH).filter(faces);
        let p = near.min_by(|a, b| distance(a.pos, middle).total_cmp(&distance(b.pos, middle)))?;
        (!self.life.friends.include(&p.name)).then(|| p.name.clone())
    }

    /// The tree or the vein that they're at stays theirs.
    fn leave_theirs(&self, by: &str, block: &'static str) -> Option<Claim> {
        let last = self.work.alongside.dug.borrow().iter().rfind(|d| d.by == by && d.block == block).map(|d| d.at)?;
        let theirs = Cuboid { min: pos(last.x - THEIRS, last.y - HIGH, last.z - THEIRS), max: pos(last.x + THEIRS, last.y + HIGH, last.z + THEIRS) };
        let same = both(block);
        let blocks: Vec<Pos> = theirs.cells().filter(|&p| same.contains(&self.block_name(p))).collect();
        Some(self.claim_for(by, blocks))
    }

    /// Digs the same as they do, near them, for as long as they go on.
    async fn help_dig(self: &Rc<Self>, by: &str, block: &'static str, token: Token, pick: u8) -> Outcome {
        loop {
            let last = self.work.alongside.dug.borrow().iter().rfind(|d| d.by == by).map(|d| (d.tick, d.block));
            let is_going_on = last.is_some_and(|(tick, now)| self.tick.get() - tick <= DONE && both(now) == both(block));
            let Some(p) = self.player_in_view(by).filter(|_| is_going_on) else { return Ok(()) };
            if self.work.backoff.is_told_off(self.tick.get(), NOT_WANTED) || self.bag.free_slots() == 0 || self.pick_level() < pick {
                return Ok(());
            }
            let feet = feet_of(p.pos);
            let job = PlanStep { token, count: 1, act: Act::Gather { pick, blocks: both(block) } };
            let has_dug = {
                let _theirs = self.leave_theirs(by, block);
                let _near = self.work.gather.keep_to(Cuboid { min: feet, max: feet }.grown(AROUND));
                let is_there = self.choose_for(&job).is_some_and(|(_, choice)| !self.is_all_taken(&choice));
                if is_there {
                    self.now(format!("Helping {by} get {}", super::bag::spaced(block)));
                    self.fetch(vec![job]).await?;
                }
                is_there
            };
            if !has_dug {
                if distance(p.pos, self.position.get()) > BESIDE + 2.0 {
                    within(100, self.tread(Goal::near(feet, BESIDE, 3))).await;
                    self.mover.stop();
                }
                let _patient = self.work.watch.patiently();
                wait(20).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dug(block: &'static str, by: &str, tick: i64) -> Dug {
        Dug { at: pos(0, 64, 0), block, by: by.into(), tick }
    }

    #[test]
    fn one_log_is_no_tree() {
        assert!(is_at_it(&[dug("oak_log", "Sam", 10)], "Sam", 20).is_none());
        let two = [dug("oak_log", "Sam", 10), dug("oak_log", "Alex", 11), dug("oak_log", "Sam", 15)];
        assert_eq!(is_at_it(&two, "Sam", 20).map(|d| d.tick), Some(15));
        assert!(is_at_it(&two, "Alex", 20).is_none() && is_at_it(&two, "Sam", 500).is_none());
        assert!(is_at_it(&[dug("iron_ore", "Sam", 10)], "Sam", 20).is_some());
    }

    #[test]
    fn knows_what_to_get_from_what_they_dig() {
        assert_eq!(source_of("oak_log").map(|s| s.0), Some("oak_log"));
        assert_eq!(source_of("deepslate_diamond_ore"), Some(("diamond", 3)));
        assert_eq!(source_of("iron_ore"), Some(("raw_iron", 2)));
        assert_eq!(source_of("coal_ore").map(|s| s.1), Some(1));
        assert_eq!(both("iron_ore"), ["iron_ore", "deepslate_iron_ore"]);
        assert_eq!(both("deepslate_iron_ore"), both("iron_ore"));
        assert_eq!(both("lit_redstone_ore"), ["redstone_ore", "deepslate_redstone_ore"]);
        assert!(source_of("lit_redstone_ore").is_some());
        assert_eq!(both("oak_log"), ["oak_log"]);
    }
}
