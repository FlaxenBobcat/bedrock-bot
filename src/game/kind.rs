//! What each block means to someone walking: can we stand on it, pass through it, climb it, open it, dig it or put
//! something in its place? Worked out once, for every state of every block.

use std::sync::LazyLock;

use super::data::{Block, Box6, data};
use crate::proto::{Pos, pos};

const FULL: &[Box6] = &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Half {
    Door,
    Gate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Z,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Facing {
    South,
    West,
    North,
    East,
}

pub struct Kind {
    pub state: u16,
    pub name: &'static str,
    /// The block itself, for its hardness, drops and tools.
    pub block: &'static Block,
    /// The game counts it as something solid.
    pub bulk: bool,
    pub water: bool,
    /// Water or lava that isn't running: a bucket takes it.
    pub source: bool,
    pub danger: bool,
    pub lava: bool,
    pub climb: bool,
    /// The scaffolding block: we climb it from the inside, and stand on top of it.
    pub frame: bool,
    /// Nothing in the way of a body.
    pub open: bool,
    /// A floor for the cell above it.
    pub solid: bool,
    /// How far up its cell it starts: half a block for an upper slab.
    pub under: f64,
    /// The height of a thin floor inside its own cell, such as a carpet or a bottom slab. 0: there is none.
    pub low: f64,
    pub leaves: bool,
    /// Something can stand on all of it, level with the next block.
    pub full: bool,
    pub door: Option<Half>,
    /// The upper half of a door.
    pub upper: bool,
    pub is_open: bool,
    /// You walk through a door or gate along this axis.
    pub axis: Axis,
    facing: Option<Facing>,
    hinge_other: bool,
    /// Whether a hand opens it.
    pub opens: bool,
    /// Only natural blocks are ever dug through, so nobody's house gets a tunnel in it.
    pub natural: bool,
    pub falling: bool,
    /// A sign that somebody built something here. When only walking (not on a job), nothing touching one is dug.
    pub built: bool,
    /// Natural too, but more often part of a building than in the way.
    pub maybe_built: bool,
    /// Gives way when a block is placed in it.
    pub replaceable: bool,
    pub web: bool,
    /// A bubble column that pulls down, as over magma. Nobody gets up one.
    pub drags: bool,
}

impl Kind {
    /// Water that's worth swimming into.
    pub fn swims(&self) -> bool {
        self.water && !self.drags
    }
}

static KINDS: LazyLock<Vec<Kind>> = LazyLock::new(|| {
    let d = data();
    let names: Vec<Names> = d.blocks.iter().map(|b| Names::of(&b.name)).collect();
    (0..d.states.len() as u16).map(|state| learn(state, &names[usize::from(d.states[usize::from(state)].block)])).collect()
});

pub fn kind_of(state: u16) -> &'static Kind {
    &KINDS[usize::from(state)]
}

/// What we'll use to bridge and pillar: common, cheap, and it stays where it's put.
pub fn is_filler(name: &str) -> bool {
    name_is!(
        name,
        r"^(dirt|cobblestone|cobbled_deepslate|stone|deepslate|netherrack|andesite|diorite|granite|tuff|blackstone|basalt|sandstone|red_sandstone|coarse_dirt|rooted_dirt|end_stone|hardened_clay|\w+_terracotta|mossy_cobblestone|calcite)$"
    )
}

/// What we put down to get somewhere, and pick up again.
pub fn is_prop(name: &str) -> bool {
    is_filler(name) || name == "scaffolding"
}

pub fn is_natural(name: &str) -> bool {
    name_is!(
        name,
        r"^(stone|cobblestone|mossy_cobblestone|deepslate|cobbled_deepslate|tuff|granite|diorite|andesite|calcite|dripstone_block|pointed_dripstone|smooth_basalt|basalt|blackstone|netherrack|dirt|coarse_dirt|rooted_dirt|grass_block|podzol|mycelium|mud|clay|gravel|sand|red_sand|sandstone|red_sandstone|snow|snow_layer|moss_block|moss_carpet|hardened_clay|(\w+_)?terracotta|(deepslate_)?\w+_ore|\w+_log|\w+_leaves|azalea_leaves_flowered|mangrove_roots|amethyst_block|raw_\w+_block|end_stone|soul_sand|soul_soil|cobweb|web|bee_nest|vine|cave_vines\w*)$"
    )
}

pub fn is_falling(name: &str) -> bool {
    name_is!(name, r"sand$|^gravel$|concrete_powder|^suspicious_")
}

pub fn is_danger(name: &str) -> bool {
    name_is!(name, r"lava|fire|magma|cactus|sweet_berry|powder_snow|campfire|wither_rose")
}

pub fn is_water(name: &str) -> bool {
    name_is!(name, r"^(flowing_)?water$|bubble_column|kelp|seagrass")
}

/// What the name alone says.
struct Names {
    water: bool,
    danger: bool,
    climb: bool,
    half: Option<Half>,
    stairs: bool,
    /// Too tall to step or jump onto.
    tall: bool,
    web: bool,
    natural: bool,
    falling: bool,
    built: bool,
    maybe_built: bool,
    replaceable: bool,
}

impl Names {
    fn of(name: &str) -> Names {
        Names {
            water: is_water(name),
            danger: is_danger(name),
            climb: name_is!(name, r"^(ladder|vine|cave_vines\w*|twisting_vines|weeping_vines|scaffolding)$"),
            half: if name.ends_with("_door") {
                Some(Half::Door)
            } else if name.ends_with("fence_gate") {
                Some(Half::Gate)
            } else {
                None
            },
            stairs: name.ends_with("stairs"),
            tall: name_is!(name, r"fence|wall$|_wall_|border_block"),
            web: matches!(name, "web" | "cobweb"),
            natural: is_natural(name),
            falling: is_falling(name),
            built: name_is!(
                name,
                r"planks|door|glass|brick|chest|barrel|torch|lantern|fence|gate|stairs|slab|table|furnace|smoker|bed$|wool|concrete$|carpet$|ladder|sign|rail|lever|button|polished|smooth_stone|smooth_quartz|chiseled|cut_|stripped|bookshelf|anvil|hopper|farmland|wheat|carrots|potatoes|beetroot|iron_block|gold_block|diamond_block|cobblestone_wall"
            ) && !matches!(name, "moss_carpet" | "pale_moss_carpet"),
            maybe_built: name_is!(name, r"^(mossy_)?cobblestone$|_log$"),
            replaceable: name_is!(
                name,
                r"^(air|cave_air|void_air|short_grass|tall_grass|tallgrass|fern|large_fern|short_dry_grass|tall_dry_grass|deadbush|leaf_litter|vine|snow_layer|double_plant|water|flowing_water|seagrass)$"
            ),
        }
    }
}

fn learn(state: u16, n: &Names) -> Kind {
    let d = data();
    let block = d.block_at(state);
    let name = block.name.as_str();
    let on = |property: &str| d.property(state, property).is_some_and(|v| v.as_i64() == Some(1) || v.as_bool() == Some(true));
    let way = match d.property(state, "minecraft:cardinal_direction").and_then(|v| v.as_str()) {
        Some("south") => Some(Facing::South),
        Some("west") => Some(Facing::West),
        Some("north") => Some(Facing::North),
        Some("east") => Some(Facing::East),
        _ => None,
    };
    // Doors name the way they face a quarter turn from everything else (measured on the server: an open door "east"
    // with its hinge at 0 stands at the west edge).
    let facing = if n.half == Some(Half::Door) { way.map(|w| turn(turn(turn(w)))) } else { way };
    let boxes = match d.shape(state) {
        _ if n.half.is_some() || n.climb || n.water => &[],
        [] if block.solid => FULL,
        shape => shape,
    };
    let top = boxes.iter().map(|b| b[4]).fold(0.0, f64::max);
    let under = if boxes.is_empty() { 0.0 } else { boxes.iter().map(|b| b[1]).fold(f64::INFINITY, f64::min) };
    // Whether it's broad enough to stand on.
    let wide = boxes.iter().any(|b| b[0] <= 0.1 && b[2] <= 0.1 && b[3] >= 0.9 && b[5] >= 0.9);
    let stairs = n.stairs && boxes.len() > 1;
    let drags = name == "bubble_column" && on("drag_down");
    let tall = n.tall || top > 1.0;
    let floor = !n.danger && !tall && n.half.is_none();
    Kind {
        state,
        name,
        block,
        bulk: block.solid,
        water: n.water,
        source: matches!(name, "water" | "lava" | "flowing_water" | "flowing_lava")
            && d.property(state, "liquid_depth").and_then(|v| v.as_i64()) == Some(0),
        danger: n.danger,
        lava: name.contains("lava"),
        climb: n.climb,
        frame: name == "scaffolding",
        open: !n.water && !n.danger && !n.web && n.half.is_none() && boxes.is_empty(),
        solid: floor && !n.climb && (wide || stairs) && top > 0.8,
        under,
        low: if floor && wide && !stairs && top > 0.0 && top <= 0.5625 { top } else { 0.0 },
        leaves: name.contains("leaves"),
        full: wide && top == 1.0,
        door: n.half,
        upper: on("upper_block_bit"),
        is_open: on("open_bit"),
        axis: if matches!(facing, Some(Facing::East | Facing::West)) { Axis::X } else { Axis::Z },
        facing,
        hinge_other: on("door_hinge_bit"),
        opens: n.half.is_some() && !name.starts_with("iron"),
        natural: n.natural,
        falling: n.falling,
        built: n.built,
        maybe_built: n.maybe_built,
        replaceable: n.replaceable,
        web: n.web,
        drags,
    }
}

const PLATE: f64 = 0.1825;

fn side(f: Facing) -> Box6 {
    match f {
        Facing::South => [0.0, 0.0, 0.0, 1.0, 1.0, PLATE],
        Facing::North => [0.0, 0.0, 1.0 - PLATE, 1.0, 1.0, 1.0],
        Facing::East => [0.0, 0.0, 0.0, PLATE, 1.0, 1.0],
        Facing::West => [1.0 - PLATE, 0.0, 0.0, 1.0, 1.0, 1.0],
    }
}

/// A quarter turn to the right.
fn turn(f: Facing) -> Facing {
    match f {
        Facing::South => Facing::West,
        Facing::West => Facing::North,
        Facing::North => Facing::East,
        Facing::East => Facing::South,
    }
}

/// Hands over the solid boxes of a block at a place. Doors need their other half: the lower one knows which way it
/// faces and whether it's open, the upper one the hinge.
pub fn boxes_at(get: impl Fn(Pos) -> Option<&'static Kind>, k: &'static Kind, at: Pos, mut each: impl FnMut(&Box6)) {
    match k.door {
        Some(Half::Door) => {
            let lower = if k.upper { get(pos(at.x, at.y - 1, at.z)) } else { Some(k) };
            let upper = if k.upper { Some(k) } else { get(pos(at.x, at.y + 1, at.z)) };
            let Some((lower, facing)) = lower.filter(|l| l.door.is_some()).and_then(|l| Some((l, l.facing?))) else {
                return each(&FULL[0]);
            };
            if !lower.is_open {
                return each(&side(facing));
            }
            let mut way = turn(facing);
            if upper.is_some_and(|u| u.hinge_other) {
                way = turn(turn(way));
            }
            each(&side(way));
        }
        Some(Half::Gate) if k.is_open => {}
        _ if k.water => {}
        _ => match data().shape(k.state) {
            [] if k.door.is_some() => {
                each(&if k.axis == Axis::Z { [0.0, 0.0, 0.375, 1.0, 1.5, 0.625] } else { [0.375, 0.0, 0.0, 0.625, 1.5, 1.0] });
            }
            [] if k.bulk => each(&FULL[0]),
            shape => shape.iter().for_each(each),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_takes_only_water_and_lava_that_is_not_running() {
        for name in ["water", "lava", "flowing_water", "flowing_lava"] {
            let states = (0..data().states.len() as u16).filter(|&s| data().block_at(s).name == name);
            assert_eq!(states.filter(|&s| kind_of(s).source).count(), 1, "{name}");
        }
        assert!(!kind_of(data().block("seagrass").unwrap().state).source);
    }
}
