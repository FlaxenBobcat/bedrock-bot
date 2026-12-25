//! Trading with villagers: what each of them sells and buys, who asks the least, and making the trades.
//!
//! What we've seen of their trades is written down in a file that the bots of one program share. The idea, and what's
//! known of the messages, come from RAZKOM's BedrockBot (see the readme).

use std::cell::{Cell, Ref, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::Bot;
use super::bag::{BAG_SIZE, Screen, lasting, open_place, spaced};
use super::craft::stack_size;
use super::entities::detail;
use super::gather::block_of;
use super::hands::REACH;
use super::life::Watched;
use super::planner::{Token, fits};
use super::script::{Step, turn, until, wait};
use super::stores::{away, now};
use super::walk::{distance, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::nbt::Tag;
use crate::proto::packets::{Item, Metadata, screen};
use crate::proto::send::{self, Change, Place, Touch, container};
use crate::proto::{Pos, Vec3, pos, vec3};

/// We look for villagers this close by, in blocks, and walk this far to one we know.
const AROUND: f64 = 48.0;
const FAR: f64 = 400.0;
/// From how far we'd see a villager that's still there.
const IN_SIGHT: f64 = 24.0;
/// In seconds: a villager that ran out may have more by then, and one we've read this lately needn't be read again.
const RESTOCKED: u64 = 600;
const FRESH: u64 = 600;
/// The most villagers to remember for each server, to go and see in one go, and to say something about.
const MOST_KNOWN: usize = 200;
const MOST_VISITS: usize = 24;
const MOST_TOLD: usize = 4;
const MOST: i32 = 2304;
/// Where the price goes on a villager's counter: what requests call the two places, and their slots.
const COUNTERS: [(u8, u8); 2] = [(container::TRADE_FIRST, 4), (container::TRADE_SECOND, 5)];
/// How far from a librarian its lectern may be, in blocks, how long we go on asking one for other offers, in ticks, and
/// the least an enchanted book costs.
const LECTERN: f64 = 16.0;
const LONGEST_RENEWAL: i64 = 12000;
const CHEAPEST_BOOK: i32 = 5;
/// Ticks within which a villager notices that its workplace is gone, or back.
const FORGETS: u32 = 300;
/// Any kind of the item will do.
const ANY_KIND: i64 = 32767;

/// What enchantments are called, by the numbers the game has for them.
const ENCHANTMENTS: [&str; 42] = [
    "protection",
    "fire_protection",
    "feather_falling",
    "blast_protection",
    "projectile_protection",
    "thorns",
    "respiration",
    "depth_strider",
    "aqua_affinity",
    "sharpness",
    "smite",
    "bane_of_arthropods",
    "knockback",
    "fire_aspect",
    "looting",
    "efficiency",
    "silk_touch",
    "unbreaking",
    "fortune",
    "power",
    "punch",
    "flame",
    "infinity",
    "luck_of_the_sea",
    "lure",
    "frost_walker",
    "mending",
    "curse_of_binding",
    "curse_of_vanishing",
    "impaling",
    "riptide",
    "loyalty",
    "channeling",
    "multishot",
    "piercing",
    "quick_charge",
    "soul_speed",
    "swift_sneak",
    "wind_burst",
    "density",
    "breach",
    "lunge",
];

/// "mending", "mending book" and "book of mending": the name of the enchantment.
pub fn enchantment_named(words: &str) -> Option<&'static str> {
    let name = words.trim().to_lowercase().replace(' ', "_");
    let name = name.strip_prefix("book_of_").or_else(|| name.strip_suffix("_books")).or_else(|| name.strip_suffix("_book")).unwrap_or(&name);
    ENCHANTMENTS.into_iter().find(|e| *e == name)
}

// ---- Offers ----

/// So many of an item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Goods {
    pub name: String,
    pub count: i32,
    /// The kind of the item. Nothing if any will do.
    #[serde(default)]
    pub kind: Option<u32>,
    /// Numbers and levels of enchantments.
    #[serde(default)]
    pub magic: Vec<(i64, i64)>,
}

impl Goods {
    fn read(tag: Option<&Tag>, count: Option<&Tag>) -> Option<Goods> {
        let tag = tag?;
        let name = tag.get("Name")?.text()?;
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let int = |t: Option<&Tag>| t.and_then(Tag::int);
        // The price after haggling, if they give one, and otherwise the usual price.
        let count = int(count).filter(|n| *n > 0).or(int(tag.get("Count")))?;
        if name.is_empty() || name == "air" || !(1..=i64::from(MOST)).contains(&count) {
            return None;
        }
        let magic = tag.get("tag").and_then(|t| t.get("ench")).map_or(&[][..], Tag::items);
        Some(Goods {
            name: name.into(),
            count: count as i32,
            kind: int(tag.get("Damage")).filter(|d| *d != ANY_KIND).and_then(|d| u32::try_from(d).ok()),
            magic: magic.iter().filter_map(|e| Some((e.get("id")?.int()?, e.get("lvl")?.int()?))).collect(),
        })
    }

    /// "6 bread", "1 enchanted book (mending 1)".
    fn told(&self, times: i32) -> String {
        let magic: Vec<String> = self
            .magic
            .iter()
            .map(|(id, level)| {
                let name = usize::try_from(*id).ok().and_then(|id| ENCHANTMENTS.get(id));
                format!("{} {level}", name.map_or("unknown".into(), |n| spaced(n)))
            })
            .collect();
        let magic = if magic.is_empty() { String::new() } else { format!(" ({})", magic.join(", ")) };
        format!("{}{magic}", counted(self.count * times, &self.name))
    }
}

/// "1 emerald", "3 emeralds", "6 bread"
fn counted(n: i32, name: &str) -> String {
    format!("{n} {}{}", spaced(name), if name == "emerald" && n != 1 { "s" } else { "" })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// What a request calls it.
    pub id: u32,
    pub price: Goods,
    #[serde(default)]
    pub also: Option<Goods>,
    pub goods: Goods,
    pub used: i32,
    pub most: i32,
    /// The level the villager has to have for it.
    pub level: i64,
}

impl Offer {
    fn read(tag: &Tag) -> Option<Offer> {
        let int = |name: &str| tag.get(name).and_then(Tag::int);
        let small = |name: &str| i32::try_from(int(name).unwrap_or(0).max(0)).unwrap_or(i32::MAX);
        Some(Offer {
            id: u32::try_from(int("netId")?).ok()?,
            price: Goods::read(tag.get("buyA"), tag.get("buyCountA"))?,
            also: Goods::read(tag.get("buyB"), tag.get("buyCountB")),
            goods: Goods::read(tag.get("sell"), None)?,
            used: small("uses"),
            most: small("maxUses"),
            level: int("tier").unwrap_or(0),
        })
    }

    fn costs(&self) -> impl Iterator<Item = &Goods> {
        std::iter::once(&self.price).chain(&self.also)
    }

    fn emeralds(&self) -> i32 {
        self.costs().filter(|g| g.name == "emerald").map(|g| g.count).sum()
    }

    fn is_sale(&self) -> bool {
        self.goods.name == "emerald"
    }

    /// The most trades that go in one request: everything has to fit in one stack.
    fn at_once(&self) -> i32 {
        self.costs().chain([&self.goods]).map(|g| i32::from(stack_size(&g.name)) / g.count).min().unwrap_or(1)
    }

    /// "1 emerald and 6 cod"
    fn price_told(&self, times: i32) -> String {
        self.costs().map(|g| g.told(times)).collect::<Vec<_>>().join(" and ")
    }
}

/// What a villager's screen shows.
#[derive(Debug)]
pub struct Shown {
    window: i32,
    who: i64,
    profession: String,
    level: i64,
    offers: Vec<Offer>,
}

/// "entity.villager.armor": armorer
fn profession_of(title: &str) -> String {
    if title.contains("wandering_trader") {
        return "wandering trader".into();
    }
    match title.strip_prefix("entity.villager.").map(|t| t.split('.').next().unwrap_or(t)) {
        Some("armor") => "armorer".into(),
        Some("weapon") => "weaponsmith".into(),
        Some("tool") => "toolsmith".into(),
        Some("leather") => "leatherworker".into(),
        Some(name) if !name.is_empty() => spaced(name),
        _ => "villager".into(),
    }
}

// ---- Who sells what ----

/// What someone wants to trade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wish {
    Buy(Token),
    /// Something with this enchantment, most likely a book.
    Magic(&'static str),
    Sell(Token),
}

impl Wish {
    fn is_met_by(self, offer: &Offer) -> bool {
        match self {
            Wish::Buy(token) => offer.emeralds() > 0 && fits(token, &offer.goods.name),
            Wish::Magic(name) => {
                offer.emeralds() > 0 && offer.goods.magic.iter().any(|m| usize::try_from(m.0).is_ok_and(|i| ENCHANTMENTS.get(i) == Some(&name)))
            }
            Wish::Sell(token) => offer.is_sale() && offer.also.is_none() && fits(token, &offer.price.name),
        }
    }

    /// What one trade counts for.
    fn each(self, offer: &Offer) -> i32 {
        if matches!(self, Wish::Sell(_)) { offer.price.count } else { offer.goods.count }
    }

    /// The lower, the better for us.
    fn rate(self, offer: &Offer) -> f64 {
        match self {
            Wish::Sell(_) => f64::from(offer.price.count) / f64::from(offer.goods.count),
            _ => f64::from(offer.emeralds()) / f64::from(offer.goods.count),
        }
    }

    /// How many trades so many come to. We don't sell more than we were told to.
    fn trades(self, offer: &Offer, count: i32) -> i32 {
        let each = self.each(offer);
        if matches!(self, Wish::Sell(_)) { count / each } else { (count + each - 1) / each }
    }

    fn what(self) -> String {
        match self {
            Wish::Buy(token) | Wish::Sell(token) => spaced(token),
            Wish::Magic(name) => format!("{} book", spaced(name)),
        }
    }
}

/// A villager we've traded with, or only had a look at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trader {
    /// The number that stays the same.
    pub who: i64,
    pub at: [i32; 3],
    pub dimension: i32,
    pub profession: String,
    pub level: i64,
    pub offers: Vec<Offer>,
    /// When we last looked, in seconds since 1970.
    pub seen: u64,
}

impl Trader {
    fn pos(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }

    /// How often an offer can still be used, as far as we know.
    fn left(&self, offer: &Offer, now: u64) -> i32 {
        match () {
            () if offer.level > self.level => 0,
            () if now.saturating_sub(self.seen) >= RESTOCKED => offer.most,
            () => (offer.most - offer.used).max(0),
        }
    }

    fn name(&self) -> String {
        format!("the {} at {}, {}, {}", self.profession, self.at[0], self.at[1], self.at[2])
    }

    /// "The farmer at 1, 64, 2 sells 6 bread for 1 emerald and buys 20 wheat for 1 emerald."
    fn told(&self, only: Option<Wish>, now: u64) -> String {
        let shown = |o: &&Offer| o.level <= self.level && only.is_none_or(|w| w.is_met_by(o));
        let list = |is_sale: bool| {
            let offers = self.offers.iter().filter(shown).filter(|o| o.is_sale() == is_sale);
            offers
                .map(|o| {
                    let (thing, other) = if is_sale { (o.price_told(1), o.goods.told(1)) } else { (o.goods.told(1), o.price_told(1)) };
                    format!("{thing} for {other}{}", if self.left(o, now) == 0 { " (none left for now)" } else { "" })
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let parts = [("sells", list(false)), ("buys", list(true))];
        let parts: Vec<String> = parts.into_iter().filter(|p| !p.1.is_empty()).map(|(verb, list)| format!("{verb} {list}")).collect();
        format!("T{} {}.", &self.name()[1..], parts.join(", and "))
    }
}

/// An offer of one of the villagers.
#[derive(Clone, Copy, Debug)]
struct Deal<'a> {
    trader: &'a Trader,
    offer: &'a Offer,
    left: i32,
}

/// The offers that will do, the best first: whoever asks the least, and of two who ask the same the nearer.
fn deals(traders: &[Trader], wish: Wish, from: Pos, now: u64) -> Vec<Deal<'_>> {
    let all = traders.iter().flat_map(|trader| trader.offers.iter().map(move |offer| Deal { trader, offer, left: trader.left(offer, now) }));
    let mut all: Vec<Deal> = all.filter(|d| d.left > 0 && wish.is_met_by(d.offer)).collect();
    let order = |d: &Deal| (wish.rate(d.offer), away(d.trader.pos(), from));
    all.sort_by(|a, b| {
        let (a, b) = (order(a), order(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    all
}

// ---- The file ----

type Atlas = BTreeMap<String, Vec<Trader>>;

/// One change at a time: the bots of one program share the file.
static FILE: Mutex<()> = Mutex::new(());

pub struct Traders {
    file: PathBuf,
    known: Watched<Atlas>,
}

impl Traders {
    pub fn new(file: PathBuf) -> Traders {
        Traders { known: Watched::new(Some(file.clone())), file }
    }

    fn all(&self) -> Ref<'_, Atlas> {
        self.known.look(|text| if text.is_empty() { Some(Atlas::new()) } else { serde_json::from_str(text).ok() })
    }

    fn on(&self, server: &str) -> Vec<Trader> {
        self.all().get(server).cloned().unwrap_or_default()
    }

    fn put(&self, server: &str, trader: Trader) -> Result<(), String> {
        self.change(server, |all| {
            all.retain(|t| t.who != trader.who);
            all.push(trader);
            // Those we haven't seen for the longest make room.
            all.sort_by_key(|t| t.seen);
            all.drain(..all.len().saturating_sub(MOST_KNOWN));
        })
    }

    fn forget(&self, server: &str, who: i64) -> Result<(), String> {
        self.change(server, |all| all.retain(|t| t.who != who))
    }

    /// A list that can't be read is left as it is, rather than written over.
    fn change(&self, server: &str, change: impl FnOnce(&mut Vec<Trader>)) -> Result<(), String> {
        let _one_at_a_time = FILE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = read(&self.file)?;
        change(all.entry(server.into()).or_default());
        let text = serde_json::to_string(&all).map_err(|e| e.to_string())?;
        let written = self.file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(&self.file, text));
        self.known.forget();
        written.map_err(|e| format!("I can't write down what the villagers sell: {e}"))
    }
}

fn read(file: &Path) -> Result<Atlas, String> {
    let unreadable = |why: String| format!("I can't read my list of villagers: {why}");
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| unreadable(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Atlas::new()),
        Err(e) => Err(unreadable(e.to_string())),
    }
}

// ---- Trading ----

/// What the bot has in front of it.
#[derive(Default)]
pub struct Memory {
    shown: RefCell<Option<Shown>>,
    /// The number of each villager's trade, 0 for none, by its lasting id.
    jobs: RefCell<BTreeMap<i64, i64>>,
}

/// Where a villager's trade is in what the server tells us about it.
const JOB: u32 = 2;

/// How far a trade has got. It's kept when dying starts the job again.
#[derive(Default)]
struct Tally {
    /// How many we've bought or sold, and the emeralds that went for it or came of it.
    done: Cell<i32>,
    emeralds: Cell<i32>,
}

/// Whether a villager would take it as it is, and nobody would miss the name or the enchantment on it.
fn is_plain(item: &Item) -> bool {
    item.details().is_none_or(|d| d.get("ench").is_none() && d.get("display").is_none())
}

const NO_VILLAGERS: &str = "I don't know any villagers yet. Take me to a village and say \"look at the villagers\".";

impl Bot {
    pub(super) fn on_trades(&self, window: i32, level: i32, who: i64, title: &str, offers: &Tag) {
        let offers = offers.get("Recipes").map_or(&[][..], Tag::items).iter().filter_map(Offer::read).collect();
        self.work.trading.shown.replace(Some(Shown { window, who, profession: profession_of(title), level: level.into(), offers }));
        // One that has just learned something shows its offers again.
        let new = Screen { window, kind: screen::TRADING };
        if self.bag.screen.get() != Some(new) {
            self.on_screen(new);
        }
    }

    pub(super) fn note_job(&self, who: i64, metadata: &Metadata) {
        if let Some(job) = detail(metadata, JOB) {
            self.work.trading.jobs.borrow_mut().insert(who, job);
        }
    }

    /// The villagers we know in this dimension, where they are now if we see them.
    fn known_traders(&self) -> Vec<Trader> {
        let dimension = self.world.borrow().dimension;
        let mut all = self.life.traders.on(&self.life.settings.server());
        all.retain(|t| t.dimension == dimension);
        let entities = self.entities.borrow();
        for t in &mut all {
            if let Some(e) = entities.values().find(|e| e.unique == t.who) {
                let p = block_of(e.pos);
                t.at = [p.x, p.y, p.z];
            }
        }
        all
    }

    /// Villagers and wandering traders in view, the nearest first: their ids, the lasting ones too.
    fn villagers_in_view(&self) -> Vec<(u64, i64)> {
        let (entities, young) = (self.entities.borrow(), self.work.young.borrow());
        let is_one = |kind: &str| matches!(kind, "villager_v2" | "villager" | "wandering_trader");
        let mut all: Vec<(f64, u64, i64)> = entities
            .iter()
            .filter(|(_, e)| is_one(e.kind) && !young.contains(&e.unique))
            .map(|(&id, e)| (self.distance_to(block_of(e.pos)), id, e.unique))
            .filter(|v| v.0 <= AROUND)
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all.into_iter().map(|v| (v.1, v.2)).collect()
    }

    /// Walks up to a villager without digging or building, and opens its trades. Returns whether they're open.
    async fn open_trades(self: &Rc<Self>, id: u64) -> bool {
        // A villager that walks about, or runs from a zombie, is out of a closer reach again before we've clicked on it.
        const REACH: f64 = 3.2;
        const CLOSE: f64 = 2.0;
        const LONGEST: i64 = 400;
        self.close_screen();
        self.work.watch.aim_at_mob(id);
        let whereabouts = || self.entities.borrow().get(&id).map(|e| e.pos);
        let (mut clicks, mut misses) = (0, 0);
        let began = self.tick.get();
        while self.tick.get() - began < LONGEST {
            let Some(at) = whereabouts() else { return false };
            if self.reach_to(at) > REACH || !self.can_see(at) {
                // Next to it isn't enough: there may be a wall in between, such as beside its bed.
                let bot = self.clone();
                let sees = move |f: Pos| {
                    let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
                    let level = (at.y - f64::from(f.y)).abs();
                    let flat = (at.x - eyes.x).hypot(at.z - eyes.z);
                    level <= 1.5 && flat <= CLOSE && bot.can_see_from(eyes, at)
                };
                if !self.tread(Goal::around(block_of(at), sees)).await {
                    misses += 1;
                    if misses >= 3 {
                        return false;
                    }
                    wait(10).await; // (it may be on its way out of there)
                }
                turn(Step::default()).await;
                continue;
            }
            // A name tag would name it.
            let is_harmless = |slot: &usize| {
                let name = self.bag.slot_names()[*slot];
                name != "name_tag" && name != "lead" && !name.ends_with("spawn_egg")
            };
            let hands = || std::iter::once(self.bag.held.get()).chain(0..9);
            let Some(slot) = hands().find(|&s| self.bag.items()[s].is_empty()).or_else(|| hands().find(is_harmless)) else { return false };
            if self.bag.held.get() != slot {
                self.hold_slot(slot);
            }
            turn(Step::look(self.face(vec3(at.x, at.y + 1.2, at.z)))).await;
            self.work.trading.shown.take();
            self.send(send::use_on_entity(id, Touch::Interact, slot, &self.bag.held_item(), self.position.get()));
            if until(20, || self.trades_are_open()).await {
                self.note_trades(at);
                return true;
            }
            clicks += 1;
            if clicks >= 3 {
                break;
            }
        }
        false
    }

    fn trades_are_open(&self) -> bool {
        let screen = self.bag.screen.get();
        self.work.trading.shown.borrow().as_ref().is_some_and(|s| screen == Some(Screen { window: s.window, kind: screen::TRADING }))
    }

    /// Writes down what the villager in front of us offers.
    fn note_trades(&self, at: Vec3) {
        let p = block_of(at);
        let trader = self.work.trading.shown.borrow().as_ref().map(|s| Trader {
            who: s.who,
            at: [p.x, p.y, p.z],
            dimension: self.world.borrow().dimension,
            profession: s.profession.clone(),
            level: s.level,
            offers: s.offers.clone(),
            seen: now(),
        });
        if let Some(Err(why)) = trader.map(|t| self.life.traders.put(&self.life.settings.server(), t)) {
            self.log(why);
        }
    }

    /// Closes the screen, and has the server tell us what we've got.
    async fn leave_trades(&self, has_traded: bool) {
        self.close_screen();
        wait(5).await;
        if has_traded {
            self.refresh_bag();
            wait(22).await;
        }
    }

    /// Following a villager can end in a hole or a cave with no way out on foot, and then we'd reach none of the others.
    /// Going back to where we began may take some digging.
    async fn climb_back(self: &Rc<Self>, start: Pos) {
        if self.feet().y < start.y - 2 && !self.tread(Goal::near(start, 3.0, 2)).await {
            self.travel(Goal::near(start, 3.0, 2), 2).await;
        }
    }

    /// Goes to every villager around that we haven't read since then. Returns how many we've read, and how many we
    /// couldn't.
    async fn read_villagers(self: &Rc<Self>, since: u64) -> (usize, usize) {
        let (mut read, mut failed) = (0, Vec::new());
        let start = self.feet();
        // Where we last saw each of them.
        let mut seen: BTreeMap<i64, Pos> = BTreeMap::new();
        for _ in 0..2 * MOST_VISITS {
            let known = self.known_traders();
            let is_new = |v: &(u64, i64)| !failed.contains(&v.1) && !known.iter().any(|t| t.who == v.1 && t.seen >= since);
            let in_view = self.villagers_in_view();
            for v in &in_view {
                if let Some(e) = self.entities.borrow().get(&v.0) {
                    seen.insert(v.1, block_of(e.pos));
                }
            }
            let Some((id, who)) = in_view.into_iter().find(is_new) else {
                // Those at the other end of the village are out of our sight by now.
                let here = self.feet();
                let left = seen.iter().filter(|(who, _)| is_new(&(0, **who)));
                let Some((&who, &at)) = left.min_by(|a, b| away(*a.1, here).total_cmp(&away(*b.1, here))) else { break };
                self.tread(Goal::near(at, 6.0, 4)).await;
                if !until(40, || self.villagers_in_view().iter().any(|v| v.1 == who)).await {
                    failed.push(who);
                    self.climb_back(start).await;
                }
                continue;
            };
            self.now("Looking at what the villagers sell");
            let is_open = self.open_trades(id).await;
            self.leave_trades(false).await;
            // One that's open but can't be written down would come up again and again.
            if is_open && self.known_traders().iter().any(|t| t.who == who && t.seen >= since) {
                read += 1;
                self.work.gather.note_progress();
            } else {
                failed.push(who);
                self.climb_back(start).await;
            }
        }
        (read, failed.len())
    }

    // ---- Paying ----

    /// The slots with something that a villager takes as this, leaving out what belongs to somebody else.
    fn purse(&self, goods: &Goods) -> Vec<(usize, i32)> {
        if self.owed.holds(&goods.name) {
            return Vec::new();
        }
        let items = self.bag.items();
        let is_good = |i: &Item| self.bag.name_of(i) == goods.name && goods.kind.is_none_or(|k| k == i.meta) && is_plain(i);
        items.iter().take(BAG_SIZE).enumerate().filter(|(_, i)| is_good(i)).map(|(slot, i)| (slot, i.count.into())).collect()
    }

    fn carried_for(&self, goods: &Goods) -> i32 {
        self.purse(goods).iter().map(|p| p.1).sum()
    }

    /// How many trades we can pay for, with what's in the chests at home too if `with_chests`.
    fn affordable(&self, offer: &Offer, with_chests: bool) -> i32 {
        let have = |g: &Goods| self.carried_for(g) + if with_chests { self.in_stock(&g.name) } else { 0 };
        offer.costs().map(|g| have(g) / g.count).min().unwrap_or(0)
    }

    /// Gets the price of so many trades out of the chests at home, as far as we don't carry it.
    async fn fetch_price(self: &Rc<Self>, offer: &Offer, times: i32) -> Outcome {
        self.go_to_chests().await?;
        for goods in offer.costs() {
            let missing = goods.count * times - self.carried_for(goods);
            if missing > 0 {
                self.take_from_stock(lasting(&goods.name), missing).await;
            }
        }
        Ok(())
    }

    /// Makes so many trades of an offer in one request, with the villager's screen open. The server does all of it or
    /// nothing, so nothing is left lying on its counter, where closing the screen would lose it.
    async fn strike_deal(&self, offer: &Offer, times: i32) -> bool {
        // What the request itself has put somewhere goes by its number.
        let request = self.bag.next_id();
        let counters = || offer.costs().zip(COUNTERS);
        let mut changes = Vec::new();
        for (goods, (kind, slot)) in counters() {
            let mut left = goods.count * times;
            for (from, have) in self.purse(goods) {
                let n = have.min(left);
                if n > 0 {
                    let stack_id = if left == goods.count * times { 0 } else { request };
                    changes.push(Change::Put { count: n as u8, from: open_place(&self.bag, from), to: Place { kind, slot, stack_id } });
                    left -= n;
                }
            }
            if left > 0 {
                return false;
            }
        }
        changes.push(Change::Trade { recipe: offer.id, times: times as u8 });
        for (goods, (kind, slot)) in counters() {
            changes.push(Change::Consume { count: (goods.count * times) as u8, from: Place { kind, slot, stack_id: request } });
        }
        let total = offer.goods.count * times;
        let made = {
            let names = self.bag.names();
            let id = names.iter().find(|n| *n.1 == offer.goods.name).map(|n| *n.0);
            let Some(id) = id else { return false };
            Item { id, meta: offer.goods.kind.unwrap_or(0), ..Default::default() }
        };
        let to = {
            let items = self.bag.items();
            let most = i32::from(stack_size(&offer.goods.name));
            let is_same = |i: &Item| i.id == made.id && i.meta == made.meta && i32::from(i.count) + total <= most && i.extra == made.extra;
            let same = if offer.goods.magic.is_empty() { items.iter().position(is_same) } else { None };
            same.or_else(|| items.iter().position(Item::is_empty))
        };
        let Some(to) = to else { return false };
        let from = Place { kind: container::CREATED, slot: 50, stack_id: self.bag.next_id() };
        changes.push(Change::Put { count: total as u8, from, to: open_place(&self.bag, to) });
        let what = format!("traded {} for {}", offer.price_told(times), offer.goods.told(times));
        self.ask(changes, what, Some(made)).await
    }

    /// Trades with the villager whose screen is open until we have so many, it has no more, or we can't pay. Returns
    /// whether it came to anything.
    async fn trade_here(&self, wish: Wish, offer_id: u32, count: i32, tally: &Tally) -> bool {
        let mut has_traded = false;
        while tally.done.get() < count {
            let offer = {
                let shown = self.work.trading.shown.borrow();
                let offer = shown.as_ref().and_then(|s| s.offers.iter().find(|o| o.id == offer_id));
                let Some(offer) = offer.filter(|_| self.trades_are_open()).cloned() else { break };
                offer
            };
            let wanted = wish.trades(&offer, count - tally.done.get());
            let times = wanted.min(offer.most - offer.used).min(self.affordable(&offer, false)).min(offer.at_once());
            if times <= 0 || !self.strike_deal(&offer, times).await {
                break;
            }
            has_traded = true;
            tally.done.set(tally.done.get() + wish.each(&offer) * times);
            let emeralds = if offer.is_sale() { offer.goods.count } else { offer.emeralds() };
            tally.emeralds.set(tally.emeralds.get() + emeralds * times);
            // The server doesn't say how many are left.
            if let Some(o) = self.work.trading.shown.borrow_mut().as_mut().and_then(|s| s.offers.iter_mut().find(|o| o.id == offer_id)) {
                o.used += times;
            }
            self.work.gather.note_progress();
        }
        has_traded
    }

    /// The villager itself, after going to where it was. None: it isn't there any more, or there's no way.
    async fn find_trader(self: &Rc<Self>, trader: &Trader) -> Option<u64> {
        let find = || self.entities.borrow().iter().find(|(_, e)| e.unique == trader.who).map(|(&id, _)| id);
        if self.distance_to(trader.pos()) > IN_SIGHT {
            self.travel(Goal::near(trader.pos(), 12.0, 6), 6).await;
        }
        until(60, || find().is_some()).await;
        if find().is_none() && self.distance_to(trader.pos()) <= IN_SIGHT {
            self.log(format!("I don't see {} any more", trader.name()));
            if let Err(why) = self.life.traders.forget(&self.life.settings.server(), trader.who) {
                self.log(why);
            }
        }
        find()
    }

    // ---- New offers ----

    /// Has a librarian that nobody has traded with yet think of other books, until one of them is the one we want: it
    /// does that when its lectern goes and comes back. Returns why not, if it didn't come to that.
    async fn renew_offers(self: &Rc<Self>, wish: Wish) -> Outcome<Option<String>> {
        let what = wish.what();
        let nobody = || format!("no villager I know sells {what}. Say trades to hear what they do trade");
        let is_new = |t: &Trader| t.profession == "librarian" && t.level == 0 && t.offers.iter().all(|o| o.used == 0);
        let here = self.feet();
        let mut librarians: Vec<Trader> = self.known_traders().into_iter().filter(|t| is_new(t) && away(t.pos(), here) <= AROUND).collect();
        librarians.sort_by(|a, b| away(a.pos(), here).total_cmp(&away(b.pos(), here)));
        if librarians.is_empty() {
            return Ok(Some(nobody()));
        }
        let have = |token| self.count(token) + self.in_stock(token);
        if have("book") == 0 || have("emerald") < CHEAPEST_BOOK {
            return Ok(Some(format!(
                "{}. A new librarian here may come to sell it, but I need a book and some emeralds before I ask for other offers",
                nobody()
            )));
        }
        if self.is_night() {
            return Ok(Some(format!("{}. By day I can have a new librarian here think of other offers", nobody())));
        }
        for librarian in librarians {
            let lecterns = self.world.borrow().find(|k| k.name == "lectern", middle(librarian.pos()), 4);
            let near = |&(p, off): &(Pos, f64)| off <= LECTERN && self.may_go(p) && !self.is_in_building(p);
            let Some((lectern, _)) = lecterns.into_iter().find(near) else { continue };
            if let Some(tries) = self.renew_at(&librarian, lectern, wish).await? {
                self.log(format!("The librarian came up with a {what} after {tries} tries"));
                return Ok(None);
            }
        }
        Ok(Some(format!("no villager I know sells {what}, and the new librarians here didn't come up with it. Ask me again to go on trying")))
    }

    /// Takes a librarian's lectern away and puts it back until it offers what we want. Returns how many tries that took.
    async fn renew_at(self: &Rc<Self>, librarian: &Trader, mut lectern: Pos, wish: Wish) -> Outcome<Option<u32>> {
        let began = self.tick.get();
        for tries in 1.. {
            if self.tick.get() - began > LONGEST_RENEWAL || self.is_night() {
                break;
            }
            self.now(format!("Having the librarian think of other books (try {tries})"));
            self.make_room(&["lectern", "emerald", "book"]).await?;
            let had = self.count("lectern");
            if !(self.stroll_into_view(lectern).await && self.dig_one(lectern).await) {
                break;
            }
            wait(10).await;
            self.collect(&|n| n == "lectern", 6.0).await;
            // It has to notice that its work is gone, or else it keeps its offers. One that never does has been traded with.
            let has_job = || self.work.trading.jobs.borrow().get(&librarian.who).is_some_and(|j| *j != 0);
            let has_lost_it = until(FORGETS, || !has_job()).await;
            let Some(place) = self.put_back(lectern, had).await? else {
                return GiveUp::because(format!("I took the lectern at {}, {}, {} and couldn't put it back", lectern.x, lectern.y, lectern.z));
            };
            lectern = place;
            if !has_lost_it {
                break;
            }
            until(FORGETS, has_job).await;
            let mut offers = None;
            for _ in 0..8 {
                wait(20).await;
                let id = self.entities.borrow().iter().find(|(_, e)| e.unique == librarian.who).map(|(&id, _)| id);
                let Some(id) = id else { return Ok(None) };
                if self.open_trades(id).await {
                    offers = self.work.trading.shown.borrow().as_ref().map(|s| s.offers.clone());
                    self.leave_trades(false).await;
                    break;
                }
            }
            // It may have taken up another trade, or none.
            let Some(offers) = offers else { return Ok(None) };
            self.work.gather.note_progress();
            let on_sale = |o: &Offer| o.level == 0 && wish.is_met_by(o);
            if offers.iter().any(on_sale) {
                return Ok(Some(tries));
            }
        }
        Ok(None)
    }

    /// Puts the lectern back where it was, or right beside that if the villager has gone to stand there. `had`: how many
    /// we carried before we took it. Returns where it is.
    async fn put_back(self: &Rc<Self>, lectern: Pos, had: i32) -> Outcome<Option<Pos>> {
        let beside = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];
        for round in 0..4 {
            // The server may not have let us take it.
            if self.block_name(lectern) == "lectern" {
                return Ok(Some(lectern));
            }
            if self.count("lectern") <= had {
                self.collect(&|n| n == "lectern", 8.0).await;
            }
            let spots = beside.iter().take(if round < 2 { 1 } else { beside.len() });
            for p in spots.map(|(x, z)| pos(lectern.x + x, lectern.y, lectern.z + z)) {
                if self.count("lectern") > 0 && self.block_name(p) == "air" && self.put_lectern(p).await? {
                    return Ok(Some(p));
                }
            }
            wait(10).await;
        }
        Ok(None)
    }

    async fn put_lectern(self: &Rc<Self>, p: Pos) -> Outcome<bool> {
        let is_taken = self.entities.borrow().values().any(|e| {
            let off = |a: f64, b: i32| (a - f64::from(b) - 0.5).abs() < 0.8;
            e.item.is_none() && off(e.pos.x, p.x) && off(e.pos.z, p.z) && (e.pos.y - f64::from(p.y)).abs() < 1.5
        });
        if is_taken || !self.is_solid(pos(p.x, p.y - 1, p.z)) {
            return Ok(false);
        }
        // From beside it: we may be standing where it goes, having picked it up there.
        let bot = self.clone();
        let below = middle(pos(p.x, p.y - 1, p.z));
        let will_do = move |f: Pos| {
            let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
            (f.x, f.z) != (p.x, p.z) && distance(eyes, below) <= REACH - 0.6 && bot.world.borrow().view(eyes, p).is_ok()
        };
        Ok(self.stroll(Goal::around(p, will_do)).await && self.place_at(p, "lectern", false, false).await?.is_some())
    }

    /// Buys or sells so many, going from one villager to the next until it's done. The reason when that isn't all of it.
    async fn trade(self: &Rc<Self>, wish: Wish, count: i32, tally: &Tally) -> Outcome<Option<String>> {
        let mut has_looked = false;
        let mut has_renewed = false;
        let start = self.feet();
        let mut has_checked_chests = false;
        // Those that didn't open, or refused.
        let mut skipped: Vec<i64> = Vec::new();
        for _ in 0..MOST_VISITS {
            let left = count - tally.done.get();
            let here = self.feet();
            let known: Vec<Trader> = self.known_traders().into_iter().filter(|t| !skipped.contains(&t.who) && away(t.pos(), here) <= FAR).collect();
            let all = deals(&known, wish, here, now());
            if all.iter().all(|d| wish.trades(d.offer, left) == 0) && !all.is_empty() {
                return Ok(None); // too few left to sell for another emerald
            }
            if all.is_empty() {
                if !std::mem::replace(&mut has_looked, true) {
                    self.read_villagers(now().saturating_sub(FRESH)).await;
                    continue;
                }
                let is_sold = known.iter().any(|t| t.offers.iter().any(|o| o.level <= t.level && wish.is_met_by(o)));
                if matches!(wish, Wish::Magic(_)) && !is_sold && skipped.is_empty() && !known.is_empty() && !std::mem::replace(&mut has_renewed, true)
                {
                    if let Some(why) = self.renew_offers(wish).await? {
                        return Ok(Some(why));
                    }
                    continue;
                }
                let what = wish.what();
                return Ok(Some(match () {
                    () if self.known_traders().is_empty() => "I don't see any villagers with work here. Take me to a village".into(),
                    () if !skipped.is_empty() => {
                        "the villager wouldn't trade. It may be asleep, busy with someone else, or out of my reach. Ask me again later".into()
                    }
                    () if !is_sold => {
                        let verb = if matches!(wish, Wish::Sell(_)) { "buys" } else { "sells" };
                        format!("no villager I know {verb} {what}. Say trades to hear what they do trade")
                    }
                    () if matches!(wish, Wish::Sell(_)) => {
                        format!("the villagers want no more {what} for now. They will after they've worked a while")
                    }
                    () => format!("the villagers are out of {what}. They restock twice a day, at their workplace"),
                }));
            }
            // What we'd rather buy all at once may be waiting at home, in chests we haven't looked in yet.
            let is_short = all.first().is_some_and(|d| self.affordable(d.offer, false) < wish.trades(d.offer, left).min(d.left));
            if is_short && !has_checked_chests && self.home().is_some_and(|h| away(h, here) <= FAR) && self.chests_at_home().is_empty() {
                has_checked_chests = true;
                if self.go_to_chests().await.is_ok() {
                    self.look_in_chests(0).await;
                }
                continue;
            }
            let Some(deal) = all.iter().find(|d| self.affordable(d.offer, true) > 0) else {
                // Somebody may have filled the chests since.
                if self.home().is_some_and(|h| away(h, here) <= FAR) && !std::mem::replace(&mut has_checked_chests, true) {
                    if self.go_to_chests().await.is_ok() {
                        self.look_in_chests(now().saturating_sub(60)).await;
                    }
                    continue;
                }
                let offer = all[0].offer;
                let missing: Vec<String> = offer
                    .costs()
                    .filter_map(|g| {
                        let short = g.count - self.carried_for(g) - self.in_stock(&g.name);
                        (short > 0).then(|| counted(short, &g.name))
                    })
                    .collect();
                return Ok(Some(match wish {
                    Wish::Sell(_) => format!("I need {} more for a trade", missing.join(" and ")),
                    _ => format!("I'm {} short: {} costs {}", missing.join(" and "), offer.goods.told(1), offer.price_told(1)),
                }));
            };
            let (trader, offer) = (deal.trader.clone(), deal.offer.clone());
            let times = wish.trades(&offer, left).min(deal.left).min(self.affordable(&offer, true));
            if self.affordable(&offer, false) < times {
                self.now("Getting something to pay with");
                if let Err(why) = self.fetch_price(&offer, times).await {
                    self.log(format!("Nothing from the chests: {why}"));
                }
                if self.affordable(&offer, false) == 0 {
                    return Ok(Some("I couldn't get what it costs out of the chests at home".into()));
                }
            }
            self.make_room(&offer.costs().map(|g| lasting(&g.name)).collect::<Vec<_>>()).await?;
            self.now(format!("Going to trade with {}", trader.name()));
            let Some(id) = self.find_trader(&trader).await else {
                skipped.push(trader.who);
                continue;
            };
            if !self.open_trades(id).await {
                self.leave_trades(false).await;
                self.climb_back(start).await;
                skipped.push(trader.who);
                continue;
            }
            // Prices change, so another may be the best now. One that we've just read is up to date.
            let known = self.known_traders();
            let is_open = |t: &&Trader| !skipped.contains(&t.who);
            let known: Vec<Trader> = known.iter().filter(is_open).cloned().collect();
            let best = deals(&known, wish, here, now()).into_iter().find(|d| self.affordable(d.offer, true) > 0).map(|d| (d.trader.who, d.offer.id));
            let Some((_, offer_id)) = best.filter(|b| b.0 == trader.who) else {
                self.leave_trades(false).await;
                continue;
            };
            let has_traded = self.trade_here(wish, offer_id, count, tally).await;
            if let Some(at) = self.entities.borrow().get(&id).map(|e| e.pos) {
                self.note_trades(at);
            }
            self.leave_trades(has_traded).await;
            if !has_traded {
                skipped.push(trader.who);
            }
            if tally.done.get() >= count {
                return Ok(None);
            }
        }
        Ok(Some("I've been to all the villagers I could".into()))
    }

    // ---- Orders ----

    /// "bread 12", "mending book", "oak log 5": the words and the number.
    fn wish_in(&self, args: &[&str], is_sale: bool) -> Option<(Wish, Option<i32>)> {
        let count = args.last().filter(|_| args.len() > 1).and_then(|n| n.parse::<i32>().ok());
        let words = &args[..args.len() - usize::from(count.is_some())];
        if words.is_empty() || count.is_some_and(|n| !(1..=MOST).contains(&n)) {
            return None;
        }
        let token = || self.planner().and_then(|p| p.token_for(&words.join("_")));
        let wish = match enchantment_named(&words.join("_")) {
            _ if is_sale => Wish::Sell(token()?),
            Some(magic) => Wish::Magic(magic),
            None => Wish::Buy(token()?),
        };
        Some((wish, count))
    }

    /// `buy <item> [count]` and `sell <item> [count]`
    pub(super) fn order_trade(self: &Rc<Self>, args: &[&str], is_sale: bool) {
        let Some((wish, count)) = self.wish_in(args, is_sale) else {
            return self.usage(if is_sale { "sell <item> [how many]" } else { "buy <item or enchantment> [how many]" });
        };
        // Without a number: all we carry, or else all there is at home. Buying, one trade.
        let count = count.unwrap_or_else(|| match wish {
            Wish::Sell(token) => Some(self.count(token)).filter(|n| *n > 0).unwrap_or_else(|| self.in_stock(token)).min(MOST),
            _ => 1,
        });
        if count == 0 {
            return self.refuse(format!("I have no {} to sell, and there's none in the chests at home.", wish.what()));
        }
        self.stand_down("starting a job");
        let verb = if is_sale { "selling" } else { "buying" };
        let label = if is_sale || count > 1 { format!("{verb} {count} {}", wish.what()) } else { format!("{verb} {}", wish.what()) };
        self.say(format!("{}{}.", verb[..1].to_uppercase(), &label[1..]));
        let tally = Rc::new(Tally::default());
        self.start_job(label, true, move |bot| {
            let tally = tally.clone();
            async move {
                let trouble = bot.trade(wish, count, &tally).await;
                bot.leave_trades(false).await;
                let (done, emeralds) = (tally.done.get(), counted(tally.emeralds.get(), "emerald"));
                let trouble = match trouble {
                    Ok(None) => None,
                    Ok(Some(why)) => Some(why),
                    Err(why) => Some(why.to_string()),
                };
                if done == 0 {
                    return GiveUp::because(trouble.unwrap_or_else(|| format!("{count} {} isn't enough for a trade", wish.what())));
                }
                let did = if is_sale { "sold" } else { "bought" };
                let what = wish.what();
                let Some(why) = trouble else {
                    bot.say(format!("I {did} {done} {what} for {emeralds}."));
                    return Ok(());
                };
                bot.say(format!("I {did} {done} of {count} {what} for {emeralds}, and then stopped: {why}."));
                Err(GiveUp::Told)
            }
        });
    }

    /// `trades [item]`: who sells or buys what, the nearest or the cheapest first.
    pub(super) fn order_trades(&self, args: &[&str]) {
        let known = self.known_traders();
        if known.is_empty() {
            return self.say(NO_VILLAGERS);
        }
        let (here, now) = (self.feet(), now());
        if args.is_empty() {
            let mut known: Vec<&Trader> = known.iter().filter(|t| !t.offers.is_empty()).collect();
            known.sort_by(|a, b| away(a.pos(), here).total_cmp(&away(b.pos(), here)));
            let told: Vec<String> = known.iter().take(MOST_TOLD).map(|t| t.told(None, now)).collect();
            let more = known.len().saturating_sub(MOST_TOLD);
            let more = if more > 0 { format!(" I know {more} more: ask about one thing, such as \"trades bread\".") } else { String::new() };
            return self.say(format!("{}{more}", told.join(" ")));
        }
        let Some((wish, _)) = self.wish_in(args, false) else {
            return self.say(format!("I don't know what \"{}\" is. Use the game's name, such as oak_log.", args.join(" ")));
        };
        let mut told = Vec::new();
        for wish in std::iter::once(wish).chain(if let Wish::Buy(token) = wish { Some(Wish::Sell(token)) } else { None }) {
            let mut traders: Vec<&Trader> = Vec::new();
            for d in deals(&known, wish, here, now) {
                if !traders.contains(&d.trader) {
                    traders.push(d.trader);
                }
            }
            told.extend(traders.iter().take(MOST_TOLD).map(|t| t.told(Some(wish), now)));
        }
        self.say(if told.is_empty() { format!("No villager I know trades {} right now.", wish.what()) } else { told.join(" ") });
    }

    /// `villagers`: goes round those nearby and looks at what they sell.
    pub(super) fn order_villagers(self: &Rc<Self>) {
        self.stand_down("starting a job");
        self.say("I'll see what the villagers here sell.");
        let since = now();
        self.start_job("looking at the villagers", true, move |bot| async move {
            let (read, failed) = bot.read_villagers(since).await;
            let read = read.max(bot.known_traders().iter().filter(|t| t.seen >= since).count());
            if read == 0 {
                return GiveUp::because(if failed > 0 {
                    "none of the villagers here showed me what they sell. They may be asleep, or have no work"
                } else {
                    "I see no villagers here. Take me to a village"
                });
            }
            let failed = if failed > 0 { format!(" {failed} had nothing to trade, or I couldn't get to them.") } else { String::new() };
            bot.say(format!(
                "I know what {read} villager{} here trade{}.{failed}",
                if read == 1 { "" } else { "s" },
                if read == 1 { "s" } else { "" }
            ));
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goods(count: i32, name: &str) -> Goods {
        Goods { name: name.into(), count, kind: None, magic: Vec::new() }
    }

    fn offer(id: u32, price: Goods, goods: Goods) -> Offer {
        Offer { id, price, also: None, goods, used: 0, most: 16, level: 0 }
    }

    fn trader(who: i64, x: i32, offers: Vec<Offer>) -> Trader {
        Trader { who, at: [x, 64, 0], dimension: 0, profession: "farmer".into(), level: 0, offers, seen: 1000 }
    }

    fn best(traders: &[Trader], wish: Wish, now: u64) -> Vec<(i64, u32)> {
        deals(traders, wish, pos(0, 64, 0), now).iter().map(|d| (d.trader.who, d.offer.id)).collect()
    }

    #[test]
    fn the_cheapest_comes_first_and_then_the_nearest() {
        let bread = |id, emeralds, n| offer(id, goods(emeralds, "emerald"), goods(n, "bread"));
        let traders = [trader(1, 90, vec![bread(1, 1, 6)]), trader(2, 5, vec![bread(2, 1, 5)]), trader(3, 40, vec![bread(3, 2, 12)])];
        assert_eq!(best(&traders, Wish::Buy("bread"), 1000), [(3, 3), (1, 1), (2, 2)]);
        assert!(best(&traders, Wish::Sell("bread"), 1000).is_empty());
        let wheat = |id, n| offer(id, goods(n, "wheat"), goods(1, "emerald"));
        let traders = [trader(1, 5, vec![wheat(1, 20)]), trader(2, 9, vec![wheat(2, 18)])];
        assert_eq!(best(&traders, Wish::Sell("wheat"), 1000), [(2, 2), (1, 1)], "whoever takes the fewest for an emerald");
    }

    #[test]
    fn what_is_locked_or_used_up_does_not_count() {
        let mut one = offer(1, goods(1, "emerald"), goods(6, "bread"));
        (one.used, one.most) = (16, 16);
        let locked = Offer { level: 2, ..offer(2, goods(1, "emerald"), goods(6, "bread")) };
        let traders = [trader(1, 5, vec![one, locked])];
        assert!(best(&traders, Wish::Buy("bread"), 1000).is_empty());
        assert_eq!(best(&traders, Wish::Buy("bread"), 1000 + RESTOCKED), [(1, 1)], "it has restocked by then");
    }

    #[test]
    fn counts_in_whole_trades() {
        let bread = offer(1, goods(1, "emerald"), goods(6, "bread"));
        assert_eq!([1, 6, 7].map(|n| Wish::Buy("bread").trades(&bread, n)), [1, 1, 2]);
        let wheat = offer(1, goods(20, "wheat"), goods(1, "emerald"));
        assert_eq!([19, 20, 59].map(|n| Wish::Sell("wheat").trades(&wheat, n)), [0, 1, 2]);
        assert_eq!((bread.at_once(), wheat.at_once()), (10, 3), "what fits in a stack");
    }

    #[test]
    fn reads_an_offer() {
        let tree = |fields: Vec<(&str, Tag)>| Tag::Compound(fields.into_iter().map(|(n, t)| (n.to_owned(), t)).collect());
        let item = |name: &str, n: i8, more: Vec<(&str, Tag)>| {
            let mut all = vec![("Name", Tag::String(format!("minecraft:{name}"))), ("Count", Tag::Byte(n)), ("Damage", Tag::Short(0))];
            all.extend(more);
            tree(all)
        };
        let mending = tree(vec![("ench", Tag::List(vec![tree(vec![("id", Tag::Short(26)), ("lvl", Tag::Short(1))])]))]);
        let recipe = tree(vec![
            ("buyA", item("emerald", 20, vec![])),
            ("buyCountA", Tag::Int(14)),
            ("buyB", item("book", 1, vec![])),
            ("buyCountB", Tag::Int(1)),
            ("sell", item("enchanted_book", 1, vec![("tag", mending)])),
            ("uses", Tag::Int(1)),
            ("maxUses", Tag::Int(12)),
            ("tier", Tag::Int(0)),
            ("netId", Tag::Int(4321)),
        ]);
        let offer = Offer::read(&recipe).unwrap();
        assert_eq!((offer.id, offer.used, offer.most, offer.emeralds()), (4321, 1, 12, 14), "the price is what it asks now");
        assert!(Wish::Magic("mending").is_met_by(&offer) && !Wish::Magic("sharpness").is_met_by(&offer));
        assert_eq!(
            trader(1, 5, vec![offer]).told(None, 1000),
            "The farmer at 5, 64, 0 sells 1 enchanted book (mending 1) for 14 emeralds and 1 book."
        );
        assert_eq!(Offer::read(&tree(vec![("netId", Tag::Int(1))])), None);
    }

    #[test]
    fn enchantments_go_by_their_names() {
        assert_eq!(enchantment_named("Mending"), Some("mending"));
        assert_eq!(enchantment_named("silk touch book"), Some("silk_touch"));
        assert_eq!(enchantment_named("book_of_mending"), Some("mending"));
        assert_eq!(enchantment_named("bread"), None);
        assert_eq!(ENCHANTMENTS[super::super::bag::EFFICIENCY as usize], "efficiency");
    }

    #[test]
    fn what_was_seen_is_kept_for_the_other_bots() {
        let folder = std::env::temp_dir().join(format!("traders-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let file = folder.join("bots").join("traders.json");
        let (one, two) = (Traders::new(file.clone()), Traders::new(file.clone()));
        one.put("one.test", trader(1, 5, Vec::new())).unwrap();
        one.put("one.test", trader(1, 8, Vec::new())).unwrap();
        assert_eq!(two.on("one.test").iter().map(|t| t.at[0]).collect::<Vec<_>>(), [8]);
        assert!(two.on("other.test").is_empty());
        two.forget("one.test", 1).unwrap();
        assert!(two.on("one.test").is_empty());
        fs::write(&file, "{ broken").unwrap();
        assert!(one.put("one.test", trader(1, 5, Vec::new())).is_err(), "it isn't written over");
        fs::remove_dir_all(&folder).unwrap();
    }
}
