//! What we notice about ourselves and others while fighting: health, effects, and what other players hold and do.

use std::cell::{Cell, Ref, RefCell};

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{is_spent, wear};
use super::blasts::Armour;
use super::entities::{LONG_AGO, detail};
use super::handover::kind_of;
use super::walk::flat;
use crate::proto::packets::{Attribute, Event, Item, Metadata, animate, entity_event, meta, window};

/// Numbers the game has for effects.
pub mod effect {
    pub const SPEED: i32 = 1;
    pub const SLOWNESS: i32 = 2;
    pub const HASTE: i32 = 3;
    pub const MINING_FATIGUE: i32 = 4;
    pub const STRENGTH: i32 = 5;
    pub const REGENERATION: i32 = 10;
    pub const WEAKNESS: i32 = 18;
    pub const FIRE_RESISTANCE: i32 = 12;
    pub const POISON: i32 = 19;
    pub const WITHER: i32 = 20;
    pub const SLOW_FALLING: i32 = 27;
    pub const BAD_OMEN: i32 = 28;
    pub const VILLAGE_HERO: i32 = 29;
    pub const RAID_OMEN: i32 = 36;
}

/// The flag of a player who crouches.
const SNEAKING: i64 = 1 << 1;

/// A mob that dies within this many ticks of our blow counts as ours.
const KILL_TICKS: i64 = 60;

/// Effects by number: how strong, and until which tick.
type Effects = FxHashMap<i32, (i32, i64)>;

/// What we can tell about another player from what they do.
#[derive(Clone, Debug)]
pub struct Other {
    pub held: &'static str,
    pub offhand: &'static str,
    /// The kind of tool in their hand, if it's about to break.
    pub worn_out: Option<&'static str>,
    /// The server tells this about others only when it changes.
    pub hunger: f64,
    /// Using what's in their hand, such as drawing a bow, since this tick.
    pub using: Option<i64>,
    pub sneaking: bool,
    /// Their shield is up, and since when it last was.
    pub blocking: bool,
    pub raised: i64,
    pub armour: Armour,
    pub health: f64,
    pub absorption: f64,
    /// The tick they last swung at something.
    pub swung: i64,
    /// The tick we last hit them, and last broke their shield's guard with an axe.
    pub hit: i64,
    pub broken: i64,
    /// When a totem last brought them back.
    pub popped: i64,
    /// Down to nothing since this tick. A totem brings them back at once.
    pub down: Option<i64>,
    effects: Effects,
}

impl Default for Other {
    fn default() -> Self {
        Other {
            held: "",
            offhand: "",
            worn_out: None,
            hunger: 20.0,
            using: None,
            sneaking: false,
            blocking: false,
            raised: LONG_AGO,
            armour: Armour::default(),
            health: 20.0,
            absorption: 0.0,
            swung: LONG_AGO,
            hit: LONG_AGO,
            broken: LONG_AGO,
            popped: LONG_AGO,
            down: None,
            effects: Effects::default(),
        }
    }
}

/// How the fighting has gone, for the log.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Tally {
    pub kills: u32,
    pub hits: u32,
    pub crits: u32,
    pub damage: f64,
    pub shots: u32,
    pub blocks: u32,
    pub used: std::collections::BTreeMap<String, u32>,
}

pub struct Senses {
    /// By runtime id.
    others: RefCell<FxHashMap<u64, Other>>,
    effects: RefCell<Effects>,
    /// The ticks we were last hurt, and last stopped something with the shield.
    pub hurt: Cell<i64>,
    pub blocked: Cell<i64>,
    pub tally: RefCell<Tally>,
    /// Our experience level.
    pub level: Cell<i32>,
}

impl Default for Senses {
    fn default() -> Self {
        Senses {
            others: RefCell::default(),
            effects: RefCell::default(),
            hurt: Cell::new(LONG_AGO),
            blocked: Cell::new(LONG_AGO),
            tally: RefCell::default(),
            level: Cell::default(),
        }
    }
}

impl Senses {
    /// Changes what we know about someone.
    pub fn note<T>(&self, id: u64, change: impl FnOnce(&mut Other) -> T) -> T {
        change(self.others.borrow_mut().entry(id).or_default())
    }

    /// What we know about someone, if anything.
    pub fn other(&self, id: u64) -> Option<Ref<'_, Other>> {
        Ref::filter_map(self.others.borrow(), |o| o.get(&id)).ok()
    }

    pub fn forget_effects(&self) {
        self.effects.borrow_mut().clear();
    }
}

/// Whether another player's tool will break before long. The server tells us its wear only when they take it in their hand,
/// not while they work with it, so it's sooner than for our own.
fn is_wearing_out(name: &str, item: &Item) -> bool {
    let (uses, damage) = wear(name, item);
    is_spent(name, item) || uses > 0 && (uses - damage) * 10 <= uses
}

impl Bot {
    /// Takes in what has to do with fighting.
    pub fn feel(&self, event: &Event) {
        let (senses, tick, me) = (&self.senses, self.tick.get(), self.me.get());
        match event {
            Event::AddPlayer { id, held, metadata, .. } => {
                senses.note(*id, |o| o.held = self.bag.name_of(held));
                self.read_flags(*id, metadata);
            }
            Event::SetEntityData { id, metadata } if *id == me => {
                if let Some(flags) = detail(metadata, meta::FLAGS) {
                    self.survival.escapes.is_burning.set(flags & meta::flag::ON_FIRE != 0);
                    self.survival.escapes.is_swimming.set(flags & meta::flag::SWIMMING != 0);
                }
                if let Some(flags) = detail(metadata, meta::FLAGS_EXTENDED) {
                    self.note_sleep(flags & meta::flag_extended::SLEEPING != 0);
                }
            }
            Event::SetEntityData { id, metadata } => self.read_flags(*id, metadata),
            Event::MobEquipment { id, item, window: window::INVENTORY, .. } if *id != me => {
                let name = self.bag.name_of(item);
                let kind = name.rsplit_once('_').and_then(|(_, last)| kind_of(last));
                senses.note(*id, |o| {
                    o.held = name;
                    o.worn_out = kind.filter(|_| is_wearing_out(name, item));
                })
            }
            Event::MobEquipment { id, item, window: window::OFFHAND, .. } if *id != me => senses.note(*id, |o| o.offhand = self.bag.name_of(item)),
            Event::MobArmour { id, worn } if *id != me => senses.note(*id, |o| o.armour = Armour::of(worn.iter().map(|i| (self.bag.name_of(i), i)))),
            Event::MobEffect { id, event, effect, amplifier, duration } => {
                const REMOVE: u8 = 3;
                let apply = |effects: &mut Effects| match *event {
                    REMOVE => _ = effects.remove(effect),
                    _ => _ = effects.insert(*effect, (amplifier + 1, tick + i64::from(*duration).max(0))),
                };
                if *id == me {
                    apply(&mut senses.effects.borrow_mut());
                } else {
                    senses.note(*id, |o| apply(&mut o.effects));
                }
            }
            Event::Attributes { id, attributes } if *id == me => self.read_own(attributes),
            Event::Attributes { id, attributes } if self.players.borrow().iter().any(|p| p.id == Some(*id)) => senses.note(*id, |o| {
                for a in attributes {
                    match a.name.as_str() {
                        "minecraft:health" => o.health = a.value.into(),
                        "minecraft:player.hunger" => o.hunger = a.value.into(),
                        "minecraft:absorption" => o.absorption = a.value.into(),
                        _ => {}
                    }
                }
            }),
            Event::Attributes { id, attributes } => {
                if let Some(e) = self.entities.borrow_mut().get_mut(id)
                    && let Some(health) = attributes.iter().find(|a| a.name == "minecraft:health")
                {
                    e.mind.health = Some(health.value.into());
                }
            }
            Event::Animate { id, action: animate::SWING } if *id != me => senses.note(*id, |o| o.swung = tick),
            // The server shows sparks over whoever was hit critically.
            Event::Animate { id, action: animate::CRITICAL_HIT } if self.survival.just_hit(*id, tick) => senses.tally.borrow_mut().crits += 1,
            Event::Sound { sound, position, .. } if sound == "item.shield.block" && flat(*position, self.position.get()) < 1.0 => {
                senses.blocked.set(tick);
                senses.tally.borrow_mut().blocks += 1;
            }
            Event::EntityEvent { id, event: entity_event::TOTEM, .. } if *id == me => self.used("totem"),
            Event::EntityEvent { id, event: entity_event::TOTEM, .. } => senses.note(*id, |o| o.popped = tick),
            Event::EntityEvent { id, event: entity_event::DEATH, .. }
                if self.entities.borrow_mut().remove(id).is_some_and(|e| tick - e.hit < KILL_TICKS) =>
            {
                senses.tally.borrow_mut().kills += 1;
            }
            _ => {}
        }
    }

    fn read_flags(&self, id: u64, metadata: &Metadata) {
        let (flags, more) = (detail(metadata, meta::FLAGS), detail(metadata, meta::FLAGS_EXTENDED));
        let is_player = self.players.borrow().iter().any(|p| p.id == Some(id));
        if !is_player || flags.is_none() && more.is_none() {
            return;
        }
        self.senses.note(id, |o| {
            if let Some(flags) = flags {
                o.sneaking = flags & SNEAKING != 0;
                o.using = (flags & meta::flag::USING_ITEM != 0).then(|| o.using.unwrap_or(self.tick.get()));
            }
            if let Some(more) = more {
                let was = o.blocking;
                o.blocking = more & (meta::flag_extended::BLOCKING | meta::flag_extended::TRANSITION_BLOCKING) != 0;
                if o.blocking && !was {
                    o.raised = self.tick.get();
                }
            }
        });
    }

    fn read_own(&self, attributes: &[Attribute]) {
        for a in attributes {
            let value = f64::from(a.value);
            match a.name.as_str() {
                "minecraft:health" => self.set_health(value),
                "minecraft:absorption" => self.note_harm(self.absorption.replace(value) - value),
                "minecraft:player.hunger" => self.hunger.set(value),
                "minecraft:player.level" => self.senses.level.set(value as i32),
                _ => {}
            }
        }
    }

    pub fn set_health(&self, value: f64) {
        self.note_harm(self.health.replace(value) - value);
    }

    fn note_harm(&self, harm: f64) {
        if harm > 0.0 {
            self.senses.hurt.set(self.tick.get());
            self.senses.tally.borrow_mut().damage += harm;
        }
    }

    /// Whether we were hurt in the last so many ticks.
    pub fn was_hurt(&self, ticks: i64) -> bool {
        self.tick.get() - self.senses.hurt.get() <= ticks
    }

    /// Notes for the record that something was used up.
    pub fn used(&self, what: impl Into<String>) {
        *self.senses.tally.borrow_mut().used.entry(what.into()).or_default() += 1;
    }

    /// Whether we're under an effect.
    pub fn has_effect(&self, effect: i32) -> bool {
        self.own_effect(effect) > 0
    }

    /// How strong an effect is on us. 0: we're not under it.
    pub fn own_effect(&self, effect: i32) -> i32 {
        self.senses.effects.borrow().get(&effect).filter(|e| e.1 > self.tick.get()).map_or(0, |e| e.0)
    }

    pub fn is_under(&self, id: u64, effect: i32) -> bool {
        self.senses.other(id).is_some_and(|o| o.effects.get(&effect).is_some_and(|e| e.1 > self.tick.get()))
    }

    /// How much faster or slower than usual our effects make us.
    pub fn pace(&self) -> f64 {
        let level = |e| f64::from(self.own_effect(e));
        (1.0 + 0.2 * level(effect::SPEED)) * (1.0 - 0.15 * level(effect::SLOWNESS)).max(0.0)
    }
}
