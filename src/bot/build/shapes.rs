//! The shapes that can be asked for by their size, and the starter base, made into plans. They're written as whoever
//! orders one sees them: across is to their right, and forward is away from them.

use crate::game::blueprint::Blueprint;
use crate::game::data::data;
use crate::game::kind::kind_of;
use crate::proto::{Pos, pos};

/// The ways of the compass, numbered as headings: 0 south, 1 west, 2 north, 3 east.
const WAYS: [&str; 4] = ["south", "west", "north", "east"];
/// The side of a block that looks each of those ways.
const SIDES: [u8; 4] = [3, 4, 2, 5];
/// The longest side of a shape.
const LONGEST: i32 = 48;
const WOODS: [&str; 9] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak"];
/// Local directions, from where one stands who orders.
const FORWARD: u8 = 0;
const RIGHT: u8 = 1;
const BACK: u8 = 2;
const LEFT: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Wall(i32, i32),
    Floor(i32, i32),
    Tower(i32, i32),
    Bridge(i32, i32),
    Stairs(i32, i32),
    House,
    Base,
    /// For the bots that share a home: a house with only beds in it, which each of them lays down for itself.
    Bunkhouse,
    /// So many double chests, in two rows that face each other.
    Stores(i32),
}

impl Shape {
    /// How it's asked for, with every number.
    pub fn key(self) -> String {
        match self {
            Shape::Wall(a, b) => format!("wall {a} {b}"),
            Shape::Floor(a, b) => format!("floor {a} {b}"),
            Shape::Tower(a, b) => format!("tower {a} {b}"),
            Shape::Bridge(a, b) => format!("bridge {a} {b}"),
            Shape::Stairs(a, b) => format!("stairs {a} {b}"),
            Shape::House => "house".into(),
            Shape::Base => "base".into(),
            Shape::Bunkhouse => "bunkhouse".into(),
            // The same one gets more chests later on.
            Shape::Stores(_) => "chest area".into(),
        }
    }

    /// What it's made of if nothing is said: the walls, then floors and roofs. None: the wood that grows nearby.
    pub fn usual_materials(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Shape::Base | Shape::House | Shape::Bunkhouse => (Some("cobblestone"), None),
            _ => (Some("cobblestone"), Some("cobblestone")),
        }
    }
}

/// `wall 10 3 [material]` and the like. None: the words don't name a shape.
pub fn parse(words: &[&str]) -> Option<Result<(Shape, Option<String>), String>> {
    let kind = words.first()?.to_lowercase();
    let (numbers, usage): (usize, &str) = match kind.as_str() {
        "wall" => (2, "wall <length> <height>"),
        "floor" => (2, "floor <width> <depth>"),
        "tower" => (2, "tower <width> <height>"),
        "bridge" => (1, "bridge <length> [width]"),
        "stairs" => (1, "stairs <steps> [width]"),
        "house" | "base" => (0, "house"),
        _ => return None,
    };
    let given: Vec<i32> = words[1..].iter().map_while(|w| w.parse().ok()).collect();
    let material = Some(words[1 + given.len()..].join("_").to_lowercase()).filter(|m| !m.is_empty());
    let most = if matches!(kind.as_str(), "bridge" | "stairs") { 2 } else { numbers };
    if given.len() < numbers || given.len() > most {
        return Some(Err(format!("Say build {usage} [material].")));
    }
    if given.iter().any(|n| !(1..=LONGEST).contains(n)) {
        return Some(Err(format!("A side can be from 1 to {LONGEST} blocks.")));
    }
    let at = |i: usize| given.get(i).copied().unwrap_or(1);
    let shape = match kind.as_str() {
        "wall" => Shape::Wall(at(0), at(1)),
        "floor" => Shape::Floor(at(0), at(1)),
        "tower" if at(0) < 3 || at(1) < 3 => return Some(Err("A tower is at least 3 wide and 3 high.".into())),
        "tower" => Shape::Tower(at(0), at(1)),
        "bridge" => Shape::Bridge(at(0), at(1)),
        "stairs" => Shape::Stairs(at(0), at(1)),
        "house" => Shape::House,
        _ => Shape::Base,
    };
    Some(Ok((shape, material)))
}

/// The block a material word stands for. `wood`: the wood that grows nearby.
pub fn block_of(word: Option<&str>, wood: &str) -> Result<&'static str, String> {
    let planks = |wood: &str| format!("{wood}_planks");
    let name = match word {
        None | Some("wood" | "planks") => planks(wood),
        Some("cobble") => "cobblestone".into(),
        Some(w) if WOODS.contains(&w) => planks(w),
        Some(w) => w.into(),
    };
    let block = data().block(&name).filter(|b| kind_of(b.state).bulk);
    block.map(|b| kind_of(b.state).name).ok_or_else(|| format!("I don't build with {}.", name.replace('_', " ")))
}

/// The stairs that go with a material, if there are any.
fn stairs_of(material: &str) -> Option<String> {
    let name = match material {
        "cobblestone" => "stone_stairs".into(),
        "stone_bricks" => "stone_brick_stairs".into(),
        m => format!("{}_stairs", m.strip_suffix("_planks").unwrap_or(m)),
    };
    data().block(&name).map(|_| name)
}

/// A plan written from the point of view of whoever looks `turn`, a heading.
struct Frame {
    turn: u8,
    wide: i32,
    deep: i32,
    plan: Blueprint,
}

impl Frame {
    fn new(turn: u8, wide: i32, high: i32, deep: i32) -> Frame {
        let size = if turn.is_multiple_of(2) { pos(wide, high, deep) } else { pos(deep, high, wide) };
        Frame { turn, wide, deep, plan: Blueprint::new(size) }
    }

    /// Where in the plan a place is: `x` to the right, `y` up, `z` forward.
    fn cell(&self, x: i32, y: i32, z: i32) -> Pos {
        match self.turn {
            0 => pos(self.wide - 1 - x, y, z),
            1 => pos(self.deep - 1 - z, y, self.wide - 1 - x),
            2 => pos(x, y, self.deep - 1 - z),
            _ => pos(z, y, x),
        }
    }

    fn set(&mut self, x: i32, y: i32, z: i32, state: u16) {
        let cell = self.cell(x, y, z);
        self.plan.set(cell, state);
    }

    fn heading(&self, way: u8) -> usize {
        usize::from((self.turn + way) % 4)
    }
}

fn state(name: &str, properties: &[(&str, &str)]) -> u16 {
    let wanted: Vec<(String, String)> = properties.iter().map(|p| (p.0.into(), p.1.into())).collect();
    data().state_with(name, &wanted).unwrap_or_else(|| panic!("no block called {name}"))
}

/// A plan, and how it goes into the world.
pub struct Made {
    pub plan: Blueprint,
    /// How many of its lowest layers go into the ground.
    pub sunk: i32,
    /// A bridge or stairs begin right ahead of our feet, this much higher: the cell of the plan that goes there.
    pub from_feet: Option<(Pos, i32)>,
}

/// Makes a shape of `walls`, with floors and roofs of `floors`, as seen looking `turn`. `glazed`: whether there's glass for
/// the windows.
pub fn make(shape: Shape, turn: u8, walls: &str, floors: &str, glazed: bool) -> Made {
    let solid = state(walls, &[]);
    let ground = |plan, sunk| Made { plan, sunk, from_feet: None };
    match shape {
        Shape::Wall(long, high) => {
            let mut f = Frame::new(turn, long, high, 1);
            for (x, y) in (0..long).flat_map(|x| (0..high).map(move |y| (x, y))) {
                f.set(x, y, 0, solid);
            }
            ground(f.plan, 0)
        }
        Shape::Floor(wide, deep) => {
            let mut f = Frame::new(turn, wide, 3, deep);
            for (x, z) in (0..wide).flat_map(|x| (0..deep).map(move |z| (x, z))) {
                f.set(x, 0, z, solid);
                // Room to stand on it. Cells under an edge of the ground could not be seen to be filled.
                (1..3).for_each(|y| f.set(x, y, z, state("air", &[])));
            }
            ground(f.plan, 1)
        }
        Shape::Tower(wide, high) => ground(tower(turn, wide, high, solid), 0),
        Shape::Bridge(long, wide) => {
            let mut f = Frame::new(turn, wide, 1, long);
            for (x, z) in (0..wide).flat_map(|x| (0..long).map(move |z| (x, z))) {
                f.set(x, 0, z, solid);
            }
            let start = f.cell(wide / 2, 0, 0);
            Made { plan: f.plan, sunk: 0, from_feet: Some((start, -1)) }
        }
        Shape::Stairs(steps, wide) => {
            let mut f = Frame::new(turn, wide, steps + 2, steps);
            let way = ["2", "1", "3", "0"][f.heading(FORWARD)];
            let step = stairs_of(walls).map_or(solid, |name| state(&name, &[("weirdo_direction", way), ("upside_down_bit", "0")]));
            for (x, i) in (0..wide).flat_map(|x| (0..steps).map(move |i| (x, i))) {
                f.set(x, i, i, step);
                if i > 0 {
                    f.set(x, i - 1, i, solid);
                }
                f.set(x, i + 1, i, state("air", &[]));
                f.set(x, i + 2, i, state("air", &[]));
            }
            let start = f.cell(wide / 2, 0, 0);
            Made { plan: f.plan, sunk: 0, from_feet: Some((start, 0)) }
        }
        Shape::House => ground(house(turn, solid, state(floors, &[]), glazed, false), 1),
        Shape::Base => ground(house(turn, solid, state(floors, &[]), glazed, true), 1),
        Shape::Bunkhouse => ground(bunkhouse(turn, solid, state(floors, &[])), 1),
        Shape::Stores(pairs) => ground(stores(turn, solid, pairs), 1),
    }
}

/// A hollow square tower with a way in at the front, a ladder up the back and a floor on top.
fn tower(turn: u8, wide: i32, high: i32, solid: u16) -> Blueprint {
    let mut f = Frame::new(turn, wide, high, wide);
    let ladder = state("ladder", &[("facing_direction", &SIDES[f.heading(BACK)].to_string())]);
    let (middle, top) = (wide / 2, high - 1);
    for (x, z) in (0..wide).flat_map(|x| (0..wide).map(move |z| (x, z))) {
        let is_wall = x == 0 || z == 0 || x == wide - 1 || z == wide - 1;
        for y in 0..high {
            f.set(x, y, z, if is_wall || y == top { solid } else { state("air", &[]) });
        }
    }
    for y in 0..high {
        f.set(middle, y, wide - 2, ladder);
    }
    for y in 0..2.min(top) {
        f.set(middle, y, 0, state("air", &[]));
    }
    f.plan
}

/// A house 7 wide and 6 deep with its floor in the ground: a door, windows, torches inside and out. `furnished`: a bed, a
/// crafting table, a furnace, a smoker and a chest too. The row in front of it is for the torches by the door.
fn house(turn: u8, walls: u16, planks: u16, glazed: bool, furnished: bool) -> Blueprint {
    const WIDE: i32 = 7;
    const DEEP: i32 = 7;
    let mut f = Frame::new(turn, WIDE, 5, DEEP);
    let air = state("air", &[]);
    for (x, z) in (0..WIDE).flat_map(|x| (1..DEEP).map(move |z| (x, z))) {
        let is_wall = x == 0 || z == 1 || x == WIDE - 1 || z == DEEP - 1;
        f.set(x, 0, z, planks);
        (1..4).for_each(|y| f.set(x, y, z, if is_wall { walls } else { air }));
        f.set(x, 4, z, planks);
    }
    let way = |f: &Frame, local: u8| WAYS[f.heading(local)];
    // As somebody outside sets it down, a door is named a quarter turn from the way they look.
    let door = WAYS[(f.heading(FORWARD) + 1) % 4];
    for (y, upper) in [(1, "0"), (2, "1")] {
        f.set(3, y, 1, state("wooden_door", &[("minecraft:cardinal_direction", door), ("upper_block_bit", upper), ("open_bit", "0")]));
        f.set(3, y, 0, air);
    }
    let pane = if glazed { state("glass", &[]) } else { air };
    [(1, 1), (5, 1), (0, 3), (6, 3), (3, 6)].into_iter().for_each(|(x, z)| f.set(x, 2, z, pane));
    // Each torch says on which side of it the wall is.
    // None of those walls has a window there, which would leave it hanging on nothing.
    for (x, z, side) in [(2, 0, FORWARD), (4, 0, FORWARD), (1, 4, LEFT), (5, 4, RIGHT)] {
        let torch = state("torch", &[("torch_facing_direction", way(&f, side))]);
        f.set(x, 2, z, torch);
    }
    if furnished {
        let towards_door = way(&f, BACK);
        let chest = state("chest", &[("minecraft:cardinal_direction", towards_door)]);
        let furnace = state("furnace", &[("minecraft:cardinal_direction", towards_door)]);
        f.set(1, 1, 5, chest);
        f.set(2, 1, 5, state("crafting_table", &[]));
        f.set(3, 1, 5, furnace);
        f.set(4, 1, 5, state("smoker", &[("minecraft:cardinal_direction", towards_door)]));
        let lies = f.heading(FORWARD).to_string();
        // Away from the walls at its feet: it can only be laid down from behind, looking the way it goes.
        for (z, head) in [(3, "0"), (4, "1")] {
            f.set(5, 1, z, state("bed", &[("direction", &lies), ("head_piece_bit", head)]));
        }
    }
    f.plan
}

const BUNKS_WIDE: i32 = 7;
const BUNKS_DEEP: i32 = 10;
/// Beds along each of its two long walls.
const ALONG: i32 = 7;

/// A house 7 wide and 9 deep with a door at one end and an aisle down the middle. The places for the beds, with their heads
/// to the long walls, are left as they are.
fn bunkhouse(turn: u8, walls: u16, planks: u16) -> Blueprint {
    let mut f = Frame::new(turn, BUNKS_WIDE, 5, BUNKS_DEEP);
    let air = state("air", &[]);
    for (x, z) in (0..BUNKS_WIDE).flat_map(|x| (1..BUNKS_DEEP).map(move |z| (x, z))) {
        let is_wall = x == 0 || z == 1 || x == BUNKS_WIDE - 1 || z == BUNKS_DEEP - 1;
        f.set(x, 0, z, planks);
        for y in (1..4).filter(|&y| is_wall || y > 1 || x == 3) {
            f.set(x, y, z, if is_wall { walls } else { air });
        }
        f.set(x, 4, z, planks);
    }
    let door = WAYS[(f.heading(FORWARD) + 1) % 4];
    for (y, upper) in [(1, "0"), (2, "1")] {
        f.set(3, y, 1, state("wooden_door", &[("minecraft:cardinal_direction", door), ("upper_block_bit", upper), ("open_bit", "0")]));
        f.set(3, y, 0, air);
    }
    for (x, y, z, side) in [(2, 2, 0, FORWARD), (4, 2, 0, FORWARD), (3, 2, 8, FORWARD), (1, 3, 4, LEFT), (5, 3, 4, RIGHT)] {
        let torch = state("torch", &[("torch_facing_direction", WAYS[f.heading(side)])]);
        f.set(x, y, z, torch);
    }
    f.plan
}

/// Where a bed goes in a base or a bunkhouse: the cells of its foot, of its head, and of whoever lays it down. None: there's
/// no such bed.
pub fn bed_in(shape: Shape, turn: u8, number: usize) -> Option<[Pos; 3]> {
    if shape == Shape::Base {
        let f = Frame::new(turn, 7, 5, 7);
        return (number == 0).then(|| [f.cell(5, 1, 3), f.cell(5, 1, 4), f.cell(5, 1, 2)]);
    }
    let (row, is_right) = (number as i32 / 2, number % 2 == 1);
    let f = Frame::new(turn, BUNKS_WIDE, 5, BUNKS_DEEP);
    let (foot, head) = if is_right { (4, 5) } else { (2, 1) };
    (row < ALONG).then(|| [f.cell(foot, 1, 2 + row), f.cell(head, 1, 2 + row), f.cell(3, 1, 2 + row)])
}

/// A floor 9 wide and 5 deep, with double chests along both long sides. The places for more are left as they are.
fn stores(turn: u8, floor: u16, pairs: i32) -> Blueprint {
    let mut f = Frame::new(turn, 9, 3, 5);
    for (x, z) in (0..9).flat_map(|x| (0..5).map(move |z| (x, z))) {
        f.set(x, 0, z, floor);
        let is_row = z == 0 || z == 4;
        (1..3).filter(|&y| !is_row || y == 2).for_each(|y| f.set(x, y, z, state("air", &[])));
    }
    for (x, z, way) in (0..pairs).map(pair) {
        let chest = state("chest", &[("minecraft:cardinal_direction", WAYS[f.heading(way)])]);
        (0..2).for_each(|half| f.set(x + half, 1, z, chest));
    }
    for (x, z) in [(2, 0), (8, 0), (2, 4), (8, 4)] {
        f.set(x, 1, z, state("torch", &[("torch_facing_direction", "top")]));
    }
    f.plan
}

/// Where a pair of chests begins, and the way they face.
fn pair(number: i32) -> (i32, i32, u8) {
    let x = number / 2 * 3;
    if number % 2 == 0 { (x, 4, BACK) } else { (x, 0, FORWARD) }
}

/// The cell of the first chest of a pair in a chest area.
pub fn pair_in(turn: u8, number: i32) -> Pos {
    let (x, z, _) = pair(number);
    Frame::new(turn, 9, 3, 5).cell(x, 1, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_at(plan: &Blueprint, p: Pos) -> &'static str {
        plan.at(p).map_or("-", |s| kind_of(s).name)
    }

    #[test]
    fn reads_what_is_asked_for() {
        let read = |text: &str| parse(&text.split(' ').collect::<Vec<_>>());
        assert_eq!(read("wall 10 3"), Some(Ok((Shape::Wall(10, 3), None))));
        assert_eq!(read("Bridge 20 oak planks"), Some(Ok((Shape::Bridge(20, 1), Some("oak_planks".into())))));
        assert_eq!(read("base"), Some(Ok((Shape::Base, None))));
        assert!(read("wall 10").unwrap().is_err() && read("floor 99 2").unwrap().is_err() && read("tower 2 9").unwrap().is_err());
        assert_eq!(read("castle"), None);
        assert_eq!(block_of(Some("spruce"), "oak"), Ok("spruce_planks"));
        assert_eq!(block_of(None, "birch"), Ok("birch_planks"));
        assert!(block_of(Some("torch"), "oak").is_err() && block_of(Some("nonsense"), "oak").is_err());
    }

    #[test]
    fn turns_with_whoever_orders() {
        // A wall goes across in front of them: east and west when they look south or north.
        assert_eq!(make(Shape::Wall(5, 2), 0, "cobblestone", "cobblestone", true).plan.size, pos(5, 2, 1));
        assert_eq!(make(Shape::Wall(5, 2), 3, "cobblestone", "cobblestone", true).plan.size, pos(1, 2, 5));
        // Stairs rise away from them: looking east, the second step is one further east and one higher.
        let stairs = make(Shape::Stairs(3, 1), 3, "cobblestone", "cobblestone", true);
        assert_eq!((name_at(&stairs.plan, pos(1, 1, 0)), name_at(&stairs.plan, pos(1, 0, 0))), ("stone_stairs", "cobblestone"));
        assert_eq!(stairs.from_feet, Some((pos(0, 0, 0), 0)));
        let bridge = make(Shape::Bridge(4, 1), 2, "oak_planks", "oak_planks", true);
        assert_eq!(bridge.from_feet, Some((pos(0, 0, 3), -1)), "looking north it starts at its south end");
    }

    #[test]
    fn a_floor_has_room_to_stand_on_it() {
        let made = make(Shape::Floor(4, 2), 1, "cobblestone", "cobblestone", true);
        assert_eq!((made.plan.size, made.sunk), (pos(2, 3, 4), 1));
        assert_eq!((name_at(&made.plan, pos(1, 0, 3)), name_at(&made.plan, pos(1, 2, 3))), ("cobblestone", "air"));
    }

    #[test]
    fn every_torch_has_a_wall_to_hang_on() {
        for (turn, glazed) in (0..4).flat_map(|t| [(t, false), (t, true)]) {
            let plan = make(Shape::Base, turn, "cobblestone", "oak_planks", glazed).plan;
            let torches: Vec<(Pos, u16)> = plan.cells().filter(|c| kind_of(c.1).name == "torch").collect();
            assert_eq!(torches.len(), 4);
            for (p, torch) in torches {
                let way = data().property(torch, "torch_facing_direction").and_then(|v| v.as_str()).expect("a side");
                let (x, z) =
                    [("west", (-1, 0)), ("east", (1, 0)), ("north", (0, -1)), ("south", (0, 1))].iter().find(|w| w.0 == way).expect("a side").1;
                let wall = name_at(&plan, pos(p.x + x, p.y, p.z + z));
                assert_eq!(wall, "cobblestone", "torch at {p:?}, turned {turn}, glazed {glazed}");
            }
        }
    }

    #[test]
    fn a_bunkhouse_has_room_for_fourteen_beds() {
        for turn in 0..4 {
            let plan = make(Shape::Bunkhouse, turn, "cobblestone", "oak_planks", false).plan;
            let beds: Vec<[Pos; 3]> = (0..99).map_while(|n| bed_in(Shape::Bunkhouse, turn, n)).collect();
            assert_eq!(beds.len(), 14);
            let mut cells: Vec<Pos> = beds.iter().flat_map(|b| [b[0], b[1]]).collect();
            // Nothing is said about them, so that nobody digs up a bed that's there.
            assert!(cells.iter().all(|&c| plan.at(c).is_none() && name_at(&plan, pos(c.x, 0, c.z)) == "oak_planks"));
            assert!(beds.iter().all(|b| name_at(&plan, b[2]) == "air"));
            cells.sort_unstable_by_key(|c| (c.x, c.z));
            cells.dedup();
            assert_eq!(cells.len(), 28);
            let house = make(Shape::Base, turn, "cobblestone", "oak_planks", false).plan;
            let [foot, head, stand] = bed_in(Shape::Base, turn, 0).unwrap();
            assert_eq!([name_at(&house, foot), name_at(&house, head), name_at(&house, stand)], ["bed", "bed", "air"]);
        }
    }

    #[test]
    fn a_chest_area_takes_more_chests() {
        for turn in 0..4 {
            let few = make(Shape::Stores(4), turn, "cobblestone", "cobblestone", false).plan;
            let count = |plan: &Blueprint| plan.cells().filter(|c| kind_of(c.1).name == "chest").count();
            assert_eq!((count(&few), count(&make(Shape::Stores(6), turn, "cobblestone", "cobblestone", false).plan)), (8, 12));
            assert_eq!((name_at(&few, pair_in(turn, 3)), few.at(pair_in(turn, 4))), ("chest", None));
        }
    }

    #[test]
    fn a_base_has_what_a_first_night_needs() {
        for turn in 0..4 {
            let made = make(Shape::Base, turn, "cobblestone", "oak_planks", true);
            let count = |name: &str| made.plan.cells().filter(|c| kind_of(c.1).name == name).count();
            assert_eq!(
                (count("chest"), count("furnace"), count("smoker"), count("crafting_table"), count("bed"), count("torch"), count("wooden_door")),
                (1, 1, 1, 1, 2, 4, 2)
            );
            assert_eq!(count("glass"), 5);
        }
        let dark = make(Shape::House, 0, "cobblestone", "oak_planks", false);
        assert!(dark.plan.cells().all(|c| !matches!(kind_of(c.1).name, "glass" | "chest")));
    }
}
