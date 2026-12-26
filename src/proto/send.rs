//! The packets the bot sends, one function for each.

use super::buf::{Pos, Vec3, Writer, vec3};
use super::packets::{Item, PROTOCOL, text_kind};

// ---- Joining and leaving ----

pub fn request_network_settings() -> Writer {
    let mut w = Writer::packet(193);
    w.bytes(&PROTOCOL.to_be_bytes());
    w
}

pub fn login(identity: &str, client: &str) -> Writer {
    let mut tokens = Writer::default();
    for text in [identity, client] {
        tokens.bytes(&(text.len() as i32).to_le_bytes()).bytes(text.as_bytes());
    }
    let mut w = Writer::packet(1);
    w.bytes(&PROTOCOL.to_be_bytes()).sized(&tokens.out);
    w
}

pub fn handshake_done() -> Writer {
    Writer::packet(4)
}

pub fn packs_done() -> Writer {
    let mut w = Writer::packet(8);
    w.varint(3).string("resourcepackstackfinished");
    w
}

pub fn no_cache() -> Writer {
    let mut w = Writer::packet(129);
    w.bool(false);
    w
}

pub fn chunk_radius(radius: u8) -> Writer {
    let mut w = Writer::packet(69);
    w.zigzag32(radius.into()).u8(radius);
    w
}

pub fn initialized(me: u64) -> Writer {
    let mut w = Writer::packet(113);
    w.varint64(me);
    w
}

pub fn latency(timestamp: u64) -> Writer {
    let mut w = Writer::packet(115);
    w.bytes(&timestamp.to_le_bytes()).bool(false);
    w
}

pub fn goodbye(message: &str) -> Writer {
    const DISCONNECTED: i32 = 41;
    let mut w = Writer::packet(5);
    w.zigzag32(DISCONNECTED).bool(false).string(message).string("");
    w
}

pub fn chat(name: &str, message: &str) -> Writer {
    const AUTHORED: u8 = 1;
    let mut w = Writer::packet(9);
    w.bool(false).u8(AUTHORED).u8(text_kind::CHAT).string(name).string(message);
    w.string("").string("").bool(false);
    w
}

pub fn loading_screen(step: i32, id: Option<u32>) -> Writer {
    let mut w = Writer::packet(312);
    w.zigzag32(step).bool(id.is_some());
    if let Some(id) = id {
        w.bytes(&id.to_le_bytes());
    }
    w
}

pub fn respawn(position: Vec3, state: u8, me: u64) -> Writer {
    let mut w = Writer::packet(45);
    w.vec3(position).u8(state).varint64(me);
    w
}

pub mod action {
    pub const START_BREAK: i32 = 0;
    pub const ABORT_BREAK: i32 = 1;
    pub const STOP_BREAK: i32 = 2;
    pub const STOP_SLEEPING: i32 = 6;
    pub const RESPAWN: i32 = 7;
    pub const DIMENSION_CHANGE_ACK: i32 = 14;
    pub const CRACK_BREAK: i32 = 18;
    pub const PREDICT_BREAK: i32 = 26;
    pub const CONTINUE_BREAK: i32 = 27;
}

pub fn player_action(me: u64, action: i32, face: i32) -> Writer {
    let mut w = Writer::packet(36);
    w.varint64(me).zigzag32(action).pos(Pos::default()).pos(Pos::default()).zigzag32(face);
    w
}

pub fn subchunk_request(dimension: i32, origin: Pos, heights: impl ExactSizeIterator<Item = i32>) -> Writer {
    let mut w = Writer::packet(175);
    w.zigzag32(dimension).varint(heights.len() as u32);
    for y in heights {
        w.u8(0).u8(y as u8).u8(0);
    }
    for v in [origin.x, origin.y, origin.z] {
        w.bytes(&v.to_le_bytes());
    }
    w
}

// ---- Hands ----

pub fn swing(me: u64) -> Writer {
    let mut w = Writer::packet(44);
    w.u8(1).varint64(me).lf32(0.0).bool(false).u8(0);
    w
}

/// An emote, such as a wave, for the others to see. The server fills in who we are.
pub fn emote(me: u64, id: &str, ticks: u32) -> Writer {
    const UNSAID: u8 = 2;
    let mut w = Writer::packet(138);
    w.varint64(me).string(id).varint(ticks).string("").string("").u8(UNSAID);
    w
}

pub fn equip(me: u64, item: &Item, slot: usize) -> Writer {
    let mut w = Writer::packet(31);
    w.varint64(me);
    item.write(&mut w);
    w.u8(slot as u8).u8(slot as u8).u8(0);
    w
}

fn transaction(kind: u32) -> Writer {
    let mut w = Writer::packet(30);
    w.zigzag32(0).bool(false).varint(kind).varint(0);
    w
}

/// Asks for our whole inventory: this claims that we've lost count of it.
pub fn resend_inventory() -> Writer {
    transaction(1)
}

#[derive(Clone, Copy, Debug)]
pub enum UseOn {
    Block {
        at: Pos,
        face: u8,
        click: Vec3,
        block: u32,
    },
    Air,
    /// Breaks a block, on servers that leave the timing to us.
    Break {
        at: Pos,
        face: u8,
        block: u32,
    },
}

pub fn use_item(on: UseOn, held: usize, item: &Item, me: Vec3) -> Writer {
    let mut w = transaction(2);
    let (action, at, face, click, block) = match on {
        UseOn::Block { at, face, click, block } => (0, at, face, click, block),
        UseOn::Air => (1, Pos::default(), 255, Vec3::default(), 0),
        UseOn::Break { at, face, block } => (2, at, face, Vec3::default(), block),
    };
    w.zigzag32(action).u8(1).pos(at).u8(face).zigzag32(held as i32).u8(0);
    item.write(&mut w);
    w.vec3(me).vec3(click).varint(block).u8(1).u8(0);
    w
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    Interact,
    Attack,
}

pub fn use_on_entity(entity: u64, touch: Touch, held: usize, item: &Item, me: Vec3) -> Writer {
    let mut w = transaction(3);
    w.varint64(entity).zigzag32((touch == Touch::Attack).into()).zigzag32(held as i32).u8(0);
    item.write(&mut w);
    w.vec3(me).vec3(if touch == Touch::Attack { Vec3::default() } else { vec3(0.0, 1.0, 0.0) });
    w
}

pub fn release_item(held: usize, item: &Item, me: Vec3) -> Writer {
    let mut w = transaction(4);
    w.zigzag32(0).zigzag32(held as i32);
    item.write(&mut w);
    w.vec3(me).u8(0);
    w
}

// ---- Moving items about ----

pub fn open_inventory(me: u64) -> Writer {
    let mut w = Writer::packet(33);
    w.u8(6).varint64(me).bool(false);
    w
}

/// Off what we're riding.
pub fn get_off(vehicle: u64) -> Writer {
    let mut w = Writer::packet(33);
    w.u8(3).varint64(vehicle).bool(false);
    w
}

pub fn close_container(window: i32, kind: i32) -> Writer {
    let mut w = Writer::packet(47);
    w.u8(window as u8).u8(kind as u8).bool(false);
    w
}

/// What a request calls each group of slots.
pub mod container {
    pub const ANVIL_INPUT: u8 = 0;
    pub const ANVIL_MATERIAL: u8 = 1;
    pub const ARMOUR: u8 = 6;
    pub const CONTAINER: u8 = 7;
    pub const BREWING_INPUT: u8 = 9;
    pub const BREWING_RESULT: u8 = 10;
    pub const BREWING_FUEL: u8 = 11;
    pub const HOTBAR_AND_INVENTORY: u8 = 12;
    pub const CRAFTING_INPUT: u8 = 13;
    pub const ENCHANTING_INPUT: u8 = 22;
    pub const ENCHANTING_LAPIS: u8 = 23;
    pub const FURNACE_FUEL: u8 = 24;
    pub const FURNACE_INGREDIENT: u8 = 25;
    pub const FURNACE_OUTPUT: u8 = 26;
    pub const HOTBAR: u8 = 28;
    pub const INVENTORY: u8 = 29;
    pub const OFFHAND: u8 = 34;
    pub const TRADE_FIRST: u8 = 47;
    pub const TRADE_SECOND: u8 = 48;
    pub const BARREL: u8 = 58;
    pub const CREATED: u8 = 60;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub kind: u8,
    pub slot: u8,
    pub stack_id: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Put {
        count: u8,
        from: Place,
        to: Place,
    },
    Swap {
        from: Place,
        to: Place,
    },
    Drop {
        count: u8,
        from: Place,
    },
    Consume {
        count: u8,
        from: Place,
    },
    /// Which item goes in each square of the recipe, and how many.
    Craft {
        recipe: u32,
        times: u8,
        squares: Vec<(String, u16)>,
    },
    /// Says which of the things a recipe makes is taken next, counted from 0. For a cake, 1 is the empty buckets.
    Result {
        which: u8,
    },
    /// Takes an offer of a villager so many times, or what a recipe makes of the things in the crafting squares.
    Trade {
        recipe: u32,
        times: u8,
    },
    /// Takes one of the offers of an enchanting table.
    Enchant {
        offer: u32,
    },
    /// Takes what an anvil makes of the things in it. An item without a name keeps none.
    Repair {
        name: String,
    },
}

pub fn item_request(id: i32, changes: &[Change]) -> Writer {
    let mut w = Writer::packet(147);
    w.varint(1).zigzag32(id).varint(changes.len() as u32);
    let place = |w: &mut Writer, p: &Place| {
        w.u8(p.kind).bool(false).u8(p.slot).bytes(&p.stack_id.to_le_bytes());
    };
    for change in changes {
        match change {
            Change::Put { count, from, to } => {
                w.varint(1).u8(1).u8(*count);
                place(&mut w, from);
                place(&mut w, to);
            }
            Change::Swap { from, to } => {
                w.varint(2).u8(2);
                place(&mut w, from);
                place(&mut w, to);
            }
            Change::Drop { count, from } => {
                w.varint(3).u8(3).u8(*count);
                place(&mut w, from);
                w.bool(false);
            }
            Change::Consume { count, from } => {
                w.varint(5).u8(5).u8(*count);
                place(&mut w, from);
            }
            Change::Result { which } => {
                w.varint(6).u8(6).u8(*which);
            }
            Change::Craft { recipe, times, squares } => {
                w.varint(11).u8(13).varint(*recipe).u8(*times).varint(squares.len() as u32);
                for (name, count) in squares {
                    w.varint(1).u8(1).string(name).zigzag32(0).bytes(&count.to_le_bytes());
                }
            }
            Change::Trade { recipe, times } => {
                w.varint(10).u8(12).varint(*recipe).u8(*times);
            }
            Change::Enchant { offer } => {
                w.varint(10).u8(12).varint(*offer).u8(1);
            }
            Change::Repair { .. } => {
                w.varint(13).u8(15).varint(0).bytes(&0i32.to_le_bytes());
            }
        }
    }
    let names: Vec<&String> = changes.iter().filter_map(|c| if let Change::Repair { name } = c { Some(name) } else { None }).collect();
    w.varint(names.len() as u32);
    for name in names {
        w.string(name);
    }
    w.bytes(&0i32.to_le_bytes());
    w
}

// ---- Moving ourselves ----

pub mod button {
    pub const JUMP_DOWN: u32 = 3;
    pub const SPRINT_DOWN: u32 = 4;
    pub const JUMPING: u32 = 6;
    pub const SNEAKING: u32 = 8;
    pub const SNEAK_DOWN: u32 = 9;
    pub const UP: u32 = 10;
    pub const DOWN: u32 = 11;
    pub const LEFT: u32 = 12;
    pub const RIGHT: u32 = 13;
    pub const WANT_UP: u32 = 16;
    pub const WANT_DOWN: u32 = 17;
    pub const SPRINTING: u32 = 20;
    pub const START_SPRINTING: u32 = 25;
    pub const STOP_SPRINTING: u32 = 26;
    pub const START_SNEAKING: u32 = 27;
    pub const STOP_SNEAKING: u32 = 28;
    pub const STOP_SWIMMING: u32 = 30;
    pub const START_JUMPING: u32 = 31;
    pub const BLOCK_ACTION: u32 = 35;
    pub const START_USING_ITEM: u32 = 53;
    pub const COUNT: u32 = 66;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockAction {
    pub action: i32,
    pub at: Pos,
    pub face: i32,
}

pub struct Input<'a> {
    pub pitch: f64,
    pub yaw: f64,
    pub position: Vec3,
    /// Which way we push, relative to where we look: left and forward.
    pub push: (f64, f64),
    /// One bit for each button that's held.
    pub buttons: u128,
    pub tick: u64,
    pub delta: Vec3,
    pub actions: &'a [BlockAction],
}

pub fn input(i: Input) -> Writer {
    let mut w = Writer::packet(144);
    let push = |w: &mut Writer| {
        w.lf32(i.push.0).lf32(i.push.1);
    };
    w.lf32(i.pitch).lf32(i.yaw).vec3(i.position);
    push(&mut w);
    w.lf32(i.yaw).varint(i.buttons.count_ones());
    for button in (0..button::COUNT).filter(|b| i.buttons >> b & 1 == 1) {
        w.zigzag32(button as i32);
    }
    w.varint(1).varint(0).zigzag32(1); // mouse, normal, crosshair
    w.lf32(0.0).lf32(i.yaw).varint64(i.tick).vec3(i.delta);
    w.bool(false).bool(false).bool(!i.actions.is_empty());
    if !i.actions.is_empty() {
        w.varint(i.actions.len() as u32);
        for a in i.actions {
            w.zigzag32(a.action).pos(a.at).zigzag32(a.face);
        }
    }
    w.bool(false).bool(false);
    push(&mut w);
    let turn = i.yaw.to_radians();
    w.vec3(vec3(-turn.sin(), 0.0, turn.cos()));
    push(&mut w);
    w
}
