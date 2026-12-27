//! What's in the chests around home. Every chest we look into there is written down, in a file that the bots of one
//! program share, so that we can say what's in stock, fetch it, and put things away where they belong.

use std::cell::Ref;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::bag::{armour_of, food_points, spaced};
use super::craft::stack_size;
use super::life::Watched;
use super::planner::{fits, is_coal, is_log, is_planks};
use crate::proto::packets::Item;
use crate::proto::{Pos, pos};

/// Chests this close to the home chest are ours to use.
pub const AROUND_HOME: f64 = 16.0;
/// The same for the chests beside a building site, of which a big dig takes hundreds.
pub const AROUND_SITE: f64 = 84.0;
/// Slots in a chest by itself, and in two that are joined.
const SINGLE: usize = 27;
pub(super) const DOUBLE: usize = 54;

/// So many of an item, in so many slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pile {
    pub count: i32,
    pub slots: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chest {
    pub at: [i32; 3],
    pub dimension: i32,
    /// The other half of a double chest, as far as we can tell.
    #[serde(default)]
    pub other: Option<[i32; 3]>,
    /// "chest" or "barrel".
    pub name: String,
    pub size: usize,
    pub items: BTreeMap<String, Pile>,
    /// When we last looked, in seconds since 1970.
    pub seen: u64,
}

/// The chests of each server.
type Atlas = BTreeMap<String, Vec<Chest>>;

fn list(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn away(a: Pos, b: Pos) -> f64 {
    f64::from(a.x - b.x).hypot(f64::from(a.z - b.z)).hypot(f64::from(a.y - b.y))
}

impl Chest {
    pub fn new(at: Pos, dimension: i32, name: &str, contents: &[Item], name_of: impl Fn(&Item) -> &'static str) -> Chest {
        let mut items: BTreeMap<String, Pile> = BTreeMap::new();
        for item in contents.iter().filter(|i| !i.is_empty()) {
            let pile = items.entry(name_of(item).into()).or_default();
            pile.count += i32::from(item.count);
            pile.slots += 1;
        }
        Chest { at: list(at), dimension, other: None, name: name.into(), size: contents.len(), items, seen: now() }
    }

    pub fn pos(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }

    /// The blocks it's made of.
    pub fn blocks(&self) -> impl Iterator<Item = Pos> {
        [Some(self.at), self.other].into_iter().flatten().map(|a| pos(a[0], a[1], a[2]))
    }

    pub fn covers(&self, p: Pos) -> bool {
        self.blocks().any(|b| b == p)
    }

    pub fn count(&self, token: &str) -> i32 {
        self.items.iter().filter(|(name, _)| fits(token, name)).map(|(_, pile)| pile.count).sum()
    }

    pub(super) fn free_slots(&self) -> usize {
        self.size.saturating_sub(self.items.values().map(|p| p.slots).sum())
    }

    /// How many more of an item go in.
    pub fn room_for(&self, name: &str) -> i32 {
        let most = i32::from(stack_size(name));
        let pile = self.items.get(name).copied().unwrap_or_default();
        (pile.slots as i32 * most - pile.count).max(0) + self.free_slots() as i32 * most
    }

    /// The kind of thing that takes up most of it.
    pub fn family(&self) -> Option<Family> {
        let mut slots: BTreeMap<Family, usize> = BTreeMap::new();
        for (name, pile) in &self.items {
            *slots.entry(family_of(name)).or_default() += pile.slots;
        }
        slots.into_iter().max_by_key(|f| f.1).map(|f| f.0)
    }

    fn place(&self) -> String {
        format!("the {} at {}, {}, {}", spaced(&self.name), self.at[0], self.at[1], self.at[2])
    }
}

// ---- What belongs together ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Ore,
    Wood,
    Stone,
    Earth,
    Food,
    Crops,
    Gear,
    Redstone,
    Drops,
    Other,
}

pub fn family_of(name: &str) -> Family {
    if armour_of(name).is_some()
        || name_is!(
            name,
            r"_(sword|axe|pickaxe|shovel|hoe|spear)$|^(bow|crossbow|arrow|shield|mace|trident|elytra|shears|fishing_rod|flint_and_steel|totem_of_undying|bucket|\w+_bucket|torch)$"
        )
    {
        Family::Gear
    } else if is_coal(name)
        || name_is!(
            name,
            r"_(ore|ingot|nugget)$|^raw_(iron|gold|copper)|^(diamond|emerald|lapis_lazuli|quartz|amethyst_shard|ancient_debris|netherite_scrap)$|^(iron|gold|copper|diamond|emerald|lapis|coal|netherite|quartz)_block$"
        )
    {
        Family::Ore
    } else if is_log(name)
        || is_planks(name)
        || name == "stick"
        || name_is!(
            name,
            r"_sapling$|^(oak|spruce|birch|jungle|acacia|dark_oak|mangrove|cherry|pale_oak|bamboo|crimson|warped|wooden)_|_wood$|^chest$|^crafting_table$|^barrel$|^ladder$|^scaffolding$"
        )
    {
        Family::Wood
    } else if food_points(name) > 0.0 && !matches!(name, "carrot" | "beetroot" | "potato") || name == "golden_apple" {
        Family::Food
    } else if name_is!(
        name,
        r"_seeds$|^(wheat|carrot|potato|beetroot|sugar_cane|pumpkin|melon_block|cactus|kelp|cocoa_beans|bone_meal|nether_wart|hay_block)$"
    ) {
        Family::Crops
    } else if name_is!(
        name,
        r"^(dirt|grass_block|coarse_dirt|podzol|mud|clay|clay_ball|gravel|flint|sand|red_sand|snowball|snow|farmland|moss_block)$"
    ) {
        Family::Earth
    } else if name_is!(
        name,
        r"stone|brick|andesite|diorite|granite|deepslate|tuff|basalt|obsidian|concrete|terracotta|glass|calcite|netherrack|^furnace$"
    ) && !name.contains("redstone")
    {
        Family::Stone
    } else if name_is!(name, r"redstone|repeater|comparator|piston|hopper|dispenser|dropper|observer|rail|lever|tnt|minecart|slime_ball") {
        Family::Redstone
    } else if name_is!(
        name,
        r"^(bone|string|gunpowder|rotten_flesh|spider_eye|ender_pearl|blaze_rod|leather|feather|rabbit_hide|rabbit_foot|phantom_membrane|ink_sac|ghast_tear|egg)$|_wool$"
    ) {
        Family::Drops
    } else {
        Family::Other
    }
}

/// Where an item goes: with others of the same, else with its like, else in an empty chest, else wherever there's room.
/// Of two that are as good, the nearer to `from`.
pub fn best_for<'a>(name: &str, chests: impl IntoIterator<Item = &'a Chest>, from: Pos) -> Option<&'a Chest> {
    let family = family_of(name);
    let rank = |c: &Chest| match () {
        () if c.items.contains_key(name) => 0,
        () if c.family() == Some(family) => 1,
        () if c.items.is_empty() => 2,
        () => 3,
    };
    let with_room = chests.into_iter().filter(|c| c.room_for(name) > 0);
    with_room.map(|c| (rank(c), away(c.pos(), from), c)).min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|b| b.2)
}

// ---- Double chests ----

/// Which chests of a row that stand side by side and face the same way are joined. The game doesn't say, but starting from
/// an end of the row there's only one way it can be. `is_double`: nothing for a chest we haven't looked into.
fn pairs_in(row: &[Pos], is_double: impl Fn(Pos) -> Option<bool>) -> Vec<(Pos, Pos)> {
    let mut pairs: Vec<(Pos, Pos)> = Vec::new();
    let mut from_an_end = |row: &[Pos]| {
        let mut i = 0;
        while let Some(is_joined) = row.get(i).and_then(|&p| is_double(p)) {
            let Some(&next) = row.get(i + 1).filter(|&&n| is_joined && is_double(n) != Some(false)) else {
                i += 1;
                continue;
            };
            let is_new = |p: Pos| pairs.iter().all(|q| q.0 != p && q.1 != p);
            if is_new(row[i]) && is_new(next) {
                pairs.push((row[i], next));
            }
            i += 2;
        }
    };
    from_an_end(row);
    from_an_end(&row.iter().rev().copied().collect::<Vec<_>>());
    pairs
}

/// Puts a chest on the list in place of what was known of it. `row`: the chests beside it that it may be joined to.
fn put(all: &mut Vec<Chest>, new: Chest, row: &[Pos]) {
    let (dimension, here) = (new.dimension, new.pos());
    if let Some(mate) = new.other {
        // It's known for sure which two belong together.
        let mate = pos(mate[0], mate[1], mate[2]);
        all.retain(|c| c.dimension != dimension || !c.covers(here) && !c.covers(mate));
        all.push(new);
        return;
    }
    all.retain(|c| c.dimension != dimension || !c.covers(here));
    all.push(new);
    let pairs = pairs_in(row, |p| all.iter().find(|c| c.dimension == dimension && c.covers(p)).map(|c| c.size >= DOUBLE));
    for (a, b) in pairs {
        let is_half = |c: &Chest| c.dimension == dimension && (c.covers(a) || c.covers(b));
        let Some(mut latest) = all.iter().filter(|c| is_half(c)).max_by_key(|c| (c.at == list(here), c.seen)).cloned() else { continue };
        all.retain(|c| !is_half(c));
        latest.other = Some(list(if latest.at == list(a) { b } else { a }));
        all.push(latest);
    }
}

// ---- The file ----

/// One change at a time: the bots of one program share the file.
static FILE: Mutex<()> = Mutex::new(());

pub struct Stores {
    file: PathBuf,
    known: Watched<Atlas>,
}

impl Stores {
    pub fn new(file: PathBuf) -> Stores {
        Stores { known: Watched::new(Some(file.clone())), file }
    }

    fn all(&self) -> Ref<'_, Atlas> {
        self.known.look(|text| if text.is_empty() { Some(Atlas::new()) } else { serde_json::from_str(text).ok() })
    }

    /// What we know of the chests around a home.
    pub fn around(&self, server: &str, home: Pos, range: f64) -> Vec<Chest> {
        let all = self.all();
        all.get(server).into_iter().flatten().filter(|c| c.blocks().any(|b| away(b, home) <= range)).cloned().collect()
    }

    pub fn put(&self, server: &str, chest: Chest, row: &[Pos]) -> Result<(), String> {
        self.change(server, |all| put(all, chest, row))
    }

    /// Forgets chests that are gone.
    pub fn forget(&self, server: &str, dimension: i32, gone: &[Pos]) -> Result<(), String> {
        self.change(server, |all| all.retain(|c| c.dimension != dimension || !gone.iter().any(|&p| c.covers(p))))
    }

    /// A list that can't be read is left as it is, rather than written over.
    fn change(&self, server: &str, change: impl FnOnce(&mut Vec<Chest>)) -> Result<(), String> {
        let _one_at_a_time = FILE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = read(&self.file)?;
        change(all.entry(server.into()).or_default());
        let text = serde_json::to_string(&all).map_err(|e| e.to_string())?;
        let written = self.file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(&self.file, text));
        self.known.forget();
        written.map_err(|e| format!("I can't write down what's in the chests: {e}"))
    }
}

fn read(file: &Path) -> Result<Atlas, String> {
    let unreadable = |why: String| format!("I can't read my list of chests: {why}");
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| unreadable(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Atlas::new()),
        Err(e) => Err(unreadable(e.to_string())),
    }
}

// ---- Saying what there is ----

fn chests_text(n: usize) -> String {
    if n == 1 { "the chest I know at home".into() } else { format!("the {n} chests I know at home") }
}

/// What's in stock: all of it, or how much of one thing and where.
pub fn stock_text(chests: &[Chest], token: Option<&str>) -> String {
    if chests.is_empty() {
        return "I haven't looked in any chests at home yet. Say \"check the chests\" and I will.".into();
    }
    let known = chests_text(chests.len());
    let Some(token) = token else {
        let mut totals: BTreeMap<&str, i32> = BTreeMap::new();
        chests.iter().flat_map(|c| &c.items).for_each(|(name, pile)| *totals.entry(name).or_default() += pile.count);
        if totals.is_empty() {
            return format!("There's nothing in {known}.");
        }
        let mut totals: Vec<(&str, i32)> = totals.into_iter().collect();
        totals.sort_by_key(|t| (std::cmp::Reverse(t.1), t.0));
        let listed: Vec<String> = totals.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect();
        return format!("In {known}: {}.", listed.join(", "));
    };
    let mut places: Vec<(i32, &Chest)> = chests.iter().map(|c| (c.count(token), c)).filter(|p| p.0 > 0).collect();
    places.sort_by_key(|p| std::cmp::Reverse(p.0));
    let what = spaced(token);
    match places[..] {
        [] => format!("There's no {what} in {known}."),
        [(n, only)] => format!("We have {n} {what}, in {}.", only.place()),
        _ => {
            let listed: Vec<String> = places.iter().map(|(n, c)| format!("{n} in {}", c.place())).collect();
            format!("We have {} {what}: {}.", places.iter().map(|p| p.0).sum::<i32>(), listed.join(", "))
        }
    }
}

/// Whether a screen has shown us all of a chest.
pub fn is_whole(slots: usize) -> bool {
    slots >= SINGLE
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: &str = "one.test:19132";

    fn chest(x: i32, size: usize, items: &[(&str, i32, usize)]) -> Chest {
        let items = items.iter().map(|&(name, count, slots)| (name.to_owned(), Pile { count, slots })).collect();
        Chest { at: [x, 64, 0], dimension: 0, other: None, name: "chest".into(), size, items, seen: 100 }
    }

    fn at(x: i32) -> Pos {
        pos(x, 64, 0)
    }

    #[test]
    fn things_go_where_their_like_is() {
        let chests = [
            chest(0, 27, &[("cobblestone", 64, 1)]),
            chest(9, 27, &[("iron_ingot", 5, 1), ("dirt", 3, 1), ("coal", 9, 1)]),
            chest(5, 27, &[]),
            chest(20, 27, &[("bread", 27 * 64, 27)]),
        ];
        let goes = |name: &str| best_for(name, &chests, at(0)).map(|c| c.at[0]);
        assert_eq!(goes("dirt"), Some(9), "there's dirt there already");
        assert_eq!(goes("diamond"), Some(9), "with the other ores");
        assert_eq!(goes("andesite"), Some(0), "with the stone");
        assert_eq!(goes("bread"), Some(5), "the chest with bread is full, so an empty one");
        assert_eq!(best_for("bone", &chests[..2], at(0)).map(|c| c.at[0]), Some(0), "anywhere, rather than keep it");
        assert_eq!(best_for("bone", &chests[3..], at(0)), None, "no room at all");
        assert_eq!(best_for("bread", &[chest(0, 27, &[("bread", 27 * 64 - 1, 27)])], at(0)).map(|c| c.at[0]), Some(0), "one more fits");
    }

    #[test]
    fn everyday_things_have_a_family() {
        for (name, family) in [
            ("raw_iron", Family::Ore),
            ("oak_log", Family::Wood),
            ("cobblestone", Family::Stone),
            ("gravel", Family::Earth),
            ("cooked_beef", Family::Food),
            ("wheat_seeds", Family::Crops),
            ("carrot", Family::Crops),
            ("iron_pickaxe", Family::Gear),
            ("wooden_sword", Family::Gear),
            ("redstone", Family::Redstone),
            ("string", Family::Drops),
            ("painting", Family::Other),
        ] {
            assert_eq!(family_of(name), family, "{name}");
        }
    }

    #[test]
    fn halves_are_told_from_the_end_of_a_row() {
        let row: Vec<Pos> = (0..5).map(at).collect();
        let pairs = |sizes: [Option<bool>; 5]| pairs_in(&row, |p| sizes[p.x as usize]).iter().map(|p| (p.0.x, p.1.x)).collect::<Vec<_>>();
        let (yes, no) = (Some(true), Some(false));
        assert_eq!(pairs([yes, yes, yes, yes, no]), [(0, 1), (2, 3)]);
        assert_eq!(pairs([no, yes, yes, yes, yes]), [(1, 2), (3, 4)]);
        assert_eq!(pairs([yes, None, None, None, None]), [(0, 1)], "its other half has to be the next one");
        assert_eq!(pairs([None, yes, None, None, None]), [], "it could be either side");
        assert_eq!(pairs([None, None, None, None, yes]), [(4, 3)]);
        assert_eq!(pairs([no, no, no, no, no]), []);
    }

    #[test]
    fn a_double_chest_counts_once() {
        let row: Vec<Pos> = (0..4).map(at).collect();
        let mut all = Vec::new();
        // The one in the middle first, when it could still be joined to either side.
        put(&mut all, chest(1, 54, &[("dirt", 64, 1)]), &row);
        assert_eq!(all[0].other, None);
        put(&mut all, chest(0, 54, &[("dirt", 60, 1)]), &row);
        assert_eq!((all.len(), all[0].count("dirt"), all[0].covers(at(1))), (1, 60, true));
        put(&mut all, chest(2, 54, &[]), &row);
        assert_eq!(all.len(), 2);
        assert!(all[1].covers(at(3)));
        // Looking in from the other side changes nothing but what's in it.
        put(&mut all, chest(1, 54, &[("dirt", 5, 1)]), &row);
        assert_eq!((all.len(), all.iter().map(|c| c.count("dirt")).sum::<i32>()), (2, 5));
    }

    #[test]
    fn what_was_seen_is_kept_for_the_other_bots() {
        let folder = std::env::temp_dir().join(format!("stores-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let file = folder.join("bots").join("chests.json");
        let (one, two) = (Stores::new(file.clone()), Stores::new(file.clone()));
        assert!(one.around(HERE, at(0), AROUND_HOME).is_empty(), "no file yet");
        one.put(HERE, chest(3, 27, &[("dirt", 5, 1)]), &[]).unwrap();
        one.put(HERE, chest(300, 27, &[("dirt", 7, 1)]), &[]).unwrap();
        two.known.forget();
        assert_eq!(two.around(HERE, at(0), AROUND_HOME).iter().map(|c| c.count("dirt")).collect::<Vec<_>>(), [5], "the other one is far from home");
        assert!(two.around("other.test:19132", at(0), AROUND_HOME).is_empty());
        two.forget(HERE, 1, &[at(3)]).unwrap();
        assert_eq!(two.around(HERE, at(0), AROUND_HOME).len(), 1, "that was in another dimension");
        two.forget(HERE, 0, &[at(3)]).unwrap();
        assert!(two.around(HERE, at(0), AROUND_HOME).is_empty());
        fs::write(&file, "{ broken").unwrap();
        assert!(one.put(HERE, chest(3, 27, &[]), &[]).is_err(), "it isn't written over");
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ broken");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn says_what_is_in_stock() {
        assert!(stock_text(&[], None).contains("check the chests"));
        let mut barrel = chest(4, 27, &[("iron_ingot", 3, 1), ("oak_log", 7, 1)]);
        barrel.name = "barrel".into();
        let chests = [chest(1, 27, &[("iron_ingot", 70, 2)]), barrel];
        assert_eq!(stock_text(&chests, None), "In the 2 chests I know at home: 73 iron ingot, 7 oak log.");
        assert_eq!(stock_text(&chests, Some("log")), "We have 7 log, in the barrel at 4, 64, 0.");
        assert_eq!(stock_text(&chests, Some("iron_ingot")), "We have 73 iron ingot: 70 in the chest at 1, 64, 0, 3 in the barrel at 4, 64, 0.");
        assert_eq!(stock_text(&chests, Some("diamond")), "There's no diamond in the 2 chests I know at home.");
        assert_eq!(stock_text(&chests[..1], Some("diamond")), "There's no diamond in the chest I know at home.");
    }
}
