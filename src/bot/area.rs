//! Jobs on a piece of land that's marked out, such as on the console's map: look it over, chop its trees, harvest its
//! crops, or dig it out.

use std::cell::Cell;
use std::cmp::Reverse;
use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::Bot;
use super::bag::spaced;
use super::build::{parts, site};
use super::script::{until, wait};
use super::travel::apart;
use super::walk::{distance, middle};
use super::work::{GiveUp, Outcome};
use crate::game::cuboid::Cuboid;
use crate::game::world::{MAX_Y, MIN_Y};
use crate::path::guess_to;
use crate::path::router::Goal;
use crate::proto::{Pos, pos};

/// What we see from one place when looking land over: the server shows at least five chunks around us.
const VIEW: i32 = 96;
/// How many blocks are dug out before we look again what's left.
const BATCH: usize = 256;
/// Rounds in which nothing gets better before we stop.
const STALLS: u32 = 3;
/// A chest further off than this isn't worth the walk with a full bag.
const CHEST_NEARBY: f64 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Look,
    Chop,
    Harvest,
    Clear,
}

impl Work {
    pub fn read(word: &str) -> Option<Work> {
        Some(match word {
            "look" => Work::Look,
            "chop" => Work::Chop,
            "harvest" => Work::Harvest,
            "clear" => Work::Clear,
            _ => return None,
        })
    }

    /// The longest side the land may have.
    pub fn longest(self) -> i32 {
        match self {
            Work::Look => 1024,
            Work::Chop | Work::Harvest => 128,
            Work::Clear => parts::WIDE,
        }
    }

    /// What we say we're doing.
    pub fn told(self) -> &'static str {
        match self {
            Work::Look => "looking over",
            Work::Chop => "chopping the trees on",
            Work::Harvest => "harvesting",
            Work::Clear => "clearing",
        }
    }
}

/// How much of the height is dug out at most.
pub const HIGHEST: i32 = 64;
const USAGE: &str = "area look|chop|harvest <x> <z> <x> <z>, or area clear <x> <z> <x> <z> <lowest y> <highest y>";

/// `look 0 0 90 40`, between two corners in any order, or `clear 0 0 9 9 64 70` with two heights as well.
pub fn read(args: &[&str]) -> Result<(Work, Cuboid), String> {
    let usage = || format!("Say {USAGE}.");
    let (word, rest) = args.split_first().ok_or_else(usage)?;
    let work = Work::read(&word.to_lowercase()).ok_or_else(usage)?;
    let numbers: Vec<i32> = rest.iter().map(|a| a.parse().ok().filter(|n: &i32| n.abs() <= 30_000_000)).collect::<Option<_>>().ok_or_else(usage)?;
    let (x, z, y) = match (work, numbers[..].as_ref()) {
        (Work::Clear, &[a, b, c, d, low, high]) => ((a, c), (b, d), (low, high)),
        (Work::Clear, _) => return Err(usage()),
        (_, &[a, b, c, d]) => ((a, c), (b, d), (MIN_Y, MAX_Y - 1)),
        _ => return Err(usage()),
    };
    let land = Cuboid { min: pos(x.0.min(x.1), y.0.min(y.1), z.0.min(z.1)), max: pos(x.0.max(x.1), y.0.max(y.1), z.0.max(z.1)) };
    let longest = work.longest();
    if land.max.x - land.min.x >= longest || land.max.z - land.min.z >= longest {
        return Err(format!("That's too big for {} it: a side can be up to {longest} blocks.", work.told().trim_end_matches(" the trees on")));
    }
    if work == Work::Clear && (land.max.y - land.min.y >= HIGHEST || land.min.y < MIN_Y || land.max.y >= MAX_Y) {
        return Err(format!("The heights can be from {MIN_Y} to {}, and up to {HIGHEST} blocks apart.", MAX_Y - 1));
    }
    Ok((work, land))
}

/// The land cut into pieces with sides no longer than `most`, going back and forth over it.
fn pieces(land: Cuboid, most: i32) -> Vec<Cuboid> {
    let cut = |low: i32, high: i32| {
        let (long, count) = (high - low + 1, (high - low + most) / most);
        (0..count).map(move |i| (low + i * long / count, low + (i + 1) * long / count - 1))
    };
    let mut all = Vec::new();
    for (row, (z0, z1)) in cut(land.min.z, land.max.z).enumerate() {
        let mut line: Vec<_> =
            cut(land.min.x, land.max.x).map(|(x0, x1)| Cuboid { min: pos(x0, land.min.y, z0), max: pos(x1, land.max.y, z1) }).collect();
        if row % 2 == 1 {
            line.reverse();
        }
        all.extend(line);
    }
    all
}

impl Bot {
    pub(super) fn order_area(self: &Rc<Self>, args: &[&str]) {
        let (work, land) = match read(args) {
            Ok(both) => both,
            Err(why) => return self.refuse(why),
        };
        let what = format!("{} the land from {}, {} to {}, {}", work.told(), land.min.x, land.min.z, land.max.x, land.max.z);
        self.stand_down("starting a job");
        self.say(format!("I'm {what}."));
        // Begun again after dying, it doesn't say twice what it has done.
        let done = Rc::new(Cell::new(0));
        self.start_task(what, move |bot| {
            let done = done.clone();
            async move {
                match work {
                    Work::Look => bot.look_over(land).await,
                    Work::Clear => bot.clear_out(land, &done).await,
                    Work::Chop | Work::Harvest => bot.gather_on(work, land, &done).await,
                }
            }
        });
    }

    /// Whether the server has shown us all corners of a piece of land.
    fn is_in_view(&self, land: Cuboid) -> bool {
        let corners = [(land.min.x, land.min.z), (land.min.x, land.max.z), (land.max.x, land.min.z), (land.max.x, land.max.z)];
        corners.iter().all(|c| self.kind(pos(c.0, 0, c.1)).is_some())
    }

    /// Gets close to the middle of a piece of land, whatever its height. Returns whether we see it all then.
    async fn go_to_land(self: &Rc<Self>, land: Cuboid, close: f64) -> bool {
        let centre = land.middle();
        if apart(self.feet(), centre) > close || !self.is_in_view(land) {
            self.now(format!("Going to {}, {}", centre.x, centre.z));
            let near = close.min(8.0);
            let goal = Goal { reached: Rc::new(move |f| apart(f, centre) <= near), guess: guess_to(centre.x, None, centre.z) };
            self.travel(goal, 8).await;
        }
        until(100, || self.is_in_view(land)).await
    }

    /// Goes round the land until we've had all of it in view.
    async fn look_over(self: &Rc<Self>, land: Cuboid) -> Outcome {
        let all = pieces(land, VIEW);
        let mut missed = 0;
        for (i, &piece) in all.iter().enumerate() {
            if !self.is_in_view(piece) && !self.go_to_land(piece, 8.0).await {
                missed += 1;
                self.log(format!("I couldn't get to part {} of {}", i + 1, all.len()));
            }
            wait(1).await;
        }
        match missed {
            0 => self.say("I've seen all of it."),
            n if n == all.len() => return GiveUp::because("I can't get there"),
            n => self.say(format!("I've looked it over, but I couldn't get to {n} of its {} parts.", all.len())),
        }
        Ok(())
    }

    /// Chops the trees or harvests the crops on a piece of land.
    async fn gather_on(self: &Rc<Self>, work: Work, land: Cuboid, done: &Cell<i32>) -> Outcome {
        let (mut missed, mut planted) = (0, 0);
        for piece in pieces(land, parts::WIDE) {
            if !self.go_to_land(piece, 40.0).await {
                missed += 1;
                continue;
            }
            {
                let _field = self.work.gather.keep_to(piece);
                if work == Work::Chop { self.chop_trees(done).await? } else { self.harvest_all(done).await? }
            }
            if work == Work::Chop {
                planted += self.replant().await;
            }
        }
        let more = if missed > 0 { " I couldn't get to all of it." } else { "" };
        self.say(match (work, done.get()) {
            (_, 0) if missed > 0 => return GiveUp::because("I can't get there"),
            (Work::Chop, 0) => format!("I see no trees there that I may chop.{more}"),
            (Work::Chop, n) if planted > 0 => {
                format!("I chopped {n} logs and planted {planted} new tree{}.{more}", if planted == 1 { "" } else { "s" })
            }
            (Work::Chop, n) => format!("I chopped {n} logs.{more}"),
            (_, 0) => format!("I see no ripe crops there.{more}"),
            (_, n) => format!("Harvested {n} and planted again.{more}"),
        });
        Ok(())
    }

    /// What there is to dig out in a box. Water, lava and bedrock stay.
    fn to_dig_out(&self, land: Cuboid) -> Vec<Pos> {
        let world = self.world.borrow();
        let can_go = |p: &Pos| world.at(*p).is_some_and(|k| k.name != "air" && !k.water && !k.lava && k.block.hardness.is_some_and(|h| h >= 0.0));
        land.cells().filter(can_go).collect()
    }

    /// Digs a box out from the top down, unless somebody built something in it.
    async fn clear_out(self: &Rc<Self>, land: Cuboid, done: &Cell<i32>) -> Outcome {
        if !self.go_to_land(land, 40.0).await {
            return GiveUp::because("I can't get there");
        }
        if self.kept().iter().any(|b| b.overlaps(&land)) {
            return GiveUp::because("one of my buildings stands there");
        }
        let built = site::built_in(&self.world.borrow(), land, |p| self.life.own.borrow().contains(&p));
        if let Some((p, name)) = built {
            return GiveUp::because(format!("something is built there, such as {} at {}, {}, {}", spaced(name), p.x, p.y, p.z));
        }
        self.work.stumps.forget_on(land.grown(1));
        let _land = self.work.gather.dig_out(land);
        let (mut stalls, mut fewest, mut picks_up, mut no_tool) = (0, usize::MAX, true, FxHashSet::default());
        loop {
            wait(1).await;
            let mut cells = self.to_dig_out(land);
            let left = cells.len();
            if fewest != usize::MAX {
                done.set(done.get() + fewest.saturating_sub(left) as i32);
            }
            if left == 0 {
                self.say(format!("It's clear: I dug out {} blocks.", done.get()));
                return Ok(());
            }
            stalls = if left < fewest { 0 } else { stalls + 1 };
            fewest = fewest.min(left);
            if stalls >= STALLS {
                let p = cells[0];
                return GiveUp::because(format!("{left} blocks are left that I can't get at, such as the one at {}, {}, {}", p.x, p.y, p.z));
            }
            self.now(format!("Clearing: {left} blocks to go"));
            if picks_up && self.bag.free_slots() <= 2 && !self.empty_bag().await {
                picks_up = false;
                self.say("My bag is full and I have no chest close by with room in it, so I leave the rest lying.");
            }
            // The highest layers first, and in them what's closest.
            let me = self.position.get();
            cells.sort_by(|a, b| {
                let layer = |p: &Pos| Reverse(p.y.div_euclid(3));
                layer(a).cmp(&layer(b)).then(distance(me, middle(*a)).total_cmp(&distance(me, middle(*b))))
            });
            cells.truncate(BATCH);
            self.clear_site(&cells, &mut no_tool, picks_up, &|| false, &|_| false).await;
            self.go_to_land(land, 40.0).await;
        }
    }

    /// Takes what we've gathered to our chest. Returns whether there's room in the bag now.
    async fn empty_bag(self: &Rc<Self>) -> bool {
        match self.home().filter(|&c| apart(c, self.feet()) <= CHEST_NEARBY) {
            Some(chest) => self.empty_into(chest).await.is_ok() && self.bag.free_slots() > 2,
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(text: &str) -> Result<(Work, Cuboid), String> {
        read(&text.split(' ').collect::<Vec<_>>())
    }

    #[test]
    fn corners_come_in_any_order() {
        let (work, land) = order("clear 9 -4 0 5 70 64").unwrap();
        assert_eq!((work, land.min, land.max), (Work::Clear, pos(0, 64, -4), pos(9, 70, 5)));
        let (work, land) = order("look 0 0 1023 9").unwrap();
        assert_eq!((work, land.min.y, land.max.x), (Work::Look, MIN_Y, 1023));
    }

    #[test]
    fn land_that_makes_no_sense_is_turned_down() {
        for bad in [
            "",
            "dance 0 0 1 1",
            "chop 0 0 1",
            "chop 0 0 a 1",
            "chop 0 0 128 1",
            "look 0 0 1024 0",
            "clear 0 0 5 5",
            "clear 0 0 48 5 60 61",
            "clear 0 0 5 5 0 64",
            "clear 0 0 5 5 -70 -60",
            "look 0 0 40000000 1",
        ] {
            assert!(order(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn pieces_cover_the_land_once() {
        let land = Cuboid { min: pos(-10, 0, 5), max: pos(89, 0, 60) };
        let all = pieces(land, 48);
        assert_eq!(all.len(), 6);
        assert_eq!(all.iter().map(|p| p.cells().count()).sum::<usize>(), 100 * 56);
        assert!(all.iter().all(|p| p.max.x - p.min.x < 48 && p.max.z - p.min.z < 48));
        assert_eq!(all[3].max.x, land.max.x, "the second row begins where the first ended");
        assert_eq!(pieces(Cuboid { min: pos(3, 0, 3), max: pos(3, 0, 3) }, 48).len(), 1);
    }
}
