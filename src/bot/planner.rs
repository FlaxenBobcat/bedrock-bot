//! Works out how to obtain items: which blocks to mine, what to craft and smelt, which animals to hunt, and in what
//! order. It only thinks. The jobs act on it.
//!
//! A "token" is the name of an item, or a group (`GROUPS`) when any of several will do.

use std::hash::BuildHasher;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use super::bag::{Names, lasting, spaced};
use crate::game::data::data;
use crate::game::kind::is_natural;
use crate::proto::packets::{Ingredient, Recipe, Want};

pub type Token = &'static str;

/// Whether an item is one of a group, by its name.
pub type Test = fn(&str) -> bool;

/// What counts as an ingredient, for recipes that accept several things.
const GROUPS: [(Token, Test); 9] = [
    ("log", is_log),
    ("planks", is_planks),
    // "stone" is the smelted block.
    ("rock", |n| matches!(n, "cobblestone" | "cobbled_deepslate" | "blackstone")),
    ("fuel", is_coal),
    ("wool", |n| n.ends_with("_wool")),
    ("wooden_slab", is_wooden_slab),
    ("egg", |n| matches!(n, "egg" | "blue_egg" | "brown_egg")),
    ("raw_meat", |n| matches!(n, "beef" | "porkchop" | "mutton" | "chicken" | "rabbit")),
    ("cooked_meat", |n| n.strip_prefix("cooked_").is_some_and(|n| matches!(n, "beef" | "porkchop" | "mutton" | "chicken" | "rabbit"))),
];

pub fn is_log(name: &str) -> bool {
    (name.ends_with("_log") || name.ends_with("_stem")) && !name.starts_with("stripped")
}

pub fn is_planks(name: &str) -> bool {
    name.ends_with("_planks")
}

/// What a bucket can be filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liquid {
    Water,
    Lava,
    Milk,
}

impl Liquid {
    pub const ALL: [Liquid; 3] = [Liquid::Water, Liquid::Lava, Liquid::Milk];

    pub fn name(self) -> &'static str {
        match self {
            Liquid::Water => "water",
            Liquid::Lava => "lava",
            Liquid::Milk => "milk",
        }
    }

    pub fn bucket(self) -> Token {
        match self {
            Liquid::Water => "water_bucket",
            Liquid::Lava => "lava_bucket",
            Liquid::Milk => "milk_bucket",
        }
    }

    pub fn in_bucket(token: &str) -> Option<Liquid> {
        Liquid::ALL.into_iter().find(|l| l.bucket() == token)
    }
}

pub fn is_coal(name: &str) -> bool {
    matches!(name, "coal" | "charcoal")
}

fn is_wooden_slab(name: &str) -> bool {
    name_is!(name, "^(oak|spruce|birch|jungle|acacia|dark_oak|mangrove|cherry|bamboo|pale_oak|crimson|warped|poplar)_slab$")
}

fn group(token: &str) -> Option<fn(&str) -> bool> {
    GROUPS.iter().find(|g| g.0 == token).map(|g| g.1)
}

/// Whether an item will do for a token.
pub fn fits(token: &str, name: &str) -> bool {
    match group(token) {
        Some(test) => test(name),
        None => name == token,
    }
}

/// The groups that the server's own groups of ingredients stand for.
fn group_of_tag(tag: &str) -> Option<Token> {
    Some(match tag.strip_prefix("minecraft:").unwrap_or(tag) {
        "planks" => "planks",
        "stone_crafting_materials" | "stone_tool_materials" => "rock",
        "coals" => "fuel",
        "logs" | "logs_that_burn" => "log",
        "wool" => "wool",
        "wooden_slabs" => "wooden_slab",
        "egg" => "egg",
        _ => return None,
    })
}

/// Words people use for things.
fn everyday_word(word: &str) -> Option<Token> {
    Some(match word {
        "tree" | "wood" | "logs" => "log",
        "oak" => "oak_log",
        "birch" => "birch_log",
        "spruce" => "spruce_log",
        "jungle" => "jungle_log",
        "acacia" => "acacia_log",
        "dark_oak" => "dark_oak_log",
        "cherry" => "cherry_log",
        "food" | "meat" => "cooked_meat",
        "cow" | "cooked_steak" | "steak" => "cooked_beef",
        "pig" | "cooked_pork" | "pork" => "cooked_porkchop",
        "sheep" => "wool",
        "chicken_meat" => "cooked_chicken",
        "pickaxe" => "stone_pickaxe",
        "axe" => "stone_axe",
        "shovel" => "stone_shovel",
        "sword" => "stone_sword",
        "hoe" => "stone_hoe",
        "emeralds" => "emerald",
        "cobble" => "cobblestone",
        "iron" | "steel" => "iron_ingot",
        "gold" => "gold_ingot",
        "copper" => "copper_ingot",
        "diamonds" => "diamond",
        "lapis" => "lapis_lazuli",
        "table" | "workbench" => "crafting_table",
        "seeds" => "wheat_seeds",
        "potatoes" => "potato",
        "carrots" => "carrot",
        "bed" => "bed",
        "boat" => "oak_boat",
        "door" | "oak_door" => "wooden_door",
        "furnaces" => "furnace",
        "torches" => "torch",
        "sticks" => "stick",
        "melon" => "melon_slice",
        "sugarcane" => "sugar_cane",
        "sapling" => "oak_sapling",
        "obsidians" => "obsidian",
        "water" => "water_bucket",
        "lava" => "lava_bucket",
        "milk" => "milk_bucket",
        "flower" => "dandelion",
        "terracotta" => "hardened_clay",
        "fence" => "oak_fence",
        "sign" => "oak_sign",
        _ => return None,
    })
}

/// How good a pickaxe (or another tool) of a material is. 0: there's no such thing.
pub fn level_of(material: &str) -> u8 {
    match material {
        "wooden" | "golden" => 1,
        "stone" | "copper" => 2,
        "iron" => 3,
        "diamond" => 4,
        "netherite" => 5,
        _ => 0,
    }
}

/// The level of a tool of this kind. 0: it's something else.
pub fn tool_level(name: &str, kind: &str) -> u8 {
    name.strip_suffix(kind).and_then(|n| n.strip_suffix('_')).map_or(0, level_of)
}

pub fn pickaxe_for(level: u8) -> Token {
    ["", "wooden_pickaxe", "stone_pickaxe", "iron_pickaxe", "diamond_pickaxe"][usize::from(level.min(4))]
}

/// Average drops for each kill, with a weapon that has no enchantments.
const MOBS: [(&str, &[(Token, f64)]); 20] = [
    ("cow", &[("beef", 2.0), ("leather", 1.0)]),
    ("mooshroom", &[("beef", 2.0), ("leather", 1.0)]),
    ("pig", &[("porkchop", 2.0)]),
    ("sheep", &[("mutton", 1.5), ("wool", 1.0), ("white_wool", 1.0)]),
    ("chicken", &[("chicken", 1.0), ("feather", 1.0)]),
    ("rabbit", &[("rabbit", 0.5), ("rabbit_hide", 0.5)]),
    ("cod", &[("cod", 1.0)]),
    ("salmon", &[("salmon", 1.0)]),
    ("squid", &[("ink_sac", 2.0)]),
    ("glow_squid", &[("glow_ink_sac", 2.0)]),
    ("spider", &[("string", 1.0), ("spider_eye", 0.3)]),
    ("cave_spider", &[("string", 1.0), ("spider_eye", 0.3)]),
    ("zombie", &[("rotten_flesh", 1.0)]),
    ("husk", &[("rotten_flesh", 1.0)]),
    ("zombie_villager_v2", &[("rotten_flesh", 1.0)]),
    ("skeleton", &[("bone", 1.0), ("arrow", 1.0)]),
    ("stray", &[("bone", 1.0), ("arrow", 1.0)]),
    ("creeper", &[("gunpowder", 1.0)]),
    ("enderman", &[("ender_pearl", 0.5)]),
    ("slime", &[("slime_ball", 1.0)]),
];

/// What a rod brings up, and how often a cast does: the game's odds without luck or enchantments. The rest is junk and
/// treasure.
const CATCHES: [(&str, f64); 4] = [("cod", 0.51), ("salmon", 0.21), ("pufferfish", 0.11), ("tropical_fish", 0.017)];
/// A cast, the wait for a bite and reeling in.
const CAST_TICKS: f64 = 500.0;
/// How near a spider or a cobweb has to be to count as string for a rod: nobody goes looking for one.
const STRING_IN_VIEW: f64 = 48.0;

fn catch_share(token: &str) -> Option<f64> {
    CATCHES.iter().find(|c| c.0 == token).map(|c| c.1)
}

pub fn is_animal(mob: &str) -> bool {
    matches!(mob, "cow" | "mooshroom" | "pig" | "sheep" | "chicken" | "rabbit" | "cod" | "salmon" | "squid" | "glow_squid")
}

pub struct Crop {
    pub block: &'static str,
    pub seed: Token,
    pub yields: Token,
}

pub const CROPS: [Crop; 4] = [
    Crop { block: "wheat", seed: "wheat_seeds", yields: "wheat" },
    Crop { block: "carrots", seed: "carrot", yields: "carrot" },
    Crop { block: "potatoes", seed: "potato", yields: "potato" },
    Crop { block: "beetroot", seed: "beetroot_seeds", yields: "beetroot" },
];

pub fn crop(block: &str) -> Option<&'static Crop> {
    CROPS.iter().find(|c| c.block == block)
}

/// Plants and the like that grow wild and may be taken, on top of the natural blocks that are also dug through.
fn is_wild(name: &str) -> bool {
    name_is!(
        name,
        r"^(reeds|cactus|pumpkin|melon_block|brown_mushroom|red_mushroom|sweet_berry_bush|bamboo|kelp|waterlily|cocoa|dandelion|poppy|blue_orchid|allium|azure_bluet|\w+_tulip|oxeye_daisy|cornflower|lily_of_the_valley|torchflower|pitcher_plant|sunflower|lilac|rose_bush|peony|wildflowers|pink_petals|leaf_litter|short_grass|tall_grass|fern|large_fern|deadbush|obsidian|glowstone|azalea|flowering_azalea|big_dripleaf|spore_blossom|amethyst_cluster|magma|cactus_flower)$"
    )
}

/// For blocks whose drops are a matter of luck: how many it takes on average for each thing.
pub fn luck(block: &str) -> Option<&'static [(Token, f64)]> {
    Some(match block {
        "gravel" => &[("flint", 10.0)],
        "short_grass" | "tall_grass" | "fern" | "large_fern" => &[("wheat_seeds", 8.0)],
        "oak_leaves" => &[("oak_sapling", 20.0), ("apple", 200.0)],
        "dark_oak_leaves" => &[("dark_oak_sapling", 20.0), ("apple", 200.0)],
        "spruce_leaves" => &[("spruce_sapling", 20.0)],
        "birch_leaves" => &[("birch_sapling", 20.0)],
        "acacia_leaves" => &[("acacia_sapling", 20.0)],
        "cherry_leaves" => &[("cherry_sapling", 20.0)],
        "jungle_leaves" => &[("jungle_sapling", 40.0)],
        _ => return None,
    })
}

/// How many blocks it takes for one of an item.
pub fn tries_for(block: &str, token: &str) -> f64 {
    luck(block).and_then(|l| l.iter().find(|l| l.0 == token)).map_or(1.0, |l| l.1)
}

/// More than one from each.
fn plenty(block: &str) -> f64 {
    match block {
        "redstone_ore" | "deepslate_redstone_ore" | "lit_redstone_ore" | "lit_deepslate_redstone_ore" => 4.5,
        "lapis_ore" | "deepslate_lapis_ore" => 6.5,
        "copper_ore" | "deepslate_copper_ore" => 3.5,
        "clay" | "amethyst_cluster" | "snow" => 4.0,
        "melon_block" => 5.0,
        "sweet_berry_bush" => 2.0,
        "cocoa" => 2.5,
        _ => 1.0,
    }
}

/// Drops the block data leaves out, or gets wrong.
fn real_drops(block: &str) -> Option<&'static [Token]> {
    Some(match block {
        "snow_layer" | "vine" | "wheat" | "carrots" | "potatoes" | "beetroot" => &[],
        "waterlily" => &["waterlily"],
        "cave_vines_head_with_berries" | "cave_vines_body_with_berries" => &["glow_berries"],
        _ => return None,
    })
}

/// Why some things can't be had. The first match wins.
fn hopeless(token: &str) -> Option<&'static str> {
    static REASONS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (r"^(blaze_|nether|quartz|glowstone|magma_cream|ghast_tear|soul_|crimson_|warped_|shroomlight|ancient_debris|wither_|crying_obsidian|polished_blackstone|blackstone|basalt|gilded|respawn_anchor|lodestone|potion|brewing_stand|piglin|weeping|twisting|netherite)", "it only comes from the Nether, and I can't gather things there yet"),
            (r"^(elytra|shulker|chorus|popped|purpur|end_|dragon)", "it only comes from the End"),
            (r"^(ice|packed_ice|blue_ice|grass_block|mycelium|podzol|\w+_ore|bee_nest|sculk\w*|\w*coral\w*|glass_pane_silk|turtle_egg)$", "it needs a silk touch tool"),
            (r"^(vine|\w+_leaves|seagrass|glow_lichen|hanging_roots|shears_only)$", "it has to be cut with shears, which I do not use"),
            (r"^powder_snow_bucket$", "I cannot fill a bucket with powder snow"),
            (r"^(trident|totem|heart_of_the_sea|nautilus|music_disc|name_tag|saddle|enchanted|horn|goat|heavy_core|mace|breeze|trial|ominous|disc_|\w*armor_trim|\w*pottery_sherd|sponge|chainmail|\w+_horse_armor|tipped|sniffer|echo_shard|experience_bottle|recovery)", "it is only found as treasure or dropped by rare mobs"),
            (r"^(egg|milk|honey|honeycomb|\w*froglight|scute|turtle_scute|armadillo_scute|dragon_breath)", "it has to be collected from a living animal, which I cannot do yet"),
            (r"(command|barrier|bedrock|structure|spawn_egg|jigsaw|light_block|deny|allow|end_portal|mob_spawner|reinforced)", "nobody can get it in survival"),
            (r"^(prismarine|sponge)", "it comes from the water, and I cannot dive yet"),
        ]
        .into_iter()
        .map(|(pattern, why)| (Regex::new(pattern).expect("a valid pattern"), why))
        .collect()
    });
    REASONS.iter().find(|r| r.0.is_match(token)).map(|r| r.1)
}

/// A token in words.
fn worded(token: &str) -> String {
    match token {
        "rock" => "cobblestone".into(),
        "log" => "logs".into(),
        "fuel" => "coal".into(),
        "raw_meat" => "raw meat".into(),
        "cooked_meat" => "cooked meat".into(),
        _ => spaced(token),
    }
}

/// Not worth wandering off in search of: found by luck, in odd places, or not in this world at all.
fn is_rare(block: &str) -> bool {
    name_is!(
        block,
        r"^(glowstone|netherrack|soul_|blackstone|basalt|end_stone|nether_|quartz_ore|ancient|crimson|warped|magma|mangrove|raw_\w+_block|obsidian|amethyst|budding|torchflower|pitcher|bee_nest|web|spore|cave_vines)"
    )
}

const SMELT_TICKS: f64 = 200.0;
/// Mining a block of obsidian, with the diamond pickaxe it takes.
const OBSIDIAN_DIG: f64 = 360.0;
/// To dig the stone for a furnace, make it, set it down, fill and empty it, and pick it up again.
const FURNACE_TICKS: f64 = 240.0;
/// Of distance, with some digging and detours.
const TICKS_PER_BLOCK: f64 = 8.0;
/// Exploring for something takes about this long.
const UNSEEN: f64 = 6000.0;

/// So much raw food makes it worth having a smoker.
const WORTH_A_SMOKER: i32 = 8;
/// The logs that go into a smoker, on top of a furnace.
const SMOKER_LOGS: i32 = 4;

/// Whether a smoker takes it. It cooks food twice as fast as a furnace, and nothing else.
pub fn is_for_smoker(name: &str) -> bool {
    matches!(name, "raw_meat" | "beef" | "porkchop" | "mutton" | "chicken" | "rabbit" | "cod" | "salmon" | "potato" | "kelp")
}

/// The same for a blast furnace, which does so with ore.
pub fn is_for_blast(name: &str) -> bool {
    name.ends_with("_ore") || matches!(name, "raw_iron" | "raw_gold" | "raw_copper" | "ancient_debris")
}

/// How many smokers to use for so much food, or blast furnaces for so much ore, of those there are.
pub fn smokers_for(food: i32, have: i32) -> i32 {
    have.min((food + 3) / 4)
}

/// How many furnaces make the quickest job of it, beside so many smokers. They all burn at once, so it's done when the
/// last one is. A smoker does the work of two, but only on food, and a blast furnace on ore: `food` is whatever goes in those.
pub fn furnaces_for(food: i32, rest: i32, smokers: i32) -> i32 {
    let shared = |count: i32, among: i32| if count == 0 { 0 } else { (count + among - 1) / among };
    let ticks = |furnaces: i32| {
        let in_the_fullest = shared(food + rest, furnaces + 2 * smokers).max(shared(rest, furnaces));
        f64::from(furnaces) * FURNACE_TICKS + f64::from(in_the_fullest) * SMELT_TICKS
    };
    let least = i32::from(smokers == 0 || rest > 0);
    (least..=8).min_by(|&a, &b| ticks(a).total_cmp(&ticks(b))).unwrap_or(1)
}

// ---- The order of the steps ----

/// What has to be there before a step can be done.
fn takes(step: &PlanStep) -> Vec<Token> {
    let (way, more): (&Way, &[Token]) = match &step.act {
        Act::Craft(way) => (way, if way.size > 2 { &["crafting_table"] } else { &[] }),
        Act::Smelt(way) => (way, &["furnace", "smoker", "fuel", "coal", "planks"]),
        Act::Gather { pick, blocks } => {
            let blade = blocks.contains(&"web").then_some("wooden_sword");
            return std::iter::once(pickaxe_for(*pick)).chain(blade).collect();
        }
        Act::Hunt { .. } => return Vec::new(),
        Act::Fish => return vec!["fishing_rod"],
        Act::Fill(_) => return vec!["bucket"],
        Act::Obsidian => return vec![pickaxe_for(4), "water_bucket"],
    };
    way.needs.iter().map(|n| n.0).chain(more.iter().copied()).collect()
}

/// Each step after those that make what it takes. More of something may have been added to a step that sits before what
/// was planned for the addition: then half of it would be done, and the rest with another round of everything.
fn in_order(mut left: Vec<PlanStep>) -> Vec<PlanStep> {
    let mut done = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let waits = |i: usize| takes(&left[i]).iter().any(|&want| left.iter().enumerate().any(|(j, other)| j != i && other.token == want));
        let next = (0..left.len()).find(|&i| !waits(i)).unwrap_or(0);
        done.push(left.remove(next));
    }
    done
}

// ---- What leads to what ----

#[derive(Clone, Debug)]
struct Source {
    block: &'static str,
    each: f64,
    pick: u8,
    hardness: f64,
    is_crop: bool,
}

#[derive(Clone, Debug)]
struct Prey {
    mob: &'static str,
    each: f64,
}

/// A way of making something.
#[derive(Clone, Debug)]
pub struct Way {
    pub token: Token,
    pub smelt: bool,
    /// None for planks of any kind.
    pub recipe: Option<Arc<Recipe>>,
    pub needs: Vec<(Token, i32)>,
    pub count: i32,
    /// 3 needs a crafting table.
    pub size: i32,
}

/// Where everything comes from in the wild. The same for every server.
struct Wild {
    sources: FxHashMap<Token, Vec<Source>>,
    prey: FxHashMap<Token, Vec<Prey>>,
}

static WILD: LazyLock<Wild> = LazyLock::new(find_wild);

/// Lists by token that remember the order things were added in.
struct Lists<T>(Vec<(Token, Vec<T>)>);

impl<T: Clone> Lists<T> {
    fn list(&mut self, token: Token) -> &mut Vec<T> {
        let i = self.0.iter().position(|l| l.0 == token).unwrap_or_else(|| {
            self.0.push((token, Vec::new()));
            self.0.len() - 1
        });
        &mut self.0[i].1
    }
}

fn find_wild() -> Wild {
    let mut sources = Lists(Vec::new());
    for b in &data().blocks {
        let name = b.name.as_str();
        let Some(hardness) = b.hardness.filter(|&h| h >= 0.0) else { continue };
        // Cobwebs give string to a sword, which digging takes up for them.
        if name == "web" {
            sources.list("string").push(Source { block: "web", each: 1.0, pick: 0, hardness, is_crop: false });
            continue;
        }
        if name.starts_with("stripped_") || !(is_natural(name) || is_wild(name) || real_drops(name).is_some()) {
            continue;
        }
        let pick = match &b.tools {
            None => 0,
            Some(tools) => match tools.iter().map(|t| tool_level(t, "pickaxe")).filter(|&l| l > 0).min() {
                Some(level) => level,
                None => continue, // needs shears, a sword or a shovel
            },
        };
        let mut drops: Vec<Token> = Vec::new();
        match real_drops(name) {
            Some(real) => drops.extend(real),
            None => b.drops.iter().map(|d| lasting(d)).for_each(|d| {
                if !drops.contains(&d) {
                    drops.push(d);
                }
            }),
        }
        for item in drops {
            let each = match luck(name) {
                Some(luck) => luck.iter().find(|l| l.0 == item).map_or(if item == name { 0.9 } else { 0.0 }, |l| 1.0 / l.1),
                None => plenty(name),
            };
            if each > 0.0 {
                sources.list(item).push(Source { block: name, each, pick, hardness, is_crop: false });
            }
        }
    }
    for c in &CROPS {
        let mut add = |item, each| sources.list(item).push(Source { block: c.block, each, pick: 0, hardness: 0.0, is_crop: true });
        add(c.yields, if c.yields == c.seed { 2.5 } else { 1.0 });
        if c.seed != c.yields {
            add(c.seed, 1.5);
        }
    }
    let mut prey = Lists(Vec::new());
    for (mob, drops) in MOBS {
        for &(item, each) in drops {
            prey.list(item).push(Prey { mob, each });
        }
    }
    // Groups draw on every member.
    for (token, test) in GROUPS {
        let mut blocks: Vec<Source> = Vec::new();
        for s in sources.0.iter().filter(|l| test(l.0)).flat_map(|l| &l.1) {
            match blocks.iter_mut().find(|b| b.block == s.block) {
                Some(same) => *same = s.clone(),
                None => blocks.push(s.clone()),
            }
        }
        if !blocks.is_empty() {
            *sources.list(token) = blocks;
        }
        let mut mobs: Vec<Prey> = Vec::new();
        for m in prey.0.iter().filter(|l| test(l.0)).flat_map(|l| &l.1) {
            match mobs.iter_mut().find(|p| p.mob == m.mob) {
                Some(same) if same.each < m.each => *same = m.clone(),
                Some(_) => {}
                None => mobs.push(m.clone()),
            }
        }
        if !mobs.is_empty() {
            *prey.list(token) = mobs;
        }
    }
    Wild { sources: sources.0.into_iter().collect(), prey: prey.0.into_iter().collect() }
}

/// A block that gives this in the wild.
pub fn first_source(token: &str) -> Option<&'static str> {
    WILD.sources.get(token)?.first().map(|s| s.block)
}

/// What a block gives in the wild, and the level of the pickaxe it takes.
pub fn source_of(block: &str) -> Option<(Token, u8)> {
    let all = WILD.sources.iter().flat_map(|(&token, list)| list.iter().map(move |s| (token, s)));
    // Coal goes for fuel too: what it's called comes first.
    let is_name = |token: &str| crate::game::data::data().item(token).is_some();
    all.filter(|(_, s)| s.block == block).max_by_key(|&(token, _)| (is_name(token), token)).map(|(token, s)| (token, s.pick))
}

/// What an ingredient of a recipe asks for, if it's something we handle.
pub fn token_of(want: &Want) -> Option<Token> {
    match want {
        Want::Tag(tag) => group_of_tag(tag),
        Want::Item(name) => {
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            let plain = name.rsplit_once(':').filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map_or(name, |(name, _)| name);
            Some(lasting(plain))
        }
        Want::Nothing | Want::Molang(_) => None,
    }
}

/// The squares of a recipe that something goes in.
pub fn filled(recipe: &Recipe) -> impl Iterator<Item = &Ingredient> {
    recipe.input.iter().filter(|i| i.want != Want::Nothing && i.count > 0)
}

// ---- Planning ----

/// How far the nearest of each kind of block and mob is, of those in view.
#[derive(Clone, Debug, Default)]
pub struct Sight {
    pub blocks: FxHashMap<&'static str, f64>,
    pub mobs: FxHashMap<&'static str, f64>,
}

impl Sight {
    /// Whether there's a spider or a cobweb close by.
    pub fn has_string(&self) -> bool {
        let found = [self.mobs.get("spider"), self.mobs.get("cave_spider"), self.blocks.get("web")];
        found.into_iter().flatten().any(|&d| d <= STRING_IN_VIEW)
    }
}

/// What we have to work with.
#[derive(Clone, Debug, Default)]
pub struct Means {
    /// What's in the bag.
    pub have: Vec<(&'static str, i32)>,
    pub sight: Sight,
    /// The level of our best pickaxe.
    pub pick: u8,
    /// A crafting table is close by.
    pub table: bool,
    /// So many furnaces are, with nothing in them as far as we know.
    pub furnaces: i32,
    /// And so many smokers.
    pub smokers: i32,
    /// And blast furnaces.
    pub blasts: i32,
    /// How far the nearest water is, if there is any to fish in.
    pub water: Option<f64>,
    pub blocked: Blocked,
}

impl Means {
    /// Whether there's a rod or the string for one, or somewhere close to get it.
    fn can_rig(&self) -> bool {
        let has = |name, n| self.have.iter().any(|h| h.0 == name && h.1 >= n);
        has("fishing_rod", 1) || has("string", 2) || self.sight.has_string()
    }
}

/// What we've tried to get and couldn't.
#[derive(Clone, Debug, Default)]
pub struct Blocked {
    pub gather: FxHashSet<Token>,
    pub hunt: FxHashSet<Token>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Gather {
        pick: u8,
        blocks: Vec<&'static str>,
    },
    Hunt {
        mobs: Vec<&'static str>,
    },
    Craft(Arc<Way>),
    Smelt(Arc<Way>),
    /// Takes a rod to the water.
    Fish,
    /// Fill empty buckets.
    Fill(Liquid),
    /// Make obsidian of lava, with water, and mine it.
    Obsidian,
}

#[derive(Clone, Debug)]
pub struct PlanStep {
    pub token: Token,
    pub count: i32,
    pub act: Act,
}

pub struct Planner {
    pub names: Arc<Names>,
    /// Ways of making each token, and the order they were learned in.
    crafts: FxHashMap<Token, Vec<Arc<Way>>>,
    order: Vec<Token>,
    /// All of them, for working out costs.
    usable: Vec<Arc<Way>>,
}

type Costs = FxHashMap<Token, f64>;

impl Planner {
    /// Takes in the server's recipes. Bots on the same server share the result.
    pub fn shared(recipes: &[Recipe], names: Arc<Names>) -> Arc<Planner> {
        static LAST: Mutex<Option<(u64, Arc<Planner>)>> = Mutex::new(None);
        let print = FxBuildHasher.hash_one(recipes);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((same, planner)) = &*last
            && *same == print
            && Arc::ptr_eq(&planner.names, &names)
        {
            return planner.clone();
        }
        let planner = Arc::new(Planner::learn(recipes, names));
        *last = Some((print, planner.clone()));
        planner
    }

    pub fn learn(recipes: &[Recipe], names: Arc<Names>) -> Planner {
        let mut planner = Planner { names, crafts: FxHashMap::default(), order: Vec::new(), usable: Vec::new() };
        for r in recipes {
            planner.learn_one(r);
        }
        // Any kind will do: the bot picks whichever it has most of.
        planner.add(Way { token: "planks", smelt: false, recipe: None, needs: vec![("log", 1)], count: 4, size: 2 });
        planner.add(Way { token: "cooked_meat", smelt: true, recipe: None, needs: vec![("raw_meat", 1)], count: 1, size: 0 });
        // A group with nothing of its own is made by making any one of its members.
        for (token, test) in GROUPS {
            if planner.crafts.contains_key(token) {
                continue;
            }
            let all: Vec<Arc<Way>> = planner.order.iter().filter(|t| test(t)).flat_map(|t| planner.crafts[t].clone()).collect();
            if all.is_empty() {
                continue;
            }
            planner.crafts.insert(token, all);
            planner.order.push(token);
        }
        planner
    }

    fn add(&mut self, way: Way) {
        let way = Arc::new(way);
        let list = self.crafts.entry(way.token).or_default();
        if list.is_empty() {
            self.order.push(way.token);
        }
        list.push(way.clone());
        self.usable.push(way);
    }

    fn learn_one(&mut self, r: &Recipe) {
        let Some(&token) = r.output.first().and_then(|o| self.names.get(&o.id)) else { return };
        let mut needs: Vec<(Token, i32)> = Vec::new();
        for i in filled(r) {
            let Some(want) = token_of(&i.want) else { return };
            match needs.iter_mut().find(|n| n.0 == want) {
                Some(n) => n.1 += i.count,
                None => needs.push((want, i.count)),
            }
        }
        if needs.is_empty() || needs.iter().any(|n| n.0 == token) {
            return;
        }
        if r.block == "furnace" {
            // Don't melt down gear, or smelt ore blocks nobody can pick up.
            let input = needs[0].0;
            if name_is!(input, "_(sword|pickaxe|axe|shovel|hoe|helmet|chestplate|leggings|boots|spear|armor|ore)$") {
                return;
            }
            self.add(Way { token, smelt: true, recipe: None, needs: vec![(input, 1)], count: 1, size: 0 });
        } else if r.block == "crafting_table"
            && r.output.iter().skip(1).all(|o| self.names.get(&o.id).is_some_and(|&n| n == "bucket")) // a cake gives the buckets back
        {
            let size = match r.shape {
                Some((width, height)) => width.max(height),
                None if r.input.len() > 4 => 3,
                None => 2,
            };
            self.add(Way { token, smelt: false, recipe: Some(Arc::new(r.clone())), needs, count: r.output[0].count.into(), size });
        }
    }

    /// The ways to make exactly this, with a recipe the server knows.
    pub fn recipes_for(&self, token: &str) -> impl Iterator<Item = &Arc<Way>> {
        self.crafts.get(token).into_iter().flatten().filter(|w| w.recipe.is_some())
    }

    /// A recipe for planks from this kind of log.
    pub fn planks_from(&self, log: &str) -> Option<&Arc<Way>> {
        self.order.iter().filter(|t| is_planks(t)).flat_map(|t| &self.crafts[t]).find(|w| w.recipe.is_some() && w.needs.iter().any(|n| n.0 == log))
    }

    fn knows(&self, token: &str) -> bool {
        WILD.sources.contains_key(token) || WILD.prey.contains_key(token) || self.crafts.contains_key(token)
    }

    /// The token for what someone typed.
    pub fn token_for(&self, text: &str) -> Option<Token> {
        let name = text.trim().to_lowercase();
        let name = name.strip_prefix("minecraft:").unwrap_or(&name);
        let name = name.split([' ', '\t', '-']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_");
        let d = data();
        let mut tries = vec![name.clone()];
        for (ending, instead) in [("s", ""), ("es", ""), ("ves", "f")] {
            tries.push(name.strip_suffix(ending).map_or(name.clone(), |stem| format!("{stem}{instead}")));
        }
        for n in &tries {
            // An ore means what it gives.
            if let Some(ore) = n.strip_suffix("_ore").map(|o| o.strip_prefix("deepslate_").unwrap_or(o)) {
                for t in [format!("raw_{ore}"), if ore == "lapis" { "lapis_lazuli".into() } else { ore.to_owned() }] {
                    if d.item(&t).is_some() {
                        return Some(lasting(&t));
                    }
                }
            }
            if let Some(t) = everyday_word(n).filter(|t| t != n) {
                return Some(t);
            }
            if group(n).is_some() || self.knows(n) || d.item(n).is_some() || d.block(n).is_some() {
                return Some(lasting(n));
            }
        }
        None
    }

    /// Roughly how many ticks one of each token takes, from scratch.
    fn costs(&self, means: &Means) -> Costs {
        let mut cost = Costs::default();
        let lower = |cost: &mut Costs, token: Token, c: f64| {
            let best = cost.entry(token).or_insert(f64::INFINITY);
            let better = c < *best;
            if better {
                *best = c;
            }
            better
        };
        for (token, list) in &WILD.sources {
            if means.blocked.gather.contains(token) {
                continue;
            }
            for s in list {
                let seen = means.sight.blocks.get(s.block);
                if seen.is_none() && (s.is_crop || is_rare(s.block)) {
                    continue;
                }
                let trip = seen.map_or(UNSEEN, |d| d * TICKS_PER_BLOCK);
                let dig = 8.0 + s.hardness * if s.pick > 0 { 10.0 } else { 25.0 };
                let tool = [0.0, 10.0, 25.0, 150.0, 900.0][usize::from(s.pick.min(4))];
                // A trip brings back several, so each bears a share of it.
                lower(&mut cost, token, trip / 6.0 + dig / s.each + tool);
            }
        }
        if let Some(water) = means.water.filter(|_| means.can_rig()) {
            for (token, share) in CATCHES {
                lower(&mut cost, token, water * TICKS_PER_BLOCK / 6.0 + CAST_TICKS / share);
            }
        }
        for (token, list) in &WILD.prey {
            if means.blocked.hunt.contains(token) {
                continue;
            }
            // Fish only flop about where they can be hit. Those in the water are for the rod.
            for m in list.iter().filter(|m| catch_share(token).is_none() || means.sight.mobs.contains_key(m.mob)) {
                let wild = is_animal(m.mob);
                let trip = means.sight.mobs.get(m.mob).map_or(UNSEEN * if wild { 1.0 } else { 2.0 }, |d| d * 6.0);
                // Monsters hit back: only when there's no other way.
                lower(&mut cost, token, trip / 4.0 + 120.0 / m.each + if wild { 0.0 } else { 600.0 });
            }
        }
        cost.retain(|_, c| c.is_finite());
        // What fills a bucket is found where it is; the bucket is the lesser part.
        for liquid in Liquid::ALL {
            cost.entry(liquid.bucket()).or_insert(1000.0);
        }
        let groups: Vec<(Token, &Arc<Way>)> =
            GROUPS.iter().flat_map(|&(g, _)| self.crafts.get(g).into_iter().flatten().filter(move |w| w.token != g).map(move |w| (g, w))).collect();
        let all: Vec<(Token, &Arc<Way>)> = self.usable.iter().map(|w| (w.token, w)).chain(groups).collect();
        for _ in 0..12 {
            let mut changed = false;
            for (token, way) in &all {
                let mut c = if way.smelt { 80.0 } else { 4.0 };
                for (want, n) in &way.needs {
                    c += cost.get(want).map_or(f64::INFINITY, |each| each * f64::from(*n));
                }
                if c < f64::INFINITY {
                    changed |= lower(&mut cost, token, c / f64::from(way.count));
                }
            }
            if !changed {
                break;
            }
        }
        cost
    }

    /// What to do, in order, to hold so many of each target in the end. Or why that can't be done.
    pub fn plan(&self, targets: &[(Token, i32)], means: &Means) -> Result<Vec<PlanStep>, String> {
        let mut planning = self.start(means, Vec::new());
        for &(token, n) in targets {
            planning.missing = None;
            planning.effort = 0;
            if !planning.need(token, n) {
                return Err(self.why(token, means));
            }
        }
        planning.add_fuel()?;
        Ok(in_order(planning.draft.steps))
    }

    fn start<'a>(&'a self, means: &'a Means, stock: Vec<(&'static str, i32)>) -> Planning<'a> {
        let draft = Draft { bag: means.have.clone(), stock, fetched: Vec::new(), steps: Vec::new(), level: means.pick, has_table: means.table };
        Planning { planner: self, means, cost: self.costs(means), draft, busy: Vec::new(), missing: None, effort: 0 }
    }

    /// What to take along from the chests for these targets, when so many of each thing are in there.
    pub fn from_stock(&self, targets: &[(Token, i32)], means: &Means, stock: Vec<(&'static str, i32)>) -> Vec<(&'static str, i32)> {
        let mut planning = self.start(means, stock);
        for &(token, n) in targets {
            planning.effort = 0;
            // What can't be had doesn't matter here: what there is of it still helps.
            planning.need(token, n);
        }
        let _ = planning.add_fuel();
        planning.draft.fetched
    }

    /// Says why something can't be had, naming the part that's the trouble.
    fn why(&self, token: Token, means: &Means) -> String {
        let blocked = |t: Token| means.blocked.gather.contains(t) || means.blocked.hunt.contains(t);
        // Follow the recipe down to whatever nothing leads to.
        let cost = self.costs(means);
        let mut at = token;
        let mut seen: Vec<Token> = Vec::new();
        while !seen.contains(&at) {
            seen.push(at);
            if blocked(at) || hopeless(at).is_some() || WILD.sources.contains_key(at) {
                break;
            }
            if Liquid::in_bucket(at).is_some() {
                at = "bucket";
                continue;
            }
            let ways = self.crafts.get(at).into_iter().flatten().filter(|w| !w.needs.iter().all(|n| seen.contains(&n.0)));
            let mut lacking: Vec<Vec<Token>> =
                ways.map(|w| w.needs.iter().map(|n| n.0).filter(|w| !cost.contains_key(w) && !seen.contains(w)).collect()).collect();
            // Prefer to name what we could have got in principle.
            lacking.sort_by_key(|l| (l.iter().any(|t| hopeless(t).is_some()), l.len()));
            match lacking.iter().find_map(|l| l.first()) {
                Some(worst) => at = worst,
                None => break,
            }
        }
        let give = "Give me some if you have it";
        let (reason, next): (String, &str) = if catch_share(at).is_some() {
            match means.water {
                None => ("there is no water in sight to fish in".into(), "Take me to a lake or the sea"),
                Some(_) if !means.can_rig() => ("fishing takes a rod or 2 string, and I see no spider or cobweb".into(), "Give me string or a rod"),
                Some(_) => ("I found no good place to fish".into(), "Take me to other water"),
            }
        } else if blocked(at) {
            (format!("I looked and could not get any {}", worded(at)), "Take me somewhere else, or give me some")
        } else if let Some(reason) = hopeless(at) {
            (reason.into(), give)
        } else if crop(at).is_some() || WILD.sources.get(at).is_some_and(|s| s.iter().all(|s| s.is_crop)) {
            ("it has to be grown, and I see no ripe crops around here".into(), "Ask me to plant some")
        } else if WILD.sources.contains_key(at) {
            ("there is none in sight and it is too rare to go looking for".into(), "Show me where, or give me some")
        } else {
            ("I know no way to get it".into(), give)
        };
        let reason = if at == token { reason } else { format!("it takes {}, and {reason}", worded(at)) };
        format!("{reason}. {next}")
    }
}

/// A plan in words, for the log and chat.
pub fn describe(steps: &[PlanStep]) -> String {
    let mut parts: [(&str, Vec<String>); 7] =
        [("gather", vec![]), ("hunt for", vec![]), ("fish for", vec![]), ("smelt", vec![]), ("craft", vec![]), ("fill", vec![]), ("make", vec![])];
    for s in steps {
        let part = match s.act {
            Act::Gather { .. } => 0,
            Act::Hunt { .. } => 1,
            Act::Fish => 2,
            Act::Smelt(_) => 3,
            Act::Craft(_) => 4,
            Act::Fill(_) => 5,
            Act::Obsidian => 6,
        };
        parts[part].1.push(format!("{} {}", s.count, worded(s.token)));
    }
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.1.is_empty()).map(|(verb, list)| format!("{verb} {}", list.join(", "))).collect();
    if parts.is_empty() { "nothing to do".into() } else { parts.join("; ") }
}

/// What can be taken back if a way turns out not to work.
#[derive(Clone)]
struct Draft {
    bag: Vec<(&'static str, i32)>,
    /// What's in the chests, and what we take from there.
    stock: Vec<(&'static str, i32)>,
    fetched: Vec<(&'static str, i32)>,
    steps: Vec<PlanStep>,
    level: u8,
    has_table: bool,
}

struct Planning<'a> {
    planner: &'a Planner,
    means: &'a Means,
    cost: Costs,
    draft: Draft,
    /// What we're already in the middle of working out how to get.
    busy: Vec<Token>,
    missing: Option<Token>,
    /// Trying every way of making everything could take for ever.
    effort: u32,
}

/// One way to get some of a token.
struct Choice {
    cost: f64,
    act: Act,
    /// How often to make it.
    times: i32,
}

/// In the bag a group can go by its own name too.
fn will_do(token: &str, name: &str) -> bool {
    name == token || group(token).is_some_and(|test| test(name))
}

impl Planning<'_> {
    fn take(&mut self, token: Token, n: i32) -> i32 {
        let mut got = 0;
        for (name, count) in &mut self.draft.bag {
            if got >= n {
                break;
            }
            if *count > 0 && will_do(token, name) {
                let t = (*count).min(n - got);
                *count -= t;
                got += t;
            }
        }
        got
    }

    /// The same from the chests.
    fn take_from_stock(&mut self, token: Token, n: i32) -> i32 {
        let Draft { stock, fetched, .. } = &mut self.draft;
        let mut got = 0;
        for (name, count) in stock.iter_mut().filter(|s| will_do(token, s.0)) {
            let t = (*count).min(n - got);
            if t <= 0 {
                continue;
            }
            *count -= t;
            got += t;
            match fetched.iter_mut().find(|f| f.0 == *name) {
                Some(f) => f.1 += t,
                None => fetched.push((*name, t)),
            }
        }
        got
    }

    fn held(&self, token: Token) -> i32 {
        self.draft.bag.iter().chain(&self.draft.stock).filter(|b| will_do(token, b.0)).map(|b| b.1).sum()
    }

    fn is_carried(&self, token: Token, n: i32) -> bool {
        self.draft.bag.iter().filter(|b| will_do(token, b.0)).map(|b| b.1).sum::<i32>() >= n
    }

    fn put(&mut self, token: Token, n: i32) {
        match self.draft.bag.iter_mut().find(|b| b.0 == token) {
            Some(b) => b.1 += n,
            None => self.draft.bag.push((token, n)),
        }
    }

    fn step(&mut self, token: Token, n: i32, act: Act) {
        let same = |s: &&mut PlanStep| {
            s.token == token
                && match (&s.act, &act) {
                    (Act::Gather { .. }, Act::Gather { .. })
                    | (Act::Hunt { .. }, Act::Hunt { .. })
                    | (Act::Fish, Act::Fish)
                    | (Act::Obsidian, Act::Obsidian) => true,
                    (Act::Fill(a), Act::Fill(b)) => a == b,
                    (Act::Craft(a), Act::Craft(b)) => a.recipe.as_ref().map(|r| &r.id) == b.recipe.as_ref().map(|r| &r.id),
                    (Act::Smelt(a), Act::Smelt(b)) => a.needs == b.needs,
                    _ => false,
                }
        };
        match self.draft.steps.iter_mut().find(same) {
            Some(s) => s.count += n,
            None => self.draft.steps.push(PlanStep { token, count: n, act }),
        }
    }

    /// Has n of a token set aside: from the bag first, then from the chests, then by producing them.
    fn need(&mut self, token: Token, n: i32) -> bool {
        let short = n - self.take(token, n);
        let short = short - self.take_from_stock(token, short);
        short <= 0 || self.produce(token, short)
    }

    fn choices(&self, token: Token, n: i32) -> Vec<Choice> {
        let (sight, blocked, level) = (&self.means.sight, &self.means.blocked, self.draft.level);
        let mut choices = Vec::new();
        if let Some(sources) = WILD.sources.get(token).filter(|_| !blocked.gather.contains(token)) {
            let seen: Vec<&Source> = sources.iter().filter(|s| sight.blocks.contains_key(s.block)).collect();
            let some = if seen.is_empty() { sources.iter().filter(|s| !s.is_crop && !is_rare(s.block)).collect() } else { seen };
            if !some.is_empty() {
                let tool = |s: &Source| if s.pick > level { [0.0, 5.0, 10.0, 60.0, 400.0][usize::from(s.pick.min(4))] } else { 0.0 };
                let near = some
                    .iter()
                    .map(|s| sight.blocks.get(s.block).copied().unwrap_or(UNSEEN / TICKS_PER_BLOCK) + tool(s))
                    .fold(f64::INFINITY, f64::min);
                let best = some.iter().copied().reduce(|a, b| if b.each > a.each { b } else { a }).expect("there's at least one");
                let dig = 8.0 + best.hardness * if best.pick > 0 { 10.0 } else { 25.0 };
                let act = Act::Gather { pick: some.iter().map(|s| s.pick).min().unwrap_or(0), blocks: some.iter().map(|s| s.block).collect() };
                choices.push(Choice { cost: near * TICKS_PER_BLOCK + f64::from(n) * dig / best.each, act, times: 0 });
            }
        }
        if let Some(share) = catch_share(token)
            && let Some(water) = self.means.water.filter(|_| self.means.can_rig())
        {
            let cost = water * TICKS_PER_BLOCK + f64::from(n) * CAST_TICKS / share;
            choices.push(Choice { cost, act: Act::Fish, times: 0 });
        }
        let is_in_reach = |p: &&Vec<Prey>| catch_share(token).is_none() || p.iter().any(|p| sight.mobs.contains_key(p.mob));
        if let Some(prey) = WILD.prey.get(token).filter(|_| !blocked.hunt.contains(token)).filter(is_in_reach) {
            let unseen = |mob| UNSEEN * if is_animal(mob) { 1.0 } else { 2.0 } / TICKS_PER_BLOCK;
            let near = prey.iter().map(|p| sight.mobs.get(p.mob).copied().unwrap_or_else(|| unseen(p.mob))).fold(f64::INFINITY, f64::min);
            let each = prey.iter().map(|p| p.each).fold(0.0, f64::max);
            let danger = if prey.iter().all(|p| !is_animal(p.mob)) { 600.0 * f64::from(n) } else { 0.0 };
            let act = Act::Hunt { mobs: prey.iter().map(|p| p.mob).collect() };
            choices.push(Choice { cost: near * 6.0 + 120.0 * f64::from(n) / each + danger, act, times: 0 });
        }
        if let Some(liquid) = Liquid::in_bucket(token) {
            choices.push(Choice { cost: 400.0 + 100.0 * f64::from(n), act: Act::Fill(liquid), times: n });
        }
        if token == "obsidian" {
            // The same digging as for obsidian that's there already, and the pouring on top: so it's a question of
            // which is nearer, obsidian or lava.
            let lava = sight.blocks.get("lava").copied().unwrap_or(UNSEEN / TICKS_PER_BLOCK);
            choices.push(Choice { cost: lava * TICKS_PER_BLOCK + 400.0 + OBSIDIAN_DIG * f64::from(n), act: Act::Obsidian, times: n });
        }
        for way in self.planner.crafts.get(token).into_iter().flatten() {
            // Dyeing the wool we have doesn't make it more wool.
            if group(token).is_some() && way.needs.iter().any(|w| will_do(token, w.0)) {
                continue;
            }
            let times = n.div_euclid(way.count) + i32::from(n % way.count != 0);
            let mut c = if way.smelt { 300.0 + f64::from(times) * 40.0 } else { 4.0 };
            for &(want, count) in &way.needs {
                let want_all = count * times;
                let short = (want_all - self.held(want)).max(0);
                c += match self.cost.get(want) {
                    _ if short == 0 => f64::from(want_all) * 0.2,
                    Some(each) if !self.busy.contains(&want) => f64::from(short) * each,
                    _ => f64::INFINITY,
                };
            }
            // The plain recipe rather than one for a special wood.
            if way.recipe.as_ref().is_some_and(|r| r.id.contains("_from_")) {
                c += 1.0;
            }
            if c < f64::INFINITY {
                let act = if way.smelt { Act::Smelt(way.clone()) } else { Act::Craft(way.clone()) };
                choices.push(Choice { cost: c, act, times });
            }
        }
        choices.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        choices
    }

    /// Makes n of a token available in the bag, whatever it takes.
    fn produce(&mut self, token: Token, n: i32) -> bool {
        if self.busy.contains(&token) || self.busy.len() > 14 {
            return false;
        }
        self.effort += 1;
        if self.effort > 6000 {
            return false;
        }
        let choices = self.choices(token, n);
        self.busy.push(token);
        // If the cheapest turns out not to work, undo it and try the next.
        let width = match self.busy.len() {
            _ if self.effort > 1500 => 1,
            0..4 => 4,
            _ => 2,
        };
        for (i, choice) in choices.iter().enumerate() {
            if i >= width && !matches!(choice.act, Act::Gather { .. } | Act::Hunt { .. } | Act::Fish) {
                continue;
            }
            let saved = self.draft.clone();
            if self.follow(token, n, choice) {
                self.busy.pop();
                return true;
            }
            self.draft = saved;
        }
        self.busy.pop();
        self.missing.get_or_insert(token);
        false
    }

    fn follow(&mut self, token: Token, n: i32, choice: &Choice) -> bool {
        match &choice.act {
            Act::Gather { pick, blocks } => {
                if *pick > self.draft.level && !self.tool(*pick) {
                    return false;
                }
                // Only a sword gets the string out of a cobweb.
                if blocks.contains(&"web") && !self.draft.bag.iter().any(|b| b.1 > 0 && b.0.ends_with("_sword")) {
                    if !self.need("wooden_sword", 1) {
                        return false;
                    }
                    self.put("wooden_sword", 1);
                }
                self.step(token, n, choice.act.clone());
            }
            Act::Hunt { .. } => self.step(token, n, choice.act.clone()),
            Act::Fish => {
                if !self.is_carried("fishing_rod", 1) {
                    if !self.need("fishing_rod", 1) {
                        return false;
                    }
                    self.put("fishing_rod", 1);
                }
                self.step(token, n, Act::Fish);
            }
            Act::Fill(_) => {
                if !self.need("bucket", n) {
                    return false;
                }
                self.step(token, n, choice.act.clone());
            }
            Act::Obsidian => {
                if !self.tool(4) || !self.need("water_bucket", 1) {
                    return false;
                }
                self.put("water_bucket", 1); // it comes back with us
                self.step(token, n, choice.act.clone());
            }
            Act::Craft(way) | Act::Smelt(way) => {
                if !way.smelt && way.size > 2 && !self.draft.has_table {
                    if !self.need("crafting_table", 1) {
                        return false;
                    }
                    self.draft.has_table = true;
                }
                if !way.needs.iter().all(|&(want, count)| self.need(want, count * choice.times)) {
                    return false;
                }
                self.step(way.token, n, choice.act.clone());
                if !way.smelt {
                    self.put(way.token, choice.times * way.count - n);
                    self.draft.level = self.draft.level.max(tool_level(way.token, "pickaxe"));
                }
            }
        }
        true
    }

    fn tool(&mut self, want: u8) -> bool {
        // Stone and copper ones are made with the pickaxe below. Wood needs nothing.
        for level in self.draft.level + 1..=want {
            if !self.need(pickaxe_for(level), 1) {
                return false;
            }
            self.draft.level = self.draft.level.max(level);
        }
        true
    }

    /// A smoker for the food, if the logs for one are at hand. We keep it, so it may cost more than it saves this once.
    fn add_smoker(&mut self) -> bool {
        let short = (SMOKER_LOGS - self.held("log")).max(0);
        let each = self.cost.get("log").copied().unwrap_or(f64::INFINITY);
        if short > 0 && f64::from(short) * each > 2.0 * FURNACE_TICKS {
            return false;
        }
        let saved = self.draft.clone();
        let is_made = self.need("smoker", 1);
        if !is_made {
            self.draft = saved;
        }
        is_made
    }

    /// Something to burn. Planks will do for a few, coal is better for many.
    fn add_fuel(&mut self) -> Result<(), String> {
        let is_smelt = |s: &&PlanStep| matches!(s.act, Act::Smelt(_));
        let total: i32 = self.draft.steps.iter().filter(is_smelt).map(|s| s.count).sum();
        if total == 0 {
            return Ok(());
        }
        let kinds = self.draft.steps.iter().filter(is_smelt).count() as i32;
        let is_food = |s: &&PlanStep| matches!(&s.act, Act::Smelt(way) if is_for_smoker(way.needs[0].0));
        let food: i32 = self.draft.steps.iter().filter(is_food).map(|s| s.count).sum();
        let mut smokers = smokers_for(food, self.means.smokers + self.held("smoker"));
        if smokers == 0 && food >= WORTH_A_SMOKER && self.add_smoker() {
            smokers = 1;
        }
        self.missing = None;
        let is_ore = |s: &&PlanStep| matches!(&s.act, Act::Smelt(way) if is_for_blast(way.needs[0].0));
        let ore: i32 = self.draft.steps.iter().filter(is_ore).map(|s| s.count).sum();
        let blasts = smokers_for(ore, self.means.blasts);
        // Each needs its own share, rounded up. A smoker or blast furnace takes two.
        let quick = if smokers > 0 { food } else { 0 } + if blasts > 0 { ore } else { 0 };
        let smokers = smokers + blasts;
        let wanted = furnaces_for(quick, total - quick, smokers);
        let parts = wanted + 2 * smokers;
        let share = |i: i32| (f64::from((total - i).max(0)) / f64::from(parts)).ceil();
        let burn = |each: f64| {
            let in_smokers = (0..smokers).map(|i| share(2 * i) + share(2 * i + 1));
            in_smokers.chain((2 * smokers..parts).map(share)).map(|n| (n / each).ceil() as i32).sum::<i32>() + kinds - 1
        };
        let (coal, wood) = (burn(8.0), burn(1.5));
        let spare = self.held("fuel");
        let mut fuel = ("fuel", coal);
        // Charcoal is made with wood: burning a piece for every piece we make would go on for ever.
        if self.draft.steps.iter().any(|s| is_smelt(&s) && is_coal(s.token)) {
            fuel = ("planks", wood);
        } else if spare < coal {
            let each = |token| self.cost.get(token).copied().unwrap_or(f64::INFINITY);
            let lacking = wood - self.held("planks");
            let wood_cost = if lacking > 0 { f64::from(lacking) * each("planks") } else { 0.0 };
            let coal_cost = f64::from(coal - spare) * each("fuel") * 2.0 + if self.draft.level < 1 { 200.0 } else { 0.0 };
            if wood_cost <= coal_cost {
                fuel = ("planks", wood);
            }
        }
        let furnaces = wanted - self.means.furnaces;
        if !self.need(fuel.0, fuel.1) || !self.is_carried("furnace", furnaces) && !self.need("furnace", furnaces) {
            let part = self.missing.unwrap_or("planks");
            let what = self.missing.map_or("fuel".into(), worded);
            return Err(format!("smelting takes {what}, and {}", self.planner.why(part, self.means)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::packets::Made;

    /// A planner that knows how to make a rod, and what it takes.
    fn planner() -> Planner {
        let mut names = Names::default();
        let names_in_order = ["stick", "planks", "crafting_table", "fishing_rod"];
        for (id, name) in (1..).zip(names_in_order) {
            names.insert(id, name);
        }
        let recipe = |out: i32, count: u16, side: i32, needs: &[(&str, i32)]| Recipe {
            id: out.to_string(),
            shape: Some((side, side)),
            input: needs.iter().map(|&(name, count)| Ingredient { want: Want::Item(name.into()), meta: 0, count }).collect(),
            output: vec![Made { id: out, count, meta: 0, block: 0 }],
            block: "crafting_table".into(),
            priority: 0,
            network_id: 0,
        };
        let recipes = [recipe(1, 4, 2, &[("planks", 2)]), recipe(3, 1, 2, &[("planks", 4)]), recipe(4, 1, 3, &[("stick", 3), ("string", 2)])];
        Planner::learn(&recipes, Arc::new(names))
    }

    fn means(have: &[(&'static str, i32)], water: Option<f64>) -> Means {
        let mut means = Means { have: have.to_vec(), water, ..Default::default() };
        means.sight.blocks.insert("oak_log", 10.0);
        means
    }

    fn steps(means: &Means, token: Token, count: i32) -> Result<String, String> {
        planner().plan(&[(token, count)], means).map(|p| describe(&p))
    }

    #[test]
    fn fish_come_by_rod() {
        let rod = means(&[("fishing_rod", 1)], Some(20.0));
        assert_eq!(steps(&rod, "cod", 5).unwrap(), "fish for 5 cod");
        let string = means(&[("string", 2)], Some(20.0));
        let plan = planner().plan(&[("salmon", 1)], &string).unwrap();
        assert_eq!(describe(&plan), "gather 2 logs; fish for 1 salmon; craft 6 planks, 1 crafting table, 3 stick, 1 fishing rod");
        assert!(matches!(plan.last().unwrap().act, Act::Fish), "the rod comes first");
        let mut spider = means(&[], Some(20.0));
        spider.sight.mobs.insert("spider", 8.0);
        assert!(steps(&spider, "cod", 1).unwrap().contains("hunt for 2 string"));
    }

    #[test]
    fn the_chests_come_before_a_trip() {
        let from = |have: &[(&'static str, i32)], stock: &[(&'static str, i32)]| planner().from_stock(&[("fishing_rod", 1)], &means(have, None), stock.to_vec());
        assert_eq!(from(&[], &[("fishing_rod", 1), ("string", 9)]), [("fishing_rod", 1)], "the thing itself is quickest");
        let mut parts = from(&[("string", 1)], &[("string", 9), ("stick", 64), ("crafting_table", 1), ("dirt", 64)]);
        parts.sort_unstable();
        assert_eq!(parts, [("crafting_table", 1), ("stick", 3), ("string", 1)], "only what's short, and nothing that's no use");
        assert_eq!(from(&[("fishing_rod", 1)], &[("string", 9)]), [], "it has one already");
        assert_eq!(from(&[], &[("oak_planks", 9)]).iter().map(|p| p.1).sum::<i32>(), 6, "planks for the table and the sticks");
    }

    #[test]
    fn says_at_once_why_there_is_no_fish() {
        assert_eq!(
            steps(&means(&[("fishing_rod", 1)], None), "cod", 1).unwrap_err(),
            "there is no water in sight to fish in. Take me to a lake or the sea"
        );
        assert_eq!(
            steps(&means(&[], Some(20.0)), "cod", 1).unwrap_err(),
            "fishing takes a rod or 2 string, and I see no spider or cobweb. Give me string or a rod"
        );
    }

    #[test]
    fn string_comes_from_a_cobweb_with_a_sword() {
        let mut web = means(&[("wooden_sword", 1)], Some(20.0));
        web.sight.blocks.insert("web", 9.0);
        assert!(steps(&web, "cod", 1).unwrap().contains("2 string"));
        web.sight.blocks.insert("web", 90.0);
        assert!(steps(&web, "cod", 1).is_err(), "nobody goes looking for one");
    }

    #[test]
    fn hunts_only_a_fish_that_is_out_of_the_water() {
        let mut flopping = means(&[], None);
        flopping.sight.mobs.insert("cod", 3.0);
        assert_eq!(steps(&flopping, "cod", 1).unwrap(), "hunt for 1 cod");
    }

    fn planned(token: Token, n: i32, have: &[(&'static str, i32)], pick: u8) -> Result<String, String> {
        let planner = Planner::learn(&[], Arc::new(Names::default()));
        let means = Means { have: have.to_vec(), pick, ..Default::default() };
        planner.plan(&[(token, n)], &means).map(|steps| describe(&steps))
    }

    #[test]
    fn buckets_are_filled_where_something_to_fill_them_with_is() {
        assert_eq!(planned("water_bucket", 1, &[("bucket", 1)], 0), Ok("fill 1 water bucket".into()));
        assert_eq!(planned("milk_bucket", 2, &[("bucket", 2)], 0), Ok("fill 2 milk bucket".into()));
        assert_eq!(planned("water_bucket", 1, &[("water_bucket", 1)], 0), Ok("nothing to do".into()));
        let why = planned("lava_bucket", 1, &[], 0).unwrap_err();
        assert!(why.starts_with("it takes bucket"), "{why}");
    }

    #[test]
    fn obsidian_is_made_of_lava_with_water_and_a_diamond_pickaxe() {
        let kit = [("water_bucket", 1), ("diamond_pickaxe", 1)];
        assert_eq!(planned("obsidian", 10, &kit, 4), Ok("make 10 obsidian".into()));
        let bucket_first = [("bucket", 1), ("diamond_pickaxe", 1)];
        assert_eq!(planned("obsidian", 4, &bucket_first, 4), Ok("fill 1 water bucket; make 4 obsidian".into()));
    }

    #[test]
    fn no_more_furnaces_than_are_worth_making() {
        assert_eq!(furnaces_for(0, 1, 0), 1);
        assert_eq!(furnaces_for(8, 0, 0), 2);
        assert_eq!(furnaces_for(0, 30, 0), 5, "a sixth saves less than it takes to make");
        assert_eq!(furnaces_for(0, 500, 0), 8);
    }

    #[test]
    fn a_smoker_does_the_work_of_furnaces() {
        assert_eq!(furnaces_for(8, 0, 1), 0, "a smoker is enough for a little food");
        assert_eq!(furnaces_for(32, 0, 1), 2, "and has help with a lot");
        assert_eq!(furnaces_for(8, 1, 1), 1, "ore needs a furnace all the same");
        assert_eq!((smokers_for(8, 3), smokers_for(1, 1), smokers_for(0, 1)), (2, 1, 0));
    }

    #[test]
    fn food_is_cooked_in_a_smoker_when_there_is_wood_for_one() {
        let planner = knows(&[
            ("cooked_beef", true, &[("beef", 1)], 1),
            ("iron_ingot", true, &[("raw_iron", 1)], 1),
            ("furnace", false, &[("cobblestone", 8)], 1),
            ("smoker", false, &[("furnace", 1), ("log", 4)], 1),
            ("planks", false, &[("log", 1)], 4),
        ]);
        let plan = |targets: &[(Token, i32)], logs: i32, smokers: i32| {
            let have = vec![("beef", 8), ("raw_iron", 8), ("coal", 8), ("cobblestone", 64), ("oak_log", logs)];
            describe(&planner.plan(targets, &Means { have, smokers, ..Default::default() }).expect("a plan"))
        };
        assert_eq!(plan(&[("cooked_beef", 8)], 4, 0), "smelt 8 cooked beef; craft 1 furnace, 1 smoker");
        assert_eq!(plan(&[("cooked_beef", 8)], 0, 0), "smelt 8 cooked beef; craft 2 furnace", "no trees around");
        assert_eq!(plan(&[("cooked_beef", 2)], 4, 0), "smelt 2 cooked beef; craft 1 furnace", "too little to bother");
        assert_eq!(plan(&[("cooked_beef", 8)], 4, 1), "smelt 8 cooked beef", "one is standing there");
        assert_eq!(plan(&[("iron_ingot", 8)], 4, 1), "smelt 8 iron ingot; craft 2 furnace", "it's no use for ore");
    }

    /// A way of making something: what, whether in a furnace, from what, and how many of it that makes.
    type Known = (Token, bool, &'static [(Token, i32)], i32);

    /// A planner that knows only what it's told.
    fn knows(ways: &[Known]) -> Planner {
        let mut planner = Planner { names: Arc::default(), crafts: FxHashMap::default(), order: Vec::new(), usable: Vec::new() };
        for &(token, smelt, needs, count) in ways {
            planner.add(Way { token, smelt, recipe: None, needs: needs.to_vec(), count, size: if smelt { 0 } else { 2 } });
        }
        planner
    }

    fn assert_all_before_the_fire(plan: &[PlanStep], token: Token) {
        let lit = plan.iter().position(|s| matches!(s.act, Act::Smelt(_))).expect("smelting");
        assert!(plan[..lit].iter().any(|s| s.token == token), "{plan:?}");
        assert!(plan[lit..].iter().all(|s| s.token != token), "{plan:?}");
    }

    #[test]
    fn everything_the_fire_takes_is_made_before_it_is_lit() {
        let planner = knows(&[
            ("planks", false, &[("log", 1)], 4),
            ("iron_ingot", true, &[("raw_iron", 1)], 1),
            ("furnace", false, &[("cobblestone", 8)], 1),
            ("shield", false, &[("planks", 6), ("iron_ingot", 1)], 1),
        ]);
        let means = Means { have: vec![("raw_iron", 31), ("cobblestone", 56)], ..Default::default() };
        let plan = planner.plan(&[("iron_ingot", 30), ("shield", 1)], &means).expect("a plan");
        assert_all_before_the_fire(&plan, "planks");
    }

    #[test]
    fn nothing_is_mined_before_the_pickaxe_it_takes() {
        let made = |token, needs: &[(Token, i32)], smelt| {
            let way = Arc::new(Way { token, smelt, recipe: None, needs: needs.to_vec(), count: 1, size: 0 });
            PlanStep { token, count: 1, act: if smelt { Act::Smelt(way) } else { Act::Craft(way) } }
        };
        let diamond = PlanStep { token: "diamond", count: 3, act: Act::Gather { pick: 3, blocks: vec!["diamond_ore"] } };
        // The planks to burn came last, so the smelting and the pickaxe have to wait. The diamonds too.
        let steps = vec![
            made("iron_ingot", &[("raw_iron", 1)], true),
            made("iron_pickaxe", &[("iron_ingot", 3)], false),
            diamond,
            made("planks", &[("log", 1)], false),
        ];
        let order: Vec<Token> = in_order(steps).iter().map(|s| s.token).collect();
        assert_eq!(order, ["planks", "iron_ingot", "iron_pickaxe", "diamond"]);
    }

    #[test]
    fn ore_that_comes_in_blocks_is_taken_apart_before_it_is_smelted() {
        let planner = knows(&[
            ("raw_iron", false, &[("raw_iron_block", 1)], 9),
            ("iron_ingot", true, &[("raw_iron", 1)], 1),
            ("iron_pickaxe", false, &[("iron_ingot", 3)], 1),
            ("iron_chestplate", false, &[("iron_ingot", 8)], 1),
        ]);
        let have = vec![("raw_iron", 3), ("raw_iron_block", 1), ("coal", 4), ("furnace", 4)];
        let plan = planner.plan(&[("iron_pickaxe", 1), ("iron_chestplate", 1)], &Means { have, ..Default::default() }).expect("a plan");
        assert_all_before_the_fire(&plan, "raw_iron");
    }

    #[test]
    fn charcoal_is_not_made_by_burning_charcoal() {
        let planner = knows(&[("charcoal", true, &[("log", 1)], 1), ("planks", false, &[("log", 1)], 4)]);
        let mut means = means(&[("charcoal", 15), ("furnace", 4)], None);
        means.furnaces = 4;
        let plan = planner.plan(&[("charcoal", 16)], &means).expect("a plan");
        assert_eq!(describe(&plan), "gather 2 logs; smelt 1 charcoal; craft 1 planks");
    }
}
