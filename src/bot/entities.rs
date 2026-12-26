//! What moves around us: mobs, things lying about and other players.

use std::collections::BTreeMap;

use super::Bot;
use super::bag::lasting;
use super::mobs::{Mind, is_shot};
use super::walk::distance;
use crate::game::physics::EYE;
use crate::proto::packets::{Event, Item, MetaValue, Metadata, meta, meta::flag};
use crate::proto::send::{self, Touch};
use crate::proto::{Vec3, vec3};

/// A mob, or something lying about. Its position is at the feet.
#[derive(Clone, Debug)]
pub struct Entity {
    pub unique: i64,
    pub kind: &'static str,
    pub pos: Vec3,
    pub velocity: Vec3,
    pub item: Option<Item>,
    /// The tick it showed up.
    pub born: i64,
    /// The tick we last hit it, and last saw it.
    pub hit: i64,
    pub seen: i64,
    /// Ticks we've been after it without getting to it, and till when we leave it alone because of that.
    pub chased: i64,
    /// How close to it we've got while at it, for one that shoots, and the last tick we were at it.
    pub closest: f64,
    pub fought: i64,
    pub dull: i64,
    pub mind: Mind,
}

/// Where the ticks of air someone has left are in what the server says about them.
const AIR: u32 = 7;

/// By the ids the server gives them for now. Those only go up, so this is also the order they showed up in.
pub type Entities = BTreeMap<u64, Entity>;

/// Someone else in the game. Positions are at eye level.
#[derive(Clone, Debug)]
pub struct Player {
    /// None for someone we've only been told the whereabouts of.
    pub id: Option<u64>,
    pub unique: i64,
    pub name: String,
    pub pos: Vec3,
    pub yaw: Option<f64>,
    /// Out of sight: this is where they were last.
    pub gone: bool,
}

/// The flag of an animal that has just been fed and looks for another.
const IN_LOVE: i64 = 1 << 7;

/// Long ago, for ticks of things that haven't happened.
pub const LONG_AGO: i64 = -100_000;

/// A whole number among the details of someone or something.
pub fn detail(metadata: &Metadata, key: u32) -> Option<i64> {
    metadata.iter().find(|m| m.0 == key).and_then(|m| if let MetaValue::Int(v) = m.1 { Some(v) } else { None })
}

/// Names can carry colour codes, such as "§r".
pub fn plain_name(name: &str) -> String {
    let mut plain = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            plain.push(c);
        }
    }
    plain
}

impl Bot {
    /// Keeps track of who and what is where.
    pub fn track(&self, event: &Event) {
        let tick = self.tick.get();
        match event {
            Event::AddEntity { unique_id, id, kind, position, velocity, metadata, .. } => {
                let kind = lasting(kind.strip_prefix("minecraft:").unwrap_or(kind));
                if is_shot(kind) {
                    self.note_shot(*position, detail(metadata, meta::OWNER));
                    self.note_archer(detail(metadata, meta::OWNER));
                }
                let mut mind = Mind::default();
                mind.read(metadata, tick);
                let (pos, velocity) = (*position, *velocity);
                self.add_entity(
                    *id,
                    Entity {
                        unique: *unique_id,
                        kind,
                        pos,
                        velocity,
                        item: None,
                        born: tick,
                        hit: LONG_AGO,
                        seen: LONG_AGO,
                        chased: 0,
                        closest: f64::INFINITY,
                        fought: LONG_AGO,
                        dull: LONG_AGO,
                        mind,
                    },
                );
                self.note_animal(*id, metadata);
            }
            Event::AddItem { unique_id, id, item, position } => {
                let velocity = Vec3::default();
                self.add_entity(
                    *id,
                    Entity {
                        unique: *unique_id,
                        kind: "item",
                        pos: *position,
                        velocity,
                        item: Some(item.clone()),
                        born: tick,
                        hit: LONG_AGO,
                        seen: LONG_AGO,
                        chased: 0,
                        closest: f64::INFINITY,
                        fought: LONG_AGO,
                        dull: LONG_AGO,
                        mind: Mind::default(),
                    },
                );
            }
            Event::RemoveEntity { unique_id } => {
                self.entities.borrow_mut().retain(|_, e| e.unique != *unique_id);
                self.work.pets.note_gone(*unique_id);
                self.players.borrow_mut().iter_mut().filter(|p| p.unique == *unique_id).for_each(|p| p.gone = true);
            }
            Event::Link { ridden, rider, kind } => self.work.pets.note_link(self.unique.get(), *ridden, *rider, *kind),
            Event::TakeItem { item, taker } => self.pickups.note(*item, *taker),
            Event::MoveEntity { id, position, .. } => {
                if let Some(e) = self.entities.borrow_mut().get_mut(id) {
                    e.pos = *position;
                }
            }
            Event::MoveEntityDelta { id, x, y, z, .. } => {
                if let Some(e) = self.entities.borrow_mut().get_mut(id) {
                    let change = |old: &mut f64, new: Option<f32>| *old = new.map_or(*old, f64::from);
                    change(&mut e.pos.x, *x);
                    change(&mut e.pos.y, *y);
                    change(&mut e.pos.z, *z);
                }
            }
            Event::SetEntityData { id, metadata } => {
                if *id == self.me.get()
                    && let Some(air) = detail(metadata, AIR)
                {
                    self.note_air(air);
                }
                if let Some(e) = self.entities.borrow_mut().get_mut(id) {
                    e.mind.read(metadata, tick);
                }
                self.note_animal(*id, metadata);
            }
            Event::AddPlayer { unique_id, id, name, position, yaw, .. } => {
                let mut players = self.players.borrow_mut();
                players.retain(|p| p.unique != *unique_id);
                // This one message gives the position at the feet, not the eyes.
                let pos = vec3(position.x, position.y + EYE, position.z);
                players.push(Player { id: Some(*id), unique: *unique_id, name: plain_name(name), pos, yaw: Some((*yaw).into()), gone: false });
            }
            Event::MovePlayer { id, position, head_yaw, .. } if *id != self.me.get() => {
                if let Some(p) = self.players.borrow_mut().iter_mut().find(|p| p.id == Some(*id)) {
                    p.pos = *position;
                    p.yaw = Some((*head_yaw).into());
                }
            }
            Event::PlayerList(records) => {
                let mut roster = self.roster.borrow_mut();
                for r in records {
                    roster.retain(|p| p.0 != r.unique_id);
                    roster.push((r.unique_id, plain_name(&r.name)));
                }
            }
            // The server shares where everyone is for its locator bar, so we can find people who are out of sight.
            Event::PlayerLocation { unique_id, position: Some(position) } => {
                let name = self.roster.borrow().iter().find(|p| p.0 == *unique_id).map(|p| p.1.clone());
                let Some(name) = name.filter(|n| **n != *self.life.player()) else { return };
                let mut players = self.players.borrow_mut();
                match players.iter_mut().find(|p| p.unique == *unique_id) {
                    Some(p) if p.gone => p.pos = *position,
                    Some(_) => {}
                    None => players.push(Player { id: None, unique: *unique_id, name, pos: *position, yaw: None, gone: true }),
                }
            }
            _ => {}
        }
    }

    fn add_entity(&self, id: u64, entity: Entity) {
        self.entities.borrow_mut().insert(id, entity);
    }

    /// Whether a sheep has its wool, whether an animal is young or has just been fed, and whether it belongs to someone: tamed, named, on a lead or saddled.
    fn note_animal(&self, id: u64, metadata: &Metadata) {
        let flags = detail(metadata, meta::FLAGS);
        if let Some(flags) = flags {
            let mut shorn = self.work.shorn.borrow_mut();
            if flags & flag::SHEARED != 0 {
                shorn.insert(id);
            } else {
                shorn.remove(&id);
            }
            if let Some(unique) = self.entities.borrow().get(&id).map(|e| e.unique) {
                let mut young = self.work.young.borrow_mut();
                if flags & flag::BABY != 0 {
                    young.insert(unique);
                } else {
                    young.remove(&unique);
                }
                if flags & IN_LOVE != 0 {
                    self.work.pens.note_fed(unique, self.tick.get());
                }
            }
        }
        if let Some(unique) = self.entities.borrow().get(&id).map(|e| e.unique) {
            self.work.pets.note(unique, metadata);
            self.note_job(unique, metadata);
        }
        let named = metadata.iter().any(|(key, value)| *key == meta::NAMETAG && matches!(value, MetaValue::Text(name) if !name.is_empty()));
        if named || flags.is_some_and(|f| f & (flag::TAMED | flag::LEASHED | flag::SADDLED) != 0) {
            self.work.owned.borrow_mut().insert(id);
        }
    }

    /// By name, or the start of one if only one player matches. Someone in view beats a last known position.
    pub fn find_player(&self, name: &str) -> Option<Player> {
        let want = name.to_lowercase();
        let players = self.players.borrow();
        let mut all: Vec<&Player> = players.iter().collect();
        all.sort_by_key(|p| p.gone);
        if let Some(p) = all.iter().find(|p| p.name.to_lowercase() == want) {
            return Some((*p).clone());
        }
        let close: Vec<&&Player> = all.iter().filter(|p| want.chars().count() >= 3 && p.name.to_lowercase().starts_with(&want)).collect();
        let first = close.first()?;
        close.iter().all(|p| p.name == first.name).then(|| (**first).clone())
    }

    /// Someone in view, by their exact name.
    pub fn player_in_view(&self, name: &str) -> Option<Player> {
        self.players.borrow().iter().find(|p| p.name == name && !p.gone).cloned()
    }

    /// From our own body to the nearest point of another, taking it as 0.6 wide and 1.8 tall.
    pub fn reach_to(&self, feet: Vec3) -> f64 {
        let me = self.position.get();
        let dx = ((feet.x - me.x).abs() - 0.3).max(0.0);
        let dz = ((feet.z - me.z).abs() - 0.3).max(0.0);
        let dy = (feet.y - me.y).max(me.y - EYE - feet.y - 1.8).max(0.0);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// Whether nothing solid is between a point and the middle of someone standing there.
    pub fn can_see_from(&self, from: Vec3, feet: Vec3) -> bool {
        let to = vec3(feet.x, feet.y + 1.0, feet.z);
        let steps = (distance(from, to) * 4.0).ceil();
        let world = self.world.borrow();
        (1..steps as i32).all(|i| {
            let t = f64::from(i) / steps;
            let at = |a: f64, b: f64| (a + (b - a) * t).floor() as i32;
            !world.kind(at(from.x, to.x), at(from.y, to.y), at(from.z, to.z)).is_some_and(|k| k.bulk)
        })
    }

    pub fn can_see(&self, feet: Vec3) -> bool {
        self.can_see_from(self.position.get(), feet)
    }

    /// A blow with whatever is in the hand.
    pub fn strike(&self, id: u64) {
        self.send(send::swing(self.me.get()));
        self.send(send::use_on_entity(id, Touch::Attack, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
    }
}
