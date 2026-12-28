//! How to click so that a block comes out facing the way the plan has it. A block goes beyond the side of the one we
//! click, and which way it faces comes from that side, from whether we click its upper or lower half, and from the way
//! we look. Simple rules give the likely click, what came out is remembered, and a wrong one is broken and tried another
//! way. So there's no list of hundreds of blocks to keep.

use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::bot::hands::{REACH, beyond};
use crate::bot::walk::{distance, heading};
use crate::game::blueprint::CHOSEN;
use crate::game::data::data;
use crate::game::kind::kind_of;
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::proto::{Pos, Vec3, vec3};

/// Where on the side of a block to click, as parts of it: its middle first, then towards its edges.
const ACROSS: [f64; 3] = [0.5, 0.15, 0.85];
/// A click is only offered if we look this clearly one way, so the server can't see it the other way.
const SQUARELY: f64 = 40.0;

/// What a click is made of, as far as it decides how the block comes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Click {
    /// The side of the neighbour we click: 0 bottom, 1 top, 2 -z, 3 +z, 4 -x, 5 +x.
    pub face: u8,
    /// The upper half of a side.
    pub high: bool,
    /// The way we look: 0 south, 1 west, 2 north, 3 east.
    pub heading: u8,
    /// Looking down (1), up (-1) or neither, for the blocks that care.
    pub tilt: i8,
}

/// A click that can be made from where we are: on this block, at this point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub on: Pos,
    pub click: Click,
    pub point: Vec3,
}

impl Aim {
    /// The point, counted from the corner of the block we click.
    pub fn cursor(&self) -> Vec3 {
        vec3(self.point.x - f64::from(self.on.x), self.point.y - f64::from(self.on.y), self.point.z - f64::from(self.on.z))
    }
}

/// The click likely to give a block, as far as the rules say. What isn't said doesn't matter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hint {
    /// The sides that will do, one bit each. 0: any.
    pub faces: u8,
    pub high: Option<bool>,
    pub heading: Option<u8>,
    pub tilt: Option<i8>,
}

impl Hint {
    pub fn allows_face(&self, face: u8) -> bool {
        self.faces == 0 || self.faces & (1 << face) != 0
    }

    pub fn allows(&self, c: &Click) -> bool {
        self.allows_face(c.face)
            // The halves are those of a side. A top or bottom has none.
            && (c.face < 2 || self.high.is_none_or(|h| h == c.high))
            && self.heading.is_none_or(|h| h == c.heading)
            && self.tilt.is_none_or(|t| t == c.tilt)
    }
}

/// Where the compass names are in our numbering.
fn cardinal(name: &str) -> u8 {
    match name {
        "west" => 1,
        "north" => 2,
        "east" => 3,
        _ => 0,
    }
}

/// The number of a side, from the number or the name the game has for it.
fn side_of(value: &Value) -> Option<u8> {
    value.as_u64().map(|n| n as u8).or_else(|| ["down", "up", "north", "south", "west", "east"].iter().position(|s| value == s).map(|i| i as u8))
}

/// Blocks that are fixed to what we click, and face away from it.
fn faces_away_from_what_holds_it(name: &str) -> bool {
    name_is!(name, r"ladder|wall_sign|wall_banner|_button$|frame$|end_rod|lightning_rod|hanging_sign|amethyst|_head$|_skull$")
}

/// Blocks whose rules below have been tried out for every way round. Where those can't be kept, any other click only gives
/// one that faces the wrong way.
pub fn is_well_known(name: &str) -> bool {
    name_is!(name, r"^hopper$|chest$|_stairs$|repeater$|comparator$|^dropper$|^dispenser$|^observer$|piston$|furnace$|^lectern$|^grindstone$|^chiseled_bookshelf$")
}

/// Simple rules for the likely click.
pub fn hint(state: u16) -> Hint {
    const SIDES: u8 = 0b11_1100;
    let name = kind_of(state).name;
    let text = |property: &str| data().property(state, property).and_then(Value::as_str);
    let number = |property: &str| data().property(state, property).and_then(Value::as_u64);
    let mut hint = Hint::default();
    if number("upside_down_bit") == Some(1) || text("minecraft:vertical_half") == Some("top") {
        (hint.faces, hint.high) = (SIDES | 1, Some(true)); // under a block, or high up on a side
    } else if number("upside_down_bit") == Some(0) || text("minecraft:vertical_half") == Some("bottom") {
        (hint.faces, hint.high) = (SIDES | 2, Some(false));
    }
    match text("pillar_axis") {
        Some("x") => hint.faces = 0b11_0000,
        Some("y") => hint.faces = 0b00_0011,
        Some("z") => hint.faces = 0b00_1100,
        _ => {}
    }
    if let Some(d) = number("weirdo_direction") {
        hint.heading = [3, 1, 0, 2].get(d as usize).copied();
    }
    if let Some(way) = text("minecraft:cardinal_direction").map(cardinal) {
        // Doors name the way a quarter turn from everything else, gates and campfires the way we look, and the rest face us.
        hint.heading = Some(if name.ends_with("_door") {
            (way + 3) % 4
        } else if name.ends_with("fence_gate") || name.ends_with("campfire") {
            way
        } else {
            (way + 2) % 4
        });
    }
    if let Some(d) = number("direction").filter(|&d| d < 4) {
        let d = d as u8;
        hint.heading = Some(match name {
            _ if name.ends_with("trapdoor") => [1, 3, 2, 0][usize::from(d)],
            "bell" | "grindstone" | "chiseled_bookshelf" | "decorated_pot" => (d + 2) % 4, // they face us
            _ => d,
        });
    }
    if let Some(side) = data().property(state, "facing_direction").or_else(|| data().property(state, "minecraft:facing_direction")).and_then(side_of)
    {
        if faces_away_from_what_holds_it(name) {
            hint.faces = 1 << side;
        } else if name == "hopper" {
            hint.faces = 1 << (side ^ 1); // its spout goes into what we click
        } else {
            // It faces whoever puts it down, but an observer watches what they look at. Pistons do too, only their states
            // name the other side, except up and down.
            match if name == "observer" || name.ends_with("piston") && side > 1 { side ^ 1 } else { side } {
                0 => hint.tilt = Some(-1),
                1 => hint.tilt = Some(1),
                side => hint.heading = [0, 2, 3, 1].get(usize::from(side) - 2).copied(),
            }
        }
    }
    if name == "cactus" {
        hint.faces = 1 << 1; // it stands on sand, and nothing solid may be beside it
    }
    match text("torch_facing_direction") {
        Some("top") => hint.faces = 1 << 1,
        Some("west") => hint.faces = 1 << 5,
        Some("east") => hint.faces = 1 << 4,
        Some("north") => hint.faces = 1 << 3,
        Some("south") => hint.faces = 1 << 2,
        _ => {}
    }
    match number("hanging") {
        Some(1) => hint.faces = 1 << 0,
        Some(0) => hint.faces = 1 << 1,
        _ => {}
    }
    hint
}

/// The part of a name that says how a block is put down: what's learned from one stair holds for them all.
pub fn group(name: &'static str) -> &'static str {
    const GROUPS: [&str; 11] = ["comparator", "repeater", "_stairs", "_slab", "_log", "_wood", "trapdoor", "_door", "fence_gate", "torch", "_button"];
    GROUPS.iter().find(|&&end| name.ends_with(end)).copied().unwrap_or(name)
}

/// What came of the clicks we've made, so that the next one is right: the block, and how often in a row it came.
#[derive(Default)]
pub struct Lessons(FxHashMap<(&'static str, Click), (u16, u8)>);

impl Lessons {
    fn key(wanted: u16, mut click: Click) -> (&'static str, Click) {
        // Only those that face whoever puts them down care how we tilt our head.
        let cares = |p: &str| data().property(wanted, p).is_some();
        if !cares("facing_direction") && !cares("minecraft:facing_direction") {
            click.tilt = 0;
        }
        (group(kind_of(wanted).name), click)
    }

    /// A click meant for `wanted` gave `got`.
    pub fn learn(&mut self, wanted: u16, click: Click, got: u16) {
        if group(kind_of(got).name) == group(kind_of(wanted).name) {
            let lesson = self.0.entry(Lessons::key(wanted, click)).or_insert((got, 0));
            let same = data().agree(lesson.0, got, &CHOSEN);
            *lesson = (got, if same { lesson.1.saturating_add(1) } else { 1 });
        }
    }

    /// How promising a click is, the smaller the better: 0 it gave this before, 1 the rules say it will, 2 the rules
    /// say so but once it didn't, 3 nothing is known. None: it gives something else.
    pub fn rate(&self, wanted: u16, click: Click) -> Option<u8> {
        let ruled = hint(wanted).allows(&click);
        match self.0.get(&Lessons::key(wanted, click)) {
            Some(&(got, _)) if data().agree(got, wanted, &CHOSEN) => Some(0),
            // Once can be chance: the server may not have seen us turn our head yet.
            Some(&(_, times)) => (ruled && times < 2).then_some(2),
            None => Some(if ruled { 1 } else { 3 }),
        }
    }
}

/// The quarter of the compass that a way of looking is in, if it's clearly in one.
fn quadrant(yaw: f64) -> Option<u8> {
    let quarter = (yaw / 90.0).round();
    ((yaw - quarter * 90.0).abs() <= SQUARELY).then(|| (quarter as i32).rem_euclid(4) as u8)
}

/// Whether somebody with their eyes there would be in the way of a block in a cell.
pub fn is_in_the_way(eyes: Vec3, p: Pos) -> bool {
    let feet = eyes.y - EYE;
    let overlaps = |low: f64, high: f64, cell: i32| low < f64::from(cell) + 1.0 && high > f64::from(cell);
    overlaps(eyes.x - 0.3, eyes.x + 0.3, p.x) && overlaps(feet, feet + 1.8, p.y) && overlaps(eyes.z - 0.3, eyes.z + 0.3, p.z)
}

/// The ways to click a block into a cell from where the eyes are. `onto_itself`: what's there gets more of the same,
/// such as the second half of a slab.
pub fn aims(world: &World, eyes: Vec3, p: Pos, onto_itself: bool) -> Vec<Aim> {
    let mut found: Vec<Aim> = Vec::new();
    for face in 0..if onto_itself { 2 } else { 6u8 } {
        let on = if onto_itself { p } else { beyond(p, face ^ 1) };
        let Some(k) = world.at(on) else { continue };
        if !k.bulk || (!onto_itself && k.replaceable) {
            continue;
        }
        let shape = world.outline(on);
        let axis = [1, 1, 2, 2, 0, 0][usize::from(face)];
        let is_high_side = face & 1 == 1;
        let corner = [f64::from(on.x), f64::from(on.y), f64::from(on.z)];
        let plane = corner[axis] + shape[if is_high_side { axis + 3 } else { axis }];
        let eye = [eyes.x, eyes.y, eyes.z];
        if !(if is_high_side { eye[axis] > plane } else { eye[axis] < plane }) {
            continue; // that side looks away from us
        }
        let along = |i: usize, t: f64| corner[i] + shape[i] + (shape[i + 3] - shape[i]) * t;
        let points: Vec<(bool, [f64; 3])> = if axis == 1 {
            let spots = ACROSS.iter().flat_map(|&u| ACROSS.iter().map(move |&v| (u, v)));
            spots.map(|(u, v)| (false, [along(0, u), plane, along(2, v)])).collect()
        } else {
            let other = 2 - axis;
            let halves = [(false, 0.25), (true, 0.75)].into_iter().filter(|h| shape[1] < h.1 && h.1 < shape[4]);
            let point = move |high: bool, up: f64, u: f64| {
                let mut at = [0.0; 3];
                (at[axis], at[1], at[other]) = (plane, corner[1] + up, along(other, u));
                (high, at)
            };
            halves.flat_map(|(high, up)| ACROSS.iter().map(move |&u| point(high, up, u))).collect()
        };
        for (high, at) in points {
            let point = vec3(at[0], at[1], at[2]);
            if distance(eyes, point) > REACH - 0.3 || !world.sees(eyes, on, point) {
                continue;
            }
            let (dx, dy, dz) = (point.x - eyes.x, point.y - eyes.y, point.z - eyes.z);
            let Some(way) = quadrant(heading(dx, dz)) else { continue };
            let pitch = -dy.atan2(dx.hypot(dz)).to_degrees();
            let tilt = if pitch > 45.0 {
                1
            } else if pitch < -45.0 {
                -1
            } else {
                0
            };
            let click = Click { face, high, heading: way, tilt };
            if !found.iter().any(|a| a.click == click) {
                found.push(Aim { on, click, point });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    fn state(name: &str, properties: &[(&str, &str)]) -> u16 {
        let wanted: Vec<(String, String)> = properties.iter().map(|p| (p.0.into(), p.1.into())).collect();
        data().state_with(name, &wanted).expect("a block")
    }

    /// A floor of stone with its top at 64, and these blocks about.
    fn world(blocks: &[(Pos, &str)]) -> World {
        let mut w = World::new(0, true);
        for (x, z) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            w.add_empty(x, z);
        }
        for (x, z) in (-6..=6).flat_map(|x| (-6..=6).map(move |z| (x, z))) {
            w.set_named(pos(x, 63, z), "stone");
        }
        blocks.iter().for_each(|&(p, name)| w.set_named(p, name));
        w
    }

    #[test]
    fn the_rules_know_the_usual_blocks() {
        let log = hint(state("oak_log", &[("pillar_axis", "x")]));
        assert!(log.allows_face(4) && log.allows_face(5) && !log.allows_face(1));
        let stairs = |down: &str, way: &str| hint(state("oak_stairs", &[("upside_down_bit", down), ("weirdo_direction", way)]));
        assert_eq!((stairs("0", "0").heading, stairs("0", "0").high), (Some(3), Some(false)), "rising to the east");
        assert_eq!((stairs("1", "3").heading, stairs("1", "3").high), (Some(2), Some(true)));
        assert!(!stairs("1", "3").allows_face(1) && stairs("1", "3").allows_face(0));
        let furnace = hint(state("furnace", &[("minecraft:cardinal_direction", "south")]));
        assert_eq!(furnace.heading, Some(2), "we look north to set down what faces south");
        let ladder = hint(state("ladder", &[("facing_direction", "4")]));
        assert_eq!(ladder.faces, 1 << 4);
        let torch = hint(state("torch", &[("torch_facing_direction", "west")]));
        assert_eq!(torch.faces, 1 << 5, "on the block to the west, so on its east side");
        let dispenser = hint(state("dispenser", &[("facing_direction", "1")]));
        assert_eq!(dispenser.tilt, Some(1), "facing up: we look down on it");
        let observer = |side: &str| hint(state("observer", &[("minecraft:facing_direction", side)]));
        assert_eq!(["south", "west", "north", "east"].map(|s| observer(s).heading), [0, 1, 2, 3].map(Some), "it watches what we look at");
        let bell = hint(state("bell", &[("direction", "3"), ("attachment", "standing")]));
        assert_eq!((bell.heading, hint(state("campfire", &[("minecraft:cardinal_direction", "east")])).heading), (Some(1), Some(3)));
        let piston = |side: &str| hint(state("sticky_piston", &[("facing_direction", side)]));
        assert_eq!((["3", "4", "2", "5"].map(|s| piston(s).heading), piston("1").tilt), ([0, 1, 2, 3].map(Some), Some(1)));
        assert_eq!(["down", "up"].map(|s| observer(s).tilt), [Some(1), Some(-1)]);
        // As a 1.26 server has it: looking south gives 3, west 0, north 2, east 1.
        let trapdoor = |way: &str| hint(state("trapdoor", &[("direction", way)])).heading;
        assert_eq!(["0", "1", "2", "3"].map(trapdoor), [Some(1), Some(3), Some(2), Some(0)]);
        assert_eq!(hint(state("cobblestone", &[])), Hint::default());
        let cactus = hint(state("cactus", &[]));
        assert!(cactus.allows_face(1) && (2..6).all(|side| !cactus.allows_face(side)), "only on top of what's below");
    }

    #[test]
    fn a_lesson_beats_the_rules() {
        let wanted = state("oak_stairs", &[("upside_down_bit", "0"), ("weirdo_direction", "2")]);
        let other = state("oak_stairs", &[("upside_down_bit", "0"), ("weirdo_direction", "1")]);
        let click = |heading| Click { face: 1, high: false, heading, tilt: 0 };
        let mut lessons = Lessons::default();
        assert_eq!((lessons.rate(wanted, click(0)), lessons.rate(wanted, click(2))), (Some(1), Some(3)));
        lessons.learn(wanted, click(0), other);
        assert_eq!(lessons.rate(wanted, click(0)), Some(2), "it should have risen south, and didn't this once");
        lessons.learn(wanted, click(0), other);
        assert_eq!(lessons.rate(wanted, click(0)), None, "it gives stairs that rise another way");
        // What one kind of stairs taught holds for the others, whatever we tilted.
        lessons.learn(state("spruce_stairs", &[]), click(2), state("spruce_stairs", &[("weirdo_direction", "2")]));
        assert_eq!(lessons.rate(wanted, Click { tilt: 1, ..click(2) }), Some(0));
    }

    #[test]
    fn clicks_what_is_in_view_from_outside_the_cell() {
        let p = pos(2, 64, 0);
        let eyes = vec3(0.5, 64.0 + EYE, 0.5);
        let found = aims(&world(&[]), eyes, p, false);
        let floor = found.iter().find(|a| a.click.face == 1).expect("the floor under the cell");
        assert_eq!((floor.on, floor.click.heading), (pos(2, 63, 0), 3), "we look east");
        assert_eq!(floor.cursor().y, 1.0);
        // With a block beyond, its near side can be clicked too, above or below the middle.
        let found = aims(&world(&[(pos(3, 64, 0), "stone")]), eyes, p, false);
        let sides: Vec<bool> = found.iter().filter(|a| a.click.face == 4).map(|a| a.click.high).collect();
        assert_eq!(sides, [false, true]);
        // Behind a wall nothing of it can be seen.
        let wall = [(pos(1, 64, 0), "stone"), (pos(1, 65, 0), "stone"), (pos(1, 64, 1), "stone"), (pos(1, 64, -1), "stone")];
        assert!(aims(&world(&wall), eyes, p, false).iter().all(|a| a.click.face != 1));
        assert!(is_in_the_way(eyes, pos(0, 64, 0)) && is_in_the_way(eyes, pos(0, 65, 0)) && !is_in_the_way(eyes, p));
    }

    #[test]
    fn a_second_slab_goes_onto_the_first() {
        let p = pos(2, 64, 0);
        let eyes = vec3(0.5, 64.0 + EYE, 0.5);
        let found = aims(&world(&[(p, "oak_slab")]), eyes, p, true);
        assert!(found.iter().all(|a| a.on == p) && found.iter().any(|a| a.click.face == 1 && a.cursor().y == 0.5));
    }
}
