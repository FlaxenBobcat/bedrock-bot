//! The stairs that everybody at a big dig shares: a square shaft beside the pit with steps two wide around a core of rock, and
//! doors into the pit on the way.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::kind::kind_of;
use crate::proto::{Pos, pos};

/// How wide the shaft is.
pub const WIDE: i32 = 6;
/// Steps in one turn, and from one corner to the next.
const TURN: i32 = 12;
const FLIGHT: i32 = 3;
/// Cells kept open above each step.
const ROOM: i32 = 4;
/// How far a door may be from the pit, and how much further apart two may be if only the second leads onto a floor.
const REACH: i32 = 24;
const DOORS_APART: i32 = 9;
/// How far outside the plan the shaft may be.
const AROUND: i32 = 10;
/// A space smaller than this isn't a pit.
const SMALLEST: usize = 16;
/// Blocks further from the pit we'd rather go for each block nearer to the chests.
const TO_CHESTS: f64 = 0.02;
/// A layer with less than one part in so many of the widest one isn't worth going down to.
const NARROW: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stairs {
    /// The corner of the shaft, at the height of the lowest step.
    pub at: [i32; 3],
    /// How much higher the last step is.
    pub high: i32,
    /// The cells of the tunnels to the pit that our feet are in.
    #[serde(default)]
    pub doors: Vec<[i32; 3]>,
    #[serde(default)]
    pub done: bool,
}

/// How high the step in a column of the shaft is, within one turn. None: the core.
fn step_in(dx: i32, dz: i32) -> Option<i32> {
    let (low, high) = (|d: i32| d < 2, |d: i32| d >= 4);
    Some(match (dx, dz) {
        _ if low(dx) && low(dz) => 0,
        _ if low(dz) && !high(dx) => dx - 1,
        _ if high(dx) && low(dz) => FLIGHT,
        _ if high(dx) && !high(dz) => FLIGHT + dz - 1,
        _ if high(dx) && high(dz) => 2 * FLIGHT,
        _ if high(dz) && !low(dx) => 2 * FLIGHT + 4 - dx,
        _ if low(dx) && high(dz) => 3 * FLIGHT,
        _ if low(dx) => 3 * FLIGHT + 4 - dz,
        _ => return None,
    })
}

impl Stairs {
    pub fn corner(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }

    /// The shaft, with the blocks under the lowest steps and the room above the highest.
    pub fn area(&self) -> Cuboid {
        let c = self.corner();
        Cuboid::new(pos(c.x, c.y - 1, c.z), pos(WIDE, self.high + 1 + ROOM, WIDE))
    }

    fn step_at(&self, p: Pos) -> Option<i32> {
        let c = self.corner();
        let (dx, dz) = (p.x - c.x, p.z - c.z);
        ((0..WIDE).contains(&dx) && (0..WIDE).contains(&dz)).then(|| step_in(dx, dz)).flatten()
    }

    /// Whether our feet are in this cell when we stand on one of the steps.
    pub fn is_step(&self, p: Pos) -> bool {
        let up = p.y - self.at[1];
        (0..=self.high).contains(&up) && self.step_at(p).is_some_and(|t| (up - t).rem_euclid(TURN) == 0)
    }

    /// Whether a block is one of the steps, or of the core.
    pub fn is_part(&self, p: Pos) -> bool {
        self.area().contains(p) && (self.step_at(p).is_none() && p.y < self.at[1] + self.high || self.is_step(pos(p.x, p.y + 1, p.z)))
    }

    /// Everything there is to see to: the cells to be open, and those that need a block to stand on.
    pub fn cells(&self) -> (Vec<Pos>, Vec<Pos>) {
        let (mut open, mut firm) = (Vec::new(), Vec::new());
        for p in self.area().cells().filter(|&p| self.is_step(p)) {
            open.extend((0..ROOM).map(|up| pos(p.x, p.y + up, p.z)));
            firm.push(pos(p.x, p.y - 1, p.z));
        }
        (open, firm)
    }

    pub fn door_cells(&self) -> impl Iterator<Item = Pos> + '_ {
        self.doors.iter().map(|d| pos(d[0], d[1], d[2]))
    }
}

/// A grid of the columns in and around a plan.
struct Grid {
    wide: i32,
    deep: i32,
}

impl Grid {
    fn index(&self, x: i32, z: i32) -> Option<usize> {
        let (x, z) = (x + AROUND, z + AROUND);
        ((0..self.wide).contains(&x) && (0..self.deep).contains(&z)).then(|| (z * self.wide + x) as usize)
    }

    fn place(&self, i: usize) -> (i32, i32) {
        (i as i32 % self.wide - AROUND, i as i32 / self.wide - AROUND)
    }

    fn beside(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, z) = self.place(i);
        [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().filter_map(move |(dx, dz)| self.index(x + dx, z + dz))
    }

    fn len(&self) -> usize {
        (self.wide * self.deep) as usize
    }

    /// The biggest space of a layer, of those under or over the given one.
    fn biggest(&self, is_open: impl Fn(i32, i32) -> bool, over: Option<&[bool]>) -> Option<(usize, Vec<bool>)> {
        let open: Vec<bool> = (0..self.len()).map(|i| self.place(i)).map(|(x, z)| is_open(x, z)).collect();
        let mut seen = vec![false; self.len()];
        let mut best: Option<Vec<usize>> = None;
        for first in 0..self.len() {
            if !open[first] || seen[first] {
                continue;
            }
            seen[first] = true;
            let (mut space, mut next) = (vec![first], 0);
            while next < space.len() {
                for n in self.beside(space[next]) {
                    if open[n] && !std::mem::replace(&mut seen[n], true) {
                        space.push(n);
                    }
                }
                next += 1;
            }
            let meets = over.is_none_or(|over| space.iter().any(|&i| over[i]));
            if meets && space.len() >= SMALLEST && best.as_ref().is_none_or(|b| b.len() < space.len()) {
                best = Some(space);
            }
        }
        best.map(|space| {
            let mut all = vec![false; self.len()];
            space.iter().for_each(|&i| all[i] = true);
            (space.len(), all)
        })
    }
}

/// The best place for stairs beside the biggest pit of a plan, whose ground reaches up to `ground`. They go where the plan has
/// nothing, so nothing ever has to move. `avoid`: columns to keep off. `near`: where the chests are. All of it in cells of the
/// plan.
pub fn choose(plan: &Blueprint, ground: i32, avoid: impl Fn(i32, i32) -> bool, near: Option<(i32, i32)>) -> Option<Stairs> {
    let grid = Grid { wide: plan.size.x + 2 * AROUND, deep: plan.size.z + 2 * AROUND };
    let is_air = |x: i32, y: i32, z: i32| plan.at(pos(x, y, z)).map(|s| kind_of(s).name == "air");
    let space = |y: i32, over: Option<&[bool]>| grid.biggest(|x, z| is_air(x, y, z) == Some(true), over);
    let top = ground.min(plan.size.y);
    let (widest_has, widest) = (0..top).filter_map(|y| space(y, None)).max_by_key(|s| s.0)?;
    let pit: Vec<Option<Vec<bool>>> = (0..top).map(|y| space(y, Some(&widest)).filter(|s| s.0 * NARROW >= widest_has).map(|s| s.1)).collect();
    let low = pit.iter().position(Option::is_some)? as i32;
    let taken: Vec<bool> = (0..grid.len())
        .map(|i| {
            let (x, z) = grid.place(i);
            avoid(x, z) || (low - 1..plan.size.y).any(|y| is_air(x, y, z).is_some_and(|air| !air || y < ground))
        })
        .collect();
    // How far it is to the pit, for a few of the layers.
    let far = |from: &[bool]| {
        let mut far = vec![REACH; grid.len()];
        let mut next: VecDeque<usize> = (0..grid.len()).filter(|&i| from[i]).collect();
        next.iter().for_each(|&i| far[i] = 0);
        while let Some(i) = next.pop_front() {
            for n in grid.beside(i) {
                if far[n] > far[i] + 1 {
                    far[n] = far[i] + 1;
                    next.push_back(n);
                }
            }
        }
        far
    };
    let layers: Vec<Vec<i32>> = pit.iter().step_by(2 * FLIGHT as usize).flatten().map(|space| far(space)).collect();
    let fits = |x: i32, z: i32| (-1..=WIDE).all(|dx| (-1..=WIDE).all(|dz| grid.index(x + dx, z + dz).is_some_and(|i| !taken[i])));
    let cost = |x: i32, z: i32| {
        let corners = [(0, 0), (WIDE - 1, 0), (0, WIDE - 1), (WIDE - 1, WIDE - 1)];
        let at = |layer: &Vec<i32>| corners.iter().filter_map(|c| grid.index(x + c.0, z + c.1)).map(|i| layer[i]).min().unwrap_or(REACH);
        let to_pit = layers.iter().map(|l| f64::from(at(l))).sum::<f64>() / layers.len().max(1) as f64;
        to_pit + near.map_or(0.0, |n| f64::from(x - n.0).hypot(f64::from(z - n.1)) * TO_CHESTS)
    };
    let places = (0..grid.len()).map(|i| grid.place(i)).filter(|&(x, z)| x % 2 == 0 && z % 2 == 0 && fits(x, z));
    let (_, (x, z)) = places.map(|p| (cost(p.0, p.1), p)).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let mut stairs = Stairs { at: [x, low, z], high: ground - low, doors: Vec::new(), done: false };
    let mut last: Option<i32> = None;
    for y in (low..top).step_by(FLIGHT as usize) {
        let Some(space) = &pit[y as usize] else { continue };
        let Some(door) = door(plan, &grid, &stairs, space, y) else { continue };
        let end = door.last().copied().unwrap_or([x, y, z]);
        // Where it comes out onto a floor it's any good, whatever has been built.
        let has_floor = [(1, 0), (-1, 0), (0, 1), (0, -1), (0, 0)]
            .iter()
            .any(|d| grid.index(end[0] + d.0, end[2] + d.1).is_some_and(|i| space[i]) && is_air(end[0] + d.0, y - 1, end[2] + d.1) != Some(true));
        // One right over another would be its roof.
        let apart = if has_floor { 2 * FLIGHT } else { DOORS_APART };
        if last.is_none_or(|l| y - l >= apart) {
            stairs.doors.extend(door);
            last = Some(y);
        }
    }
    Some(stairs)
}

/// The shortest way from the corner of the stairs at a height to the pit there.
fn door(plan: &Blueprint, grid: &Grid, stairs: &Stairs, pit: &[bool], y: i32) -> Option<Vec<[i32; 3]>> {
    let shaft = |x: i32, z: i32| stairs.step_at(pos(x, y, z)).is_some() || stairs.area().contains(pos(x, stairs.at[1], z));
    let inside: Vec<usize> = stairs.area().cells().filter(|&p| p.y == y && stairs.is_step(p)).filter_map(|p| grid.index(p.x, p.z)).collect();
    let mut from: Vec<Option<usize>> = vec![None; grid.len()];
    let mut next: VecDeque<(usize, i32)> = inside.iter().map(|&i| (i, 0)).collect();
    let mut end = None;
    while let Some((i, long)) = next.pop_front() {
        if pit[i] {
            end = Some(i);
            break;
        }
        for n in grid.beside(i).filter(|_| long < REACH) {
            let (x, z) = grid.place(n);
            // Other rooms aren't a way through.
            let is_way = pit[n] || (0..3).all(|up| plan.at(pos(x, y + up, z)).is_none_or(|s| kind_of(s).name != "air"));
            if from[n].is_none() && !shaft(x, z) && is_way {
                from[n] = Some(i);
                next.push_back((n, long + 1));
            }
        }
    }
    let mut at = from[end?]?;
    let mut way = Vec::new();
    while let Some(before) = from[at] {
        let ((x, z), (bx, bz)) = (grid.place(at), grid.place(before));
        way.push([x, y, z]);
        // Two wide where there's room.
        let (sx, sz) = (x + (z - bz).abs(), z + (x - bx).abs());
        if !shaft(sx, sz) && (0..3).all(|up| plan.at(pos(sx, y + up, sz)).is_none()) {
            way.push([sx, y, sz]);
        }
        at = before;
    }
    way.reverse();
    Some(way)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;

    fn stairs() -> Stairs {
        Stairs { at: [10, 20, 30], high: 30, doors: Vec::new(), done: true }
    }

    #[test]
    fn the_steps_lead_from_the_bottom_to_the_top_one_block_at_a_time() {
        let s = stairs();
        let mut at: Vec<Pos> = s.area().cells().filter(|&p| p.y == 20 && s.is_step(p)).collect();
        for y in 21..=50 {
            let up: Vec<Pos> = s.area().cells().filter(|&p| p.y == y && s.is_step(p)).collect();
            assert!(up.len() >= 2, "two wide");
            assert!(up.iter().any(|p| at.iter().any(|q| (p.x - q.x).abs() + (p.z - q.z).abs() == 1)), "at {y}");
            at = up;
        }
        let (open, firm) = s.cells();
        assert!(open.iter().all(|p| !firm.contains(p)), "nothing in the way");
        assert!(firm.iter().all(|&p| s.is_part(p)) && !open.iter().any(|&p| s.is_part(p)));
    }

    #[test]
    fn they_go_beside_the_pit_with_doors_into_it() {
        let state = |name: &str| data().block(name).unwrap().state;
        // A room 20 wide and 24 deep, with floors 8 apart, walls round it and rock outside.
        let mut plan = Blueprint::new(pos(44, 30, 44));
        for p in Cuboid::new(pos(12, 0, 12), pos(20, 24, 20)).cells() {
            let is_wall = p.x == 12 || p.x == 31 || p.z == 12 || p.z == 31 || p.y % 8 == 0;
            plan.set(p, state(if is_wall { "cobblestone" } else { "air" }));
        }
        let s = choose(&plan, 24, |x, _| x > 31, Some((-10, 20))).unwrap();
        assert_eq!((s.at[1], s.high), (1, 23));
        assert!(s.area().cells().all(|p| plan.at(p).is_none()), "all of it in the rock");
        assert!(s.at[0] <= 12 - WIDE && s.at[0] >= 12 - WIDE - 3, "on the side of the chests, not far off: {:?}", s.at);
        assert!(s.door_cells().any(|d| d.y <= 4) && s.door_cells().any(|d| d.y >= 13), "{:?}", s.doors);
        assert!(s.door_cells().all(|a| s.door_cells().all(|b| (a.x, a.z) != (b.x, b.z) || a.y == b.y || (a.y - b.y).abs() > 3)), "no door in the roof of another");
    }
}
