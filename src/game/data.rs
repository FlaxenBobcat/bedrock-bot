//! What the bot knows about the game itself: blocks and items. And the skin it wears by default.

use std::io::Read;
use std::sync::LazyLock;

use flate2::read::GzDecoder;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::skin::Skin;

static PACKED: &[u8] = include_bytes!("../../assets/data/game.json.gz");

#[derive(Deserialize)]
struct File {
    blocks: Vec<Block>,
    states: Vec<(u16, i64, u16, u16)>,
    shapes: Vec<Vec<Box6>>,
    properties: Vec<Map<String, Value>>,
    speeds: Vec<FxHashMap<String, f64>>,
    items: Vec<(String, String, u16, i32)>,
    reasons: FxHashMap<i32, String>,
}

/// A solid box inside a block's cell: from x, y, z to x, y, z.
pub type Box6 = [f64; 6];

#[derive(Deserialize)]
pub struct Block {
    pub name: String,
    /// How long it takes to dig. None or below zero: it can't be.
    pub hardness: Option<f64>,
    pub stack: u16,
    /// Which tools are quick at it: an index into `Data::speeds`.
    material: u16,
    /// The tools that make it drop something. None: any will do, even a hand.
    pub tools: Option<Vec<String>>,
    pub drops: Vec<String>,
    pub solid: bool,
    /// The state it usually has.
    pub state: u16,
}

/// One state of a block, such as an open door facing north.
pub struct State {
    pub block: u16,
    shape: u16,
    properties: u16,
}

pub struct Item {
    pub name: String,
    /// What the game shows, such as "Iron Ingot".
    pub label: String,
    pub stack: u16,
    /// How many uses a new one has. 0: it doesn't wear out.
    pub uses: i32,
}

pub struct Data {
    pub blocks: Vec<Block>,
    pub states: Vec<State>,
    pub items: Vec<Item>,
    shapes: Vec<Vec<Box6>>,
    properties: Vec<Map<String, Value>>,
    speeds: Vec<FxHashMap<String, f64>>,
    by_hash: FxHashMap<u32, u16>,
    hashes: Vec<u32>,
    blocks_by_name: FxHashMap<String, u16>,
    items_by_name: FxHashMap<String, u16>,
    reasons: FxHashMap<i32, String>,
}

static DATA: LazyLock<Data> = LazyLock::new(|| {
    let mut text = Vec::new();
    GzDecoder::new(PACKED).read_to_end(&mut text).expect("the game data inside the program is whole");
    let file: File = serde_json::from_slice(&text).expect("the game data inside the program is valid");
    let hashes: Vec<u32> = file.states.iter().map(|s| s.1 as u32).collect();
    Data {
        by_hash: hashes.iter().enumerate().map(|(i, &h)| (h, i as u16)).collect(),
        hashes,
        blocks_by_name: file.blocks.iter().enumerate().map(|(i, b)| (b.name.clone(), i as u16)).collect(),
        items_by_name: file.items.iter().enumerate().map(|(i, b)| (b.0.clone(), i as u16)).collect(),
        blocks: file.blocks,
        states: file.states.into_iter().map(|(block, _, shape, properties)| State { block, shape, properties }).collect(),
        items: file.items.into_iter().map(|(name, label, stack, uses)| Item { name, label, stack, uses }).collect(),
        shapes: file.shapes,
        properties: file.properties,
        speeds: file.speeds,
        reasons: file.reasons,
    }
});

pub fn data() -> &'static Data {
    &DATA
}

pub fn default_skin() -> &'static Map<String, Value> {
    static SKIN: LazyLock<Map<String, Value>> = LazyLock::new(|| Skin::all_built_in()[0].for_login());
    &SKIN
}

impl Data {
    /// The state behind the number the server uses for it.
    pub fn state_of(&self, network_id: u32, hashed: bool) -> Option<u16> {
        if hashed { self.by_hash.get(&network_id).copied() } else { u16::try_from(network_id).ok().filter(|&s| usize::from(s) < self.states.len()) }
    }

    pub fn network_id(&self, state: u16, hashed: bool) -> u32 {
        if hashed { self.hashes[usize::from(state)] } else { state.into() }
    }

    pub fn block(&self, name: &str) -> Option<&Block> {
        self.blocks_by_name.get(name).map(|&i| &self.blocks[usize::from(i)])
    }

    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items_by_name.get(name).map(|&i| &self.items[usize::from(i)])
    }

    pub fn block_at(&self, state: u16) -> &Block {
        &self.blocks[usize::from(self.states[usize::from(state)].block)]
    }

    pub fn shape(&self, state: u16) -> &[Box6] {
        &self.shapes[usize::from(self.states[usize::from(state)].shape)]
    }

    pub fn property(&self, state: u16, name: &str) -> Option<&Value> {
        self.properties[usize::from(self.states[usize::from(state)].properties)].get(name)
    }

    /// Whether two states of one block have these properties the same.
    pub fn agree(&self, a: u16, b: u16, properties: &[&str]) -> bool {
        let of = |state: u16| &self.properties[usize::from(self.states[usize::from(state)].properties)];
        let (a, b) = (of(a), of(b));
        properties.iter().all(|&p| a.get(p) == b.get(p))
    }

    /// The first state of a block with these properties. Those that it doesn't have (any more) don't count.
    pub fn state_with(&self, name: &str, wanted: &[(String, String)]) -> Option<u16> {
        let block = *self.blocks_by_name.get(name)?;
        let is_like = |s: &State| {
            let has = &self.properties[usize::from(s.properties)];
            wanted.iter().all(|(k, v)| match has.get(k) {
                None => true,
                Some(Value::String(text)) => text == v,
                Some(other) => other.as_i64().is_some_and(|n| v.parse() == Ok(n)),
            })
        };
        self.states.iter().position(|s| s.block == block && is_like(s)).map(|i| i as u16)
    }

    /// Why a server turned us away, such as "server_full".
    pub fn reason(&self, number: i32) -> &str {
        self.reasons.get(&number).map_or("unknown", String::as_str)
    }

    /// How many times as fast as a hand a tool digs this.
    pub fn speed(&self, block: &Block, tool: &str) -> f64 {
        self.speeds[usize::from(block.material)].get(tool).copied().unwrap_or(1.0)
    }
}
