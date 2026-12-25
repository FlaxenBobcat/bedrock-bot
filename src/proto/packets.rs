//! The packets the bot understands, for protocol 2259 (Minecraft 1.26.70 and 1.26.71).
//! What it has no use for is skipped while reading. What it sends is in `send`.

use std::rc::Rc;

use super::buf::{Broken, Pos, Read, Reader, Vec3, Writer};
use super::nbt::{self, Form, Tag};

pub const PROTOCOL: i32 = 2259;

// ---- Items ----

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: i32,
    pub count: u16,
    pub meta: u32,
    pub stack_id: Option<i32>,
    pub block: u32,
    /// Enchantments, wear and so on, just as the server sent them: it wants them back unchanged.
    pub extra: Rc<[u8]>,
}

const NO_EXTRA: [u8; 10] = [0; 10];

thread_local! {
    static PLAIN: Rc<[u8]> = Rc::new(NO_EXTRA);
}

impl Default for Item {
    fn default() -> Self {
        Item { id: 0, count: 0, meta: 0, stack_id: None, block: 0, extra: PLAIN.with(Rc::clone) }
    }
}

impl Item {
    pub fn is_empty(&self) -> bool {
        self.id == 0
    }

    fn read(r: &mut Reader) -> Read<Item> {
        let id = r.li16()?.into();
        let count = r.lu16()?;
        let meta = r.varint()?;
        let stack_id = r.option(Reader::zigzag32)?;
        let block = r.varint()?;
        let extra = r.sized()?;
        let extra = if extra == NO_EXTRA { PLAIN.with(Rc::clone) } else { extra.into() };
        Ok(Item { id, count, meta, stack_id, block, extra })
    }

    pub fn write(&self, w: &mut Writer) {
        w.bytes(&(self.id as i16).to_le_bytes()).bytes(&self.count.to_le_bytes()).varint(self.meta);
        w.bool(self.stack_id.is_some());
        if let Some(id) = self.stack_id {
            w.zigzag32(id);
        }
        w.varint(self.block).sized(&self.extra);
    }

    /// The tree of further details, such as `ench`, `Damage` and `display`.
    pub fn details(&self) -> Option<Tag> {
        let mut r = Reader::new(&self.extra);
        if r.lu16().ok()? != 0xffff {
            return None;
        }
        r.u8().ok()?;
        nbt::read(&mut r, Form::Fixed).ok()
    }
}

// ---- Packets coming in ----

#[derive(Debug, PartialEq)]
pub enum MetaValue {
    Int(i64),
    Float(f32),
    Text(String),
    Other,
}

pub type Metadata = Vec<(u32, MetaValue)>;

pub mod meta {
    pub const FLAGS: u32 = 0;
    pub const NAMETAG: u32 = 4;
    pub const OWNER: u32 = 5;
    pub const TARGET: u32 = 6;
    pub const POTION_COLOR: u32 = 8;
    pub const POTION_AUX_VALUE: u32 = 36;
    pub const FUSE: u32 = 55;
    pub const FLAGS_EXTENDED: u32 = 92;

    /// Bits of `FLAGS`.
    pub mod flag {
        pub const ON_FIRE: i64 = 1;
        pub const USING_ITEM: i64 = 1 << 4;
        pub const SADDLED: i64 = 1 << 8;
        pub const IGNITED: i64 = 1 << 10;
        pub const BABY: i64 = 1 << 11;
        pub const CHARGED: i64 = 1 << 27;
        pub const TAMED: i64 = 1 << 28;
        pub const LEASHED: i64 = 1 << 30;
        pub const SHEARED: i64 = 1 << 31;
        pub const SWIMMING: i64 = 1 << 57;
    }

    /// Bits of `FLAGS_EXTENDED`.
    pub mod flag_extended {
        pub const BLOCKING: i64 = 1 << 7;
        pub const TRANSITION_BLOCKING: i64 = 1 << 8;
        pub const SLEEPING: i64 = 1 << 12;
    }
}

/// What `Event::EntityEvent` can be about.
pub mod entity_event {
    pub const DEATH: u8 = 3;
    /// Alive again after dying.
    pub const RESPAWN: u8 = 18;
    pub const TOTEM: u8 = 65;
}

/// What `Event::Link` can be about.
pub mod link {
    /// The rider got off, or was thrown.
    pub const OFF: u8 = 0;
}

/// What `Event::Animate` shows.
pub mod animate {
    pub const SWING: u8 = 1;
    pub const CRITICAL_HIT: u8 = 4;
}

/// Lists of slots the server sends.
pub mod window {
    pub const INVENTORY: i32 = 0;
    pub const OFFHAND: i32 = 119;
    pub const ARMOUR: i32 = 120;
}

/// Kinds of screens.
pub mod screen {
    pub const INVENTORY: i32 = -1;
    pub const CONTAINER: i32 = 0;
    pub const WORKBENCH: i32 = 1;
    pub const FURNACE: i32 = 2;
    pub const ENCHANTING: i32 = 3;
    pub const BREWING: i32 = 4;
    pub const ANVIL: i32 = 5;
    pub const TRADING: i32 = 15;
    pub const BLAST_FURNACE: i32 = 27;
    pub const SMOKER: i32 = 28;
}

#[derive(Debug)]
pub struct StartGame {
    pub unique_id: i64,
    pub runtime_id: u64,
    pub position: Vec3,
    pub dimension: i32,
    pub level_id: String,
    pub world_name: String,
    pub tick: i64,
    /// The time of day the sun stands still at, if it does.
    pub day_stops_at: i32,
    /// Whether the server times our digging, rather than leaving it to us to say when a block is broken.
    pub server_times_digging: bool,
    pub hashed_blocks: bool,
}

#[derive(Debug)]
pub struct PlayerRecord {
    pub unique_id: i64,
    pub name: String,
}

#[derive(Debug)]
pub struct SectionReply<'a> {
    pub at: Pos,
    pub result: u8,
    pub payload: Option<&'a [u8]>,
}

pub const SECTION_FOUND: u8 = 1;
pub const SECTION_OF_AIR: u8 = 6;

#[derive(Debug)]
pub struct Attribute {
    pub name: String,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Want {
    Nothing,
    Item(String),
    /// Any item with this tag, such as `minecraft:planks`.
    Tag(String),
    Molang(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ingredient {
    pub want: Want,
    pub meta: i32,
    pub count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Made {
    pub id: i32,
    pub count: u16,
    pub meta: u32,
    pub block: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Recipe {
    pub id: String,
    /// Width and height, for one that has to be laid out.
    pub shape: Option<(i32, i32)>,
    pub input: Vec<Ingredient>,
    pub output: Vec<Made>,
    pub block: String,
    pub priority: i32,
    pub network_id: u32,
}

#[derive(Debug)]
pub struct Response {
    pub status: u8,
    pub request_id: i32,
    pub containers: Vec<ResponseContainer>,
}

#[derive(Debug)]
pub struct ResponseContainer {
    pub kind: u8,
    pub slots: Vec<ResponseSlot>,
}

#[derive(Debug)]
pub struct ResponseSlot {
    pub slot: u8,
    pub count: u8,
    pub stack_id: Option<i32>,
}

/// What an enchanting table offers for the item on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The level it takes. What it costs is another matter: one level for the first offer, two for the second, three for the third.
    pub level: i32,
    /// Ids and levels.
    pub enchantments: Vec<(u8, u8)>,
    /// What to call it when choosing it.
    pub id: u32,
}

#[derive(Debug)]
pub enum Event<'a> {
    NetworkSettings,
    PlayStatus(i32),
    Handshake,
    Disconnect { reason: i32, message: String },
    ResourcePacksInfo,
    ResourcePackStack,
    Latency { timestamp: u64, needs_response: bool },
    Text { kind: u8, source: String, message: String },
    Time(i32),
    Clocks(Vec<Clock>),
    StartGame(Box<StartGame>),
    AddPlayer { unique_id: i64, id: u64, name: String, position: Vec3, yaw: f32, held: Item, metadata: Metadata },
    AddEntity { unique_id: i64, id: u64, kind: String, position: Vec3, velocity: Vec3, yaw: f32, metadata: Metadata },
    AddItem { unique_id: i64, id: u64, item: Item, position: Vec3 },
    RemoveEntity { unique_id: i64 },
    TakeItem { item: u64, taker: u64 },
    MoveEntity { id: u64, position: Vec3, yaw: f32 },
    MoveEntityDelta { id: u64, x: Option<f32>, y: Option<f32>, z: Option<f32>, yaw: Option<f32>, on_ground: bool },
    MovePlayer { id: u64, position: Vec3, pitch: f32, yaw: f32, head_yaw: f32, on_ground: bool },
    SetEntityMotion { id: u64, velocity: Vec3 },
    SetEntityData { id: u64, metadata: Metadata },
    EntityEvent { id: u64, event: u8, data: i32 },
    MobEffect { id: u64, event: u8, effect: i32, amplifier: i32, duration: i32 },
    Attributes { id: u64, attributes: Vec<Attribute> },
    MobEquipment { id: u64, item: Item, slot: u8, window: i32 },
    MobArmour { id: u64, worn: [Item; 4] },
    Animate { id: u64, action: u8 },
    Link { ridden: i64, rider: i64, kind: u8 },
    Respawn { position: Vec3, state: u8, id: u64 },
    Health(i32),
    DeathInfo { cause: String },
    ChangeDimension { dimension: i32, position: Vec3, respawn: bool, loading_screen: Option<u32> },
    Corrected { vehicle: bool, position: Vec3, delta: Vec3, on_ground: bool, tick: u64 },
    UpdateBlock { at: Pos, block: u32, layer: u32 },
    UpdateBlocks(Vec<(Pos, u32)>),
    LevelChunk { x: i32, z: i32, dimension: i32, count: u32, highest: Option<i32>, cached: bool, payload: &'a [u8] },
    Subchunks { dimension: i32, origin: Pos, entries: Vec<SectionReply<'a>> },
    LevelEvent { event: i32, position: Vec3, data: i32 },
    Sound { sound: String, position: Vec3, data: i32, kind: String },
    ContainerOpen { window: i32, kind: i32, at: Pos },
    ContainerClose { window: i32 },
    /// What a villager offers, and the level it has: 0 to 4.
    Trades { window: i32, level: i32, who: i64, title: String, offers: Tag },
    Hotbar { slot: u32, select: bool },
    InventoryContent { window: i32, items: Vec<Item> },
    InventorySlot { window: i32, slot: u32, item: Item },
    InventoryChanged,
    /// How far along something in an open screen is: which of its numbers, and what it is now.
    ContainerData { property: i32, value: i32 },
    ItemRegistry(Vec<(String, i32)>),
    /// `repair`: the number of the recipe that makes one worn item out of two.
    Crafting { recipes: Vec<Recipe>, repair: Option<u32> },
    Offers(Vec<Offer>),
    Responses(Vec<Response>),
    PlayerList(Vec<PlayerRecord>),
    PlayerLocation { unique_id: i64, position: Option<Vec3> },
}

/// One of the clocks of the world's dimensions. Games from 1.26 on tell the time with these. The name only comes with the
/// first message.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    pub id: u64,
    pub name: Option<String>,
    pub time: i32,
    pub is_paused: bool,
}

/// Reads a packet, or says `None` for one that's of no use here.
pub fn read<'a>(packet: &'a [u8]) -> Read<Option<Event<'a>>> {
    let mut reader = Reader::new(packet);
    let r = &mut reader;
    let id = r.varint()? & 0x3ff;
    Ok(Some(match id {
        2 => Event::PlayStatus(r.i32()?),
        3 => Event::Handshake,
        5 => {
            let reason = r.zigzag32()?;
            let hidden = r.bool()?;
            Event::Disconnect { reason, message: if hidden { String::new() } else { r.string()? } }
        }
        6 => Event::ResourcePacksInfo,
        7 => Event::ResourcePackStack,
        9 => text(r)?,
        10 => Event::Time(r.zigzag32()?),
        11 => Event::StartGame(Box::new(start_game(r)?)),
        12 => add_player(r)?,
        13 => add_entity(r)?,
        14 => Event::RemoveEntity { unique_id: r.zigzag64()? },
        15 => Event::AddItem { unique_id: r.zigzag64()?, id: r.varint64()?, item: Item::read(r)?, position: r.vec3()? },
        // Someone has picked up an item.
        17 => Event::TakeItem { item: r.varint64()?, taker: r.varint64()? },
        18 => {
            let id = r.varint64()?;
            r.u8()?;
            let position = r.vec3()?;
            Event::MoveEntity { id, position, yaw: turn(r.u8()?) }
        }
        19 => {
            let id = r.varint()?.into();
            let position = r.vec3()?;
            let (pitch, yaw, head_yaw) = (r.lf32()?, r.lf32()?, r.lf32()?);
            r.u8()?;
            Event::MovePlayer { id, position, pitch, yaw, head_yaw, on_ground: r.bool()? }
        }
        // The second is for sand and the like, when it starts to fall and when it lands. It goes on with which falling block it was.
        21 | 110 => {
            let (at, block) = (r.pos()?, r.varint()?);
            r.varint()?;
            Event::UpdateBlock { at, block, layer: r.varint()? }
        }
        25 => Event::LevelEvent { event: r.zigzag32()?, position: r.vec3()?, data: r.zigzag32()? },
        27 => Event::EntityEvent { id: r.varint64()?, event: r.u8()?, data: r.zigzag32()? },
        28 => {
            let (id, event, effect, amplifier) = (r.varint64()?, r.u8()?, r.zigzag32()?, r.zigzag32()?);
            r.bool()?;
            Event::MobEffect { id, event, effect, amplifier, duration: r.zigzag32()? }
        }
        29 => attributes(r)?,
        30 => {
            r.zigzag32()?;
            r.option(|r| {
                r.list(|r| {
                    r.u8()?;
                    r.list(Reader::u8)
                })
            })?;
            if r.varint()? != 0 {
                return Ok(None);
            }
            Event::InventoryChanged
        }
        31 => {
            let (id, item, slot) = (r.varint64()?, Item::read(r)?, r.u8()?);
            r.u8()?;
            Event::MobEquipment { id, item, slot, window: r.i8()?.into() }
        }
        32 => Event::MobArmour { id: r.varint64()?, worn: [Item::read(r)?, Item::read(r)?, Item::read(r)?, Item::read(r)?] },
        39 => Event::SetEntityData { id: r.varint64()?, metadata: metadata(r)? },
        40 => Event::SetEntityMotion { id: r.varint64()?, velocity: r.vec3()? },
        // Someone got on something, or off it. These are unique ids.
        41 => Event::Link { ridden: r.zigzag64()?, rider: r.zigzag64()?, kind: r.u8()? },
        42 => Event::Health(r.zigzag32()?),
        44 => {
            let action = r.u8()?;
            Event::Animate { id: r.varint64()?, action }
        }
        45 => Event::Respawn { position: r.vec3()?, state: r.u8()?, id: r.varint64()? },
        46 => Event::ContainerOpen { window: r.i8()?.into(), kind: r.i8()?.into(), at: r.pos()? },
        47 => Event::ContainerClose { window: r.i8()?.into() },
        48 => {
            let slot = r.varint()?;
            r.i8()?;
            Event::Hotbar { slot, select: r.bool()? }
        }
        49 => Event::InventoryContent { window: r.varint()? as i32, items: r.list(Item::read)? },
        50 => {
            let (window, slot) = (r.varint()? as i32, r.varint()?);
            r.option(container_name)?;
            r.option(Item::read)?;
            Event::InventorySlot { window, slot, item: Item::read(r)? }
        }
        51 => {
            r.i8()?;
            Event::ContainerData { property: r.zigzag32()?, value: r.zigzag32()? }
        }
        52 => {
            let recipes = crafting(r)?;
            Event::Crafting { recipes, repair: repair_recipe(r).unwrap_or(None) }
        }
        58 => level_chunk(r)?,
        61 => Event::ChangeDimension { dimension: r.zigzag32()?, position: r.vec3()?, respawn: r.bool()?, loading_screen: r.option(Reader::lu32)? },
        63 => Event::PlayerList(player_list(r)?),
        80 => {
            let window = r.i8()?.into();
            r.i8()?;
            r.zigzag32()?;
            let level = r.zigzag32()?;
            let who = r.zigzag64()?;
            r.zigzag64()?;
            let title = r.string()?;
            r.bytes(2)?;
            Event::Trades { window, level, who, title, offers: nbt::read(r, Form::Var)? }
        }
        111 => {
            let id = r.varint64()?;
            let (x, y, z) = (r.option(Reader::lf32)?, r.option(Reader::lf32)?, r.option(Reader::lf32)?);
            r.option(Reader::u8)?;
            let yaw = r.option(Reader::u8)?;
            r.option(Reader::u8)?;
            Event::MoveEntityDelta { id, x, y, z, yaw: yaw.map(turn), on_ground: r.bool()? }
        }
        115 => Event::Latency { timestamp: r.lu64()?, needs_response: r.bool()? },
        123 => Event::Sound { sound: r.string()?, position: r.vec3()?, data: r.zigzag32()?, kind: r.string()? },
        143 => Event::NetworkSettings,
        146 => Event::Offers(r.list(offer)?),
        148 => Event::Responses(r.list(response)?),
        161 => {
            let vehicle = r.u8()? != 0;
            let (position, delta) = (r.vec3()?, r.vec3()?);
            r.bytes(8)?;
            r.option(Reader::lf32)?;
            Event::Corrected { vehicle, position, delta, on_ground: r.bool()?, tick: r.varint64()? }
        }
        162 => Event::ItemRegistry(r.list(|r| {
            let (name, id) = (r.string()?, r.li16()?.into());
            r.bool()?;
            r.zigzag32()?;
            nbt::read(r, Form::Var)?;
            Ok((name, id))
        })?),
        172 => {
            r.pos()?;
            Event::UpdateBlocks(r.list(|r| {
                let change = (r.pos()?, r.varint()?);
                r.varint()?;
                r.zigzag64()?;
                r.varint()?;
                Ok(change)
            })?)
        }
        174 => subchunks(r)?,
        189 => Event::DeathInfo { cause: r.string()? },
        344 => Event::Clocks(clocks(r)?),
        326 => {
            let (unique_id, hidden) = (r.zigzag64()?, r.varint()? != 0);
            r.zigzag32()?;
            Event::PlayerLocation { unique_id, position: if hidden { None } else { Some(r.vec3()?) } }
        }
        _ => return Ok(None),
    }))
}

fn turn(byte: u8) -> f32 {
    f32::from(byte) * (360.0 / 256.0)
}

pub mod text_kind {
    pub const CHAT: u8 = 1;
    pub const WHISPER: u8 = 7;
    pub const ANNOUNCEMENT: u8 = 8;
}

fn text<'a>(r: &mut Reader) -> Read<Event<'a>> {
    r.bool()?;
    r.u8()?;
    let kind = r.u8()?;
    let named = matches!(kind, text_kind::CHAT | text_kind::WHISPER | text_kind::ANNOUNCEMENT);
    let source = if named { r.string()? } else { String::new() };
    Ok(Event::Text { kind, source, message: r.string()? })
}

fn start_game(r: &mut Reader) -> Read<StartGame> {
    let unique_id = r.zigzag64()?;
    let runtime_id = r.varint64()?;
    r.zigzag32()?; // game mode
    let position = r.vec3()?;
    r.bytes(8 + 8 + 2)?; // the way we look, seed, kind of climate
    r.sized()?;
    let dimension = r.zigzag32()?;
    r.zigzag32()?; // generator
    r.zigzag32()?; // the world's game mode
    r.bool()?;
    r.zigzag32()?; // difficulty
    r.pos()?;
    r.bool()?;
    r.zigzag32()?; // editor
    r.bytes(3)?;
    let day_stops_at = r.zigzag32()?;
    r.varint()?;
    r.bool()?;
    r.sized()?;
    r.bytes(4 + 4 + 3)?; // rain, lightning
    r.varint()?;
    r.varint()?;
    r.bytes(2)?;
    r.list(|r| {
        r.sized()?;
        r.bool()?;
        match r.varint()? {
            1 => r.bytes(1),
            2 | 3 => r.bytes(4),
            _ => Err(Broken("an unknown kind of game rule")),
        }
    })?;
    for _ in 0..r.li32()? {
        r.sized()?;
        r.bool()?;
    }
    r.bytes(3 + 1 + 4 + 10)?; // permission level and tick range between switches
    r.sized()?;
    r.bytes(4 + 4 + 1)?;
    r.sized()?;
    r.sized()?;
    r.bytes(3)?;
    r.zigzag32()?;
    r.bool()?;
    let level_id = r.string()?;
    let world_name = r.string()?;
    r.sized()?;
    r.bool()?;
    r.zigzag32()?;
    let server_times_digging = r.bool()?;
    let tick = r.li64()?;
    r.zigzag32()?;
    r.list(|r| {
        r.sized()?;
        nbt::read(r, Form::Var)
    })?;
    r.sized()?;
    r.bool()?;
    r.sized()?;
    nbt::read(r, Form::Var)?;
    r.bytes(8 + 16 + 1)?;
    let hashed_blocks = r.bool()?;
    Ok(StartGame { unique_id, runtime_id, position, dimension, level_id, world_name, tick, day_stops_at, server_times_digging, hashed_blocks })
}

fn metadata(r: &mut Reader) -> Read<Metadata> {
    r.list(|r| {
        let key = r.varint()?;
        let kind = r.varint()?;
        r.u8()?;
        let value = match kind {
            0 => MetaValue::Int(r.i8()?.into()),
            1 => MetaValue::Int(r.li16()?.into()),
            2 => MetaValue::Int(r.zigzag32()?.into()),
            3 => MetaValue::Float(r.lf32()?),
            4 => MetaValue::Text(r.string()?),
            5 => {
                nbt::read(r, Form::Var)?;
                MetaValue::Other
            }
            6 => {
                r.pos()?;
                MetaValue::Other
            }
            7 => MetaValue::Int(r.zigzag64()?),
            8 => {
                r.vec3()?;
                MetaValue::Other
            }
            _ => return Err(Broken("an unknown kind of detail")),
        };
        Ok((key, value))
    })
}

fn add_player<'a>(r: &mut Reader) -> Read<Event<'a>> {
    r.bytes(16)?;
    let name = r.string()?;
    let id = r.varint64()?;
    r.sized()?;
    let position = r.vec3()?;
    r.vec3()?;
    r.bytes(8)?;
    let yaw = r.lf32()?;
    let held = Item::read(r)?;
    r.zigzag32()?;
    let metadata = metadata(r)?;
    r.list(|r| Ok((r.varint()?, r.zigzag32()?)))?;
    r.list(|r| Ok((r.varint()?, r.lf32()?)))?;
    Ok(Event::AddPlayer { unique_id: r.li64()?, id, name, position, yaw, held, metadata })
}

fn add_entity<'a>(r: &mut Reader) -> Read<Event<'a>> {
    let (unique_id, id, kind) = (r.zigzag64()?, r.varint64()?, r.string()?);
    let (position, velocity) = (r.vec3()?, r.vec3()?);
    r.lf32()?;
    let yaw = r.lf32()?;
    r.bytes(8)?;
    r.list(|r| {
        r.sized()?;
        r.bytes(12)
    })?;
    Ok(Event::AddEntity { unique_id, id, kind, position, velocity, yaw, metadata: metadata(r)? })
}

fn attributes<'a>(r: &mut Reader) -> Read<Event<'a>> {
    let id = r.varint64()?;
    let attributes = r.list(|r| {
        r.bytes(8)?;
        let value = r.lf32()?;
        r.bytes(12)?;
        let name = r.string()?;
        r.list(|r| {
            r.sized()?;
            r.sized()?;
            r.bytes(13)
        })?;
        Ok(Attribute { name, value })
    })?;
    Ok(Event::Attributes { id, attributes })
}

fn container_name(r: &mut Reader) -> Read<u8> {
    let kind = r.u8()?;
    r.option(Reader::lu32)?;
    Ok(kind)
}

fn response(r: &mut Reader) -> Read<Response> {
    let status = r.u8()?;
    let request_id = r.zigzag32()?;
    let containers = r.option(|r| {
        r.list(|r| {
            let kind = container_name(r)?;
            let slots = r.list(|r| {
                let slot = r.u8()?;
                r.u8()?;
                let count = r.u8()?;
                let stack_id = r.option(Reader::zigzag32)?;
                r.sized()?;
                r.sized()?;
                r.zigzag32()?;
                Ok(ResponseSlot { slot, count, stack_id })
            })?;
            Ok(ResponseContainer { kind, slots })
        })
    })?;
    Ok(Response { status, request_id, containers: containers.unwrap_or_default() })
}

fn offer(r: &mut Reader) -> Read<Offer> {
    let level = r.varint()? as i32;
    r.li32()?;
    // Those that work when worn, when held, and by themselves.
    let mut enchantments = Vec::new();
    for _ in 0..3 {
        enchantments.extend(r.list(|r| Ok((r.u8()?, r.u8()?)))?);
    }
    r.sized()?;
    Ok(Offer { level, enchantments, id: r.varint()? })
}

fn clocks(r: &mut Reader) -> Read<Vec<Clock>> {
    const TIMES: u32 = 0;
    const ALL: u32 = 1;
    match r.varint()? {
        TIMES => r.list(|r| Ok(Clock { id: r.varint64()?, name: None, time: r.zigzag32()?, is_paused: r.bool()? })),
        ALL => r.list(|r| {
            let clock = Clock { id: r.varint64()?, name: Some(r.string()?), time: r.zigzag32()?, is_paused: r.bool()? };
            // Moments of the day that have a name.
            r.list(|r| {
                r.varint64()?;
                r.string()?;
                r.zigzag32()?;
                r.option(Reader::i32)
            })?;
            Ok(clock)
        }),
        _ => Ok(Vec::new()),
    }
}

fn level_chunk<'a>(r: &mut Reader<'a>) -> Read<Event<'a>> {
    let (x, z, dimension, count) = (r.zigzag32()?, r.zigzag32()?, r.zigzag32()?, r.varint()?);
    let highest = r.option(Reader::zigzag32)?;
    let cached = r.bool()?;
    r.list(Reader::lu64)?;
    Ok(Event::LevelChunk { x, z, dimension, count, highest, cached, payload: r.sized()? })
}

fn subchunks<'a>(r: &mut Reader<'a>) -> Read<Event<'a>> {
    r.bool()?;
    let dimension = r.zigzag32()?;
    let origin = Pos { x: r.li32()?, y: r.li32()?, z: r.li32()? };
    let heights = |r: &mut Reader<'a>| {
        r.u8()?;
        r.option(|r| {
            for _ in 0..16 {
                r.sized()?;
            }
            Ok(())
        })
    };
    let entries = r.list(|r| {
        let (dx, dy, dz) = (i32::from(r.i8()?), i32::from(r.i8()?), i32::from(r.i8()?));
        let result = r.u8()?;
        let payload = r.option(Reader::sized)?;
        heights(r)?;
        heights(r)?;
        r.option(Reader::lu64)?;
        Ok(SectionReply { at: Pos { x: origin.x + dx, y: origin.y + dy, z: origin.z + dz }, result, payload })
    })?;
    Ok(Event::Subchunks { dimension, origin, entries })
}

fn ingredient(r: &mut Reader) -> Read<Ingredient> {
    let (want, meta) = if r.varint()? == 0 {
        (Want::Nothing, r.zigzag32()?)
    } else {
        match r.string()?.as_str() {
            "empty" => (Want::Nothing, r.zigzag32()?),
            "name" => (Want::Item(r.string()?), r.zigzag32()?),
            "molang" => (Want::Molang(r.string()?), r.li16()?.into()),
            "item_tag" => (Want::Tag(r.string()?), r.zigzag32()?),
            _ => return Err(Broken("an unknown kind of ingredient")),
        }
    };
    Ok(Ingredient { want, meta, count: r.zigzag32()? })
}

fn made(r: &mut Reader) -> Read<Made> {
    let made = Made { id: r.zigzag32()?, count: r.lu16()?, meta: r.varint()?, block: r.zigzag32()? };
    r.sized()?;
    Ok(made)
}

fn recipe(r: &mut Reader, laid_out: bool) -> Read<Recipe> {
    let id = r.string()?;
    let shape = if laid_out { Some((r.zigzag32()?, r.zigzag32()?)) } else { None };
    let (input, output) = (r.list(ingredient)?, r.list(made)?);
    r.bytes(16)?;
    let (block, priority) = (r.string()?, r.zigzag32()?);
    if laid_out {
        r.bool()?;
    }
    r.option(|r| {
        r.zigzag32()?;
        r.option(|r| r.list(ingredient))
    })?;
    Ok(Recipe { id, shape, input, output, block, priority, network_id: r.varint()? })
}

/// The recipes with squares to fill. The special ones after them (banners, smithing, potions) are of no use here.
fn crafting(r: &mut Reader) -> Read<Vec<Recipe>> {
    let mut recipes = r.list(|r| recipe(r, true))?;
    recipes.extend(r.list(|r| recipe(r, false))?);
    Ok(recipes)
}

/// Finds the recipe for repairing among the ones that go by a fixed number of 16 bytes. They come after those above.
fn repair_recipe(r: &mut Reader) -> Read<Option<u32>> {
    const REPAIR: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    let all = r.list(|r| Ok((r.bytes(16)? == REPAIR, r.varint()?)))?;
    Ok(all.into_iter().find(|a| a.0).map(|a| a.1))
}

fn player_list(r: &mut Reader) -> Read<Vec<PlayerRecord>> {
    let mut records = Vec::new();
    for _ in 0..r.varint()? {
        // The server may count more than it sends.
        if r.left() == 0 {
            break;
        }
        let add = r.varint()? == 1;
        r.u8()?;
        r.bytes(16)?;
        if !add {
            continue;
        }
        let (unique_id, name) = (r.zigzag64()?, r.string()?);
        records.push(PlayerRecord { unique_id, name });
        if skip_look(r).is_err() {
            break;
        }
    }
    Ok(records)
}

/// The rest of a player's entry: other names, and the skin with its pictures.
fn skip_look(r: &mut Reader) -> Read<()> {
    fn texts(r: &mut Reader, count: usize) -> Read<()> {
        for _ in 0..count {
            r.sized()?;
        }
        Ok(())
    }
    fn picture(r: &mut Reader) -> Read<()> {
        r.bytes(8)?;
        texts(r, 1)
    }
    texts(r, 3)?;
    r.li32()?;
    texts(r, 2)?;
    picture(r)?;
    r.list(|r| {
        picture(r)?;
        r.varint()?;
        r.lf32()?;
        r.varint()
    })?;
    picture(r)?;
    texts(r, 5)?;
    r.bytes(1 + 4)?;
    r.list(|r| {
        texts(r, 1)?;
        r.bytes(4 + 16 + 1)?;
        texts(r, 1)
    })?;
    r.list(|r| {
        texts(r, 1)?;
        r.bytes(16)
    })?;
    r.bytes(5)?;
    texts(r, 2)?;
    r.bytes(3 + 4)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn sand_that_lands_is_a_block_like_any_other() {
        // At 1, 64, -2: block 300, some flags, the first layer. When it lands the falling block's number follows.
        let rest = [2, 128, 1, 3, 172, 2, 3, 0];
        for packet in [[&[21][..], &rest].concat(), [&[110][..], &rest, &[9, 1]].concat()] {
            let Ok(Some(Event::UpdateBlock { at, block, layer })) = read(&packet) else { panic!("not a block") };
            assert_eq!((at, block, layer), (pos(1, 64, -2), 300, 0));
        }
    }

    #[test]
    fn a_villager_shows_its_offers() {
        // Window 3, level 1, villager -2, player 1, its title, two switches, and a tree with nothing in it.
        let packet = [&[80, 3, 15, 0, 2, 3, 2, 23][..], b"entity.villager.librarian"[..23].as_ref(), &[1, 1, 10, 0, 0]].concat();
        let Ok(Some(Event::Trades { window, level, who, title, offers })) = read(&packet) else { panic!("no offers") };
        assert_eq!((window, level, who, title.as_str()), (3, 1, -2, "entity.villager.librari"));
        assert_eq!(offers, Tag::Compound(Vec::new()));
    }

    #[test]
    fn finds_the_recipe_for_repairing() {
        let list = [&[2][..], &[7; 16], &[5], &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0], &[0xb6, 0x16]].concat();
        assert_eq!(repair_recipe(&mut Reader::new(&list)).ok(), Some(Some(2870)));
        assert_eq!(repair_recipe(&mut Reader::new(&[0])).ok(), Some(None));
    }

    #[test]
    fn an_enchanting_table_says_what_it_offers() {
        // Level 16 for silk touch and unbreaking 2, which work when held, and efficiency 1, which works by itself.
        let packet = [&[146, 1, 1, 16, 0, 4, 0, 0, 0, 2, 16, 1, 17, 2, 1, 15, 1, 4][..], b"wet ", &[169, 37]].concat();
        let Ok(Some(Event::Offers(offers))) = read(&packet) else { panic!("no offers") };
        assert_eq!(offers, [Offer { level: 16, enchantments: vec![(16, 1), (17, 2), (15, 1)], id: 4777 }]);
    }

    #[test]
    fn the_time_comes_from_the_worlds_clocks() {
        let clocks = |packet: &[u8]| match read(packet) {
            Ok(Some(Event::Clocks(clocks))) => clocks,
            other => panic!("no clocks: {other:?}"),
        };
        // Clock 7 shows 12000, first with its name and a moment called "dusk", then without.
        let named = [&[216, 2, 1, 1, 7, 3][..], b"day", &[192, 187, 1, 0, 1, 1, 4], b"dusk", &[192, 187, 1, 0]].concat();
        assert_eq!(clocks(&named), [Clock { id: 7, name: Some("day".into()), time: 12000, is_paused: false }]);
        assert_eq!(clocks(&[216, 2, 0, 1, 7, 192, 187, 1, 1]), [Clock { id: 7, name: None, time: 12000, is_paused: true }]);
    }
}
