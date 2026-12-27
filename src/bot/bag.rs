//! What the bot is carrying, and moving it around.
//!
//! Slots 0 to 8 are the hotbar, 9 to 35 the rest of the bag. Armour slots: helmet, chestplate, leggings, boots.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use rustc_hash::FxHashMap;

use super::Bot;
use super::craft::stack_size;
use super::food::meal_points;
use super::script::until;
use crate::game::data::data;
use crate::proto::nbt::Tag;
use crate::proto::packets::{Item, Offer, Response, screen, window};
use crate::proto::send::{self, Change, container};

pub const BAG_SIZE: usize = 36;
pub(super) const WEAPON_SLOT: usize = 0;
const FOOD_SLOT: usize = 1;
pub(super) const BOW_SLOT: usize = 6;
/// How long to wait for the server's answer, in ticks.
const PATIENCE: i64 = 60;
/// And before trying a refused move again.
const SULK: i64 = 600;

// ---- Names ----

/// The names of items by their number on this server.
pub type Names = FxHashMap<i32, &'static str>;

/// Keeps one copy of a name for good. There are only as many as the game has items.
pub fn lasting(name: &str) -> &'static str {
    static OTHERS: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    if let Some(item) = data().item(name) {
        return &item.name;
    }
    let mut others = OTHERS.lock().expect("nothing goes wrong while this is held");
    if let Some(known) = others.get(name) {
        return known;
    }
    let name: &'static str = Box::leak(name.into());
    others.insert(name);
    name
}

/// The list of items the server sends to everyone who joins. Bots on the same server share it.
fn shared_names(list: &[(String, i32)]) -> Arc<Names> {
    static LAST: Mutex<Option<Arc<Names>>> = Mutex::new(None);
    let names: Names = list.iter().map(|(name, id)| (*id, lasting(name.strip_prefix("minecraft:").unwrap_or(name)))).collect();
    let mut last = LAST.lock().expect("nothing goes wrong while this is held");
    match &*last {
        Some(same) if **same == names => same.clone(),
        _ => last.insert(Arc::new(names)).clone(),
    }
}

// ---- What things are worth ----

/// Protection points by material: helmet, chestplate, leggings, boots. Ties are broken by toughness, added as a fraction.
fn armour_points(material: &str) -> Option<[f64; 4]> {
    Some(match material {
        "leather" => [1.0, 3.0, 2.0, 1.0],
        "golden" => [2.0, 5.0, 3.0, 1.0],
        "copper" => [2.0, 4.0, 3.0, 1.0],
        "chainmail" => [2.0, 5.0, 4.0, 1.0],
        "iron" => [2.0, 6.0, 5.0, 2.0],
        "turtle" => [2.0, 0.0, 0.0, 0.0],
        "diamond" => [3.2, 8.2, 6.2, 3.2],
        "netherite" => [3.3, 8.3, 6.3, 3.3],
        _ => return None,
    })
}

const PIECES: [&str; 4] = ["helmet", "chestplate", "leggings", "boots"];

/// The slot a piece of armour goes in and what it's worth there.
pub fn armour_of(name: &str) -> Option<(usize, f64)> {
    let (material, piece) = name.rsplit_once('_')?;
    let slot = PIECES.iter().position(|&p| p == piece)?;
    Some((slot, armour_points(material)?[slot]))
}

/// The same, but a piece about to break is worth less than any other.
fn worth_wearing(name: &str, item: &Item) -> Option<(usize, f64)> {
    let (slot, points) = armour_of(name)?;
    Some((slot, if is_spent(name, item) { points * 0.01 } else { points }))
}

/// A few more hits and it breaks.
pub(super) fn is_spent(name: &str, item: &Item) -> bool {
    const LAST_HITS: i32 = 12;
    let (uses, damage) = wear(name, item);
    uses > 0 && uses - damage <= LAST_HITS
}

/// The name somebody gave an item. Empty: none.
pub(super) fn own_name(item: &Item) -> String {
    let details = item.details();
    let name = details.as_ref().and_then(|d| match d.get("display")?.get("Name")? {
        Tag::String(name) => Some(name.to_string()),
        _ => None,
    });
    name.unwrap_or_default()
}

/// Too good to break: with a few more hits left, an enchanted or named item is put by until it's repaired.
pub(super) fn is_put_by(name: &str, item: &Item) -> bool {
    is_spent(name, item) && (!enchantments(item).is_empty() || !own_name(item).is_empty())
}

pub fn weapon_score(name: &str) -> f64 {
    let material = |m: &str| match m {
        "wooden" | "golden" => 1.0,
        "stone" | "copper" => 2.0,
        "iron" => 3.0,
        "diamond" => 4.0,
        "netherite" => 5.0,
        _ => f64::NEG_INFINITY,
    };
    let score = match name.rsplit_once('_') {
        _ if name == "trident" => 8.0,
        _ if name == "mace" => 7.0,
        Some((m, "sword")) => 4.0 + material(m),
        Some((m, "axe")) => 3.0 + material(m),
        _ => 0.0,
    };
    score.max(0.0)
}

/// Hunger points restored by what's safe to eat.
pub(super) fn food_points(name: &str) -> f64 {
    match name {
        "rabbit_stew" => 10.0,
        "golden_carrot" => 9.0,
        "cooked_beef" | "cooked_porkchop" | "pumpkin_pie" => 8.0,
        "cooked_mutton" | "cooked_chicken" | "cooked_salmon" | "mushroom_stew" | "beetroot_soup" => 6.0,
        "baked_potato" | "cooked_rabbit" | "cooked_cod" | "bread" => 5.0,
        "apple" => 4.0,
        "carrot" | "beef" | "porkchop" | "rabbit" => 3.0,
        "mutton" | "cod" | "salmon" | "melon_slice" | "cookie" | "sweet_berries" | "glow_berries" => 2.0,
        "beetroot" | "potato" | "dried_kelp" | "tropical_fish" => 1.0,
        _ => 0.0,
    }
}

/// Where the food goes in a smoker's screen. The rest of it is numbered like a furnace's.
pub(super) const SMOKER_INGREDIENT: u8 = 46;
/// The same for the ore in a blast furnace.
pub(super) const BLAST_INGREDIENT: u8 = 45;

/// Whether it's worth far more cooked. We eat it only when we're starving.
pub(super) fn is_raw(name: &str) -> bool {
    matches!(name, "beef" | "porkchop" | "rabbit" | "mutton" | "cod" | "salmon" | "potato")
}

/// Starving, or hurt with nothing healing by itself: then even rotten flesh is better than none.
fn takes_risks(hunger: f64, health: f64) -> bool {
    hunger <= 6.0 || health <= 10.0 && hunger < 18.0
}

/// Things that can make you ill, for when there's nothing else. What's poisonous isn't in here.
fn risky_food(name: &str) -> f64 {
    match name {
        "rotten_flesh" => 4.0,
        "chicken" => 2.0,
        _ => 0.0,
    }
}

/// What's safe comes first, and what could make us ill counts for far less, but for more than nothing.
fn last_resort_points(name: &str) -> f64 {
    match food_points(name) {
        0.0 => risky_food(name) / 10.0,
        safe => safe,
    }
}

fn healing_food(name: &str) -> f64 {
    match name {
        "enchanted_golden_apple" => 9.0,
        "golden_apple" => 8.0,
        _ => 0.0,
    }
}

/// Whether something lying on the ground is worth walking over to.
pub fn is_useful(name: &str) -> bool {
    matches!(name, "bow" | "arrow" | "shield" | "string" | "feather")
        || armour_of(name).is_some()
        || weapon_score(name) > 0.0
        || food_points(name) > 0.0
        || healing_food(name) > 0.0
}

/// "stone_pickaxe" as "stone pickaxe".
pub fn spaced(name: &str) -> String {
    name.replace('_', " ")
}

// ---- The bag ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Bag(usize),
    Armour(usize),
    Offhand,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Best {
    pub slot: usize,
    pub score: f64,
    pub name: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub window: i32,
    pub kind: i32,
}

/// A request that waits for the server's answer. There is only ever one.
struct Request {
    id: i32,
    what: String,
    until: i64,
    then: Then,
}

type MoveKey = (Slot, Slot, Option<i32>, Option<i32>);

enum Then {
    Moved {
        from: Slot,
        to: Slot,
        source: Item,
        there: Item,
        key: MoveKey,
    },
    /// `made`: what a slot holds that was empty before.
    Told {
        made: Option<Item>,
        answer: Rc<Cell<Option<bool>>>,
    },
}

#[derive(Default)]
pub struct Bag {
    names: RefCell<Arc<Names>>,
    items: RefCell<Vec<Item>>,
    armour: RefCell<Vec<Item>>,
    /// A shield, if we have one.
    offhand: RefCell<Item>,
    pub held: Cell<usize>,
    /// When we last chose that ourselves.
    held_at: Cell<Option<i64>>,
    /// The server has told us what's in it.
    pub ready: Cell<bool>,
    pub screen: Cell<Option<Screen>>,
    /// What's in the furnace or chest that's open.
    container: RefCell<Vec<Item>>,
    /// What the enchanting table that's open offers.
    offers: RefCell<Vec<Offer>>,
    /// The numbers of the open screen: for a brewing stand the ticks left, and how many more times its fuel will do.
    dials: Cell<[i32; 2]>,
    /// What's in the brewing stand that's open is ours, so it comes back when we're told to stop.
    pub(super) is_brewing: Cell<bool>,
    /// Close the screen as soon as the server has answered: something is on its way into it.
    closing: Cell<bool>,
    /// Sent as soon as the screen is open.
    after_open: RefCell<Option<(i32, Change)>>,
    request: RefCell<Option<Request>>,
    last_id: Cell<i32>,
    failed: RefCell<FxHashMap<MoveKey, i64>>,
    refreshed: Cell<i64>,
    refresh_wanted: Cell<bool>,
}

/// What we hold once the server has named a slot, and whether to tell it ours again. It names one along with every change
/// to our bag, so just after a switch that may still be the old one. Believing it, we'd dig with a sword and think it's an
/// axe.
fn settle_held(ours: usize, chosen_ago: Option<i64>, named: usize) -> (usize, bool) {
    const CROSSING: i64 = 40;
    if named != ours && chosen_ago.is_some_and(|t| t < CROSSING) { (ours, true) } else { (named, false) }
}

impl Bag {
    pub fn new() -> Bag {
        Bag {
            items: RefCell::new(vec![Item::default(); BAG_SIZE]),
            armour: RefCell::new(vec![Item::default(); 4]),
            last_id: Cell::new(1),
            ..Default::default()
        }
    }

    pub fn learn_names(&self, list: &[(String, i32)]) {
        *self.names.borrow_mut() = shared_names(list);
    }

    pub fn names(&self) -> Arc<Names> {
        self.names.borrow().clone()
    }

    pub fn items(&self) -> Ref<'_, Vec<Item>> {
        self.items.borrow()
    }

    pub fn container(&self) -> Ref<'_, Vec<Item>> {
        self.container.borrow()
    }

    /// Empty for no item at all.
    pub fn name_of(&self, item: &Item) -> &'static str {
        if item.is_empty() {
            return "";
        }
        self.names.borrow().get(&item.id).copied().unwrap_or_else(|| lasting(&format!("item_{}", item.id)))
    }

    pub fn item(&self, slot: Slot) -> Item {
        match slot {
            Slot::Bag(i) => self.items.borrow()[i].clone(),
            Slot::Armour(i) => self.armour.borrow()[i].clone(),
            Slot::Offhand => self.offhand.borrow().clone(),
        }
    }

    pub(super) fn set(&self, slot: Slot, item: Item) {
        match slot {
            Slot::Bag(i) => self.items.borrow_mut()[i] = item,
            Slot::Armour(i) => self.armour.borrow_mut()[i] = item,
            Slot::Offhand => *self.offhand.borrow_mut() = item,
        }
    }

    pub fn put_in_slot(&self, slot: usize, item: Item) {
        self.set(Slot::Bag(slot), item);
    }

    pub fn name_in(&self, slot: Slot) -> &'static str {
        match slot {
            Slot::Bag(i) => self.name_of(&self.items.borrow()[i]),
            Slot::Armour(i) => self.name_of(&self.armour.borrow()[i]),
            Slot::Offhand => self.name_of(&self.offhand.borrow()),
        }
    }

    pub fn held_item(&self) -> Item {
        self.item(Slot::Bag(self.held.get()))
    }

    pub fn held_name(&self) -> &'static str {
        self.name_in(Slot::Bag(self.held.get()))
    }

    /// The names of what's in each slot, empty for nothing.
    pub fn slot_names(&self) -> Vec<&'static str> {
        self.items.borrow().iter().map(|i| self.name_of(i)).collect()
    }

    pub fn armour_names(&self) -> [&'static str; 4] {
        std::array::from_fn(|i| self.name_in(Slot::Armour(i)))
    }

    /// The first slot with an item whose name will do.
    pub fn find(&self, test: impl Fn(&'static str) -> bool) -> Option<usize> {
        self.items.borrow().iter().position(|i| !i.is_empty() && test(self.name_of(i)))
    }

    pub fn has(&self, name: &str) -> Option<usize> {
        self.find(|n| n == name)
    }

    /// How many there are of everything whose name will do.
    pub fn count(&self, test: impl Fn(&'static str) -> bool) -> u32 {
        self.items.borrow().iter().filter(|i| !i.is_empty() && test(self.name_of(i))).map(|i| u32::from(i.count)).sum()
    }

    pub fn free_slot(&self) -> Option<usize> {
        self.items.borrow().iter().position(Item::is_empty)
    }

    pub fn free_slots(&self) -> usize {
        self.items.borrow().iter().filter(|i| i.is_empty()).count()
    }

    /// The slot that scores highest, of those above nothing.
    pub fn best(&self, score: impl Fn(&'static str) -> f64) -> Option<Best> {
        let mut found: Option<Best> = None;
        for (slot, item) in self.items.borrow().iter().enumerate() {
            let name = self.name_of(item);
            let score = if name.is_empty() { 0.0 } else { score(name) };
            if score > 0.0 && found.is_none_or(|f| score > f.score) {
                found = Some(Best { slot, score, name });
            }
        }
        found
    }

    /// Whether something on the ground would be an improvement. The rest is left for others.
    pub fn wants(&self, name: &str) -> bool {
        if let Some((slot, score)) = armour_of(name) {
            let worn = armour_of(self.name_in(Slot::Armour(slot))).map_or(0.0, |a| a.1);
            let carried = self.best(|n| armour_of(n).filter(|a| a.0 == slot).map_or(0.0, |a| a.1)).map_or(0.0, |b| b.score);
            return score > worn.max(carried);
        }
        let score = weapon_score(name);
        if score > 0.0 {
            return score > self.best(weapon_score).map_or(0.0, |b| b.score);
        }
        is_useful(name)
    }

    pub fn has_shield(&self) -> bool {
        self.name_in(Slot::Offhand) == "shield"
    }

    /// The hunger that all we have ready to eat would make up for.
    pub fn meals(&self) -> f64 {
        self.items.borrow().iter().map(|i| meal_points(self.name_of(i)) * f64::from(i.count)).sum()
    }

    pub fn meal(&self) -> Option<Best> {
        self.best(food_points)
    }

    pub fn healing_food(&self) -> Option<Best> {
        self.best(healing_food)
    }

    /// Whatever fills us at all, raw or not.
    pub fn any_food(&self) -> Option<Best> {
        self.best(food_points)
    }

    /// The same, and with nothing safe, what could make us ill.
    pub fn last_resort(&self) -> Option<Best> {
        self.best(last_resort_points)
    }

    /// The best thing to eat now. `keep`: what we've been told to bring, so not that.
    pub fn food(&self, hunger: f64, health: f64, keep: impl Fn(&str) -> bool) -> Option<Best> {
        let healing = || self.healing_food();
        if health <= 8.0
            && let Some(food) = healing()
        {
            return Some(food);
        }
        let hungry = hunger <= 6.0;
        // Raw meat is worth far more cooked, and may be what we're out collecting.
        self.best(|n| if keep(n) { 0.0 } else { meal_points(n) })
            .or_else(|| hungry.then(|| self.best(food_points)).flatten())
            .or_else(healing)
            .or_else(|| takes_risks(hunger, health).then(|| self.best(risky_food)).flatten())
    }

    pub(super) fn offers(&self) -> Vec<Offer> {
        self.offers.borrow().clone()
    }

    pub(super) fn dials(&self) -> [i32; 2] {
        self.dials.get()
    }

    fn is_open(&self, kind: i32) -> bool {
        self.screen.get().is_some_and(|s| s.kind == kind)
    }

    /// Whether the open screen is one that loses, or leaves behind, what we don't take out again.
    fn is_table_open(&self) -> bool {
        self.is_open(screen::ENCHANTING) || self.is_brewing.get() && self.is_open(screen::BREWING)
    }

    // ---- What the server tells us ----

    pub fn on_dial(&self, property: i32, value: i32) {
        let mut dials = self.dials.get();
        if let Some(dial) = usize::try_from(property).ok().and_then(|i| dials.get_mut(i)) {
            *dial = value;
        }
        self.dials.set(dials);
    }

    pub fn on_offers(&self, offers: Vec<Offer>) {
        *self.offers.borrow_mut() = offers;
    }

    pub fn on_content(&self, window: i32, items: Vec<Item>) {
        if self.screen.get().is_some_and(|s| s.window == window) {
            *self.container.borrow_mut() = items;
            return;
        }
        let fit = |mut items: Vec<Item>, size: usize| {
            items.resize(size, Item::default());
            items
        };
        match window {
            window::INVENTORY => {
                *self.items.borrow_mut() = fit(items, BAG_SIZE);
                self.ready.set(true);
            }
            window::ARMOUR => *self.armour.borrow_mut() = fit(items, 4),
            window::OFFHAND => *self.offhand.borrow_mut() = items.into_iter().next().unwrap_or_default(),
            _ => {}
        }
    }

    pub fn on_slot(&self, window: i32, slot: usize, item: Item) {
        if self.screen.get().is_some_and(|s| s.window == window) {
            let mut container = self.container.borrow_mut();
            if slot >= container.len() && slot < 256 {
                container.resize(slot + 1, Item::default());
            }
            if let Some(place) = container.get_mut(slot) {
                *place = item;
            }
            return;
        }
        match window {
            window::INVENTORY if slot < BAG_SIZE => self.set(Slot::Bag(slot), item),
            window::ARMOUR if slot < 4 => self.set(Slot::Armour(slot), item),
            window::OFFHAND if slot == 0 => self.set(Slot::Offhand, item),
            _ => {}
        }
    }

    // ---- Requests ----

    pub fn is_waiting(&self) -> bool {
        self.request.borrow().is_some()
    }

    fn new_id(&self) -> i32 {
        // Request ids are negative and odd.
        self.last_id.set(self.last_id.get() - 2);
        self.last_id.get()
    }

    /// The id the next request will have. What a recipe makes goes by that until the server gives it one of its own.
    pub fn next_id(&self) -> i32 {
        self.last_id.get() - 2
    }

    pub fn describe(&self, full: bool) -> String {
        let list = |names: Vec<String>| if names.is_empty() { "nothing".to_owned() } else { names.join(", ") };
        let worn = self.armour_names().into_iter().filter(|n| !n.is_empty()).map(str::to_owned).collect();
        let held = self.held_name();
        let mut text = format!("Wearing: {}. Holding: {}.", list(worn), if held.is_empty() { "nothing" } else { held });
        if full {
            let count = |i: &Item| if i.count > 1 { format!("{} x{}", self.name_of(i), i.count) } else { self.name_of(i).to_owned() };
            text += &format!(" Carrying: {}.", list(self.items.borrow().iter().filter(|i| !i.is_empty()).map(count).collect()));
        }
        text
    }
}

/// How worn an item is: the uses a new one has and how many of those are gone.
pub fn wear(name: &str, item: &Item) -> (i32, i32) {
    let uses = data().item(name).map_or(0, |i| i.uses);
    let damage = if uses > 0 { item.details().and_then(|d| d.get("Damage")?.int()).unwrap_or(0) as i32 } else { 0 };
    (uses, damage)
}

/// The number the game has for the enchantment.
pub const EFFICIENCY: i64 = 15;

/// The enchantments on an item, by number, and their levels.
pub fn enchantments(item: &Item) -> Vec<(i64, i32)> {
    let details = item.details();
    let Some(Tag::List(list)) = details.as_ref().and_then(|d| d.get("ench")) else { return Vec::new() };
    let int = |e: &Tag, name| e.get(name).and_then(Tag::int);
    list.iter().filter_map(|e| Some((int(e, "id")?, int(e, "lvl")?.clamp(0, 10) as i32))).collect()
}

/// The level of an enchantment on an item. 0: it hasn't got it.
pub fn enchantment(item: &Item, id: i64) -> i32 {
    enchantments(item).into_iter().find(|e| e.0 == id).map_or(0, |e| e.1)
}

/// The name of a slot in a request while a screen is open, when all of ours have the same.
pub fn open_place(bag: &Bag, slot: usize) -> send::Place {
    send::Place { kind: container::HOTBAR_AND_INVENTORY, slot: slot as u8, stack_id: bag.items.borrow()[slot].stack_id.unwrap_or(0) }
}

/// What a request calls a slot of an enchanting table, or of a brewing stand but for its fuel.
pub(super) fn table_place(kind: i32, slot: usize, stack_id: i32) -> Option<send::Place> {
    let (kind, slot) = match (kind, slot) {
        (screen::ENCHANTING, 0) => (container::ENCHANTING_INPUT, 14),
        (screen::ENCHANTING, 1) => (container::ENCHANTING_LAPIS, 15),
        (screen::BREWING, 0) => (container::BREWING_INPUT, 0),
        (screen::BREWING, 1..=3) => (container::BREWING_RESULT, slot as u8),
        _ => return None,
    };
    Some(send::Place { kind, slot, stack_id })
}

fn place(bag: &Bag, slot: Slot) -> send::Place {
    let stack_id = bag.item(slot).stack_id.unwrap_or(0);
    let (kind, slot) = match slot {
        Slot::Bag(i) => (if i < 9 { container::HOTBAR } else { container::INVENTORY }, i),
        Slot::Armour(i) => (container::ARMOUR, i),
        // Requests call the one slot of the off hand slot 1.
        Slot::Offhand => (container::OFFHAND, 1),
    };
    send::Place { kind, slot: slot as u8, stack_id }
}

impl Bot {
    /// Has the server send our whole bag again, at most once a second.
    pub fn refresh_bag(&self) {
        self.bag.refresh_wanted.set(true);
        self.mind_bag();
    }

    /// Sees to what has waited long enough. Called every tick.
    pub fn mind_bag(&self) {
        let (bag, tick) = (&self.bag, self.tick.get());
        if bag.closing.get() && !bag.is_waiting() {
            self.close_screen();
        }
        if bag.refresh_wanted.get() && tick - bag.refreshed.get() >= 20 {
            bag.refresh_wanted.set(false);
            bag.refreshed.set(tick);
            self.send(send::resend_inventory());
        }
        if bag.request.borrow().as_ref().is_some_and(|r| tick > r.until) {
            let request = bag.request.take().expect("it was there just now");
            self.log(format!("Inventory: no answer about {}", request.what));
            match request.then {
                Then::Moved { key, .. } => {
                    bag.failed.borrow_mut().insert(key, tick);
                    bag.after_open.take();
                    self.close_screen();
                }
                Then::Told { answer, .. } => {
                    self.refresh_bag();
                    answer.set(Some(false));
                }
            }
        }
    }

    /// Moves a stack to another slot, swapping if something is there already. Returns whether it has asked for that.
    pub fn move_item(&self, from: Slot, to: Slot, what: String) -> bool {
        let bag = &self.bag;
        let (source, there) = (bag.item(from), bag.item(to));
        // A refused move is worth trying again once either item has changed.
        let key = (from, to, source.stack_id, there.stack_id);
        let tick = self.tick.get();
        // Things only move about once nothing is left on a table, as moving ends with closing the screen.
        // A brewing stand keeps what's in it, and goes on meanwhile.
        if bag.is_open(screen::BREWING) {
            if !bag.is_waiting() {
                self.leave_screen();
            }
            return false;
        }
        if bag.is_table_open() {
            self.close_screen();
            return false;
        }
        if bag.is_waiting() || source.is_empty() || bag.failed.borrow().get(&key).is_some_and(|&at| tick - at < SULK) {
            return false;
        }
        let (mut a, mut b) = (place(bag, from), place(bag, to));
        if matches!((from, to), (Slot::Bag(_), Slot::Bag(_))) {
            a.kind = container::HOTBAR_AND_INVENTORY;
            b.kind = container::HOTBAR_AND_INVENTORY;
        }
        let change = if there.is_empty() { Change::Put { count: source.count as u8, from: a, to: b } } else { Change::Swap { from: a, to: b } };
        let id = bag.new_id();
        *bag.request.borrow_mut() = Some(Request { id, what, until: tick + PATIENCE, then: Then::Moved { from, to, source, there, key } });
        // Moves are only reliable with the inventory screen open, as for a player.
        if bag.screen.get().is_some() {
            self.send(send::item_request(id, &[change]));
        } else {
            *bag.after_open.borrow_mut() = Some((id, change));
            self.send(send::open_inventory(self.me.get()));
        }
        true
    }

    /// Sends any request about items and waits for the answer. `made`: the item this creates, so that we know what's in
    /// its new slot.
    pub async fn ask(&self, changes: Vec<Change>, what: String, made: Option<Item>) -> bool {
        let bag = &self.bag;
        until(80, || !bag.is_waiting()).await;
        let from_furnace = |c: &Change| matches!(c, Change::Put { from, .. } if from.kind == container::FURNACE_OUTPUT);
        let made = if changes.iter().any(from_furnace) { bag.container.borrow().get(2).cloned() } else { made };
        let answer = Rc::new(Cell::new(None));
        let id = bag.new_id();
        let then = Then::Told { made, answer: answer.clone() };
        *bag.request.borrow_mut() = Some(Request { id, what, until: self.tick.get() + PATIENCE, then });
        self.send(send::item_request(id, &changes));
        until(80, || answer.get().is_some()).await;
        answer.get().unwrap_or(false)
    }

    /// Opens our own inventory screen, for a move that wants it open.
    pub async fn open_bag(&self) {
        if self.bag.screen.get().is_none() {
            self.send(send::open_inventory(self.me.get()));
            until(30, || self.bag.screen.get().is_some()).await;
        }
    }

    /// Closes whatever screen is open. What's still on an enchanting table then would be lost, so that comes back first, and
    /// so do our bottles from a brewing stand.
    pub fn close_screen(&self) {
        let is_table = self.bag.is_table_open();
        // Something may be on its way there: then it's closed once the server has answered.
        self.bag.closing.set(is_table && self.bag.is_waiting());
        if self.bag.closing.get() {
            return;
        }
        if is_table {
            self.clear_table();
        }
        self.bag.is_brewing.set(false);
        self.leave_screen();
    }

    /// Closes the screen and leaves everything as it is.
    pub(super) fn leave_screen(&self) {
        self.bag.dials.set([0; 2]);
        if let Some(screen) = self.bag.screen.take() {
            self.send(send::close_container(screen.window, screen.kind));
        }
    }

    /// Takes back what's on the table that's open.
    fn clear_table(&self) {
        let kind = self.bag.screen.get().map_or(screen::ENCHANTING, |s| s.kind);
        let mut taken = Vec::new();
        let mut changes = Vec::new();
        for (slot, item) in self.bag.container().iter().enumerate().filter(|s| !s.1.is_empty()) {
            let Some(from) = table_place(kind, slot, item.stack_id.unwrap_or(0)) else { continue };
            let count = item.count as u8;
            let most = stack_size(self.bag.name_of(item));
            let fits =
                |s: usize, i: &Item| !taken.contains(&s) && (i.is_empty() || i.id == item.id && i.meta == item.meta && i.count + item.count <= most);
            let to = self.bag.items().iter().enumerate().position(|(s, i)| fits(s, i));
            changes.push(match to {
                Some(to) => {
                    taken.push(to);
                    Change::Put { count, from, to: open_place(&self.bag, to) }
                }
                // On the ground it can be picked up again.
                None => Change::Drop { count, from },
            });
        }
        if !changes.is_empty() {
            self.send(send::item_request(self.bag.new_id(), &changes));
            self.refresh_bag();
        }
    }

    pub fn on_screen(&self, screen: Screen) {
        self.bag.container.borrow_mut().clear();
        self.bag.screen.set(Some(screen));
        if let Some((id, change)) = self.bag.after_open.take() {
            self.send(send::item_request(id, &[change]));
        }
    }

    /// The server's answer to a request.
    pub fn on_response(&self, r: &Response) {
        let bag = &self.bag;
        if bag.request.borrow().as_ref().is_none_or(|q| q.id != r.request_id) {
            return;
        }
        let Request { what, then, .. } = bag.request.take().expect("it was there just now");
        let ok = r.status == 0;
        match then {
            Then::Moved { from, to, source, there, key } => {
                self.close_screen();
                if !ok {
                    self.log(format!("Inventory: the server refused {what} ({})", r.status));
                    bag.failed.borrow_mut().insert(key, self.tick.get());
                    self.refresh_bag();
                    return;
                }
                // Use the items as they were when we asked: the server may have sent updates for some of these slots.
                bag.set(from, there);
                bag.set(to, source);
                bag.note_changes(r, None);
                self.log(format!("Inventory: {what}"));
                if [from, to].contains(&Slot::Bag(bag.held.get())) {
                    self.hold_slot(bag.held.get());
                }
            }
            Then::Told { made, answer } => {
                if ok {
                    bag.note_changes(r, made.as_ref());
                    // How worn it is now, for one, only the server knows.
                    if made.is_some_and(|m| m.extra != Item::default().extra) {
                        self.refresh_bag();
                    }
                    self.log(format!("Inventory: {what}"));
                } else {
                    self.log(format!("Inventory: the server refused: {what} ({})", r.status));
                    self.refresh_bag();
                }
                answer.set(Some(ok));
            }
        }
    }

    pub fn hold_slot(&self, slot: usize) {
        self.bag.held.set(slot);
        self.bag.held_at.set(Some(self.tick.get()));
        self.tell_held();
    }

    fn tell_held(&self) {
        let slot = self.bag.held.get();
        self.send(send::equip(self.me.get(), &self.bag.item(Slot::Bag(slot)), slot));
    }

    pub fn on_held(&self, named: usize) {
        let chosen_ago = self.bag.held_at.get().map(|at| self.tick.get() - at);
        let (held, tell_again) = settle_held(self.bag.held.get(), chosen_ago, named.min(8));
        self.bag.held.set(held);
        if tell_again {
            self.tell_held();
        }
    }

    // ---- Choices ----

    /// Puts on anything better than what's worn. Returns whether it has started a move, as do the next few.
    pub fn wear_best(&self) -> bool {
        // Piglins leave whoever wears gold alone.
        let is_gold = |name: &str| name.starts_with("golden_");
        let is_calming = self.is_in_nether() && (0..4).any(|i| is_gold(self.bag.name_in(Slot::Armour(i))));
        if self.is_in_nether() && !is_calming && self.wear_gold() {
            return true;
        }
        (0..4).any(|i| {
            let name = self.bag.name_in(Slot::Armour(i));
            let worn = worth_wearing(name, &self.bag.armour.borrow()[i]).map_or(0.0, |w| w.1);
            // An elytra stays on, but a pumpkin or a head is no use.
            if name == "elytra" || is_calming && is_gold(name) {
                return false;
            }
            let better = {
                let items = self.bag.items();
                let worth = |(slot, item)| Some((slot, worth_wearing(self.bag.name_of(item), item).filter(|w| w.0 == i)?.1));
                let ours = |b: &(usize, f64)| !self.owed.holds(self.bag.name_of(&items[b.0]));
                items.iter().enumerate().filter_map(worth).filter(|b| b.1 > worn).filter(ours).max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
            };
            better.is_some_and(|(slot, _)| {
                let what = format!("put on {}", self.bag.name_in(Slot::Bag(slot)));
                self.move_item(Slot::Bag(slot), Slot::Armour(i), what)
            })
        })
    }

    /// Puts on the piece of golden armour that costs us the least protection.
    fn wear_gold(&self) -> bool {
        let best = {
            let (items, armour) = (self.bag.items(), self.bag.armour.borrow());
            let loss = |(slot, item): (usize, &Item)| {
                let name = self.bag.name_of(item);
                let (i, points) = worth_wearing(name, item).filter(|_| name.starts_with("golden_") && !is_spent(name, item) && !self.owed.holds(name))?;
                let worn = self.bag.name_of(&armour[i]);
                (worn != "elytra").then(|| (slot, i, worth_wearing(worn, &armour[i]).map_or(0.0, |w| w.1) - points))
            };
            items.iter().enumerate().filter_map(loss).min_by(|a, b| a.2.total_cmp(&b.2))
        };
        best.is_some_and(|(slot, i, _)| self.move_item(Slot::Bag(slot), Slot::Armour(i), format!("put on {}", self.bag.name_in(Slot::Bag(slot)))))
    }

    /// Whether something we wear is about to break.
    pub(super) fn is_armour_spent(&self) -> bool {
        self.bag.armour.borrow().iter().any(|i| is_spent(self.bag.name_of(i), i))
    }

    /// Puts a shield in the off hand.
    pub fn ready_shield(&self) -> bool {
        self.bag.name_in(Slot::Offhand).is_empty()
            && !self.owed.holds("shield")
            && self.bag.has("shield").is_some_and(|slot| self.move_item(Slot::Bag(slot), Slot::Offhand, "shield in the off hand".into()))
    }

    /// Keeps the best weapon in the first slot of the hotbar.
    pub fn ready_weapon(&self) -> bool {
        let best = {
            let items = self.bag.items();
            let score = |slot: usize| {
                let name = self.bag.name_of(&items[slot]);
                let score = weapon_score(name);
                // One that's put by is still better than our fists.
                if score > 0.0 && is_put_by(name, &items[slot]) { score * 0.01 } else { score }
            };
            let there = score(WEAPON_SLOT);
            (0..BAG_SIZE).map(|s| (s, score(s))).filter(|s| s.1 > there).max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        };
        best.is_some_and(|(slot, _)| {
            self.move_item(Slot::Bag(slot), Slot::Bag(WEAPON_SLOT), format!("{} ready to use", self.bag.name_in(Slot::Bag(slot))))
        })
    }

    pub fn hold_weapon(&self) {
        if self.bag.held.get() != WEAPON_SLOT {
            self.hold_slot(WEAPON_SLOT);
        }
    }

    /// Gets what's in a slot into the hand, by way of a slot of the hotbar if need be. Returns whether it's held.
    pub fn bring_to_hand(&self, slot: usize, hotbar: usize, what: impl FnOnce() -> String) -> bool {
        if slot >= 9 {
            self.move_item(Slot::Bag(slot), Slot::Bag(hotbar), what());
            return false;
        }
        if self.bag.held.get() != slot {
            self.hold_slot(slot);
        }
        true
    }

    pub fn hold_bow(&self) -> bool {
        self.bag.has("bow").is_some_and(|slot| self.bring_to_hand(slot, BOW_SLOT, || "bow ready to use".into()))
    }

    pub fn hold_food(&self, food: Best) -> bool {
        self.bring_to_hand(food.slot, FOOD_SLOT, || format!("{} ready to eat", food.name))
    }
}

impl Bag {
    /// Takes over the counts and stack ids of the slots that an answer lists. Later requests must quote those ids.
    fn note_changes(&self, r: &Response, made: Option<&Item>) {
        for c in &r.containers {
            for s in &c.slots {
                // The slots of an enchanting table go by numbers of their own.
                let is_table = matches!(c.kind, container::ENCHANTING_INPUT | container::ENCHANTING_LAPIS);
                let i = usize::from(s.slot).saturating_sub(if is_table { 14 } else { 0 });
                let mut container = self.container.borrow_mut();
                let (mut items, mut armour, mut offhand);
                let place: Option<&mut Item> = match c.kind {
                    container::ARMOUR => {
                        armour = self.armour.borrow_mut();
                        armour.get_mut(i)
                    }
                    container::HOTBAR | container::INVENTORY | container::HOTBAR_AND_INVENTORY => {
                        items = self.items.borrow_mut();
                        items.get_mut(i)
                    }
                    container::OFFHAND => {
                        offhand = self.offhand.borrow_mut();
                        Some(&mut offhand)
                    }
                    container::CONTAINER
                    | container::BARREL
                    | container::FURNACE_FUEL
                    | container::FURNACE_INGREDIENT
                    | SMOKER_INGREDIENT
                    | BLAST_INGREDIENT
                    | container::FURNACE_OUTPUT
                    | container::ENCHANTING_INPUT
                    | container::ENCHANTING_LAPIS
                    | container::BREWING_INPUT
                    | container::BREWING_RESULT
                    | container::BREWING_FUEL => {
                        if i >= container.len() {
                            container.resize(i + 1, Item::default());
                        }
                        container.get_mut(i)
                    }
                    _ => None,
                };
                let Some(place) = place else { continue };
                if s.count == 0 {
                    *place = Item::default();
                    continue;
                }
                if place.is_empty() {
                    let Some(made) = made else { continue };
                    *place = Item { id: made.id, meta: made.meta, block: made.block, ..Default::default() };
                }
                place.count = s.count.into();
                place.stack_id = s.stack_id.or(place.stack_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotten_flesh_is_for_when_there_is_nothing_else() {
        assert!(takes_risks(4.0, 20.0), "starving");
        assert!(takes_risks(14.0, 7.0), "hurt, and it won't heal");
        assert!(!takes_risks(14.0, 16.0) && !takes_risks(18.0, 7.0));
    }

    #[test]
    fn behind_walls_whatever_fills_will_do() {
        assert!(last_resort_points("potato") > last_resort_points("rotten_flesh"), "safe food first");
        assert!(last_resort_points("rotten_flesh") > 0.0);
        assert_eq!(last_resort_points("spider_eye"), 0.0, "poison is never food");
    }

    #[test]
    fn worth_is_told_from_the_name() {
        assert_eq!(armour_of("iron_chestplate"), Some((1, 6.0)));
        assert_eq!(armour_of("iron_sword"), None);
        assert_eq!(weapon_score("diamond_sword"), 8.0);
        assert_eq!(weapon_score("golden_axe"), 4.0);
        assert_eq!(weapon_score("strange_axe"), 0.0);
        assert_eq!(weapon_score("stone_pickaxe"), 0.0);
        assert!(is_useful("bread") && !is_useful("dirt"));
    }

    #[test]
    fn old_news_about_the_held_slot_changes_nothing() {
        assert_eq!(settle_held(0, Some(3), 1), (0, true), "from before our switch");
        assert_eq!(settle_held(0, Some(3), 0), (0, false));
        assert_eq!(settle_held(0, Some(400), 1), (1, false), "the server's own choice");
        assert_eq!(settle_held(0, None, 8), (8, false), "on joining");
    }

    #[test]
    fn only_what_is_too_good_to_break_is_put_by() {
        let worn = |damage: i32, more: &[u8]| {
            let extra = [&[255, 255, 1, 10, 0, 0, 3, 6, 0][..], b"Damage", &damage.to_le_bytes(), more, &[0]].concat();
            Item { extra: extra.into(), ..Default::default() }
        };
        let magic = [&[9, 4, 0][..], b"ench", &[10, 1, 0, 0, 0, 2, 2, 0], b"id", &[15, 0, 2, 3, 0], b"lvl", &[3, 0, 0]].concat();
        assert!(is_put_by("iron_pickaxe", &worn(240, &magic)));
        assert!(!is_put_by("iron_pickaxe", &worn(200, &magic)) && !is_put_by("iron_pickaxe", &worn(240, &[])));
    }

    #[test]
    fn a_piece_about_to_break_is_worth_less_than_any_other() {
        let worn = |damage: i32| {
            let extra = [&[255, 255, 1, 10, 0, 0, 3, 6, 0][..], b"Damage", &damage.to_le_bytes(), &[0]].concat();
            Item { extra: extra.into(), ..Default::default() }
        };
        let uses = wear("iron_helmet", &worn(0)).0;
        let points = |name, damage| worth_wearing(name, &worn(damage)).unwrap().1;
        assert_eq!(points("iron_helmet", uses / 2), 2.0);
        assert!(points("iron_helmet", uses - 5) < points("leather_helmet", 0));
        assert!(points("iron_helmet", uses - 5) > 0.0, "still better than nothing");
    }
}
