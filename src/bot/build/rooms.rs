//! What a plan has under the ground: its rooms are dug out, and the rock around them stays.
//!
//! A plan says "nothing" both for a room and for what's around the building, so the two are told apart by their shape.
//! Empty space is outside if a cube of `GAP` blocks can get there from the sides of the plan or from below it, through
//! empty space only. It never goes down, so a hole in the ground above doesn't make the hall under it outside, and it
//! doesn't fit through doors and other narrow openings.

use std::collections::VecDeque;

use crate::game::blueprint::Blueprint;
use crate::game::kind::kind_of;
use crate::proto::{Pos, pos};

/// Openings narrower than this don't let the outside in.
const GAP: usize = 4;
/// So much land beside what stands on the ground is cleared too, to get at it.
const ROOM: i32 = 3;

/// A layer of the plan with room for the cube on every side of it.
struct Grid {
    wide: usize,
    deep: usize,
}

impl Grid {
    fn at(&self, x: i32, z: i32) -> usize {
        (z as usize + GAP) * self.wide + x as usize + GAP
    }

    fn cells(&self) -> usize {
        self.wide * self.deep
    }

    /// Where a cube with its lowest corner there would touch something in this layer.
    fn walls(&self, plan: &Blueprint, y: i32) -> Vec<bool> {
        let mut walls = vec![false; self.cells()];
        for (z, x) in (0..plan.size.z).flat_map(|z| (0..plan.size.x).map(move |x| (z, x))) {
            walls[self.at(x, z)] = plan.at(pos(x, y, z)).is_some_and(is_there);
        }
        for step in [1, self.wide] {
            for i in 0..walls.len() {
                walls[i] = (0..GAP).any(|n| walls.get(i + n * step) == Some(&true));
            }
        }
        walls
    }

    /// Goes on from the cells in `reached` to all others in the layer that are free.
    fn spread(&self, reached: &mut [bool], free: impl Fn(usize) -> bool) {
        let mut from: Vec<usize> = (0..reached.len()).filter(|&i| reached[i]).collect();
        let all = reached.len();
        while let Some(i) = from.pop() {
            let x = i % self.wide;
            let next = [(x > 0).then(|| i - 1), (x + 1 < self.wide).then_some(i + 1), i.checked_sub(self.wide), Some(i + self.wide)];
            for n in next.into_iter().flatten().filter(|&n| n < all) {
                if !reached[n] && free(n) {
                    reached[n] = true;
                    from.push(n);
                }
            }
        }
    }

    /// What the cubes with their corners in `reached` take up of a layer.
    fn filled(&self, mut reached: Vec<bool>) -> Vec<bool> {
        for step in [1, self.wide] {
            for i in (0..reached.len()).rev() {
                reached[i] = (0..GAP).any(|n| i >= n * step && reached[i - n * step]);
            }
        }
        reached
    }
}

fn is_there(state: u16) -> bool {
    kind_of(state).name != "air"
}

/// Tells of every empty cell that's outside, a layer at a time from the bottom. Only up to a height, if there's one.
fn each_outside(plan: &Blueprint, top: i32, mut tell: impl FnMut(Pos)) {
    let grid = Grid { wide: plan.size.x as usize + GAP + 1, deep: plan.size.z as usize + GAP + 1 };
    let gap = GAP as i32;
    // The walls in the layers a cube takes up, from its lowest, and where cubes got to in the layers under this one.
    let mut walls: VecDeque<Vec<bool>> = (0..GAP).map(|_| vec![false; grid.cells()]).collect();
    let mut cubes: VecDeque<Vec<bool>> = walls.clone();
    // Below the plan it's all outside.
    let mut reached = vec![true; grid.cells()];
    for y in 1 - gap..top.min(plan.size.y) {
        walls.pop_front();
        let above = y + gap - 1;
        walls.push_back(if above < plan.size.y { grid.walls(plan, above) } else { vec![false; grid.cells()] });
        let free = |i: usize| walls.iter().all(|w| !w[i]);
        (0..reached.len()).for_each(|i| reached[i] &= free(i));
        grid.spread(&mut reached, free);
        cubes.pop_front();
        cubes.push_back(grid.filled(reached.clone()));
        if y < 0 {
            continue;
        }
        for (z, x) in (0..plan.size.z).flat_map(|z| (0..plan.size.x).map(move |x| (z, x))) {
            let (p, i) = (pos(x, y, z), grid.at(x, z));
            if cubes.iter().any(|c| c[i]) && !plan.at(p).is_some_and(is_there) {
                tell(p);
            }
        }
    }
}

/// How many empty cells of a plan are rooms, and how many are outside.
pub fn count(plan: &Blueprint) -> (usize, usize) {
    let mut outside = 0;
    each_outside(plan, plan.size.y, |p| outside += usize::from(plan.at(p).is_some()));
    (plan.tally().values().map(|&n| n as usize).sum::<usize>() - plan.count() - outside, outside)
}

/// Whether something there needs the space beside it, such as rails, redstone and doors, or a chest's lid.
fn needs_space(state: u16) -> bool {
    let k = kind_of(state);
    k.name != "air" && !k.water && !k.lava && (!k.bulk || name_is!(k.name, r"chest$|shulker_box|piston$"))
}

/// Whether nobody sees past it.
fn covers(state: u16) -> bool {
    let k = kind_of(state);
    k.bulk
        && k.full
        && k.under == 0.0
        && !k.leaves
        && !name_is!(k.name, r"glass|ice$|slab$|stairs$|chest|piston|spawner|hopper|composter|cauldron|slime|honey_block")
}

/// Plain blocks that walls and floors are made of. Where nobody sees one, rock does as well.
fn is_plain(state: u16) -> bool {
    let k = kind_of(state);
    let is_wall = name_is!(
        k.name,
        r"stone$|bricks?$|brick_block$|planks$|deepslate|dirt$|sand$|gravel$|clay$|mud$|tuff|andesite|granite|diorite|basalt|concrete$|terracotta"
    );
    covers(state) && is_wall && !name_is!(k.name, r"redstone|glowstone|lodestone|infested|_ore")
}

/// The plan for a site where the ground reaches up to a height in it. Below that what's outside is left as it is, apart
/// from the cells beside what needs space, and so are plain blocks with solid ones on every side: once the walls stand,
/// there's no getting at those. Above it only what stands there gets the ground around it cleared.
pub fn in_the_ground(plan: &Blueprint, ground: i32) -> Blueprint {
    let mut new = plan.clone();
    if ground <= 0 {
        return new;
    }
    let sides = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
    each_outside(plan, ground, |p| {
        if !sides.iter().any(|s| plan.at(pos(p.x + s.0, p.y + s.1, p.z + s.2)).is_some_and(needs_space)) {
            new.unset(p);
        }
    });
    let is_solid = |p: Pos| {
        let is_in = (0..plan.size.x).contains(&p.x) && (0..plan.size.y).contains(&p.y) && (0..plan.size.z).contains(&p.z);
        // Beyond the plan and where we leave it, there's rock up to the height of the ground.
        if is_in && let Some(state) = new.at(p) { covers(state) } else { p.y < ground }
    };
    // Not in the topmost layer: that's the floor of a house, or a garden.
    let low = (0..(ground - 1).min(plan.size.y)).flat_map(|y| (0..plan.size.z).flat_map(move |z| (0..plan.size.x).map(move |x| pos(x, y, z))));
    let is_hidden = |p: &Pos| new.at(*p).is_some_and(is_plain) && sides.iter().all(|s| is_solid(pos(p.x + s.0, p.y + s.1, p.z + s.2)));
    let hidden: Vec<Pos> = low.filter(is_hidden).collect();
    hidden.into_iter().for_each(|p| new.unset(p));
    // From the topmost layer of the ground up: that may be a garden with nothing but a tree on it.
    let layers = |from: i32| (from..plan.size.y).flat_map(|y| (0..plan.size.z).flat_map(move |z| (0..plan.size.x).map(move |x| pos(x, y, z))));
    let stands = layers(ground - 1).filter(|&p| plan.at(p).is_some_and(is_there));
    let is_over = with_room(plan.size, stands);
    layers(ground).filter(|&p| !is_over[(p.z * plan.size.x + p.x) as usize]).for_each(|p| new.unset(p));
    new
}

/// The columns of a plan with something standing in them, with `ROOM` around them and whatever they enclose, such as a
/// courtyard. The land beside that stays as it is.
fn with_room(size: Pos, stands: impl Iterator<Item = Pos>) -> Vec<bool> {
    let at = |x: i32, z: i32| (z * size.x + x) as usize;
    let is_in = |x: i32, z: i32| (0..size.x).contains(&x) && (0..size.z).contains(&z);
    let mut has = vec![false; (size.x * size.z) as usize];
    stands.for_each(|p| has[at(p.x, p.z)] = true);
    let mut near = has.clone();
    for (z, x) in (0..size.z).flat_map(|z| (0..size.x).map(move |x| (z, x))).filter(|&(z, x)| has[at(x, z)]) {
        for (dz, dx) in (-ROOM..=ROOM).flat_map(|dz| (-ROOM..=ROOM).map(move |dx| (dz, dx))).filter(|&(dz, dx)| is_in(x + dx, z + dz)) {
            near[at(x + dx, z + dz)] = true;
        }
    }
    // What can be got to from the edges of the plan is outside.
    let mut over = vec![true; near.len()];
    let edges = (0..size.z).flat_map(|z| (0..size.x).map(move |x| (x, z))).filter(|&(x, z)| x == 0 || z == 0 || x == size.x - 1 || z == size.z - 1);
    let mut from: Vec<(i32, i32)> = edges.collect();
    while let Some((x, z)) = from.pop() {
        if is_in(x, z) && over[at(x, z)] && !near[at(x, z)] {
            over[at(x, z)] = false;
            from.extend([(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)]);
        }
    }
    over
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::cuboid::Cuboid;
    use crate::game::data::data;

    fn named(name: &str) -> u16 {
        data().block(name).expect("a block").state
    }

    /// Nothing but air, to build in.
    fn empty(size: Pos) -> Blueprint {
        let mut plan = Blueprint::new(size);
        put(&mut plan, pos(0, 0, 0), size, "air");
        plan
    }

    fn put(plan: &mut Blueprint, at: Pos, size: Pos, name: &str) {
        Cuboid::new(at, size).cells().for_each(|p| plan.set(p, named(name)));
    }

    /// A room with walls, a floor and a roof one block thick.
    fn room(plan: &mut Blueprint, at: Pos, size: Pos) {
        put(plan, at, size, "stone");
        put(plan, pos(at.x + 1, at.y + 1, at.z + 1), pos(size.x - 2, size.y - 2, size.z - 2), "air");
    }

    fn is_dug(plan: &Blueprint, p: Pos) -> bool {
        plan.at(p) == Some(named("air"))
    }

    #[test]
    fn a_room_is_dug_and_the_rock_around_it_stays() {
        let mut plan = empty(pos(30, 20, 30));
        room(&mut plan, pos(8, 4, 8), pos(12, 8, 12));
        assert_eq!(count(&plan), (10 * 6 * 10, 30 * 20 * 30 - 12 * 8 * 12));
        let new = in_the_ground(&plan, 30);
        // The edges of the room are behind its walls, so what's there may stay.
        assert_eq!((new.size, new.count()), (plan.size, 2 * (10 * 10 + 10 * 6 + 10 * 6)));
        assert_eq!(new.cells().filter(|c| c.1 == named("air")).count(), 600);
    }

    #[test]
    fn a_doorway_does_not_let_the_outside_in() {
        let mut plan = empty(pos(30, 20, 30));
        room(&mut plan, pos(8, 4, 8), pos(12, 8, 12));
        put(&mut plan, pos(8, 5, 12), pos(1, 3, 3), "air");
        let new = in_the_ground(&plan, 20);
        assert!(is_dug(&new, pos(14, 6, 14)) && is_dug(&new, pos(8, 5, 13)));
        assert!(!is_dug(&new, pos(3, 6, 13)));
    }

    #[test]
    fn a_wide_shaft_to_the_surface_belongs_to_the_hall_under_it() {
        let mut plan = empty(pos(50, 40, 50));
        room(&mut plan, pos(5, 2, 5), pos(40, 20, 40));
        // Twelve wide inside, up to a garden, with a tree beside it.
        room(&mut plan, pos(18, 21, 18), pos(14, 14, 14));
        put(&mut plan, pos(10, 30, 10), pos(30, 1, 30), "grass_block");
        put(&mut plan, pos(19, 21, 19), pos(12, 19, 12), "air");
        put(&mut plan, pos(12, 31, 12), pos(1, 5, 1), "oak_log");
        for ground in [29, 31, 33] {
            let new = in_the_ground(&plan, ground);
            assert!([pos(25, 10, 25), pos(7, 5, 7), pos(25, 28, 25)].iter().all(|&p| is_dug(&new, p)), "{ground}");
            assert!(![pos(2, 10, 25), pos(12, 25, 12), pos(47, 28, 47)].iter().any(|&p| is_dug(&new, p)), "{ground}");
        }
        let new = in_the_ground(&plan, 31);
        assert!(is_dug(&new, pos(30, 36, 15)), "over the garden");
        assert!(!is_dug(&new, pos(3, 36, 3)), "beside it");
    }

    #[test]
    fn land_beside_a_round_garden_is_left_alone() {
        let mut plan = empty(pos(40, 20, 40));
        let is_garden = |x: i32, z: i32| (x - 20).pow(2) + (z - 20).pow(2) <= 18 * 18;
        for (x, z) in (0..40).flat_map(|x| (0..40).map(move |z| (x, z))).filter(|&(x, z)| is_garden(x, z)) {
            plan.set(pos(x, 9, z), named("grass_block"));
        }
        let new = in_the_ground(&plan, 10);
        assert!([pos(20, 12, 20), pos(2, 12, 20), pos(0, 15, 20)].iter().all(|&p| is_dug(&new, p)));
        assert!(![pos(0, 12, 0), pos(3, 10, 3), pos(39, 19, 39)].iter().any(|&p| is_dug(&new, p)), "the corners");
    }

    #[test]
    fn a_courtyard_is_cleared() {
        let mut plan = empty(pos(40, 10, 40));
        put(&mut plan, pos(5, 1, 5), pos(30, 4, 30), "stone");
        put(&mut plan, pos(6, 1, 6), pos(28, 4, 28), "air");
        let new = in_the_ground(&plan, 1);
        assert!(is_dug(&new, pos(20, 2, 20)) && is_dug(&new, pos(3, 2, 20)) && !is_dug(&new, pos(1, 2, 20)));
    }

    #[test]
    fn a_pit_without_a_roof_is_dug_as_high_as_its_walls() {
        let mut plan = empty(pos(30, 20, 30));
        room(&mut plan, pos(5, 0, 5), pos(20, 11, 20));
        put(&mut plan, pos(6, 10, 6), pos(18, 1, 18), "air");
        let new = in_the_ground(&plan, 11);
        assert!(is_dug(&new, pos(15, 1, 15)) && is_dug(&new, pos(15, 10, 15)) && !is_dug(&new, pos(1, 5, 15)));
    }

    #[test]
    fn rock_between_separate_rooms_stays() {
        let mut plan = empty(pos(50, 12, 20));
        room(&mut plan, pos(2, 2, 2), pos(14, 8, 14));
        room(&mut plan, pos(30, 2, 2), pos(14, 8, 14));
        // A tunnel three wide between them, walled in.
        room(&mut plan, pos(15, 2, 6), pos(16, 5, 5));
        put(&mut plan, pos(14, 3, 7), pos(18, 3, 3), "air");
        let new = in_the_ground(&plan, 12);
        assert!([pos(8, 5, 8), pos(36, 5, 8), pos(22, 4, 8)].iter().all(|&p| is_dug(&new, p)));
        assert!(![pos(22, 5, 16), pos(22, 9, 8)].iter().any(|&p| is_dug(&new, p)));
    }

    #[test]
    fn what_needs_space_gets_it() {
        let mut plan = empty(pos(20, 10, 20));
        put(&mut plan, pos(2, 2, 10), pos(16, 1, 1), "stone");
        put(&mut plan, pos(2, 3, 10), pos(16, 1, 1), "rail");
        let new = in_the_ground(&plan, 10);
        assert!(is_dug(&new, pos(9, 4, 10)) && is_dug(&new, pos(9, 3, 11)));
        assert!(!is_dug(&new, pos(9, 5, 10)) && !is_dug(&new, pos(9, 1, 10)));
    }

    #[test]
    fn hidden_blocks_that_matter_are_still_placed() {
        let mut plan = empty(pos(20, 12, 20));
        room(&mut plan, pos(4, 2, 4), pos(12, 8, 12));
        put(&mut plan, pos(6, 1, 6), pos(5, 3, 5), "iron_block");
        put(&mut plan, pos(4, 5, 5), pos(1, 1, 1), "redstone_block");
        let new = in_the_ground(&plan, 12);
        assert_eq!(new.cells().filter(|c| c.1 == named("iron_block")).count(), 5 * 3 * 5);
        assert_eq!(new.at(pos(4, 5, 5)), Some(named("redstone_block")));
        // What's behind glass can be seen.
        put(&mut plan, pos(9, 9, 9), pos(1, 1, 1), "stone");
        put(&mut plan, pos(9, 8, 9), pos(1, 1, 1), "glass");
        put(&mut plan, pos(9, 10, 9), pos(1, 1, 1), "stone");
        assert_eq!(in_the_ground(&plan, 12).at(pos(9, 9, 9)), Some(named("stone")));
        // The floor under the edge of a wall is out of sight, but not where the ground ends.
        assert_eq!(new.at(pos(4, 2, 4)), None);
        assert_eq!(in_the_ground(&plan, 10).at(pos(4, 9, 4)), Some(named("stone")));
    }

    #[test]
    fn a_house_on_the_ground_gets_its_whole_site_cleared() {
        let mut plan = empty(pos(20, 10, 20));
        put(&mut plan, pos(0, 0, 0), pos(20, 1, 20), "grass_block");
        room(&mut plan, pos(6, 1, 6), pos(8, 6, 8));
        for ground in [-3, 0, 1] {
            assert_eq!(in_the_ground(&plan, ground), plan, "{ground}");
        }
    }

    #[test]
    fn the_fixtures_are_the_same_on_the_ground() {
        let hut = Blueprint::read(include_bytes!("../../../tests/fixtures/hut.mcstructure")).unwrap();
        assert_eq!(in_the_ground(&hut, 0), hut);
        assert_eq!(in_the_ground(&hut, 1), hut);
        let (rooms, outside) = count(&hut);
        assert_eq!(rooms + outside + hut.count(), hut.cells().count());
    }
}
