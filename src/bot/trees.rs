//! Planting trees again where we've cut one down. Chopping only writes down where a tree stood, so it takes no longer:
//! the saplings go in once there's nothing else to do, or when a job on marked land has all its trees down.

use std::cell::RefCell;
use std::rc::Rc;

use super::Bot;
use super::bag::spaced;
use super::hands::REACH;
use super::planner::{Token, is_log};
use super::script::wait;
use super::travel::apart;
use super::walk::distance;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::Kind;
use crate::game::world::World;
use crate::path::router::Goal;
use crate::proto::{Pos, pos};

/// The trees, by the names of their logs, saplings and leaves (the end of it). Not mangroves: those stand on roots.
const TREES: [(&str, Token, &str); 9] = [
    ("oak_log", "oak_sapling", "oak_leaves"),
    ("spruce_log", "spruce_sapling", "spruce_leaves"),
    ("birch_log", "birch_sapling", "birch_leaves"),
    ("jungle_log", "jungle_sapling", "jungle_leaves"),
    ("acacia_log", "acacia_sapling", "acacia_leaves"),
    ("dark_oak_log", "dark_oak_sapling", "dark_oak_leaves"),
    ("cherry_log", "cherry_sapling", "cherry_leaves"),
    ("pale_oak_log", "pale_oak_sapling", "pale_oak_leaves"),
    ("poplar_log", "poplar_sapling", "poplar_leaves"),
];
/// How far we go back to a tree we've cut.
const NEARBY: f64 = 96.0;
/// The most trees to remember. After that the oldest are forgotten.
const MOST: usize = 100;
/// Ticks before we look again for a sapling where there was none, and how often we do that.
const LATER: i64 = 6000;
const TRIES: u32 = 3;
/// The most leaves to pick for one sapling. One in twenty has one, and of a jungle tree one in forty.
const LEAVES: usize = 80;
/// Leaves within this many blocks of a trunk, to the side and up.
const CROWN: i32 = 5;
const TALLEST: i32 = 30;
/// This close to a building of ours no tree is planted: it would grow into it.
const ROOM: i32 = 3;
/// Ticks with nothing to do before we go.
const SETTLED: i64 = 100;

/// Where a tree stood that we cut down.
#[derive(Clone, Debug, PartialEq)]
struct Stump {
    /// The lowest block of each of its trunks: a thick tree has four.
    roots: Vec<Pos>,
    sapling: Token,
    dimension: i32,
    tries: u32,
    /// The tick to go there again.
    next: i64,
}

impl Stump {
    /// Where the saplings go. None: it takes four of them in a square, and not all of the tree is down.
    fn spots(&self) -> Option<&[Pos]> {
        if !matches!(self.sapling, "dark_oak_sapling" | "pale_oak_sapling") {
            return Some(&self.roots[..1]);
        }
        let low = self.roots.iter().fold(self.roots[0], |a, p| pos(a.x.min(p.x), a.y, a.z.min(p.z)));
        let is_there = |x, z| self.roots.contains(&pos(low.x + x, low.y, low.z + z));
        (self.roots.len() == 4 && is_there(0, 0) && is_there(1, 0) && is_there(0, 1) && is_there(1, 1)).then_some(&self.roots[..])
    }
}

/// The trees we've cut and not planted again yet, the oldest first.
#[derive(Default)]
pub struct Stumps(RefCell<Vec<Stump>>);

impl Stumps {
    fn add(&self, root: Pos, sapling: Token, dimension: i32) {
        let mut all = self.0.borrow_mut();
        let is_beside = |p: &Pos| (p.x - root.x).abs() <= 1 && (p.y - root.y).abs() <= 1 && (p.z - root.z).abs() <= 1;
        if let Some(same) = all.iter_mut().find(|s| s.sapling == sapling && s.dimension == dimension && s.roots.iter().any(is_beside)) {
            if !same.roots.contains(&root) {
                same.roots.push(root);
            }
            return;
        }
        if all.len() >= MOST {
            all.remove(0);
        }
        all.push(Stump { roots: vec![root], sapling, dimension, tries: 0, next: 0 });
    }

    fn remove(&self, root: Pos) {
        self.0.borrow_mut().retain(|s| s.roots[0] != root);
    }

    /// There was no sapling to be had, or no way there.
    fn put_off(&self, root: Pos, tick: i64) {
        let mut all = self.0.borrow_mut();
        for s in all.iter_mut().filter(|s| s.roots[0] == root) {
            (s.tries, s.next) = (s.tries + 1, tick + LATER);
        }
        all.retain(|s| s.tries < TRIES);
    }

    /// This land is to stay bare.
    pub(super) fn forget_on(&self, land: Cuboid) {
        self.0.borrow_mut().retain(|s| !s.roots.iter().any(|&p| land.contains(p)));
    }
}

/// What grows on: a tree's log doesn't stand on anything else unless somebody put it there.
fn is_soil(name: &str) -> bool {
    matches!(name, "dirt" | "grass_block" | "podzol" | "coarse_dirt" | "rooted_dirt" | "mycelium" | "moss_block" | "pale_moss_block" | "mud")
}

/// Leaves that grew there. What a player put down doesn't wither, and isn't ours to pick.
fn is_wild(k: &Kind, leaves: &str) -> bool {
    let is_kind = k.name == leaves || leaves == "poplar_leaves" && k.name.ends_with("_poplar_leaves");
    is_kind && data().property(k.state, "persistent_bit").and_then(serde_json::Value::as_i64) != Some(1)
}

/// The sapling for the tree that this block is the foot of, if it is one.
fn sapling_of_foot(world: &World, p: Pos) -> Option<Token> {
    let k = world.at(p).filter(|k| is_log(k.name))?;
    let &(_, sapling, leaves) = TREES.iter().find(|t| t.0 == k.name)?;
    let stands = data().property(k.state, "pillar_axis").and_then(serde_json::Value::as_str) == Some("y");
    if !stands || !world.kind(p.x, p.y - 1, p.z).is_some_and(|k| is_soil(k.name)) {
        return None;
    }
    let sides = || (-CROWN..=CROWN).flat_map(|x| (-CROWN..=CROWN).map(move |z| (x, z)));
    let has_crown = (1..=TALLEST).any(|y| sides().any(|(x, z)| world.kind(p.x + x, p.y + y, p.z + z).is_some_and(|k| is_wild(k, leaves))));
    has_crown.then_some(sapling)
}

impl Bot {
    /// Called before a log is cut. Gives the sapling to plant there afterwards, if this is the foot of a tree.
    pub(super) fn foot_of_tree(&self, p: Pos) -> Option<Token> {
        if self.life.settings.replant_trees { sapling_of_foot(&self.world.borrow(), p) } else { None }
    }

    /// Writes down that a tree is to go here again.
    pub(super) fn note_stump(&self, p: Pos, sapling: Token) {
        self.work.stumps.add(p, sapling, self.world.borrow().dimension);
    }

    /// The nearest place to plant a tree now.
    fn next_stump(&self) -> Option<Stump> {
        let (here, tick, dimension) = (self.feet(), self.tick.get(), self.world.borrow().dimension);
        let kept = self.kept();
        let all = self.work.stumps.0.borrow();
        let will_do = |s: &&Stump| {
            let p = s.roots[0];
            s.next <= tick
                && s.dimension == dimension
                && apart(here, p) <= NEARBY
                && s.spots().is_some()
                && !self.is_forbidden(p.x.into(), p.z.into())
                && !kept.iter().any(|b| b.grown(ROOM).contains(p))
        };
        all.iter().filter(will_do).min_by(|a, b| apart(here, a.roots[0]).total_cmp(&apart(here, b.roots[0]))).cloned()
    }

    /// Plants a tree wherever we've cut one around here, picking leaves for the saplings we lack. Returns how many.
    pub(super) async fn replant(self: &Rc<Self>) -> i32 {
        let mut planted = 0;
        for _ in 0..MOST {
            let Some(stump) = self.next_stump() else { break };
            let root = stump.roots[0];
            if self.plant_tree(&stump).await {
                self.work.stumps.remove(root);
                self.work.gather.note_progress();
                planted += 1;
            } else {
                self.work.stumps.put_off(root, self.tick.get());
            }
            wait(1).await;
        }
        if planted > 0 {
            self.log(format!("Planted {planted} tree{} again", if planted == 1 { "" } else { "s" }));
        }
        planted
    }

    async fn plant_tree(self: &Rc<Self>, stump: &Stump) -> bool {
        let Some(spots) = stump.spots() else { return false };
        let sapling = stump.sapling;
        self.now("Planting trees again");
        self.work.watch.aim_at(spots.iter().copied());
        if self.distance_to(spots[0]) > REACH - 1.0 && !self.travel(Goal::in_reach_of(spots[0], REACH - 1.0), 1).await {
            return false;
        }
        let is_planted = |p: Pos| self.block_name(p) == sapling;
        let short = || spots.iter().filter(|&&p| !is_planted(p)).count() as i32 - self.count(sapling);
        if short() > 0 {
            let _ = self.make_room(&[sapling]).await; // with a full bag one may still fit on a stack
            self.collect(&|n| n == sapling, 10.0).await;
            self.pick_leaves(spots[0], sapling, &|| short() <= 0).await;
        }
        if short() > 0 {
            self.log(format!("Found no {} for the tree at {}, {}", spaced(sapling), spots[0].x, spots[0].z));
            return false;
        }
        for &p in spots {
            // The bag may have changed just now, with what we've picked up: then it takes another go.
            for attempt in 0..3 {
                if is_planted(p) {
                    break;
                }
                if attempt > 0 {
                    self.close_screen();
                    self.refresh_bag();
                    wait(20).await;
                }
                // Grass may have grown there, but nothing that somebody put there.
                let is_free = self.kind(p).is_some_and(|k| k.name == "air" || k.replaceable && !k.water && !k.lava);
                if !is_free || !is_soil(self.block_name(pos(p.x, p.y - 1, p.z))) {
                    break;
                }
                if self.get_in_view(p).await
                    && let Err(why) = self.place_at(p, sapling, false, false).await
                {
                    self.log(format!("No tree planted: {why}"));
                }
            }
            if !is_planted(p) {
                self.log(format!("Couldn't plant the {} at {}, {}, {}, where there's {}", spaced(sapling), p.x, p.y, p.z, self.block_name(p)));
                return false;
            }
        }
        true
    }

    /// Picks what leaves can be reached on foot around a tree that's been cut, until there are saplings enough.
    async fn pick_leaves(self: &Rc<Self>, root: Pos, sapling: Token, is_enough: &dyn Fn() -> bool) {
        let Some(&(.., leaves)) = TREES.iter().find(|t| t.1 == sapling) else { return };
        let lies_about = || {
            let me = self.position.get();
            self.entities.borrow().values().any(|e| e.item.as_ref().is_some_and(|i| self.bag.name_of(i) == sapling) && distance(e.pos, me) < 10.0)
        };
        let mut failures = 0;
        for i in 0..LEAVES {
            // What fell shows up a moment after the leaves are gone.
            if i > 0 && lies_about() {
                self.collect(&|n| n == sapling, 10.0).await;
            }
            if is_enough() || failures > 5 {
                return;
            }
            let near = |p: Pos| {
                (p.x - root.x).abs() <= CROWN + 2
                    && (p.z - root.z).abs() <= CROWN + 2
                    && (-3..=6).contains(&(p.y - root.y))
                    && self.may_go(p)
                    && !self.is_in_building(p)
            };
            let next = self.world.borrow().find_where(|k| is_wild(k, leaves), near, self.position.get(), 1).first().map(|f| f.0);
            let Some(p) = next else { break };
            if self.stroll_into_view(p).await && self.dig(p).await {
                self.work.gather.note_progress();
            } else {
                failures += 1;
                self.skip(p, 1200);
            }
        }
        wait(10).await;
        self.collect(&|n| n == sapling, 10.0).await;
    }

    /// With nothing to do: plants trees again where we've cut them. Returns whether it goes.
    pub(super) fn tend_trees(self: &Rc<Self>) -> bool {
        if self.work.stumps.0.borrow().is_empty() || self.has_no_time_yet() || !self.is_free() || self.idle_ticks() < SETTLED {
            return false;
        }
        if self.is_night() && self.is_poorly_equipped() || self.next_stump().is_none() {
            return false;
        }
        let from = self.feet();
        self.start_job("planting trees again", true, move |bot| async move {
            bot.replant().await;
            // Back to where we were left.
            if apart(bot.feet(), from) > 4.0 {
                bot.travel(Goal::near(from, 2.0, 3), 1).await;
            }
            Ok(())
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stump(sapling: Token, roots: &[(i32, i32)]) -> Stump {
        let stumps = Stumps::default();
        roots.iter().for_each(|&(x, z)| stumps.add(pos(x, 64, z), sapling, 0));
        let all = stumps.0.take();
        assert_eq!(all.len(), 1, "one tree");
        all[0].clone()
    }

    #[test]
    fn a_dark_oak_takes_four_saplings_and_the_rest_one() {
        assert_eq!(stump("oak_sapling", &[(3, 3)]).spots(), Some(&[pos(3, 64, 3)][..]));
        assert_eq!(stump("spruce_sapling", &[(0, 0), (1, 0), (1, 1), (0, 1)]).spots().map(<[Pos]>::len), Some(1));
        assert_eq!(stump("dark_oak_sapling", &[(1, 1), (1, 0), (0, 0)]).spots(), None, "a trunk still stands");
        assert_eq!(stump("dark_oak_sapling", &[(1, 1), (1, 0), (0, 0), (0, 1)]).spots().map(<[Pos]>::len), Some(4));
    }

    #[test]
    fn stumps_are_forgotten_in_the_end() {
        let stumps = Stumps::default();
        for x in 0..MOST as i32 + 1 {
            stumps.add(pos(x * 5, 64, 0), "oak_sapling", 0);
        }
        assert_eq!(stumps.0.borrow().len(), MOST);
        assert_eq!(stumps.0.borrow()[0].roots[0].x, 5, "the oldest goes first");
        (0..TRIES).for_each(|_| stumps.put_off(pos(5, 64, 0), 0));
        assert_eq!(stumps.0.borrow().len(), MOST - 1);
        stumps.forget_on(Cuboid { min: pos(0, 60, 0), max: pos(20, 70, 9) });
        assert_eq!(stumps.0.borrow()[0].roots[0].x, 25);
    }

    #[test]
    fn only_the_foot_of_a_grown_tree_counts() {
        let state = |name: &str, property: &str, value: serde_json::Value| {
            let d = data();
            (0..d.states.len() as u16).find(|&s| crate::game::kind::kind_of(s).name == name && d.property(s, property) == Some(&value)).unwrap()
        };
        let (up, along) = (state("oak_log", "pillar_axis", "y".into()), state("oak_log", "pillar_axis", "x".into()));
        let (wild, kept) = (state("oak_leaves", "persistent_bit", 0.into()), state("oak_leaves", "persistent_bit", 1.into()));
        let foot = |log: u16, leaves: u16, ground: &str| {
            let mut world = World::new(0, false);
            [(-1, -1), (-1, 0), (0, -1), (0, 0)].into_iter().for_each(|(x, z)| world.add_empty(x, z));
            world.set_named(pos(0, 64, 0), ground);
            for y in 65..69 {
                world.set(pos(0, y, 0), log);
            }
            world.set(pos(1, 68, 0), leaves);
            [65, 66].map(|y| sapling_of_foot(&world, pos(0, y, 0)))
        };
        assert_eq!(foot(up, wild, "grass_block"), [Some("oak_sapling"), None]);
        assert_eq!(foot(along, wild, "grass_block"), [None, None], "a fallen trunk");
        assert_eq!(foot(up, kept, "grass_block"), [None, None], "leaves that somebody put there");
        assert_eq!(foot(up, wild, "stone"), [None, None]);
    }
}
