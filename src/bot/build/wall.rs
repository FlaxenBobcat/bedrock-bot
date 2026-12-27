//! Walls of chests beside a building site: six wide and three high, all facing the same way, with an aisle in front to
//! walk in. Each wall is for one kind of thing. The land is levelled wall by wall, as they're needed.

use std::ops::Range;
use std::rc::Rc;

use super::yard::places;
use crate::bot::Bot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::chests::is_chest;
use crate::bot::hands::{PLACE_SLOT, REACH, opens};
use crate::bot::planner::is_log;
use crate::bot::script::{Step, turn, until, wait};
use crate::bot::travel::{apart, ground_at};
use crate::game::kind::is_filler;
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::{Pos, pos, vec3};

/// Two chests side by side join into a double one, also when the bot sneaks, so it's an even number.
const WIDE: i32 = 6;
pub(super) const HIGH: i32 = 3;
pub(super) const IN_WALL: i32 = WIDE * HIGH;
/// Walls behind each other on the way out from the building, with a gap between them to walk through.
const DEEP: i32 = 3;
/// Once those are full they go on so far out, and then so far to the sides. The land there isn't looked at beforehand.
const DEEPEST: i32 = 6;
const WIDEST: i32 = 7;
const EACH: i32 = WIDE + 1;
/// Lines of walls to each side of the one in the middle, and how far apart they are: the wall and its aisle.
const LINES: i32 = 4;
const APART: i32 = 3;
/// Places looked at for the walls, this much farther from the building each time.
const PLACES: usize = 60;
const FARTHER: [i32; 3] = [0, 10, 20];
/// Ticks a jump takes to its top, and then some.
const JUMPS_FOR: u32 = 10;
/// Only every so many columns are looked at.
const STEP: usize = 2;
/// What a column costs that's under water or not in view, or where a tree or something built stands, and the most one costs
/// for its height. A block to dig or fill costs 1.
const WET: i32 = 40;
const TREE: i32 = 6;
const BUILT: i32 = 100;
const HIGHEST: i32 = 8;
/// More than this for each column isn't worth levelling.
const TOO_MUCH: i32 = 4;

/// A wall by how many are between it and the building, and the line it's in: those to one side of the middle are below 0.
fn wall_at(deep: i32, line: i32) -> i32 {
    deep * 100 + 50 + line
}

/// The walls, from the building outwards. The ones on land that was looked at come first.
pub(super) fn walls() -> Vec<i32> {
    let line = |n: i32| if n % 2 == 1 { n / 2 + 1 } else { -n / 2 };
    let some = |deep: Range<i32>, lines: Range<i32>| deep.flat_map(move |deep| lines.clone().map(move |n| wall_at(deep, line(n))));
    let (near, all) = (2 * LINES + 1, 2 * WIDEST + 1);
    some(0..DEEP, 0..near).chain(some(DEEP..DEEPEST, 0..near)).chain(some(0..DEEPEST, near..all)).collect()
}

/// A place in the yard: so far out from the building, and so far to the side.
fn at(yard: &Yard, out: i32, side: i32, up: i32) -> Pos {
    let ([x, y, z], [dx, dz]) = (yard.at, yard.out);
    pos(x + dx * out + dz * side, y + up, z + dz * out + dx * side)
}

/// How far out a wall begins, and how far to the side it is.
fn corner(wall: i32) -> (i32, i32) {
    (wall / 100 * EACH, (wall % 100 - 50) * APART)
}

/// Where a chest of a wall goes: along the bottom first.
pub(super) fn place_in(yard: &Yard, wall: i32, n: i32) -> Pos {
    let (out, side) = corner(wall);
    at(yard, out + n % WIDE, side, n / WIDE)
}

/// The other way round: how far out a place is, how far to the side, and how high up.
fn from(yard: &Yard, p: Pos) -> (i32, i32, i32) {
    let ([x, y, z], [dx, dz]) = (yard.at, yard.out);
    let (x, z) = (p.x - x, p.z - z);
    (x * dx + z * dz, x * dz + z * dx, p.y - y)
}

/// The wall a chest is in, and which one in it.
fn number_of(yard: &Yard, p: Pos) -> Option<(i32, i32)> {
    let (out, side, up) = from(yard, p);
    let (deep, along, line) = (out.div_euclid(EACH), out.rem_euclid(EACH), side.div_euclid(APART));
    let is_in = (0..DEEPEST).contains(&deep) && along < WIDE && side % APART == 0 && (-WIDEST..=WIDEST).contains(&line) && (0..HIGH).contains(&up);
    is_in.then_some((wall_at(deep, line), up * WIDE + along))
}

pub(super) fn wall_of(yard: &Yard, p: Pos) -> Option<i32> {
    number_of(yard, p).map(|n| n.0)
}

/// All columns of a wall, with its aisle and the gap beside it.
fn ground_of(yard: &Yard, wall: i32) -> impl Iterator<Item = Pos> {
    let ((out, side), yard) = (corner(wall), *yard);
    (0..EACH).flat_map(move |o| (0..APART).map(move |s| at(&yard, out + o, side + s, 0)))
}

/// Everything the walls take up, with so many behind each other and so many lines to each side.
fn all_ground(yard: &Yard, deep: i32, lines: i32) -> impl Iterator<Item = Pos> {
    let yard = *yard;
    (0..deep * EACH).flat_map(move |o| (-lines * APART..(lines + 1) * APART).map(move |s| at(&yard, o, s, 0)))
}

impl Yard {
    /// Whether a place is among the walls of chests, or in the air above them.
    fn is_among_walls(&self, p: Pos) -> bool {
        let (out, side, up) = from(self, p);
        self.walls && up >= -1 && (0..DEEPEST * EACH).contains(&out) && (-WIDEST * APART..(WIDEST + 1) * APART).contains(&side)
    }

    /// Where to stand for a chest in a wall: in the aisle, right in front of it.
    fn front_of(&self, p: Pos) -> Goal {
        let [dx, dz] = self.out;
        let y = self.at[1];
        Goal::around(pos(p.x + dz, y, p.z + dx), move |f| {
            let (x, z) = (f.x - p.x, f.z - p.z);
            let (out, side) = (x * dx + z * dz, x * dz + z * dx);
            out.abs() <= 1 && (1..APART).contains(&side) && (f.y - y).abs() <= 1
        })
    }
}

impl Bot {
    /// Where to go to open a chest in a wall by a site.
    pub(in crate::bot) fn aisle_at(&self, chest: Pos) -> Option<Goal> {
        let yard = self.yard_near().filter(|y| y.walls)?;
        wall_of(&yard, chest).map(|_| yard.front_of(chest))
    }

    /// The chest in a wall that one joins into a double one. They're put down from one end on, so it's always the same two.
    pub(in crate::bot) fn mate_in_wall(&self, chest: Pos) -> Option<Pos> {
        let yard = self.yard_near().filter(|y| y.walls)?;
        let (wall, n) = number_of(&yard, chest)?;
        Some(place_in(&yard, wall, n ^ 1))
    }

    /// Nothing but chests is to stand there.
    pub(in crate::bot) fn is_among_chests(&self, p: Pos) -> bool {
        self.yard_near().is_some_and(|y| y.is_among_walls(p))
    }

    /// The flattest land by a site, with room for all the walls. None: there's nothing that a little digging would level.
    pub(super) async fn choose_land(&self, site: &Building) -> Option<Yard> {
        let here = self.feet();
        let farther = |by: i32| move |y: Yard| Yard { at: [y.at[0] + y.out[0] * by, 0, y.at[2] + y.out[1] * by], walls: true, ..y };
        let mut all: Vec<Yard> = FARTHER.iter().flat_map(|&by| places(site.area()).into_iter().map(farther(by))).collect();
        all.sort_by(|a, b| apart(a.pos(), here).total_cmp(&apart(b.pos(), here)));
        let mut best: Option<(i32, Yard)> = None;
        for mut yard in all.into_iter().take(PLACES) {
            wait(1).await;
            let columns: Vec<Pos> = all_ground(&yard, DEEP, LINES).step_by(STEP).collect();
            if columns.iter().any(|&p| self.is_in_building(pos(p.x, here.y, p.z)) || !self.may_go(pos(p.x, here.y, p.z))) {
                continue;
            }
            let world = self.world.borrow();
            let ground: Vec<Option<i32>> = columns.iter().map(|p| ground_at(&world, p.x, p.z)).collect();
            let mut heights: Vec<i32> = ground.iter().flatten().copied().collect();
            if heights.is_empty() {
                continue;
            }
            heights.sort_unstable();
            let level = heights[heights.len() / 2];
            let cost = |(p, y): (&Pos, &Option<i32>)| {
                let Some(y) = *y else { return WET };
                let is = |up: i32, what: fn(&str) -> bool| world.kind(p.x, y + up, p.z).is_some_and(|k| what(k.name));
                let is_built = world.kind(p.x, y, p.z).is_some_and(|k| k.built) || is(0, is_chest) || is(1, is_chest);
                (y - level).abs().min(HIGHEST) + if is(1, is_log) { TREE } else { 0 } + if is_built { BUILT } else { 0 }
            };
            let cost: i32 = columns.iter().zip(&ground).map(cost).sum();
            yard.at[1] = level + 1;
            let is_worth_it = cost <= TOO_MUCH * columns.len() as i32;
            // A longer way with every bag costs something too.
            let cost = cost + apart(yard.pos(), here) as i32;
            if is_worth_it && best.is_none_or(|b| cost < b.0) {
                best = Some((cost, yard));
            }
        }
        best.map(|b| b.1)
    }

    /// Makes the land for a wall and its aisle level, and clears away whatever is there but chests.
    async fn level(self: &Rc<Self>, yard: &Yard, wall: i32) {
        let mut ground: Vec<Pos> = ground_of(yard, wall).collect();
        let here = self.feet();
        ground.sort_by(|a, b| apart(*a, here).total_cmp(&apart(*b, here)));
        for p in ground {
            let is_done = |p: Pos| self.kind(p).is_none_or(|k| k.name == "air" || k.water || k.lava || opens(k.name) && k.name != "crafting_table");
            // The trunk of a tree goes with it, or it'd hang in the air.
            let is_trunk = |up: i32| up < 12 && is_log(self.block_name(pos(p.x, p.y + up, p.z)));
            let top = (0..).take_while(|&up| up < HIGH || is_trunk(up)).last().unwrap_or(0);
            for up in (0..=top).rev() {
                let q = pos(p.x, p.y + up, p.z);
                if !is_done(q) && self.may_dig(q) && self.come_within_reach(q).await {
                    self.dig(q).await;
                }
            }
            let is_hole = |p: Pos| self.kind(p).is_some_and(|k| !k.bulk || k.leaves);
            let floor = pos(p.x, p.y - 1, p.z);
            let deep = (0..HIGHEST).take_while(|down| is_hole(pos(floor.x, floor.y - down, floor.z))).count() as i32;
            for down in (0..deep).rev() {
                let names = self.bag.slot_names();
                let Some(name) = names.iter().copied().find(|n| is_filler(n)) else { break };
                let q = pos(floor.x, floor.y - down, floor.z);
                if !self.come_within_reach(q).await || !self.place_against(q, name).await {
                    break;
                }
            }
        }
    }

    async fn come_within_reach(self: &Rc<Self>, p: Pos) -> bool {
        self.feet() != p && self.distance_to(p) <= REACH - 0.4 || self.travel(Goal::around(p, move |f| {
            f != p && f != pos(p.x, p.y - 1, p.z) && (Goal::in_reach_of(p, REACH - 0.8).reached)(f)
        }), 1).await
    }

    /// Puts a chest in its place in a wall, with its front to the aisle. Returns whether we did.
    pub(super) async fn put_in_wall(self: &Rc<Self>, yard: &Yard, p: Pos) -> bool {
        let Some(wall) = wall_of(yard, p) else { return false };
        if p.y == yard.at[1] {
            self.level(yard, wall).await;
        }
        let below = pos(p.x, p.y - 1, p.z);
        for _ in 0..2 {
            if !self.tread(yard.front_of(p)).await && !self.travel(yard.front_of(p), 4).await {
                return false;
            }
            if is_chest(self.block_name(p)) || !self.is_solid(below) {
                return false;
            }
            let Some(slot) = self.slot_of("chest") else { return false };
            if !self.hold(slot, PLACE_SLOT).await {
                return false;
            }
            // Straight at the wall, as a chest faces whoever puts it down. Sneaking, we don't open the one below.
            let (me, [dx, dz]) = (self.position.get(), yard.out);
            let look = self.face(vec3(me.x - f64::from(dz) * 3.0, p.y.into(), me.z - f64::from(dx) * 3.0));
            let still = || Step { sneak: true, ..Step::look(look) };
            for _ in 0..3 {
                turn(still()).await;
            }
            // The top of the second row is above our eyes, unless we jump.
            if p.y >= yard.at[1] + 2 {
                turn(Step { jump: true, ..still() }).await;
                for _ in 0..JUMPS_FOR {
                    if self.position.get().y - EYE > f64::from(yard.at[1]) + 0.9 {
                        break;
                    }
                    turn(still()).await;
                }
            }
            self.work.watch.changed(p, self.block_name(p), self.tick.get());
            self.click(below, 1);
            turn(still()).await;
            let is_there = until(12, || is_chest(self.block_name(p))).await;
            turn(Step::default()).await;
            if is_there {
                self.refresh_bag(); // the stack we placed from has changed
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn walls_stand_apart_and_in_front_of_each_is_an_aisle() {
        for out in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let yard = Yard { at: [10, 64, -5], out, walls: true };
            let chests: HashSet<Pos> = walls().into_iter().flat_map(|w| (0..IN_WALL).map(move |n| place_in(&yard, w, n))).collect();
            assert_eq!(chests.len(), 1620, "room for a dig of 2,700,000 blocks");
            // Those of an older site, which had no others, are still the first.
            assert!(walls()[..27].iter().all(|&w| corner(w).0 < DEEP * EACH && corner(w).1.abs() <= LINES * APART));
            for wall in walls() {
                for n in 0..IN_WALL {
                    let p = place_in(&yard, wall, n);
                    assert_eq!(number_of(&yard, p), Some((wall, n)));
                    let (mate, apart) = (place_in(&yard, wall, n ^ 1), |a: Pos, b: Pos| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs());
                    assert_eq!(apart(p, mate), 1);
                    let front = yard.front_of(p);
                    let stands: Vec<Pos> = all_ground(&yard, DEEPEST, WIDEST).filter(|&f| (front.reached)(f)).collect();
                    assert!(stands.len() >= 4 && stands.iter().all(|f| !chests.contains(f)), "{p:?}: {stands:?}");
                    assert!(yard.is_among_walls(p));
                }
            }
            let ground: HashSet<Pos> = walls().into_iter().flat_map(|w| ground_of(&yard, w)).collect();
            assert_eq!(ground, all_ground(&yard, DEEPEST, WIDEST).collect());
        }
    }
}
