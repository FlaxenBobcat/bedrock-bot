//! Repairing worn gear. Two plain ones make one in the crafting squares of our own bag, for nothing. Anything else goes to
//! an anvil that's already there, with the material it's made of or a second one like it. That costs us levels.
//!
//! What goes in and what comes out is all one request, which the server does whole or not at all. So nothing is ever left
//! lying in the anvil, where closing the screen would lose it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, armour_of, enchantments, is_spent, lasting, open_place, spaced, wear};
use super::planner::{Token, fits, tool_level};
use super::script::{until, wait};
use super::travel::apart;
use super::work::{GiveUp, Outcome};
use crate::game::data::data;
use crate::path::router::Goal;
use crate::proto::Pos;
use crate::proto::nbt::Tag;
use crate::proto::packets::{Item, screen};
use crate::proto::send::{Change, Place, container};

/// How far we look for an anvil, in blocks.
const FAR: f64 = 48.0;
/// The most levels an anvil lets anything cost.
const DEAREST: i32 = 39;
/// What an anvil asks for making one out of two.
const MERGING: i32 = 2;
/// How often to try if something interrupts us.
const TRIES: u32 = 4;
/// The most things to repair in one go.
const ROUND: usize = 20;
/// How long something we couldn't repair is left alone, when nobody asked for it, in ticks.
const SULK: i64 = 36000;
/// The game's number for Mending. That repairs things by itself.
const MENDING: i64 = 26;

/// All that wears and can be repaired, by the last word of its name.
const KINDS: [&str; 20] = [
    "helmet",
    "chestplate",
    "leggings",
    "boots",
    "sword",
    "pickaxe",
    "axe",
    "shovel",
    "hoe",
    "spear",
    "mace",
    "trident",
    "bow",
    "crossbow",
    "shield",
    "elytra",
    "shears",
    "fishing_rod",
    "flint_and_steel",
    "brush",
];
const ARMOUR: std::ops::Range<usize> = 0..4;
const WEAPONS: [&str; 7] = ["sword", "spear", "mace", "trident", "bow", "crossbow", "shield"];
const TOOLS: [&str; 8] = ["pickaxe", "axe", "shovel", "hoe", "shears", "fishing_rod", "flint_and_steel", "brush"];

/// The words of a `repair` order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Everything,
    Armour,
    Tools,
    Weapons,
    /// "diamond_pickaxe", or a kind such as "pickaxe".
    One(Token),
}

fn is_kind(kind: &str, name: &str) -> bool {
    name.strip_suffix(kind).is_some_and(|rest| rest.is_empty() || rest.ends_with('_'))
}

impl What {
    fn covers(self, name: &str) -> bool {
        let is_any = |kinds: &[&str]| kinds.iter().any(|k| is_kind(k, name));
        match self {
            What::Everything => is_any(&KINDS),
            What::Armour => is_any(&KINDS[ARMOUR]),
            What::Tools => is_any(&TOOLS),
            What::Weapons => is_any(&WEAPONS),
            What::One(what) => is_any(&KINDS) && (name == what || is_kind(what, name)),
        }
    }

    fn name(self) -> String {
        match self {
            What::Everything => "gear".into(),
            What::Armour => "armour".into(),
            What::Tools => "tools".into(),
            What::Weapons => "weapons".into(),
            What::One(what) => spaced(what),
        }
    }
}

/// Reads "my diamond pickaxe" or "all your armour", or says what's wrong with it.
fn read(args: &[&str]) -> Result<What, String> {
    const SMALL: [&str; 21] = [
        "a", "an", "the", "my", "your", "our", "this", "that", "these", "those", "all", "of", "please", "some", "every", "worn", "damaged", "broken",
        "old", "for", "me",
    ];
    let words: Vec<String> = args.iter().flat_map(|a| a.split([' ', '_'])).map(str::to_lowercase).filter(|w| !SMALL.contains(&w.as_str())).collect();
    let name = words.join("_");
    let name = name.strip_prefix("minecraft:").unwrap_or(&name);
    Ok(match name {
        "" | "it" | "them" | "everything" | "gear" | "stuff" | "things" | "items" | "equipment" | "kit" => What::Everything,
        "armour" | "armor" => What::Armour,
        "tool" | "tools" => What::Tools,
        "weapon" | "weapons" => What::Weapons,
        _ => {
            // It has to be something that there is, or a kind.
            let is_known = |n: &str| KINDS.contains(&n) || KINDS.iter().any(|k| is_kind(k, n)) && data().item(n).is_some_and(|i| i.uses > 0);
            let one = [Some(name), name.strip_suffix('s')].into_iter().flatten().find(|n| is_known(n));
            let Some(one) = one else {
                return Err(format!("I can't repair \"{}\". Say something like repair your diamond pickaxe, or repair your armour.", spaced(name)));
            };
            What::One(lasting(one))
        }
    })
}

/// What an anvil takes to repair something, and how many of those a new one is made of. None: only another one like it.
fn material(name: &str) -> Option<(Token, i32)> {
    let made_of = |material: &str| {
        Some(match material {
            "wooden" => "planks",
            "stone" => "rock",
            "copper" => "copper_ingot",
            "iron" | "chainmail" => "iron_ingot",
            "golden" => "gold_ingot",
            "diamond" => "diamond",
            "netherite" => "netherite_ingot",
            "leather" => "leather",
            "turtle" => "turtle_scute",
            _ => return None,
        })
    };
    match name {
        "shield" => return Some(("planks", 6)),
        "elytra" => return Some(("phantom_membrane", 4)),
        "mace" => return Some(("breeze_rod", 4)),
        _ => {}
    }
    let (from, kind) = name.rsplit_once('_')?;
    let count = match kind {
        "helmet" => 5,
        "chestplate" => 8,
        "leggings" => 7,
        "boots" => 4,
        "pickaxe" | "axe" => 3,
        "sword" | "hoe" => 2,
        "shovel" | "spear" => 1,
        _ => return None,
    };
    Some((made_of(from)?, count))
}

/// So easily made that it isn't worth repairing unless somebody asks for just that.
fn is_cheap(name: &str) -> bool {
    name.starts_with("wooden_") || name.starts_with("stone_")
}

/// How an item is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wear {
    name: Token,
    uses: i32,
    damage: i32,
    /// No enchantments, and no name of its own: crafting takes nothing from it.
    is_plain: bool,
    mends: bool,
    /// The levels an anvil adds for all it has done to it before.
    grudge: i32,
}

impl Wear {
    fn of(name: Token, item: &Item) -> Wear {
        let (uses, damage) = wear(name, item);
        let magic = enchantments(item);
        let details = item.details();
        let grudge = details.as_ref().and_then(|d| d.get("RepairCost")?.int()).unwrap_or(0).clamp(0, 1000) as i32;
        let is_plain = magic.is_empty() && own_name(item).is_empty() && details.as_ref().is_none_or(|d| d.get("Trim").is_none());
        Wear { name, uses, damage, is_plain, mends: magic.iter().any(|m| m.0 == MENDING), grudge }
    }

    fn left(&self) -> i32 {
        self.uses - self.damage
    }

    /// How many of its material it takes. Each gives back a quarter, and we don't use one for less than half of that.
    fn units(&self) -> i32 {
        let each = (self.uses / 4).max(1);
        ((self.damage + each / 2) / each).clamp(1, 4)
    }

    /// Whether one plain one and another make a third without wasting much of either.
    fn goes_with(&self, spare: &Wear) -> bool {
        self.name == spare.name && spare.is_plain && spare.damage > 0 && self.left() + spare.left() <= self.uses
    }
}

/// The name somebody gave an item. Empty: none.
fn own_name(item: &Item) -> String {
    let details = item.details();
    let name = details.as_ref().and_then(|d| match d.get("display")?.get("Name")? {
        Tag::String(name) => Some(name.to_string()),
        _ => None,
    });
    name.unwrap_or_default()
}

/// What to do for something.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// So many of its material, at an anvil.
    Material { token: Token, count: i32, price: i32 },
    /// With the plain one in this slot of the bag, at an anvil.
    Merge { spare: usize, price: i32 },
    /// The same in our own crafting squares, for nothing.
    Craft { spare: usize },
}

impl Way {
    fn price(self) -> i32 {
        match self {
            Way::Material { price, .. } | Way::Merge { price, .. } => price,
            Way::Craft { .. } => 0,
        }
    }
}

/// What we have to repair something with.
#[derive(Clone, Copy, Debug, Default)]
struct Means {
    anvil: bool,
    /// The server has the recipe for making one out of two.
    recipe: bool,
    level: i32,
    /// How many of its material we have or can fetch.
    material: i32,
    /// One like it, in the bag, and what an anvil adds for that one's past.
    spare: Option<(usize, i32)>,
}

/// How to repair something, or why we can't.
fn way_for(w: &Wear, have: &Means) -> Result<Way, String> {
    let name = spaced(w.name);
    if let (true, true, Some((spare, _))) = (w.is_plain, have.recipe, have.spare) {
        return Ok(Way::Craft { spare });
    }
    let made_of = material(w.name).map(|m| m.0);
    if !have.anvil {
        let or_pair = if w.is_plain { ", or a second worn one" } else { "" };
        return Err(format!("I see no anvil within {FAR} blocks or at home. The {name} takes one{or_pair}"));
    }
    let cost = if made_of.is_some() && have.material > 0 { 1 } else { MERGING + have.spare.map_or(0, |s| s.1) };
    if cost == 1 || have.spare.is_some() {
        if w.grudge + cost > DEAREST {
            return Err(format!("the {name} has been at an anvil too often. It won't take it any more"));
        }
        if w.grudge + cost > have.level {
            return Err(format!("repairing the {name} takes level {}, and I'm at level {}", w.grudge + cost, have.level));
        }
    }
    match (made_of, have.spare) {
        (Some(token), _) if have.material > 0 => {
            let count = w.units().min(have.material).min(have.level.min(DEAREST) - w.grudge);
            Ok(Way::Material { token, count, price: w.grudge + count })
        }
        (_, Some((spare, _))) => Ok(Way::Merge { spare, price: w.grudge + cost }),
        (Some(token), None) => {
            let what = match token {
                "rock" => "cobblestone".into(),
                _ => spaced(token),
            };
            Err(format!("I have no {what} for the {name}, and I know of none in the chests at home. Give me {}", w.units()))
        }
        (None, None) => Err(format!("a {name} can only be repaired with a second worn one. Give me one")),
    }
}

#[derive(Default)]
pub struct Memory {
    /// The number of the recipe that makes one worn item out of two.
    pub(super) recipe: Cell<Option<u32>>,
    /// Things not worth trying again for now, and until when.
    failed: RefCell<Vec<(Piece, i64)>>,
    /// The tick to look again whether anything is worn.
    next: Cell<i64>,
}

/// Something to repair. It may change places in the bag meanwhile, so we go by what it is.
#[derive(Clone)]
struct Piece {
    item: Item,
    wear: Wear,
}

impl Piece {
    fn is(&self, item: &Item) -> bool {
        item.id == self.item.id && item.extra == self.item.extra
    }
}

fn is_anvil(name: &str) -> bool {
    matches!(name, "anvil" | "chipped_anvil" | "damaged_anvil")
}

fn worn_slots() -> impl Iterator<Item = Slot> {
    (0..BAG_SIZE).map(Slot::Bag).chain((0..4).map(Slot::Armour)).chain([Slot::Offhand])
}

impl Bot {
    /// `repair [what]`
    pub(super) fn order_repair(self: &Rc<Self>, args: &[&str]) {
        let what = match read(args) {
            Ok(what) => what,
            Err(why) => return self.refuse(why),
        };
        self.stand_down("starting a job");
        self.start_job(format!("repairing its {}", what.name()), true, move |bot| async move { bot.repair(what).await });
    }

    /// What we have of this that's worn, what matters most first. `unasked`: only what's worth it to us.
    fn worn(&self, what: What, unasked: bool) -> Vec<Piece> {
        let mut all: Vec<Piece> = Vec::new();
        for slot in worn_slots() {
            let item = self.bag.item(slot);
            let name = self.bag.name_of(&item);
            if name.is_empty() || !what.covers(name) {
                continue;
            }
            let wear = Wear::of(name, &item);
            let is_worn = match what {
                _ if unasked => {
                    let is_due = wear.damage * 2 >= wear.uses && !self.owed.holds(name);
                    is_due && !is_cheap(name) && (!wear.mends || is_spent(name, &item))
                }
                What::One(_) => true,
                _ => wear.damage * 4 >= wear.uses && !(is_cheap(name) && wear.is_plain),
            };
            if wear.uses > 0 && wear.damage > 0 && is_worn {
                all.push(Piece { item, wear });
            }
        }
        let worth = |p: &Piece| {
            let name = p.wear.name;
            let kind = name.rsplit_once('_').map_or("", |n| n.1);
            armour_of(name).map_or_else(|| f64::from(tool_level(name, kind)), |a| a.1)
        };
        all.sort_by(|a, b| a.wear.is_plain.cmp(&b.wear.is_plain).then(worth(b).total_cmp(&worth(a))).then(b.wear.damage.cmp(&a.wear.damage)));
        all
    }

    /// The nearest anvil around here.
    fn nearest_anvil(&self) -> Option<Pos> {
        let found = self.world.borrow().find_where(|k| is_anvil(k.name), |p| self.may_go(p), self.position.get(), 1);
        found.into_iter().find(|f| f.1 <= FAR).map(|f| f.0)
    }

    /// A second one in the bag to repair this with, and what an anvil adds for it. Never anything enchanted or named, or
    /// that belongs to somebody else.
    fn spare_for(&self, piece: &Piece) -> Option<(usize, i32)> {
        let items = self.bag.items();
        let ours = items.iter().position(|i| piece.is(i));
        let will_do = |(slot, item): (usize, &Item)| {
            let name = self.bag.name_of(item);
            if name != piece.wear.name || Some(slot) == ours || self.owed.holds(name) {
                return None;
            }
            let wear = Wear::of(name, item);
            piece.wear.goes_with(&wear).then_some((slot, wear.grudge, wear.damage))
        };
        // The more worn one is the smaller loss.
        items.iter().enumerate().filter_map(will_do).max_by_key(|s| s.2).map(|s| (s.0, s.1))
    }

    /// How many of a material we may use.
    fn carried_material(&self, token: Token) -> i32 {
        self.bag.count(|n| fits(token, n) && !self.owed.holds(n)) as i32
    }

    fn means_for(&self, piece: &Piece) -> Means {
        let stock = material(piece.wear.name).map_or(0, |(token, _)| self.carried_material(token) + self.in_stock(token));
        Means {
            anvil: self.nearest_anvil().is_some(),
            recipe: self.work.repairs.recipe.get().is_some(),
            level: self.senses.level.get(),
            material: stock,
            spare: self.spare_for(piece),
        }
    }

    /// Whether to do this without being told to. Making a new one can be cheaper, and netherite is too dear to use unasked.
    fn is_repair_due(&self, piece: &Piece, way: Way) -> bool {
        match way {
            Way::Craft { .. } => true,
            Way::Merge { .. } => !piece.wear.is_plain,
            Way::Material { token, .. } => token != "netherite_ingot" && (!piece.wear.is_plain || material(piece.wear.name).is_some_and(|m| m.1 > 4)),
        }
    }

    /// Something of ours that we'd repair now without being told to.
    fn next_repair(&self) -> Option<(Piece, Way)> {
        let tick = self.tick.get();
        let is_left_alone = |p: &Piece| self.work.repairs.failed.borrow().iter().any(|f| f.1 > tick && f.0.is(&p.item));
        let pieces = self.worn(What::Everything, true).into_iter().filter(|p| !is_left_alone(p));
        pieces.filter_map(|p| way_for(&p.wear, &self.means_for(&p)).ok().map(|way| (p, way))).find(|(p, way)| self.is_repair_due(p, *way))
    }

    /// Whether there's something to repair, for when there's nothing else to do.
    pub(super) fn has_repairs(&self) -> bool {
        const OFTEN: i64 = 600;
        let (next, tick) = (&self.work.repairs.next, self.tick.get());
        if tick < next.get() {
            return false;
        }
        let is_due = self.next_repair().is_some();
        if !is_due {
            next.set(tick + OFTEN);
        }
        is_due
    }

    /// Repairs what's worth it, unasked. Returns whether it did.
    pub(super) async fn repair_unasked(self: &Rc<Self>) -> Outcome<bool> {
        let mut has_repaired = false;
        for _ in 0..ROUND {
            let Some((piece, way)) = self.next_repair() else { break };
            match self.repair_one(&piece, way).await {
                Ok(done) => {
                    self.log(done.told());
                    has_repaired = true;
                }
                Err(why) => {
                    self.log(format!("Can't repair the {}: {why}", spaced(piece.wear.name)));
                    let tick = self.tick.get();
                    let mut failed = self.work.repairs.failed.borrow_mut();
                    failed.retain(|f| f.1 > tick);
                    failed.push((piece, tick + SULK));
                }
            }
        }
        Ok(has_repaired)
    }

    async fn repair(self: &Rc<Self>, what: What) -> Outcome {
        self.refresh_bag();
        wait(22).await;
        if self.worn(what, false).is_empty() {
            self.fetch_worn(what).await?;
        }
        let has_all = |p: &Piece| way_for(&p.wear, &self.means_for(p)).is_ok();
        // What's missing may be at home, as far as we don't know what's there.
        let is_home_of_use = self.nearest_anvil().is_none() || self.chests_at_home().is_empty();
        if is_home_of_use && !self.worn(what, false).iter().all(has_all) && self.home().is_some() && !self.is_home_elsewhere() {
            self.go_to_chests().await?;
            if self.chests_at_home().is_empty() {
                self.look_in_chests(0).await;
            }
        }
        let (mut done, mut problems): (Vec<Done>, Vec<String>) = (Vec::new(), Vec::new());
        let mut tried: Vec<Piece> = Vec::new();
        for _ in 0..ROUND {
            let next = self.worn(what, false).into_iter().find(|p| !tried.iter().any(|t| t.is(&p.item)));
            let Some(piece) = next else { break };
            let way = match self.way_with_stock(&piece, what).await {
                Ok(way) => way,
                Err(why) => {
                    // "repair your pickaxe" is about one of them.
                    if !problems.contains(&why) {
                        problems.push(why);
                    }
                    tried.push(piece);
                    continue;
                }
            };
            match self.repair_one(&piece, way).await {
                Ok(one) => {
                    // It's done, even if there was only enough for a part of it.
                    if let Some(item) = &one.item {
                        tried.push(Piece { item: item.clone(), wear: piece.wear });
                    }
                    done.push(one);
                    if matches!(what, What::One(_)) {
                        problems.clear();
                        break;
                    }
                }
                Err(GiveUp::Full) => return Err(GiveUp::Full),
                Err(why) => {
                    problems.push(why.to_string());
                    tried.push(piece);
                }
            }
        }
        if done.is_empty() {
            return GiveUp::because(problems.into_iter().next().unwrap_or_else(|| "I've lost it. Ask me again".into()));
        }
        self.say(super::converse::clipped(summary(&done, &problems, self.senses.level.get())));
        Ok(())
    }

    /// The way to repair something for somebody who asked, with one like it out of the chests if there's no other.
    async fn way_with_stock(self: &Rc<Self>, piece: &Piece, what: What) -> Result<Way, String> {
        let way = way_for(&piece.wear, &self.means_for(piece));
        let name = piece.wear.name;
        let is_stored = matches!(what, What::One(_)) && self.spare_for(piece).is_none() && self.in_stock(name) > 0;
        let is_of_use = piece.wear.is_plain || self.nearest_anvil().is_some();
        if way.is_ok() || !is_stored || !is_of_use || self.is_home_elsewhere() {
            return way;
        }
        if self.go_to_chests().await.is_err() || self.take_from_stock(name, 1).await == 0 {
            return way;
        }
        // What came out of a chest is only known in full once the server has sent our bag again.
        self.refresh_bag();
        wait(22).await;
        way_for(&piece.wear, &self.means_for(piece))
    }

    /// Gets what we were asked to repair out of the chests at home, or says that there's nothing to repair.
    async fn fetch_worn(self: &Rc<Self>, what: What) -> Outcome {
        let has_any = worn_slots().any(|s| what.covers(self.bag.name_in(s)));
        let name = what.name();
        if has_any {
            return GiveUp::because(match what {
                What::One(_) => format!("my {name} is as good as new"),
                _ => format!("none of my {name} is worn enough to repair. Name one thing if you want that done anyway"),
            });
        }
        if matches!(what, What::One(_)) && self.home().is_some() && !self.is_home_elsewhere() {
            if self.chests_at_home().is_empty() {
                self.go_to_chests().await?;
                self.look_in_chests(0).await;
            }
            let stored = self.chests_at_home().into_iter().flat_map(|c| c.items.into_keys()).find(|n| what.covers(n));
            if let Some(stored) = stored {
                self.go_to_chests().await?;
                self.take_from_stock(lasting(&stored), 1).await;
                self.refresh_bag();
                wait(22).await;
                if !self.worn(what, false).is_empty() {
                    return Ok(());
                }
                return GiveUp::because(format!("the {} from the chest is as good as new", spaced(&stored)));
            }
        }
        GiveUp::because(format!("I have no {name} to repair. Give me what you want repaired"))
    }

    /// Fetches what it takes, goes there and does it.
    async fn repair_one(self: &Rc<Self>, piece: &Piece, mut way: Way) -> Outcome<Done> {
        // Fetching the material can take us out of its sight.
        let anvil = self.nearest_anvil();
        if let Way::Material { token, count, .. } = way {
            let short = count - self.carried_material(token);
            if short > 0 {
                self.go_to_chests().await?;
                self.take_from_stock(token, short).await;
            }
            way = way_for(&piece.wear, &Means { anvil: true, material: self.carried_material(token), ..self.means_for(piece) })
                .map_err(GiveUp::Because)?;
        }
        let anvil = match way {
            Way::Craft { .. } => None,
            _ => Some(anvil.map_or_else(|| GiveUp::because("the anvil is gone"), Ok)?),
        };
        if let Some(at) = anvil {
            self.now("Going to the anvil");
            if apart(self.feet(), at) > 16.0 {
                self.travel(Goal::near(at, 6.0, 4), 6).await;
            }
            self.walk_up_to(at).await?;
        }
        self.now(format!("Repairing the {}", spaced(piece.wear.name)));
        let mut result = GiveUp::because("something kept getting in the way. Ask me again");
        for _ in 0..TRIES {
            self.bring_to_bag(piece).await?;
            match anvil {
                Some(at) => self.open(at, screen::ANVIL).await?,
                None => self.open_bag().await,
            }
            result = self.mend(piece, way).await;
            // A meal or a fight can close the screen on us. Nothing has happened then, so we try again.
            if result.is_ok() || self.bag.screen.get().is_some() {
                break;
            }
            wait(30).await;
        }
        self.close_screen();
        let slot = result?;
        // The server has the last word on what it became.
        self.refresh_bag();
        wait(24).await;
        let item = self.bag.item(Slot::Bag(slot));
        let now = Wear::of(self.bag.name_of(&item), &item);
        if now.name != piece.wear.name {
            // It has been moved or put on since.
            return Ok(Done { was: piece.wear, left: None, price: way.price(), item: None });
        }
        self.work.gather.note_progress();
        Ok(Done { was: piece.wear, left: Some(now.left()), price: way.price(), item: Some(item) })
    }

    /// Takes the piece into the bag if we're wearing it. It goes back on by itself once we're done.
    async fn bring_to_bag(&self, piece: &Piece) -> Outcome {
        until(80, || !self.bag.is_waiting()).await;
        let worn = worn_slots().find(|&s| piece.is(&self.bag.item(s)));
        let name = spaced(piece.wear.name);
        let worn = match worn {
            Some(Slot::Bag(_)) => return Ok(()),
            Some(worn) => worn,
            None => return GiveUp::because(format!("I haven't got the {name} any more, or it has changed. Ask me again")),
        };
        let Some(free) = self.bag.free_slot() else { return Err(GiveUp::Full) };
        self.move_item(worn, Slot::Bag(free), format!("took off the {name}"));
        if until(80, || !self.bag.is_waiting() && self.bag.name_in(worn).is_empty()).await {
            return Ok(());
        }
        GiveUp::because(format!("I couldn't take off my {name}. Ask me again"))
    }

    /// Puts everything in the anvil that's open, or in our crafting squares, and takes the result out, all in one request. Gives the slot
    /// it's in then.
    async fn mend(&self, piece: &Piece, way: Way) -> Outcome<usize> {
        const REFUSED: &str = "it wouldn't take that. Ask me again";
        until(80, || !self.bag.is_waiting()).await;
        // Things may have changed places since we looked.
        let slot = self.bag.items().iter().position(|i| piece.is(i));
        let with = match way {
            Way::Material { token, .. } => {
                let items = self.bag.items();
                let will_do = |i: &Item| fits(token, self.bag.name_of(i)) && !self.owed.holds(self.bag.name_of(i));
                (0..BAG_SIZE).filter(|&s| !items[s].is_empty() && will_do(&items[s])).max_by_key(|&s| items[s].count)
            }
            Way::Merge { .. } | Way::Craft { .. } => self.spare_for(piece).map(|s| s.0),
        };
        let (Some(slot), Some(with)) = (slot, with) else { return GiveUp::because(REFUSED) };
        let count = match way {
            Way::Material { count, .. } => count.min(self.bag.item(Slot::Bag(with)).count.into()) as u8,
            _ => 1,
        };
        let (first, second, change) = match (way, self.work.repairs.recipe.get()) {
            (Way::Craft { .. }, Some(recipe)) => {
                ((container::CRAFTING_INPUT, 28), (container::CRAFTING_INPUT, 29), Change::Trade { recipe, times: 1 })
            }
            _ => ((container::ANVIL_INPUT, 1), (container::ANVIL_MATERIAL, 2), Change::Repair { name: own_name(&piece.item) }),
        };
        // What the request itself has put somewhere goes by its number.
        let request = self.bag.next_id();
        let on = |(kind, slot), stack_id| Place { kind, slot, stack_id };
        let changes = vec![
            Change::Put { count: 1, from: open_place(&self.bag, slot), to: on(first, 0) },
            Change::Put { count, from: open_place(&self.bag, with), to: on(second, 0) },
            change,
            Change::Consume { count: 1, from: on(first, request) },
            Change::Consume { count, from: on(second, request) },
            Change::Put { count: 1, from: on((container::CREATED, 50), request), to: Place { stack_id: 0, ..open_place(&self.bag, slot) } },
        ];
        let made = Item { count: 1, ..piece.item.clone() };
        if !self.ask(changes, format!("repaired {}", piece.wear.name), Some(made)).await {
            return GiveUp::because(REFUSED);
        }
        Ok(slot)
    }
}

/// What came of it.
struct Done {
    was: Wear,
    /// The uses it has left now, if we know.
    left: Option<i32>,
    price: i32,
    item: Option<Item>,
}

impl Done {
    fn told(&self) -> String {
        let how = self.left.map_or(String::new(), |left| format!(" ({left} of {} uses left)", self.was.uses));
        format!("Repaired the {}{how}", spaced(self.was.name))
    }
}

/// "I repaired the iron helmet (150 of 165 uses left) and the bow. That took 3 levels, so I'm at level 4 now."
fn summary(done: &[Done], problems: &[String], level: i32) -> String {
    let mut names: Vec<String> = done.iter().map(|d| d.told().replacen("Repaired ", "", 1)).collect();
    let last = names.pop().unwrap_or_default();
    let all = if names.is_empty() { last } else { format!("{} and {last}", names.join(", ")) };
    let price: i32 = done.iter().map(|d| d.price).sum();
    let s = if price == 1 { "" } else { "s" };
    let paid = if price == 0 { String::new() } else { format!(" That took {price} level{s}, so I'm at level {level} now.") };
    let rest = problems.first().map_or(String::new(), |why| format!(" Not everything, though: {why}."));
    format!("I repaired {all}.{paid}{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(text: &str) -> Result<What, String> {
        read(&text.split_whitespace().collect::<Vec<_>>())
    }

    #[test]
    fn says_what_to_repair() {
        assert_eq!(reads(""), Ok(What::Everything));
        assert_eq!(reads("all your gear"), Ok(What::Everything));
        assert_eq!(reads("your armor"), Ok(What::Armour));
        assert_eq!(reads("tools"), Ok(What::Tools));
        assert_eq!(reads("my worn Diamond Pickaxe"), Ok(What::One("diamond_pickaxe")));
        assert_eq!(reads("your pickaxes"), Ok(What::One("pickaxe")));
        assert_eq!(reads("boots"), Ok(What::One("boots")));
        assert_eq!(reads("fishing rod"), Ok(What::One("fishing_rod")));
        assert_eq!(reads("shears"), Ok(What::One("shears")));
        assert!(reads("the house").unwrap_err().contains("house"));
        assert!(reads("laser sword").is_err() && reads("dirt").is_err());
    }

    #[test]
    fn a_name_covers_what_it_should() {
        assert!(What::One("axe").covers("iron_axe") && !What::One("axe").covers("iron_pickaxe"));
        assert!(What::Armour.covers("turtle_helmet") && !What::Armour.covers("elytra") && What::Everything.covers("elytra"));
        assert!(What::Tools.covers("shears") && !What::Tools.covers("bow") && What::Weapons.covers("bow"));
        assert!(!What::Everything.covers("torch"));
    }

    #[test]
    fn every_material_exists() {
        for item in
            ["wooden_axe", "stone_hoe", "copper_spear", "chainmail_boots", "golden_sword", "turtle_helmet", "netherite_axe", "leather_leggings"]
        {
            let (token, _) = material(item).expect(item);
            assert!(matches!(token, "planks" | "rock") || data().item(token).is_some(), "{token}");
        }
        assert_eq!(material("bow"), None);
        assert_eq!(material("strange_axe"), None);
    }

    fn worn(name: Token, uses: i32, damage: i32) -> Wear {
        Wear { name, uses, damage, is_plain: true, mends: false, grudge: 0 }
    }

    const ANVIL: Means = Means { anvil: true, recipe: false, level: 30, material: 0, spare: None };

    #[test]
    fn uses_as_much_material_as_does_some_good() {
        let units = |damage| worn("diamond_pickaxe", 1561, damage).units();
        assert_eq!([units(10), units(390), units(600), units(1200), units(1561)], [1, 1, 2, 3, 4]);
        let pick = worn("diamond_pickaxe", 1561, 1500);
        let way = |have: Means| way_for(&pick, &have);
        assert_eq!(way(Means { material: 9, ..ANVIL }), Ok(Way::Material { token: "diamond", count: 4, price: 4 }));
        assert_eq!(way(Means { material: 2, ..ANVIL }), Ok(Way::Material { token: "diamond", count: 2, price: 2 }));
        assert_eq!(way(Means { material: 9, level: 3, ..ANVIL }), Ok(Way::Material { token: "diamond", count: 3, price: 3 }));
    }

    #[test]
    fn two_plain_ones_make_one_and_enchanted_ones_go_to_the_anvil() {
        let plain = worn("iron_axe", 250, 200);
        let have = Means { recipe: true, material: 5, spare: Some((7, 0)), ..ANVIL };
        assert_eq!(way_for(&plain, &have), Ok(Way::Craft { spare: 7 }));
        let magic = Wear { is_plain: false, ..plain };
        assert_eq!(way_for(&magic, &have), Ok(Way::Material { token: "iron_ingot", count: 3, price: 3 }));
        assert_eq!(way_for(&magic, &Means { material: 0, ..have }), Ok(Way::Merge { spare: 7, price: 2 }));
        assert!(way_for(&magic, &Means { anvil: false, ..have }).unwrap_err().contains("no anvil"));
    }

    #[test]
    fn says_what_is_missing() {
        let bow = Wear { grudge: 3, ..worn("bow", 384, 300) };
        assert!(way_for(&bow, &ANVIL).unwrap_err().contains("second worn one"));
        assert_eq!(way_for(&bow, &Means { spare: Some((1, 1)), ..ANVIL }), Ok(Way::Merge { spare: 1, price: 6 }));
        assert!(way_for(&bow, &Means { spare: Some((1, 1)), level: 5, ..ANVIL }).unwrap_err().contains("takes level 6, and I'm at level 5"));
        assert!(way_for(&worn("iron_boots", 195, 100), &ANVIL).unwrap_err().contains("no iron ingot"));
        let old = Wear { grudge: 63, ..worn("iron_boots", 195, 100) };
        assert!(way_for(&old, &Means { material: 5, level: 90, ..ANVIL }).unwrap_err().contains("too often"));
    }

    #[test]
    fn two_make_one_only_if_little_is_wasted() {
        let axe = worn("iron_axe", 250, 200);
        assert!(axe.goes_with(&worn("iron_axe", 250, 100)));
        assert!(!axe.goes_with(&worn("iron_axe", 250, 0)), "a new one is better left alone");
        assert!(!worn("iron_axe", 250, 50).goes_with(&worn("iron_axe", 250, 60)));
        assert!(!axe.goes_with(&Wear { is_plain: false, ..worn("iron_axe", 250, 200) }), "that would lose its enchantments");
        assert!(!axe.goes_with(&worn("iron_sword", 250, 200)));
    }

    #[test]
    fn sums_up() {
        let one = |name, left, price| Done { was: worn(name, 250, 200), left, price, item: None };
        assert_eq!(
            summary(&[one("iron_axe", Some(240), 3), one("iron_sword", None, 0)], &[], 4),
            "I repaired the iron axe (240 of 250 uses left) and the iron sword. That took 3 levels, so I'm at level 4 now."
        );
        assert_eq!(
            summary(&[one("iron_axe", None, 0)], &["I have no diamond".into()], 4),
            "I repaired the iron axe. Not everything, though: I have no diamond."
        );
    }
}
