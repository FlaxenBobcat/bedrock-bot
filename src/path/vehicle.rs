//! Ways for what we ride: a boat over water, a horse over land and a minecart along its rails. On foot it's `router`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::{Duration, Instant};

use rustc_hash::FxHashMap;

use crate::game::data::data;
use crate::game::world::World;
use crate::proto::{Pos, pos};

/// So close to where we want to be is there.
const THERE: f64 = 1.5;
/// Places to look at before the nearest one so far has to do.
const MOST: usize = 40_000;
/// How far a horse steps down.
const DOWN: i32 = 3;
/// The cost of a block, and of a step up or down. The guess is a little too high, which is quicker on open water.
const BLOCK: f64 = 10.0;
const LEVEL: u32 = 5;
const GUESS: f64 = 12.0;
/// The most rails to follow.
const LONGEST_LINE: usize = 4096;

const AROUND: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vehicle {
    Boat,
    Horse,
    Minecart,
}

fn is_clear(world: &World, x: i32, y: i32, z: i32) -> bool {
    world.passable(x, y, z) && world.kind(x, y, z).is_some_and(|k| !k.water && !k.danger)
}

/// The same at the height of the feet, where a carpet or some snow doesn't matter.
fn is_floor(world: &World, x: i32, y: i32, z: i32) -> bool {
    is_clear(world, x, y, z) || world.kind(x, y, z).is_some_and(|k| k.low > 0.0 && k.low <= 0.5 && !k.danger)
}

/// The top of the water, with room over it for whoever is in the boat.
fn is_afloat(world: &World, x: i32, y: i32, z: i32) -> bool {
    world.kind(x, y, z).is_some_and(|k| k.water && k.name != "bubble_column") && is_clear(world, x, y + 1, z) && is_clear(world, x, y + 2, z)
}

/// Whether there's room for a boat here, which is wider than a block. `p` is the water it's on.
pub fn floats(world: &World, p: Pos) -> bool {
    is_afloat(world, p.x, p.y, p.z) && AROUND.iter().all(|(dx, dz)| is_afloat(world, p.x + dx, p.y, p.z + dz))
}

/// Whether a horse with us on it can be here. It's wider than a block, and may have a step up or down beside it.
fn holds_horse(world: &World, p: Pos) -> bool {
    let fits_beside = |x: i32, z: i32| {
        if !is_clear(world, x, p.y + 1, z) || !is_clear(world, x, p.y + 2, z) {
            return false;
        }
        if !is_floor(world, x, p.y, z) {
            return world.kind(x, p.y, z).is_some_and(|k| k.full && !k.danger);
        }
        let floor = (1..=DOWN + 1).find_map(|down| world.kind(x, p.y - down, z).filter(|k| !k.open || k.water || k.danger));
        floor.is_some_and(|k| !k.danger)
    };
    world.stand(p.x, p.y, p.z)
        && is_floor(world, p.x, p.y, p.z)
        && (1..3).all(|up| is_clear(world, p.x, p.y + up, p.z))
        && world.kind(p.x, p.y - 1, p.z).is_some_and(|k| !k.danger)
        && AROUND.iter().all(|(dx, dz)| fits_beside(p.x + dx, p.z + dz))
}

fn flat(a: Pos, b: (i32, i32)) -> f64 {
    f64::from(a.x - b.0).hypot(f64::from(a.z - b.1))
}

/// Looks for a way for a boat or a horse, a little at a time. If there's no way to the place itself, it's the way to where
/// we get nearest to it.
pub struct Search {
    vehicle: Vehicle,
    to: (i32, i32),
    start: Pos,
    open: BinaryHeap<(Reverse<u32>, u32, Pos)>,
    /// Where we came from, and what it cost.
    from: FxHashMap<Pos, (Pos, u32)>,
    fits: FxHashMap<Pos, bool>,
    best: (f64, Pos),
}

impl Search {
    pub fn new(vehicle: Vehicle, start: Pos, to: (i32, i32)) -> Search {
        Search {
            vehicle,
            to,
            start,
            open: BinaryHeap::from([(Reverse(0), 0, start)]),
            from: FxHashMap::from_iter([(start, (start, 0))]),
            fits: FxHashMap::default(),
            best: (flat(start, to), start),
        }
    }

    fn fits(&mut self, world: &World, p: Pos) -> bool {
        let vehicle = self.vehicle;
        *self.fits.entry(p).or_insert_with(|| if vehicle == Vehicle::Boat { floats(world, p) } else { holds_horse(world, p) })
    }

    /// Where one step to the side ends.
    fn step(&mut self, world: &World, p: Pos, dx: i32, dz: i32) -> Option<Pos> {
        let n = pos(p.x + dx, p.y, p.z + dz);
        if self.fits(world, n) {
            return Some(n);
        }
        if self.vehicle == Vehicle::Boat {
            return None;
        }
        let up = pos(n.x, n.y + 1, n.z);
        if self.fits(world, up) && is_clear(world, p.x, p.y + 3, p.z) {
            return Some(up);
        }
        let room = |y: i32| is_clear(world, n.x, y, n.z);
        if !(0..3).all(|up| room(p.y + up)) {
            return None;
        }
        (1..=DOWN).map(|down| pos(n.x, p.y - down, n.z)).take_while(|d| room(d.y)).find(|&d| self.fits(world, d))
    }

    /// Goes on looking for so long. The way with where it starts, once it's done.
    pub fn run(&mut self, world: &World, slice: Duration) -> Option<Vec<Pos>> {
        let began = Instant::now();
        let mut n = 0;
        while let Some((_, cost, p)) = self.open.pop() {
            if self.from[&p].1 < cost {
                continue;
            }
            let left = flat(p, self.to);
            if left < self.best.0 {
                self.best = (left, p);
            }
            if left <= THERE || self.from.len() > MOST {
                break;
            }
            for (dx, dz) in AROUND {
                let Some(next) = self.step(world, p, dx, dz) else { continue };
                let cost = cost + (f64::from(dx).hypot(f64::from(dz)) * BLOCK) as u32 + p.y.abs_diff(next.y) * LEVEL;
                if self.from.get(&next).is_none_or(|known| cost < known.1) {
                    self.from.insert(next, (p, cost));
                    self.open.push((Reverse(cost + (flat(next, self.to) * GUESS) as u32), cost, next));
                }
            }
            n += 1;
            if n % 16 == 0 && began.elapsed() > slice {
                return None;
            }
        }
        let mut way = vec![self.best.1];
        while let Some(&p) = way.last().filter(|&&p| p != self.start) {
            way.push(self.from[&p].0);
        }
        way.reverse();
        Some(way)
    }
}

// ---- Rails ----

pub fn is_rail(name: &str) -> bool {
    name.ends_with("rail")
}

/// Where the two ends of a rail lead: to the side, and up at the higher end of a slope.
fn ends(world: &World, p: Pos) -> Option<[Pos; 2]> {
    let kind = world.at(p).filter(|k| is_rail(k.name))?;
    const EAST: (i32, i32) = (1, 0);
    const WEST: (i32, i32) = (-1, 0);
    const SOUTH: (i32, i32) = (0, 1);
    const NORTH: (i32, i32) = (0, -1);
    let (a, up, b) = match data().property(kind.state, "rail_direction")?.as_i64()? {
        0 => (NORTH, 0, SOUTH),
        1 => (EAST, 0, WEST),
        2 => (EAST, 1, WEST),
        3 => (WEST, 1, EAST),
        4 => (NORTH, 1, SOUTH),
        5 => (SOUTH, 1, NORTH),
        6 => (SOUTH, 0, EAST),
        7 => (SOUTH, 0, WEST),
        8 => (NORTH, 0, WEST),
        _ => (NORTH, 0, EAST),
    };
    Some([pos(p.x + a.0, p.y + up, p.z + a.1), pos(p.x + b.0, p.y, p.z + b.1)])
}

/// The rails that a cart runs over from one on, for each of the two ways it can go. Both begin with the first.
pub fn lines(world: &World, start: Pos) -> [Vec<Pos>; 2] {
    [0, 1].map(|end| {
        let mut line = vec![start];
        let (mut at, mut next) = (start, ends(world, start).map(|e| e[end]));
        while let Some(to) = next.take() {
            // A slope that comes up to us ends a block lower.
            let Some(rail) = [to, pos(to.x, to.y - 1, to.z)].into_iter().find(|&p| world.at(p).is_some_and(|k| is_rail(k.name))) else { break };
            if line.contains(&rail) || line.len() >= LONGEST_LINE {
                break;
            }
            line.push(rail);
            let is_back = |e: &Pos| (e.x, e.z) == (at.x, at.z);
            // One that doesn't lead back to us goes straight on, as at a crossing.
            next = ends(world, rail).and_then(|[a, b]| match (is_back(&a), is_back(&b)) {
                (true, _) => Some(b),
                (_, true) => Some(a),
                _ => None,
            });
            at = rail;
        }
        line
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 48 by 48 blocks with one kind of ground at 63 and air above.
    fn land(ground: &str) -> World {
        let mut world = World::new(0, true);
        for (x, z) in (0..3).flat_map(|x| (0..3).map(move |z| (x, z))) {
            world.add_empty(x, z);
        }
        for (x, z) in (0..48).flat_map(|x| (0..48).map(move |z| (x, z))) {
            world.set_named(pos(x, 63, z), ground);
        }
        world
    }

    fn way(world: &World, vehicle: Vehicle, from: Pos, to: (i32, i32)) -> Vec<Pos> {
        Search::new(vehicle, from, to).run(world, Duration::from_secs(10)).expect("ten seconds is plenty")
    }

    #[test]
    fn a_boat_goes_round_an_island_and_keeps_off_the_shore() {
        let mut lake = land("water");
        for (x, z) in (20..24).flat_map(|x| (5..40).map(move |z| (x, z))) {
            lake.set_named(pos(x, 63, z), "dirt");
        }
        let way = way(&lake, Vehicle::Boat, pos(5, 63, 24), (40, 24));
        assert!(flat(*way.last().unwrap(), (40, 24)) <= THERE);
        assert!(way.iter().all(|&p| floats(&lake, p)));
    }

    #[test]
    fn a_boat_gets_as_near_as_the_water_does() {
        let mut lake = land("water");
        for (x, z) in (30..48).flat_map(|x| (0..48).map(move |z| (x, z))) {
            lake.set_named(pos(x, 63, z), "sand");
        }
        assert_eq!(way(&lake, Vehicle::Boat, pos(5, 63, 24), (45, 24)).last(), Some(&pos(28, 63, 24)));
        assert_eq!(way(&lake, Vehicle::Boat, pos(5, 63, 24), (0, 24)).last(), Some(&pos(1, 63, 24)));
    }

    #[test]
    fn a_horse_steps_up_a_block_but_not_two_and_not_over_a_fence() {
        for (block, high, gets_there) in [("dirt", 1, true), ("dirt", 2, false), ("oak_fence", 1, false), ("lava", 1, false)] {
            let mut field = land("grass_block");
            for (x, z, y) in (20..30).flat_map(|x| (0..48).flat_map(move |z| (0..high).map(move |y| (x, z, 64 + y)))) {
                field.set_named(pos(x, y, z), block);
            }
            let way = way(&field, Vehicle::Horse, pos(5, 64, 24), (40, 24));
            assert_eq!(flat(*way.last().unwrap(), (40, 24)) <= THERE, gets_there, "{high} {block}");
        }
    }

    #[test]
    fn a_horse_stays_away_from_a_cliff_and_out_of_water() {
        let mut field = land("grass_block");
        for (x, z) in (20..30).flat_map(|x| (0..40).map(move |z| (x, z))) {
            field.set_named(pos(x, 63, z), if z < 20 { "air" } else { "water" });
        }
        let way = way(&field, Vehicle::Horse, pos(5, 64, 10), (40, 10));
        assert!(flat(*way.last().unwrap(), (40, 10)) <= THERE);
        assert!(way.iter().filter(|p| (20..30).contains(&p.x)).all(|p| p.z >= 40), "{way:?}");
    }

    #[test]
    fn a_line_of_rails_goes_round_corners_and_up_slopes() {
        let mut world = land("stone");
        let rail = |direction: i64| {
            let is_it = |s: &u16| {
                data().block_at(*s).name == "rail" && data().property(*s, "rail_direction").and_then(serde_json::Value::as_i64) == Some(direction)
            };
            (0..data().states.len() as u16).find(is_it).expect("rails go that way")
        };
        // East, up a step, on for one, and round to the south.
        for (x, y, z, direction) in [(5, 64, 5, 1), (6, 64, 5, 1), (7, 64, 5, 2), (8, 65, 5, 1), (9, 65, 5, 7), (9, 65, 6, 0), (9, 65, 7, 0)] {
            world.set(pos(x, y, z), rail(direction));
        }
        let [on, back] = lines(&world, pos(6, 64, 5));
        assert_eq!(on, [pos(6, 64, 5), pos(7, 64, 5), pos(8, 65, 5), pos(9, 65, 5), pos(9, 65, 6), pos(9, 65, 7)]);
        assert_eq!(back, [pos(6, 64, 5), pos(5, 64, 5)]);
        let down = lines(&world, pos(9, 65, 7));
        assert!(down.iter().any(|line| line.len() == 7), "down the slope as well: {down:?}");
    }
}
