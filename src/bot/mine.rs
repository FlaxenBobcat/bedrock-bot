//! Finding ore as a player would, for the `onlyOreInSight` setting: what we've had in view, then the caves within view,
//! and then a lit branch mine at the height where the ore is most common.

use std::rc::Rc;

use super::Bot;
use super::hands::REACH;
use super::light::is_underground;
use super::planner::{Act, PlanStep, Token, fits};
use super::script::{until, wait};
use super::travel::apart;
use super::walk::{distance, middle};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::{Pos, pos, vec3};

/// How far around the place where we drowned we leave the ore alone, and for how many ticks.
const FLOODED: f64 = 32.0;
const NOT_AGAIN: i64 = 24_000;
/// Ore is noticed this far off.
const SEE: f64 = 24.0;
/// A branch of the mine, and how far apart two of them start, which leaves two blocks of rock between them.
const BRANCH: i32 = 16;
const SPACING: i32 = 3;
/// How many steps of a mine we dig before the plan is made again.
const STEPS: u32 = 48;
/// After so many steps without a sight of what we're after, we give it up.
const MOST_STEPS: u32 = 4000;
/// The stairs turn after so many steps, so that the way up stays short.
const FLIGHT: i32 = 12;
/// How far down a view into a cave has to reach to be worth walking to.
const CAVE_FROM: f64 = 8.0;
/// After so many steps in a row that we couldn't take, the mine is given up for another.
const BLOCKED: u32 = 8;

/// A mine we're digging, to go on with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaft {
    /// Where we went down.
    pub entrance: Pos,
    /// The way the stairs or the main tunnel go.
    ahead: (i32, i32),
    level: i32,
    /// Where the main tunnel starts, once we're down.
    foot: Option<Pos>,
    /// The next branch to dig: two for every place along the main tunnel, one to each side.
    branch: i32,
    stage: Stage,
    /// Where in the mine we were last.
    at: Pos,
    /// Steps of the stairs taken in this direction.
    flight: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Along the main tunnel to where the branch starts.
    Trunk,
    /// Out to the end of the branch.
    Out,
    /// And back.
    Back,
}

/// Blocks that hide in rock: ore, and the raw blocks of its thickest veins.
pub fn is_buried(name: &str) -> bool {
    name.ends_with("_ore") || (name.starts_with("raw_") && name.ends_with("_block")) || name == "ancient_debris"
}

/// The height where an ore is found most often in the overworld since 1.18, or as near as is safe.
pub fn best_height(ore: &str) -> Option<i32> {
    let heights = [("diamond", -59), ("redstone", -59), ("gold", -16), ("iron", 16), ("copper", 48), ("lapis", 0), ("coal", 48), ("emerald", 96)];
    heights.iter().find(|h| ore.contains(h.0) && !ore.starts_with("nether")).map(|h| h.1)
}

/// The height to dig at. From the surface it has to be some way down, whatever the ore likes best.
fn level_for(best: i32, from: i32, is_below_ground: bool) -> i32 {
    if best > from - 8 && !is_below_ground { from - 12 } else { best }
}

/// A quarter turn.
fn turned(ahead: (i32, i32)) -> (i32, i32) {
    (-ahead.1, ahead.0)
}

/// Where a branch starts and ends.
fn branch(foot: Pos, ahead: (i32, i32), n: i32) -> (Pos, Pos) {
    let along = (n / 2 + 1) * SPACING;
    let from = pos(foot.x + ahead.0 * along, foot.y, foot.z + ahead.1 * along);
    let side = if n % 2 == 0 { turned(ahead) } else { turned(turned(turned(ahead))) };
    (from, pos(from.x + side.0 * BRANCH, from.y, from.z + side.1 * BRANCH))
}

/// The cell next to `from` on the way to `to`, on the level.
fn toward(from: Pos, to: Pos) -> Pos {
    let (dx, dz) = ((to.x - from.x).signum(), (to.z - from.z).signum());
    pos(from.x + dx, from.y, from.z + if dx == 0 { dz } else { 0 })
}

/// What to fetch before mining on: sticks and a table. Torches eat sticks, so at the surface we take plenty, and down
/// there we only go for more once we couldn't make another pickaxe.
fn supplies(sticks: i32, has_table: bool, is_down: bool) -> Vec<(Token, i32)> {
    let mut wanted = Vec::new();
    if sticks < if is_down { 2 } else { 16 } {
        wanted.push(("stick", 32));
    }
    if !has_table {
        wanted.push(("crafting_table", 1));
    }
    wanted
}

/// What an ore leaves to pick up.
fn is_haul(name: &str) -> bool {
    name.starts_with("raw_") || matches!(name, "coal" | "diamond" | "emerald" | "redstone" | "lapis_lazuli" | "gold_nugget")
}

impl Bot {
    /// Whether the ore there is one a player could know about: we've had it in view.
    pub(super) fn is_known(&self, p: Pos) -> bool {
        if self.work.gather.seen.borrow().contains(&p) {
            return true;
        }
        let eyes = self.position.get();
        let world = self.world.borrow();
        let is_exposed = (0..6).any(|side| world.at(super::hands::beyond(p, side)).is_some_and(|k| !k.bulk));
        let is_seen = distance(eyes, middle(p)) <= SEE && is_exposed && world.view(eyes, p).is_ok();
        if is_seen {
            self.work.gather.seen.borrow_mut().insert(p);
        }
        is_seen
    }

    /// Takes note of the ore in view from where we stand.
    pub(super) fn look_for_ore(&self) {
        let me = self.position.get();
        let near = self.world.borrow().find(|k| is_buried(k.name), me, 200);
        for (p, away) in near {
            if away <= SEE {
                self.is_known(p);
            }
        }
    }

    /// The ore we know of that's still there, with its name.
    pub(super) fn known_ore(&self) -> Vec<(Pos, &'static str)> {
        let mut seen = self.work.gather.seen.borrow_mut();
        seen.retain(|&p| self.kind(p).is_none_or(|k| is_buried(k.name)));
        seen.iter().filter_map(|&p| Some((p, self.kind(p)?.name))).collect()
    }

    /// We drowned: the ore we know of around here isn't worth another try. A bot once went back for the same one twice, and
    /// drowned each time.
    pub(super) fn leave_flooded_ore(&self) {
        let near = self.known_ore().into_iter().map(|(p, _)| p).filter(|&p| self.distance_to(p) <= FLOODED);
        near.for_each(|p| self.skip(p, NOT_AGAIN));
    }

    fn knows_of(&self, wanted: &[&str]) -> bool {
        self.known_ore().iter().any(|&(p, name)| wanted.contains(&name) && self.may_take_ore(p))
    }

    /// Whether we'd set off for it. Ore that's part of a building, or on the land of another home, stays.
    pub(super) fn may_take_ore(&self, p: Pos) -> bool {
        self.may_go(p) && self.may_gather(p) && !self.is_in_building(p)
    }

    /// Looks further for ore that nobody could know the whereabouts of: in the caves within view, and then in a mine.
    pub(super) async fn prospect(self: &Rc<Self>, job: &PlanStep) -> Outcome {
        let Act::Gather { blocks, pick } = &job.act else { return Ok(()) };
        let Some(best) = blocks.iter().find_map(|b| best_height(b)) else {
            return Err(GiveUp::OutOf { why: format!("I see no {} anywhere", job.token), gather: vec![job.token], hunt: Vec::new() });
        };
        self.look_for_ore();
        if self.knows_of(blocks) || self.explore_cave().await {
            return Ok(());
        }
        self.now(format!("Mining for {} at height {best}", super::bag::spaced(job.token)));
        self.equip_mine().await?;
        let mut shaft = self.take_shaft(best).await;
        let mut blocked = 0;
        for _ in 0..STEPS {
            if self.pick_level() < *pick || *pick > 0 && self.uses_left("pickaxe", *pick) < 4 {
                break; // a new one first
            }
            self.make_room(&[job.token]).await?;
            blocked = if self.mine_step(&mut shaft).await { 0 } else { blocked + 1 };
            wait(1).await; // whatever happens, the rest of the world gets its turn
            if blocked >= BLOCKED {
                self.work.gather.shaft.set(None);
                self.travel(Goal::off(self.feet(), 16.0), 1).await;
                return Ok(());
            }
            self.work.gather.shaft.set(Some(shaft));
            self.look_for_ore();
            self.take_in_view(blocks).await;
            if self.knows_of(blocks) {
                self.work.gather.fruitless.set(0);
                return Ok(());
            }
            let fruitless = self.work.gather.fruitless.get() + 1;
            self.work.gather.fruitless.set(fruitless);
            if fruitless > MOST_STEPS {
                self.work.gather.fruitless.set(0);
                let why = format!("I mined a long way and saw no {}", super::bag::spaced(job.token));
                return Err(GiveUp::OutOf { why, gather: vec![job.token], hunt: Vec::new() });
            }
        }
        Ok(())
    }

    /// Sticks for torches and the next tools, and a table to make them on, all fetched in one go, so that we needn't come
    /// up for them. Down there we only go for them when we're about to run out.
    async fn equip_mine(self: &Rc<Self>) -> Outcome {
        let _errand = self.work.gather.spare();
        self.pack_up().await;
        let is_down = is_underground(self.feet(), |p| self.kind(p));
        let wanted = supplies(self.count("stick"), self.count("crafting_table") > 0, is_down);
        if !wanted.is_empty() {
            self.obtain_all(wanted).await?;
            self.pack_up().await; // the table we've just used comes along
        }
        Ok(())
    }

    /// The mine to go on with: the one we have, if it's at the right height and not far off, or else a new one here. A new
    /// one that starts down in the old one goes on from it, so that the way up stays one way.
    async fn take_shaft(self: &Rc<Self>, best: i32) -> Shaft {
        if let Some(shaft) = self.work.gather.shaft.get()
            && (shaft.level == best || shaft.foot.is_some_and(|f| f.y == best))
            && apart(self.feet(), shaft.at) < 160.0
            && self.go_back_into(shaft).await
        {
            return shaft;
        }
        // Not under anybody's house.
        for _ in 0..3 {
            if !self.is_built_around(self.feet(), 10, -4..=5) && !self.in_water() {
                break;
            }
            self.travel(Goal::off(self.feet(), 24.0), 1).await;
        }
        let f = self.feet();
        let is_down = is_underground(f, |p| self.kind(p));
        let old = self.work.gather.shaft.get().filter(|s| is_down && apart(f, s.at) < 32.0);
        match old {
            Some(_) => self.mark_turn(f),
            None => self.work.gather.turns.borrow_mut().clear(),
        }
        let level = level_for(best, f.y, is_down);
        let ahead = [(1, 0), (0, 1), (-1, 0), (0, -1)][rand::random_range(0..4)];
        Shaft { entrance: old.map_or(f, |s| s.entrance), ahead, level, foot: None, branch: 0, stage: Stage::Trunk, at: f, flight: 0 }
    }

    async fn go_back_into(self: &Rc<Self>, shaft: Shaft) -> bool {
        let f = self.feet();
        if apart(f, shaft.at) < 2.0 {
            return true;
        }
        let is_above = f.y > shaft.at.y + FLIGHT / 2;
        let turns = self.work.gather.turns.borrow().clone();
        let way = is_above.then(|| [shaft.entrance].into_iter().chain(turns)).into_iter().flatten().chain([shaft.at]);
        self.follow_mine(way).await
    }

    /// Walks the mine from one turn to the next: asked for the far end at once, the search for a way would sooner dig one
    /// of its own. Returns whether we got to the last.
    async fn follow_mine(self: &Rc<Self>, way: impl IntoIterator<Item = Pos>) -> bool {
        let mut arrived = true;
        for p in way {
            arrived = self.travel(Goal::near(p, 1.0, 0), 2).await;
        }
        arrived
    }

    fn mark_turn(&self, p: Pos) {
        let mut turns = self.work.gather.turns.borrow_mut();
        if turns.last() != Some(&p) {
            turns.push(p);
        }
    }

    /// One step of the mine: down the stairs, or along the tunnels. Returns whether we got on.
    async fn mine_step(self: &Rc<Self>, shaft: &mut Shaft) -> bool {
        let f = self.feet();
        if apart(f, shaft.at) > 1.5 || (f.y - shaft.at.y).abs() > 1 {
            // We've been off after something: back to where we were.
            if !self.travel(Goal::near(shaft.at, 0.0, 0), 2).await {
                shaft.at = self.feet();
            }
            return true;
        }
        if f.y != shaft.level && shaft.foot.is_none() {
            let dy = (shaft.level - f.y).signum();
            let next = pos(f.x + shaft.ahead.0, f.y + dy, f.z + shaft.ahead.1);
            let is_stepped = self.step_into(next).await;
            if is_stepped {
                shaft.at = next;
                shaft.flight += 1;
                if shaft.flight < FLIGHT {
                    return true;
                }
            }
            (shaft.ahead, shaft.flight) = (turned(shaft.ahead), 0);
            self.mark_turn(self.feet());
            return is_stepped;
        }
        if shaft.foot.is_none() {
            self.mark_turn(f);
        }
        let foot = *shaft.foot.get_or_insert(f);
        let (from, end) = branch(foot, shaft.ahead, shaft.branch);
        let goal = match shaft.stage {
            Stage::Trunk => from,
            Stage::Out => end,
            Stage::Back => from,
        };
        if (f.x, f.z) == (goal.x, goal.z) {
            (shaft.stage, shaft.branch) = match shaft.stage {
                Stage::Trunk => (Stage::Out, shaft.branch),
                Stage::Out => (Stage::Back, shaft.branch),
                Stage::Back => (Stage::Trunk, shaft.branch + 1),
            };
            return true;
        }
        let next = toward(f, goal);
        if self.step_into(next).await {
            shaft.at = next;
            return true;
        }
        match shaft.stage {
            // Lava, water or something built ahead: a new tunnel from here, another way.
            Stage::Trunk => {
                (shaft.foot, shaft.ahead, shaft.branch) = (Some(f), turned(shaft.ahead), 0);
                self.mark_turn(f);
            }
            Stage::Out => shaft.stage = Stage::Back,
            Stage::Back => (shaft.stage, shaft.branch) = (Stage::Trunk, shaft.branch + 1),
        }
        false
    }

    /// Digs the way into the cell next to us, on the level or one up or down, and walks in. Returns whether we're there.
    async fn step_into(self: &Rc<Self>, next: Pos) -> bool {
        let f = self.feet();
        let up = pos(next.x, next.y + 1, next.z);
        let mut cells = vec![up, next];
        match next.y.cmp(&f.y) {
            std::cmp::Ordering::Less => cells.insert(0, pos(next.x, next.y + 2, next.z)),
            std::cmp::Ordering::Greater => cells.insert(0, pos(f.x, f.y + 2, f.z)),
            std::cmp::Ordering::Equal => {}
        }
        if cells.iter().any(|&p| self.is_by_liquid(p)) {
            return false;
        }
        self.light_up(&cells).await;
        for &p in &cells {
            for _ in 0..16 {
                if self.world.borrow().passable_at(p) {
                    break;
                }
                if !self.may_dig(p) || !self.dig(p).await {
                    return false;
                }
                self.let_fall(p).await;
            }
        }
        // Something to step onto, so that we don't walk into a hole or a lake.
        let floor = pos(next.x, next.y - 1, next.z);
        if !self.kind(floor).is_some_and(|k| k.solid) {
            let Some(filler) = self.bag.find(crate::game::kind::is_filler).map(|slot| self.bag.name_in(super::bag::Slot::Bag(slot))) else {
                return false;
            };
            if !self.place_against(floor, filler).await {
                return false;
            }
        }
        self.pop_over(Goal::around(next, move |p| p == next), 1).await && self.feet() == next
    }

    /// Waits for the gravel or sand above to come down into a hole we've made, so that we don't walk in under it.
    async fn let_fall(&self, p: Pos) {
        let above = pos(p.x, p.y + 1, p.z);
        let is_loose = || self.kind(above).is_some_and(|k| k.falling);
        if is_loose() {
            until(12, || !is_loose()).await;
            wait(6).await;
        }
    }

    /// Whether digging there would let water or lava in.
    fn is_by_liquid(&self, p: Pos) -> bool {
        (0..6).any(|side| self.kind(super::hands::beyond(p, side)).is_some_and(|k| k.lava || k.water))
    }

    /// Takes the ore we can reach and see on the way, whatever we came for. Copper only if it's wanted, coal only while
    /// we're short of it.
    async fn take_in_view(self: &Rc<Self>, wanted: &[&str]) {
        let mut broke = false;
        for _ in 0..24 {
            let is_worth = |name: &str| wanted.contains(&name) || !name.contains("copper") && (!name.contains("coal") || self.count("coal") < 16);
            let can_harvest = |p: Pos| {
                self.kind(p).is_some_and(|k| {
                    let tools = k.block.tools.as_ref();
                    tools.is_none_or(|tools| tools.iter().any(|t| self.bag.has(t).is_some()))
                })
            };
            let near = self
                .known_ore()
                .into_iter()
                .filter(|&(p, name)| self.distance_to(p) <= REACH + 0.3 && is_worth(name) && can_harvest(p) && self.may_go(p))
                .find(|&(p, _)| self.view(p).is_ok());
            let Some((p, _)) = near else { break };
            if !self.dig(p).await {
                self.skip(p, 1200);
                continue;
            }
            broke = true;
            self.work.gather.note_progress();
            self.look_for_ore(); // the rest of the vein shows now
        }
        if broke {
            wait(6).await;
            self.collect(&|n| is_haul(n) || wanted.iter().any(|w| fits(w, n)), 7.0).await;
        }
    }

    /// Walks into a part of a cave that we can see and haven't been to. Returns whether there was one.
    async fn explore_cave(self: &Rc<Self>) -> bool {
        self.mark_explored(self.feet());
        let Some(spot) = self.cave_in_view() else { return false };
        self.mark_explored(spot);
        self.now("Exploring a cave for ore");
        let there = self.pop_over(Goal::near(spot, 2.0, 2), 1).await;
        self.look_for_ore();
        there
    }

    fn mark_explored(&self, at: Pos) {
        let mut explored = self.work.gather.explored.borrow_mut();
        for (x, y, z) in (-1..=1).flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| (x, y, z)))) {
            explored.insert(((at.x >> 3) + x, (at.y >> 3) + y, (at.z >> 3) + z));
        }
    }

    /// The nearest place under ground, some way off, that we can see and stand in and haven't been near.
    fn cave_in_view(&self) -> Option<Pos> {
        let eyes = self.position.get();
        let world = self.world.borrow();
        let explored = self.work.gather.explored.borrow();
        let mut best: Option<(f64, Pos)> = None;
        for (turn, tilt) in (0..24).flat_map(|turn| (-5..=1).map(move |tilt| (turn, tilt))) {
            let (yaw, pitch) = (f64::from(turn) * std::f64::consts::TAU / 24.0, f64::from(tilt) * 0.2);
            let way = vec3(yaw.cos() * pitch.cos(), pitch.sin(), yaw.sin() * pitch.cos());
            for step in 1..=64 {
                let far = f64::from(step) * 0.5;
                let p = pos((eyes.x + way.x * far).floor() as i32, (eyes.y + way.y * far).floor() as i32, (eyes.z + way.z * far).floor() as i32);
                if world.at(p).is_none_or(|k| k.bulk) {
                    break;
                }
                let is_new = far >= CAVE_FROM && best.is_none_or(|b| far < b.0) && !explored.contains(&(p.x >> 3, p.y >> 3, p.z >> 3));
                if is_new && world.stand(p.x, p.y, p.z) && is_underground(p, |p| world.at(p)) {
                    best = Some((far, p));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// An order to get something: done when we're back up with it.
    pub(super) async fn fetch_and_come_up(self: &Rc<Self>, token: Token, count: i32) -> Outcome {
        let result = self.obtain(token, count).await;
        self.leave_pen().await;
        result?;
        self.come_up().await;
        Ok(())
    }

    /// Back to where we went down, if we're still down there.
    pub(super) async fn come_up(self: &Rc<Self>) {
        let Some(shaft) = self.work.gather.shaft.get() else { return };
        let f = self.feet();
        if f.y >= shaft.entrance.y - 6 || !is_underground(f, |p| self.kind(p)) {
            return;
        }
        self.now("Coming back up");
        let turns = self.work.gather.turns.borrow().clone();
        if !self.follow_mine(turns.into_iter().rev().chain([shaft.entrance])).await
            && let Err(why) = self.surface().await
        {
            self.log(format!("Couldn't get back up: {why}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_ore_has_its_height() {
        assert_eq!(best_height("deepslate_diamond_ore"), Some(-59));
        assert_eq!(best_height("iron_ore"), Some(16));
        assert_eq!(best_height("lit_redstone_ore"), Some(-59));
        assert_eq!(best_height("nether_gold_ore"), None);
        assert_eq!(best_height("oak_log"), None);
        assert!(is_buried("raw_iron_block") && is_buried("coal_ore") && !is_buried("stone") && !is_buried("iron_block"));
    }

    #[test]
    fn from_the_surface_we_always_go_down_first() {
        assert_eq!(level_for(-59, 70, false), -59);
        assert_eq!(level_for(96, 70, false), 58, "the hills where coal is aren't under our feet");
        assert_eq!(level_for(48, 30, true), 48, "already under ground, we may climb to it");
    }

    #[test]
    fn branches_leave_two_blocks_between_them_on_both_sides() {
        let foot = pos(100, 16, 200);
        let at = |n| branch(foot, (1, 0), n);
        assert_eq!(at(0), (pos(103, 16, 200), pos(103, 16, 216)));
        assert_eq!(at(1), (pos(103, 16, 200), pos(103, 16, 184)));
        assert_eq!(at(2).0, pos(106, 16, 200));
        assert_eq!(at(2).0.x - at(0).0.x, 3, "two blocks of rock between");
    }

    #[test]
    fn supplies_come_in_one_go_and_only_when_short() {
        assert_eq!(supplies(0, false, false), vec![("stick", 32), ("crafting_table", 1)]);
        assert_eq!(supplies(15, true, false), vec![("stick", 32)]);
        assert_eq!(supplies(2, true, true), Vec::new(), "not worth a trip up");
        assert_eq!(supplies(1, true, true), vec![("stick", 32)]);
    }

    #[test]
    fn a_step_goes_one_way_at_a_time() {
        let from = pos(0, 0, 0);
        assert_eq!(toward(from, pos(5, 0, 3)), pos(1, 0, 0));
        assert_eq!(toward(from, pos(0, 0, -3)), pos(0, 0, -1));
        assert_eq!(turned(turned(turned(turned((1, 0))))), (1, 0));
    }
}
