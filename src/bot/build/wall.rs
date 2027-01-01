//! Walls of chests beside a building site: six wide and three high, all facing the same way, with an aisle in front to
//! walk in. Each wall is for one kind of thing. The land is levelled wall by wall, as they're needed, and there are always
//! more walls to put up. What somebody has built there stays as it is, and the walls go around it.

use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use super::yard::{is_too_low, places};
use crate::bot::Bot;
use crate::bot::buildings::{Building, Yard};
use crate::bot::chests::is_chest;
use crate::bot::hands::{PLACE_SLOT, REACH, opens};
use crate::bot::planner::is_log;
use crate::bot::script::{Step, turn, until, wait};
use crate::bot::travel::{apart, ground_at};
use crate::game::kind::{Kind, is_filler};
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::{Pos, pos, vec3};

/// Two chests side by side join into a double one, also when the bot sneaks, so it's an even number.
const WIDE: i32 = 6;
pub(super) const HIGH: i32 = 3;
pub(super) const IN_WALL: i32 = WIDE * HIGH;
/// Walls behind each other on the way out from the building, with a gap between them to walk through.
const DEEP: i32 = 3;
/// Once those are full they go on so far out, and then so far to the sides.
const DEEP_NEXT: i32 = 6;
const LINES_NEXT: i32 = 7;
/// After that they go on by so much each time, for so many times. That's room for 35 million blocks.
const DEEPER: i32 = 2;
const WIDER: i32 = 4;
const TIMES: i32 = 6;
const DEEPEST: i32 = DEEP_NEXT + TIMES * DEEPER;
const WIDEST: i32 = LINES_NEXT + TIMES * WIDER;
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
/// Of the columns of a wall, so many may be under a hill or over a deep hole.
const STEEP: usize = 7;
/// How many of the nearest uneven walls a bot chooses from, so that two of them don't level the same one.
const NEAREST: usize = 4;
/// The most blocks to fetch for the floor of one wall.
const TO_FILL: i32 = 256;
/// Ticks to wait for somebody to get off a block.
const ACROSS: u32 = 20;
/// Ticks before we look again at a floor that couldn't be levelled.
const LATER: i64 = 12_000;

/// A wall by how many are between it and the building, and the line it's in: those to one side of the middle are below 0.
fn wall_at(deep: i32, line: i32) -> i32 {
    deep * 100 + 50 + line
}

/// The walls, from the building outwards. The ones on land that was looked at come first.
pub(super) fn walls() -> &'static [i32] {
    static WALLS: LazyLock<Vec<i32>> = LazyLock::new(|| {
        let line = |n: i32| if n % 2 == 1 { n / 2 + 1 } else { -n / 2 };
        let some = |deep: Range<i32>, lines: Range<i32>| deep.flat_map(move |deep| lines.clone().map(move |n| wall_at(deep, line(n))));
        let all = |lines: i32| 2 * lines + 1;
        let (near, next) = (all(LINES), all(LINES_NEXT));
        let mut walls: Vec<i32> = some(0..DEEP, 0..near).chain(some(DEEP..DEEP_NEXT, 0..near)).chain(some(0..DEEP_NEXT, near..next)).collect();
        for time in 1..=TIMES {
            let (deep, lines) = (DEEP_NEXT + time * DEEPER, LINES_NEXT + time * WIDER);
            walls.extend(some(deep - DEEPER..deep, 0..all(lines - WIDER)).chain(some(0..deep, all(lines - WIDER)..all(lines))));
        }
        walls
    });
    &WALLS
}

/// How far from the first chest the last one can be.
pub(in crate::bot) fn farthest() -> f64 {
    f64::from(DEEPEST * EACH).hypot(f64::from((WIDEST + 1) * APART)) + f64::from(HIGH)
}

/// Whether somebody has put this here, as far as one can tell. That includes chests.
fn is_made(k: &Kind) -> bool {
    k.built || k.opens || opens(k.name) || k.bulk && !k.natural && !k.leaves && !k.water && !k.lava && !is_filler(k.name)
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

pub(in crate::bot) fn wall_of(yard: &Yard, p: Pos) -> Option<i32> {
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
    /// How far it is from a place where the first walls go, or in the air above it, to the edge of that. None: it's not there.
    fn way_out(&self, p: Pos) -> Option<i32> {
        let (out, side, up) = from(self, p);
        let edges = [out + 1, DEEP_NEXT * EACH - out, side + LINES_NEXT * APART + 1, (LINES_NEXT + 1) * APART - side];
        edges.into_iter().min().filter(|&way| self.walls && up >= -1 && way > 0)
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

    /// Nothing but chests is to stand there: where the first walls go, and beside those that are farther off.
    pub(in crate::bot) fn is_among_chests(&self, p: Pos) -> bool {
        self.yard_near().is_some_and(|y| self.is_among(&y, p))
    }

    fn is_among(&self, yard: &Yard, p: Pos) -> bool {
        let (out, side, up) = from(yard, p);
        let wall = || wall_at(out.div_euclid(EACH), side.div_euclid(APART));
        yard.way_out(p).is_some() || yard.walls && up >= -1 && out >= 0 && wall_of(yard, place_in(yard, wall(), 0)).is_some() && self.is_begun(yard, wall())
    }

    /// Leaves the walls of chests, so as to put something else down.
    pub(in crate::bot) async fn leave_chests(self: &Rc<Self>) {
        let Some(yard) = self.yard_near().filter(|y| self.is_among(y, self.feet())) else { return };
        let me = self.clone();
        let guess = Rc::new(move |p| f64::from(yard.way_out(p).unwrap_or(0)));
        self.travel(Goal { reached: Rc::new(move |p| !me.is_among(&yard, p)), guess }, 2).await;
    }

    /// Whether there are chests in a wall.
    fn is_begun(&self, yard: &Yard, wall: i32) -> bool {
        (0..WIDE).any(|n| is_chest(self.block_name(place_in(yard, wall, n))))
    }

    /// Whether a wall can go here: nobody has built anything, and the land isn't too steep to level. The land for the first
    /// ones was looked at when we chose it.
    pub(super) fn has_room_for(&self, yard: &Yard, wall: i32) -> bool {
        if self.is_begun(yard, wall) {
            return true;
        }
        let is_steep = |p: &Pos| {
            let is_ground = |up: i32| self.kind(pos(p.x, p.y + up, p.z)).is_some_and(|k| k.bulk && !k.leaves && !is_log(k.name));
            is_ground(HIGH + 1) || !(1..=HIGHEST).any(|down| is_ground(-down))
        };
        let is_free = |p: Pos| (-1..HIGH).all(|up| self.kind(pos(p.x, p.y + up, p.z)).is_some_and(|k| !is_made(k)));
        ground_of(yard, wall).all(is_free) && ((wall / 100 < DEEP && (wall % 100 - 50).abs() <= LINES) || ground_of(yard, wall).filter(is_steep).count() <= STEEP)
    }

    /// Whether somebody has put something in this very place.
    pub(super) fn is_taken(&self, p: Pos) -> bool {
        self.kind(p).is_none_or(is_made)
    }

    /// The walls with chests that one can't walk up to on level ground.
    fn uneven_walls(&self, yard: &Yard) -> Vec<i32> {
        let is_uneven = |p: Pos| {
            let is_in_the_way = |up: i32| self.kind(pos(p.x, p.y + up, p.z)).is_some_and(|k| !k.replaceable && !is_made(k));
            self.is_hole(pos(p.x, p.y - 1, p.z)) || (0..HIGH).any(is_in_the_way)
        };
        let here = self.feet();
        let will_do = |&wall: &i32| self.is_begun(yard, wall) && self.may_go(place_in(yard, wall, 0)) && ground_of(yard, wall).any(is_uneven);
        let mut uneven: Vec<i32> = walls().iter().copied().filter(will_do).collect();
        uneven.sort_by(|&a, &b| apart(place_in(yard, a, 0), here).total_cmp(&apart(place_in(yard, b, 0), here)));
        uneven
    }

    /// Levels the floor before the walls that stand already. Returns whether all of it is level now.
    pub(super) async fn supply_floor(self: &Rc<Self>, yard: &Yard) -> bool {
        /// Walls one bot does before it goes back to building.
        const MOST: usize = 12;
        if self.kind(yard.pos()).is_none() {
            self.go_to_yard(yard).await;
        }
        for turn in 0..MOST {
            let uneven = self.uneven_walls(yard);
            if uneven.is_empty() {
                return true;
            }
            if turn == 0 {
                self.log(format!("My job for now: a level floor before {} walls of chests", uneven.len()));
            }
            self.now("Levelling the floor before the chests");
            let wall = uneven[rand::random_range(0..uneven.len().min(NEAREST))];
            self.level(yard, wall).await;
            if self.uneven_walls(yard).contains(&wall) {
                self.skip(place_in(yard, wall, 0), LATER);
            }
            wait(1).await;
        }
        false
    }

    fn is_hole(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| (!k.bulk || k.leaves) && !is_made(k))
    }

    /// How many blocks are missing under a place in the floor. Over a deep hole we only lay the floor itself.
    fn missing(&self, floor: Pos) -> i32 {
        match (0..HIGHEST).take_while(|down| self.is_hole(pos(floor.x, floor.y - down, floor.z))).count() as i32 {
            HIGHEST => 1,
            deep => deep,
        }
    }

    /// Gets what it takes to fill the holes in the floor of a wall from the chests there.
    async fn fetch_floor(self: &Rc<Self>, yard: &Yard, wall: i32) {
        let missing: i32 = ground_of(yard, wall).map(|p| self.missing(pos(p.x, p.y - 1, p.z))).sum();
        let have: i32 = self.belongings().iter().filter(|b| is_filler(b.0)).map(|b| b.1).sum();
        let short = (missing - have).min(TO_FILL);
        if short <= 0 {
            return;
        }
        let mut there: std::collections::BTreeMap<String, i32> = Default::default();
        for chest in self.chests_by_site(yard.pos()) {
            chest.items.iter().filter(|i| is_filler(i.0)).for_each(|(name, pile)| *there.entry(name.clone()).or_default() += pile.count);
        }
        if let Some((name, _)) = there.into_iter().max_by_key(|t| t.1) {
            self.take_at_site(yard, &name, short).await;
        }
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
            if is_too_low(site, yard.at[1]) {
                continue;
            }
            let is_worth_it = cost <= TOO_MUCH * columns.len() as i32;
            // A longer way with every bag costs something too.
            let cost = cost + apart(yard.pos(), here) as i32;
            if is_worth_it && best.is_none_or(|b| cost < b.0) {
                best = Some((cost, yard));
            }
        }
        best.map(|b| b.1)
    }

    /// Makes the land for a wall and its aisle level, and clears away what grows or lies there. What somebody has built stays.
    async fn level(self: &Rc<Self>, yard: &Yard, wall: i32) {
        self.fetch_floor(yard, wall).await;
        let mut ground: Vec<Pos> = ground_of(yard, wall).collect();
        let here = self.feet();
        ground.sort_by(|a, b| apart(*a, here).total_cmp(&apart(*b, here)));
        for p in ground {
            let is_done = |p: Pos| self.kind(p).is_none_or(|k| k.name == "air" || k.water || k.lava || is_made(k));
            // The trunk of a tree goes with it, or it'd hang in the air.
            let is_trunk = |up: i32| up < 12 && is_log(self.block_name(pos(p.x, p.y + up, p.z)));
            let top = (0..).take_while(|&up| up < HIGH || is_trunk(up)).last().unwrap_or(0);
            for up in (0..=top).rev() {
                let q = pos(p.x, p.y + up, p.z);
                if is_done(q) || !self.may_dig(q) || !self.come_within_reach(q).await {
                    continue;
                }
                // Somebody who's walking over it gets off first.
                if until(ACROSS, || !self.carries_others(q) && !self.lets_others_fall(q)).await && !is_done(q) {
                    self.dig(q).await;
                }
            }
        }
        // The deepest first. One we can't get at yet may be in sight once its neighbours are filled.
        for _ in 0..3 {
            let mut holes: Vec<Pos> = ground_of(yard, wall)
                .map(|p| pos(p.x, p.y - 1, p.z))
                .flat_map(|floor| (0..self.missing(floor)).map(move |down| pos(floor.x, floor.y - down, floor.z)))
                .collect();
            let (many, here) = (holes.len(), self.feet());
            holes.sort_by(|a, b| a.y.cmp(&b.y).then(apart(*a, here).total_cmp(&apart(*b, here))));
            let mut filled = 0;
            for q in holes {
                let names = self.bag.slot_names();
                let Some(name) = names.iter().copied().find(|n| is_filler(n)) else { return };
                let stands_in_it = move |f: Pos| f == q || f == pos(q.x, q.y - 1, q.z);
                let mut there = self.in_view(q);
                let sees = there.reached;
                there.reached = Rc::new(move |f| !stands_in_it(f) && sees(f));
                let is_near = !stands_in_it(self.feet()) && self.distance_to(q) <= REACH && self.view(q).is_ok();
                if (is_near || self.travel(there, 1).await) && self.place_against(q, name).await {
                    filled += 1;
                }
            }
            if filled == many || filled == 0 {
                return;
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
            let chests: HashSet<Pos> = walls().iter().flat_map(|&w| (0..IN_WALL).map(move |n| place_in(&yard, w, n))).collect();
            assert_eq!(chests.len(), 20_412, "none of them twice, and room for a dig of 35 million blocks");
            assert!(chests.iter().all(|&p| crate::bot::stores::away(p, yard.pos()) <= farthest()));
            // Those of an older site, which had no others, are still the first.
            assert!(walls()[..27].iter().all(|&w| corner(w).0 < DEEP * EACH && corner(w).1.abs() <= LINES * APART));
            let first = &walls()[..90];
            assert!(first.iter().all(|&w| corner(w).0 < DEEP_NEXT * EACH && corner(w).1.abs() <= LINES_NEXT * APART));
            for &wall in first.iter().chain(walls().last()) {
                for n in 0..IN_WALL {
                    let p = place_in(&yard, wall, n);
                    assert_eq!(number_of(&yard, p), Some((wall, n)));
                    let (mate, apart) = (place_in(&yard, wall, n ^ 1), |a: Pos, b: Pos| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs());
                    assert_eq!(apart(p, mate), 1);
                    let front = yard.front_of(p);
                    let stands: Vec<Pos> = ground_of(&yard, wall).chain(ground_of(&yard, wall - 100)).chain(ground_of(&yard, wall + 100)).filter(|&f| (front.reached)(f)).collect();
                    assert!(stands.len() >= 4 && stands.iter().all(|f| !chests.contains(f)), "{p:?}: {stands:?}");
                    assert_eq!(yard.way_out(p).is_some(), first.contains(&wall));
                }
            }
            let ground: HashSet<Pos> = first.iter().flat_map(|&w| ground_of(&yard, w)).collect();
            assert_eq!(ground, all_ground(&yard, DEEP_NEXT, LINES_NEXT).collect());
        }
    }
}
