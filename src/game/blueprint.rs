//! The plan of a building: which block goes where. Read from the files that other programs save buildings in:
//! `.schem`, `.schematic` and `.litematic` of the Java edition, and `.mcstructure`.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::{LazyLock, OnceLock};

use flate2::read::GzDecoder;
use rustc_hash::FxHashMap;
use serde::Deserialize;

use super::cuboid::Cuboid;
use super::data::data;
use super::kind::kind_of;
use crate::proto::buf::{Broken, Reader};
use crate::proto::nbt::{self, Form, Tag};
use crate::proto::{Pos, pos};

static PACKED: &[u8] = include_bytes!("../../assets/data/java.json.gz");

/// The longest side of a plan, how high it may go, and the most cells in all, which take two bytes each.
const LONGEST: i64 = 2048;
const HIGHEST: i64 = 512;
const MOST_CELLS: i64 = 200_000_000;
/// The most that a packed file may grow to.
const MOST_BYTES: u64 = 512 << 20;
/// A cell the plan says nothing about.
const NOTHING: u16 = u16::MAX;

/// The properties that somebody chose when building. The server sees to the others, such as how a fence connects.
pub const CHOSEN: [&str; 17] = [
    "pillar_axis",
    "facing_direction",
    "minecraft:facing_direction",
    "minecraft:cardinal_direction",
    "weirdo_direction",
    "direction",
    "upside_down_bit",
    "minecraft:vertical_half",
    "torch_facing_direction",
    "ground_sign_direction",
    "minecraft:block_face",
    "lever_direction",
    "attachment",
    "orientation",
    "hanging",
    "head_piece_bit",
    "upper_block_bit",
];

/// A block of the Java edition: its properties with their values, and our state for every combination, or one for all.
type JavaBlock = (Vec<(String, Vec<String>)>, Vec<u16>);

#[derive(Deserialize)]
struct Java {
    blocks: FxHashMap<String, JavaBlock>,
    /// By the numbers that blocks had in old files.
    old: Vec<(u16, u16)>,
}

static JAVA: LazyLock<Java> = LazyLock::new(|| {
    let mut text = Vec::new();
    GzDecoder::new(PACKED).read_to_end(&mut text).expect("the table inside the program is whole");
    serde_json::from_slice(&text).expect("the table inside the program is valid")
});

/// Our state for "minecraft:oak_stairs" with these properties.
fn from_java<'a>(name: &str, property: impl Fn(&str) -> Option<&'a str>) -> Option<u16> {
    let (properties, states) = JAVA.blocks.get(name.strip_prefix("minecraft:").unwrap_or(name))?;
    if let [only] = states[..] {
        return Some(only);
    }
    let place = |i: usize, (key, values): &(String, Vec<String>)| {
        let at = property(key).and_then(|v| values.iter().position(|w| w == v)).unwrap_or(0);
        i * values.len() + at
    };
    states.get(properties.iter().fold(0, place)).copied()
}

/// The same for "minecraft:oak_stairs[facing=north,half=top]".
fn from_java_text(text: &str) -> Option<u16> {
    let (name, list) = text.trim_end_matches(']').split_once('[').unwrap_or((text, ""));
    let properties: Vec<(&str, &str)> = list.split(',').filter_map(|p| p.split_once('=')).collect();
    from_java(name, |key| properties.iter().find(|p| p.0 == key).map(|p| p.1))
}

/// Whether a block is as the plan has it, so far as that's up to whoever builds it.
pub fn is_as_planned(wanted: u16, found: u16) -> bool {
    if wanted == found {
        return true;
    }
    let (a, b) = (kind_of(wanted).name, kind_of(found).name);
    // Grass grows over earth by itself, and dies under a roof.
    if item_for(wanted).is_some_and(|i| i.0 == "dirt") {
        return matches!(b, "dirt" | "grass_block" | "podzol" | "mycelium" | "farmland" | "grass_path") || a == b;
    }
    lasting_name(a) == lasting_name(b) && data().agree(wanted, found, &CHOSEN)
}

/// A furnace is the same block whether it's lit or not, only with another name.
fn lasting_name(name: &str) -> &str {
    let name = name.strip_prefix("lit_").unwrap_or(name);
    let name = name.strip_prefix("unpowered_").or_else(|| name.strip_prefix("powered_")).unwrap_or(name);
    name.strip_prefix("flowing_").unwrap_or(name)
}

/// The item that a block is made with, and how many it takes. None: it comes with another block, or nobody can place it.
pub fn item_for(state: u16) -> Option<(&'static str, u32)> {
    let k = kind_of(state);
    let is = |property: &str| data().property(state, property).and_then(serde_json::Value::as_i64) == Some(1);
    if k.name == "air" || is("upper_block_bit") || is("head_piece_bit") {
        return None;
    }
    let more = |property: &str| data().property(state, property).and_then(serde_json::Value::as_u64).unwrap_or(0) as u32 + 1;
    let name = match k.name {
        "grass_block" | "podzol" | "mycelium" | "farmland" | "grass_path" | "dirt_with_roots" => "dirt",
        "reeds" => "sugar_cane",
        "redstone_wire" => "redstone",
        "trip_wire" => "string",
        "wheat" => "wheat_seeds",
        "beetroot" => "beetroot_seeds",
        "carrots" => "carrot",
        "potatoes" => "potato",
        "melon_stem" => "melon_seeds",
        "pumpkin_stem" => "pumpkin_seeds",
        "cocoa" => "cocoa_beans",
        "sweet_berry_bush" => "sweet_berries",
        "cave_vines" | "cave_vines_body_with_berries" | "cave_vines_head_with_berries" => "glow_berries",
        "standing_sign" | "wall_sign" => "oak_sign",
        "darkoak_standing_sign" | "darkoak_wall_sign" => "dark_oak_sign",
        "standing_banner" | "wall_banner" => "banner",
        "snow_layer" => return Some(("snow_layer", more("height"))),
        "sea_pickle" => return Some(("sea_pickle", more("cluster_count"))),
        "water"
        | "flowing_water"
        | "lava"
        | "flowing_lava"
        | "bubble_column"
        | "fire"
        | "soul_fire"
        | "portal"
        | "end_portal"
        | "end_gateway"
        | "piston_arm_collision"
        | "sticky_piston_arm_collision"
        | "moving_block"
        | "barrier"
        | "structure_void"
        | "light_block"
        | "frosted_ice" => {
            return None;
        }
        name if name.ends_with("_candle") || name == "candle" => return Some((name, more("candles"))),
        name => {
            let single = |end: &str, new: &str| name.strip_suffix(end).and_then(|start| data().item(&format!("{start}{new}")));
            if let Some(slab) = single("_double_slab", "_slab") {
                return Some((slab.name.as_str(), 2));
            }
            if let Some(sign) = single("_standing_sign", "_sign").or_else(|| single("_wall_sign", "_sign")) {
                return Some((sign.name.as_str(), 1));
            }
            lasting_name(name)
        }
    };
    data().item(name).map(|i| (i.name.as_str(), 1))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blueprint {
    pub size: Pos,
    /// A state for each cell, by y, z and x, or `NOTHING`: whatever is there may stay.
    cells: Vec<u16>,
    /// How many cells there are of each state, once that's been asked for.
    tally: OnceLock<BTreeMap<u16, u32>>,
    /// What we can't make sense of, and how many of each.
    pub unknown: BTreeMap<String, u32>,
}

impl Blueprint {
    pub fn new(size: Pos) -> Blueprint {
        let cells = vec![NOTHING; size.x as usize * size.y as usize * size.z as usize];
        Blueprint { size, cells, tally: OnceLock::new(), unknown: BTreeMap::new() }
    }

    fn sized(x: i64, y: i64, z: i64) -> Result<Blueprint, String> {
        if [x, y, z].iter().any(|&n| n < 1) {
            return Err("the plan is empty".into());
        }
        if [x, y, z].iter().any(|&n| n > LONGEST) || y > HIGHEST || x * y * z > MOST_CELLS {
            return Err(format!(
                "the plan is too big: {x} x {y} x {z}. I can take {LONGEST} blocks long and wide and {HIGHEST} high, and {} million blocks of space in all",
                MOST_CELLS / 1_000_000
            ));
        }
        Ok(Blueprint::new(pos(x as i32, y as i32, z as i32)))
    }

    fn place(&self, p: Pos) -> Option<usize> {
        let is_in = (0..self.size.x).contains(&p.x) && (0..self.size.y).contains(&p.y) && (0..self.size.z).contains(&p.z);
        is_in.then(|| ((p.y * self.size.z + p.z) * self.size.x + p.x) as usize)
    }

    pub fn at(&self, p: Pos) -> Option<u16> {
        Some(self.cells[self.place(p)?]).filter(|&s| s != NOTHING)
    }

    pub fn set(&mut self, p: Pos, state: u16) {
        if let Some(i) = self.place(p) {
            self.cells[i] = state;
            self.tally.take();
        }
    }

    /// Leaves whatever is in a cell.
    pub fn unset(&mut self, p: Pos) {
        if let Some(i) = self.place(p) {
            self.cells[i] = NOTHING;
            self.tally.take();
        }
    }

    /// Every cell that has something to say, from the bottom up.
    pub fn cells(&self) -> impl Iterator<Item = (Pos, u16)> {
        let (x, z) = (self.size.x as usize, self.size.z as usize);
        let known = self.cells.iter().enumerate().filter(|c| *c.1 != NOTHING);
        known.map(move |(i, &s)| (pos((i % x) as i32, (i / x / z) as i32, (i / x % z) as i32), s))
    }

    /// The same, of the cells in a box of the plan.
    pub fn cells_in(&self, area: Cuboid) -> impl Iterator<Item = (Pos, u16)> {
        area.cells().filter_map(|p| Some((p, self.at(p)?)))
    }

    /// How many blocks there are to put down.
    pub fn count(&self) -> usize {
        self.tally().iter().filter(|t| kind_of(*t.0).name != "air").map(|t| *t.1 as usize).sum()
    }

    /// How many cells there are of each state. Counted once: a big plan has millions.
    pub fn tally(&self) -> &BTreeMap<u16, u32> {
        self.tally.get_or_init(|| {
            let mut counts = vec![0; usize::from(NOTHING) + 1];
            self.cells.iter().for_each(|&s| counts[usize::from(s)] += 1);
            (0..NOTHING).zip(counts).filter(|c| c.1 > 0).collect()
        })
    }

    /// Without the empty space around it.
    fn trimmed(mut self) -> Result<Blueprint, String> {
        let mut built = self.cells().filter(|c| kind_of(c.1).name != "air").map(|c| c.0);
        let first = built.next().ok_or("the plan is empty")?;
        let (min, max) =
            built.fold((first, first), |(a, b), p| (pos(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), pos(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z))));
        let size = pos(max.x - min.x + 1, max.y - min.y + 1, max.z - min.z + 1);
        if size == self.size {
            return Ok(self);
        }
        // Moved up within the list, row by row, as a second one might not fit in memory.
        let (wide, mut end) = (size.x as usize, 0);
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let row = self.place(pos(min.x, y, z)).expect("it lies within the plan");
                self.cells.copy_within(row..row + wide, end);
                end += wide;
            }
        }
        self.cells.truncate(end);
        self.cells.shrink_to_fit();
        self.tally.take();
        self.size = size;
        Ok(self)
    }

    /// Reads a file of any of the kinds we know.
    pub fn read(bytes: &[u8]) -> Result<Blueprint, String> {
        let is_packed = bytes.starts_with(&[0x1f, 0x8b]);
        let mut open = Vec::new();
        if is_packed {
            GzDecoder::new(bytes).take(MOST_BYTES).read_to_end(&mut open).map_err(|_| "the file is damaged")?;
        }
        let bytes = if is_packed { &open[..] } else { bytes };
        let mut is_too_full = false;
        // Only the files of the Java edition are packed, as a rule.
        for form in if is_packed { [Form::Big, Form::Fixed] } else { [Form::Fixed, Form::Big] } {
            let tree = match nbt::read(&mut Reader::new(bytes), form) {
                Ok(tree) => tree,
                Err(Broken(why)) => {
                    is_too_full |= why == "a tree holds too much";
                    continue;
                }
            };
            let read = if tree.get("structure").is_some() {
                from_structure(&tree)
            } else if tree.get("Regions").is_some() {
                from_litematic(&tree)
            } else if let Some(blocks) = tree.get("Schematic").unwrap_or(&tree).get("Blocks") {
                match blocks {
                    Tag::Bytes(_) => from_numbers(&tree),
                    _ => from_schem(tree.get("Schematic").unwrap_or(&tree), blocks, "Data"),
                }
            } else if tree.get("BlockData").is_some() {
                from_schem(&tree, &tree, "BlockData")
            } else {
                continue;
            };
            drop(tree);
            return read?.trimmed();
        }
        if is_too_full {
            return Err("it holds too much besides blocks, such as what's in its chests. Save it again without that".into());
        }
        Err("it isn't a building I can read. I know .schem, .schematic, .litematic and .mcstructure files".into())
    }

    /// Notes what a cell is, or that we don't know it.
    fn learn(&mut self, p: Pos, state: Option<u16>, name: impl Fn() -> String) {
        match state {
            Some(state) => self.set(p, state),
            None => *self.unknown.entry(name()).or_default() += 1,
        }
    }
}

const BROKEN: &str = "the file is damaged";

fn number(tree: &Tag, name: &str) -> Result<i64, String> {
    tree.get(name).and_then(Tag::int).ok_or_else(|| BROKEN.into())
}

/// The sides of a Java plan. They count as whole numbers up to 65,535.
fn sides(tree: &Tag) -> Result<Blueprint, String> {
    let side = |name| Ok::<i64, String>(number(tree, name)? & 0xffff);
    Blueprint::sized(side("Width")?, side("Height")?, side("Length")?)
}

fn bytes<'a>(tree: &'a Tag, name: &str) -> Result<&'a [u8], String> {
    match tree.get(name) {
        Some(Tag::Bytes(b)) => Ok(b),
        _ => Err(BROKEN.into()),
    }
}

/// `.schem`: a list of names, and for each cell a number in it.
fn from_schem(plan: &Tag, blocks: &Tag, cells: &str) -> Result<Blueprint, String> {
    let mut new = sides(plan)?;
    let Some(Tag::Compound(palette)) = blocks.get("Palette") else { return Err(BROKEN.into()) };
    let names: FxHashMap<u32, (&str, Option<u16>)> =
        palette.iter().filter_map(|(name, i)| Some((u32::try_from(i.int()?).ok()?, (name.as_str(), from_java_text(name))))).collect();
    let mut r = Reader::new(bytes(blocks, cells)?);
    for (y, z, x) in in_layers(new.size) {
        let &(name, state) = names.get(&r.varint().map_err(|_| BROKEN)?).ok_or(BROKEN)?;
        new.learn(pos(x, y, z), state, || name.into());
    }
    Ok(new)
}

fn in_layers(size: Pos) -> impl Iterator<Item = (i32, i32, i32)> {
    (0..size.y).flat_map(move |y| (0..size.z).flat_map(move |z| (0..size.x).map(move |x| (y, z, x))))
}

/// `.schematic`: blocks by number, as they were before 2018.
fn from_numbers(plan: &Tag) -> Result<Blueprint, String> {
    let mut new = sides(plan)?;
    let old: FxHashMap<u16, u16> = JAVA.old.iter().copied().collect();
    let (blocks, details) = (bytes(plan, "Blocks")?, bytes(plan, "Data")?);
    let high = bytes(plan, "AddBlocks").unwrap_or_default();
    for (i, (y, z, x)) in in_layers(new.size).enumerate() {
        let (&low, &detail) = (blocks.get(i).ok_or(BROKEN)?, details.get(i).ok_or(BROKEN)?);
        let more = high.get(i / 2).map_or(0, |b| if i % 2 == 0 { b & 15 } else { b >> 4 });
        let id = u16::from(more) << 8 | u16::from(low);
        let state = old.get(&(id * 16 + u16::from(detail & 15))).or_else(|| old.get(&(id * 16))).copied();
        new.learn(pos(x, y, z), state, || format!("block number {id}"));
    }
    Ok(new)
}

/// `.litematic`: any number of boxes, each with its own list of names, and the numbers packed into as few bits as will do.
fn from_litematic(tree: &Tag) -> Result<Blueprint, String> {
    struct Region<'a> {
        low: [i64; 3],
        size: [i64; 3],
        names: Vec<(String, Option<u16>)>,
        cells: &'a [i64],
    }
    let Some(Tag::Compound(regions)) = tree.get("Regions") else { return Err(BROKEN.into()) };
    let mut all = Vec::new();
    for (_, r) in regions {
        let three = |name: &str| -> Result<[i64; 3], String> {
            let v = r.get(name).ok_or(BROKEN)?;
            Ok([number(v, "x")?, number(v, "y")?, number(v, "z")?])
        };
        let (at, size) = (three("Position")?, three("Size")?);
        if size.iter().any(|n| n.unsigned_abs() > LONGEST as u64) || at.iter().any(|n| n.abs() > 1 << 24) {
            return Err("the plan is too big".into());
        }
        // A side can point backwards.
        let low = [0, 1, 2].map(|i| at[i] + (size[i] + 1).min(0));
        let palette = r.get("BlockStatePalette").map_or(&[][..], Tag::items);
        let names = palette
            .iter()
            .map(|b| {
                let name = b.get("Name").and_then(Tag::text).unwrap_or_default();
                let state = from_java(name, |key| b.get("Properties")?.get(key)?.text());
                (name.to_string(), state)
            })
            .collect();
        let Some(Tag::Longs(cells)) = r.get("BlockStates") else { return Err(BROKEN.into()) };
        all.push(Region { low, size: size.map(i64::abs), names, cells });
    }
    let low = [0, 1, 2].map(|i| all.iter().map(|r| r.low[i]).min().unwrap_or(0));
    let high = [0, 1, 2].map(|i| all.iter().map(|r| r.low[i] + r.size[i]).max().unwrap_or(0));
    let mut new = Blueprint::sized(high[0] - low[0], high[1] - low[1], high[2] - low[2])?;
    for r in &all {
        let bits = (usize::BITS - r.names.len().saturating_sub(1).leading_zeros()).max(2) as usize;
        let size = pos(r.size[0] as i32, r.size[1] as i32, r.size[2] as i32);
        for (i, (y, z, x)) in in_layers(size).enumerate() {
            let (word, shift) = (i * bits / 64, i * bits % 64);
            let part = |w: usize| r.cells.get(w).map(|&v| v as u64).ok_or(BROKEN);
            let mut v = part(word)? >> shift;
            if shift + bits > 64 {
                v |= part(word + 1)? << (64 - shift);
            }
            let (name, state) = r.names.get((v & ((1 << bits) - 1)) as usize).ok_or(BROKEN)?;
            // Where boxes overlap, empty space doesn't wipe out a block.
            let p = pos(x + (r.low[0] - low[0]) as i32, y + (r.low[1] - low[1]) as i32, z + (r.low[2] - low[2]) as i32);
            if new.at(p).is_none() || state.is_none_or(|s| kind_of(s).name != "air") {
                new.learn(p, *state, || name.clone());
            }
        }
    }
    Ok(new)
}

/// `.mcstructure`, from this edition's own structure blocks.
fn from_structure(tree: &Tag) -> Result<Blueprint, String> {
    let size = tree.get("size").map_or_else(Vec::new, Tag::numbers);
    let [x, y, z] = size[..] else { return Err(BROKEN.into()) };
    let mut new = Blueprint::sized(x, y, z)?;
    let inside = tree.get("structure").ok_or(BROKEN)?;
    let palette = inside.get("palette").and_then(|p| p.get("default")?.get("block_palette")).ok_or(BROKEN)?;
    let as_text = |v: &Tag| v.text().map_or_else(|| v.int().unwrap_or_default().to_string(), String::from);
    let names: Vec<(&str, Option<u16>)> = palette
        .items()
        .iter()
        .map(|b| {
            let name = b.get("name").and_then(Tag::text).unwrap_or_default();
            let wanted: Vec<(String, String)> = match b.get("states") {
                Some(Tag::Compound(states)) => states.iter().map(|(k, v)| (k.clone(), as_text(v))).collect(),
                _ => Vec::new(),
            };
            (name, data().state_with(name.strip_prefix("minecraft:").unwrap_or(name), &wanted))
        })
        .collect();
    let cells = inside.get("block_indices").and_then(|l| l.items().first()).ok_or(BROKEN)?.numbers();
    for (i, &cell) in cells.iter().enumerate().take((x * y * z) as usize) {
        // -1: the structure leaves this one as it is.
        let Ok(n) = usize::try_from(cell) else { continue };
        let &(name, state) = names.get(n).ok_or(BROKEN)?;
        if name == "minecraft:structure_void" {
            continue;
        }
        let i = i as i64;
        new.learn(pos((i / (y * z)) as i32, (i / z % y) as i32, (i % z) as i32), state, || name.into());
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn describe(b: &Blueprint, p: Pos, property: &str) -> String {
        let Some(state) = b.at(p) else { return "nothing".into() };
        let value = data().property(state, property).map(ToString::to_string).unwrap_or_default();
        format!("{} {}", kind_of(state).name, value.trim_matches('"'))
    }

    #[test]
    fn every_kind_of_file_gives_the_same_hut() {
        let hut = Blueprint::read(include_bytes!("../../tests/fixtures/hut.mcstructure")).unwrap();
        assert_eq!((hut.size, hut.unknown.len()), (pos(4, 3, 5), 0));
        assert_eq!(hut.count(), 20 + 8);
        assert_eq!(describe(&hut, pos(0, 0, 0), ""), "grass_block ");
        assert_eq!(describe(&hut, pos(3, 0, 4), ""), "cobblestone ");
        assert_eq!(describe(&hut, pos(0, 1, 0), "pillar_axis"), "oak_log x");
        assert_eq!(describe(&hut, pos(1, 1, 0), "upside_down_bit"), "oak_stairs 1");
        assert_eq!(describe(&hut, pos(3, 1, 0), "minecraft:cardinal_direction"), "furnace south");
        assert_eq!(describe(&hut, pos(1, 2, 2), "upper_block_bit"), "wooden_door 1");
        assert_eq!(describe(&hut, pos(0, 1, 3), ""), "air ");
        let files: [(&str, &[u8]); 4] = [
            ("hut-2.schem", include_bytes!("../../tests/fixtures/hut-2.schem")),
            ("hut-3.schem", include_bytes!("../../tests/fixtures/hut-3.schem")),
            ("hut.schematic", include_bytes!("../../tests/fixtures/hut.schematic")),
            ("hut.litematic", include_bytes!("../../tests/fixtures/hut.litematic")),
        ];
        for (name, bytes) in files {
            let other = Blueprint::read(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((other.size, other.unknown.len()), (hut.size, 0), "{name}");
            for (p, state) in hut.cells() {
                let found = other.at(p).unwrap_or_else(|| panic!("{name} has nothing at {p:?}"));
                // The upper half of a door didn't use to say which way it faces. The lower one brings it along anyway.
                let is_same = is_as_planned(state, found) || item_for(state).is_none() && kind_of(state).name == kind_of(found).name;
                assert!(is_same, "{name} at {p:?}: {} and {}", kind_of(state).name, kind_of(found).name);
            }
        }
    }

    #[test]
    fn empty_space_around_a_plan_is_cut_off() {
        let (stone, air) = (data().block("stone").unwrap().state, data().block("air").unwrap().state);
        let mut plan = Blueprint::new(pos(6, 5, 7));
        for (y, z, x) in in_layers(plan.size) {
            plan.set(pos(x, y, z), air);
        }
        plan.set(pos(1, 1, 2), stone);
        plan.set(pos(4, 3, 5), stone);
        plan.unset(pos(2, 2, 3));
        let plan = plan.trimmed().unwrap();
        assert_eq!((plan.size, plan.count(), plan.cells().count()), (pos(4, 3, 4), 2, 4 * 3 * 4 - 1));
        assert_eq!([pos(0, 0, 0), pos(3, 2, 3), pos(1, 1, 1), pos(2, 1, 1)].map(|p| plan.at(p)), [Some(stone), Some(stone), None, Some(air)]);
        assert!(Blueprint::new(pos(3, 3, 3)).trimmed().is_err());
    }

    /// The front of a `.schem` that says how big it is.
    fn sized(sides: [u16; 3]) -> Vec<u8> {
        let mut file = vec![10, 0, 0];
        for (name, side) in ["Width", "Height", "Length"].into_iter().zip(sides) {
            file.extend([2, 0, name.len() as u8]);
            file.extend(name.as_bytes());
            file.extend(side.to_be_bytes());
        }
        file
    }

    #[test]
    fn a_plan_that_is_too_big_is_turned_down_before_any_memory_goes_to_it() {
        for sides in [[2049, 1, 1], [1, 513, 1], [2048, 512, 2048]] {
            let file = [&sized(sides)[..], &[7, 0, 9], b"BlockData", &[0; 5]].concat();
            let why = Blueprint::read(&file).unwrap_err();
            assert!(why.starts_with("the plan is too big"), "{why}");
        }
    }

    #[test]
    fn says_so_when_the_chests_are_too_full() {
        // Millions of empty compounds, as a list of what's in the chests can be.
        let count = 3_000_000_u32;
        let file = [&[10, 0, 0, 9, 0, 1, b'a', 10][..], &count.to_be_bytes(), &vec![0; count as usize + 1]].concat();
        assert!(Blueprint::read(&file).unwrap_err().contains("chests"));
    }

    #[test]
    fn a_damaged_file_is_turned_down() {
        assert!(Blueprint::read(b"").is_err());
        assert!(Blueprint::read(b"not a building").is_err());
        let whole = include_bytes!("../../tests/fixtures/hut.mcstructure");
        for end in 0..whole.len() {
            assert!(Blueprint::read(&whole[..end]).is_err(), "cut off after {end}");
        }
    }

    #[test]
    fn what_a_block_is_made_with() {
        let item = |name: &str, properties: &[(&str, &str)]| {
            let wanted: Vec<_> = properties.iter().map(|p| (p.0.to_string(), p.1.to_string())).collect();
            item_for(data().state_with(name, &wanted).unwrap())
        };
        assert_eq!(item("cobblestone", &[]), Some(("cobblestone", 1)));
        assert_eq!(item("grass_block", &[]), Some(("dirt", 1)));
        assert_eq!(item("oak_double_slab", &[]), Some(("oak_slab", 2)));
        assert_eq!(item("wooden_door", &[("upper_block_bit", "0")]), Some(("wooden_door", 1)));
        assert_eq!(item("wooden_door", &[("upper_block_bit", "1")]), None);
        assert_eq!(item("darkoak_wall_sign", &[]), Some(("dark_oak_sign", 1)));
        assert_eq!(item("lit_furnace", &[]), Some(("furnace", 1)));
        assert_eq!(item("water", &[]), None);
    }
}
