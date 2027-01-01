//! Jobs the console can give a bot, in plain terms. A job is a list of steps, and each step is one order.

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bot::area;
use crate::bot::brew;
use crate::bot::build::plans;
use crate::bot::lighting::MOST_RADIUS;
use crate::bot::report::{Place, Report, Thing};
use crate::bot::sentry;
use crate::game::data::data;

/// The items that people can choose from: what the game shows, by id.
pub type Items = BTreeMap<&'static str, &'static str>;

/// The game also lists technical blocks. This keeps one entry for each name that's shown.
pub fn items() -> Items {
    let mut by_label: BTreeMap<&str, &str> = BTreeMap::new();
    for item in &data().items {
        if name_is!(
            &item.name,
            r"^(item\.|element_|deprecated_|lit_|unlit_|unpowered_|powered_(re|com)|light_block_|underwater_|hard_)|_double_slab$|(standing|wall)_sign$|(^|_)air$|_with_berries$|piston_arm"
        ) {
            continue;
        }
        let id = by_label.entry(&item.label).or_insert(&item.name);
        if item.name.len() < id.len() {
            *id = &item.name;
        }
    }
    by_label.into_iter().map(|(label, id)| (id, label)).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Order {
        name: String,
        args: Vec<String>,
    },
    /// Get so many of an item. After an interruption only what's still missing.
    Collect {
        item: String,
        count: i32,
    },
    /// Back to where the job began.
    Return,
}

impl Step {
    /// Coordinates supplied by the player belong to a particular server and dimension.
    pub fn has_coordinates(&self) -> bool {
        let Step::Order { name, args } = self else { return false };
        match name.as_str() {
            "area" | "goto" | "ride" => true,
            "guard" | "portal" => args.first().is_some_and(|a| a == "at"),
            "build" | "light" => args.get(1).is_some_and(|a| a == "at"),
            _ => false,
        }
    }

    /// Whether it can be broken off and given again later without doing any of it twice.
    fn can_wait(&self) -> bool {
        match self {
            Step::Order { name, .. } => ["farm", "guard", "follow", "goto", "ride", "build", "area", "light", "gear", "store"].contains(&&**name),
            Step::Collect { .. } | Step::Return => true,
        }
    }

    fn order(name: &str, args: &[&str]) -> Step {
        Step::Order { name: name.into(), args: args.iter().map(|a| a.to_string()).collect() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub label: String,
    /// It goes on until told otherwise.
    pub endless: bool,
    pub steps: Vec<Step>,
}

/// A job as the page asks for it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Wish {
    #[serde(rename = "type")]
    pub kind: String,
    pub player: String,
    pub endless: bool,
    /// Share the amount between the bots.
    pub split: bool,
    pub count: Value,
    friendly: bool,
    item: String,
    /// The building plan to build.
    plan: String,
    /// Whether the rock around the rooms of an underground plan goes too.
    clear_all: bool,
    then: String,
    tier: String,
    /// Which offer of the enchanting table to take.
    offer: String,
    /// What to brew, "long", "strong" or neither, and whether it's for throwing.
    potion: String,
    form: String,
    splash: bool,
    /// What to ride.
    vehicle: String,
    /// How far to light up.
    radius: Value,
    x: Value,
    y: Value,
    z: Value,
    /// For land marked out on the map: what to do there, its corners, and the heights to clear.
    work: String,
    pub land: Option<Land>,
}

/// Two corners, and two heights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct Land {
    pub x: [i32; 2],
    pub z: [i32; 2],
    #[serde(default)]
    pub y: Option<[i32; 2]>,
}

impl Land {
    /// The strip that's for one of several bots, across the longer side. With more bots than there are strips, some share one.
    pub fn strip(self, number: i32, bots: i32) -> Land {
        let sorted = |s: [i32; 2]| [s[0].min(s[1]), s[0].max(s[1])];
        let (x, z) = (sorted(self.x), sorted(self.z));
        // (page numbers can be anything, so nothing here may overflow)
        let long = |s: [i32; 2]| i64::from(s[1]) - i64::from(s[0]) + 1;
        let cut = |s: [i32; 2]| {
            let strips = i64::from(bots.max(1)).min(long(s));
            let i = i64::from(number) % strips;
            [(i64::from(s[0]) + i * long(s) / strips) as i32, (i64::from(s[0]) + (i + 1) * long(s) / strips - 1) as i32]
        };
        if long(x) >= long(z) { Land { x: cut(x), z, ..self } } else { Land { x, z: cut(z), ..self } }
    }
}

fn whole(value: &Value, what: &str, least: i32, most: i32) -> Result<i32, String> {
    let number = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    let number = number.filter(|n: &f64| n.fract() == 0.0 && (f64::from(least)..=f64::from(most)).contains(n));
    number.map(|n| n as i32).ok_or_else(|| format!("{what} has to be a whole number from {least} to {most}."))
}

impl Wish {
    fn player(&self) -> Result<&str, String> {
        let name = self.player.trim();
        if name.is_empty() || name.chars().count() > 32 || name.chars().any(char::is_control) { Err("Choose a player.".into()) } else { Ok(name) }
    }

    /// Beside whom the chest is, if not beside the bot.
    fn near(&self) -> Result<Option<&str>, String> {
        if self.player.is_empty() { Ok(None) } else { self.player().map(Some) }
    }

    fn item(&self, items: &Items) -> Result<(&'static str, &'static str), String> {
        items.get_key_value(self.item.as_str()).map(|(id, label)| (*id, *label)).ok_or("Choose an item from the list.".into())
    }

    /// The place it's for. None: nobody gave one.
    fn place(&self) -> Result<Option<[i32; 3]>, String> {
        let is_blank = |v: &Value| v.is_null() || v == "";
        if [&self.x, &self.y, &self.z].into_iter().all(is_blank) {
            return Ok(None);
        }
        let far = 30_000_000;
        Ok(Some([whole(&self.x, "X", -far, far)?, whole(&self.y, "The height", -64, 320)?, whole(&self.z, "Z", -far, far)?]))
    }

    pub fn total(&self) -> Result<i32, String> {
        whole(&self.count, "The amount", 1, 640)
    }

    /// Works out the steps, or says what's wrong with the wish.
    pub fn plan(&self, items: &Items, is_bot: impl Fn(&str) -> bool) -> Result<Plan, String> {
        let once = |label: String, steps: Vec<Step>| Ok(Plan { label, endless: false, steps });
        let endless = |label: String, step: Step| Ok(Plan { label, endless: true, steps: vec![step] });
        match self.kind.as_str() {
            "farm" => {
                let (id, label) = self.item(items)?;
                if self.endless {
                    return endless(format!("Farm {label} until stopped"), Step::order("farm", &[id]));
                }
                let count = self.total()?;
                let collect = Step::Collect { item: id.into(), count };
                match (self.then.as_str(), self.near()?) {
                    ("give", _) => {
                        let to = self.player()?;
                        once(format!("Farm {count} {label}, then give it to {to}"), vec![collect, Step::order("give", &[id, &count.to_string(), to])])
                    }
                    ("chest", Some(near)) => once(
                        format!("Farm {count} {label}, then empty the bag into a chest near {near}"),
                        vec![collect, Step::order("deposit", &[near])],
                    ),
                    ("chest", None) => {
                        let label = format!("Farm {count} {label}, then empty the bag into the chest by the starting point");
                        once(label, vec![collect, Step::Return, Step::order("deposit", &[])])
                    }
                    _ => once(format!("Farm {count} {label}"), vec![collect]),
                }
            }
            "settle" if self.player.is_empty() => once("Settle in a shared home".into(), vec![Step::order("settle", &[])]),
            "settle" => once(format!("Live with {}", self.player()?), vec![Step::order("settle", &["with", self.player()?])]),
            "goals" => once("Work on its own goals".into(), vec![Step::order("goals", &["on"])]),
            "food" => once("Gather food".into(), vec![Step::order("food", &[])]),
            "protect" => endless(format!("Protect {}", self.player()?), Step::order("guard", &[self.player()?])),
            "guard" => {
                let radius = whole(&self.radius, "How far", sentry::LEAST_RADIUS, sentry::MOST_RADIUS)?.to_string();
                match self.place()? {
                    None => endless(format!("Guard home and {radius} blocks around it"), Step::order("guard", &["home", &radius])),
                    Some(at) => {
                        let [x, y, z] = at.map(|n| n.to_string());
                        endless(format!("Guard {radius} blocks around {x}, {y}, {z}"), Step::order("guard", &["at", &x, &y, &z, &radius]))
                    }
                }
            }
            "follow" => endless(format!("Follow {}", self.player()?), Step::order("follow", &[self.player()?])),
            "come" => once(format!("Go to {}", self.player()?), vec![Step::order("come", &[self.player()?])]),
            "goto" | "ride" => {
                let mut at = vec![whole(&self.x, "X", -30_000_000, 30_000_000)?];
                if !self.y.is_null() && self.y != "" {
                    at.push(whole(&self.y, "The height", -64, 320)?);
                }
                at.push(whole(&self.z, "Z", -30_000_000, 30_000_000)?);
                let mut args: Vec<String> = at.iter().map(i32::to_string).collect();
                let mut label = format!("Go to {}", args.join(", "));
                if self.kind == "ride" {
                    if !matches!(&*self.vehicle, "boat" | "horse" | "minecart") {
                        return Err("Choose a boat, a horse or a minecart.".into());
                    }
                    label += &format!(" by {}", self.vehicle);
                    args.insert(0, self.vehicle.clone());
                }
                once(label, vec![Step::Order { name: self.kind.clone(), args }])
            }
            "build" => {
                let plan = self.plan.trim();
                if !plans::is_plain(plan) {
                    return Err("Choose a plan.".into());
                }
                let mut args = vec![plan.to_string()];
                let Some([x, y, z]) = self.place()? else {
                    return once(format!("Build {plan}"), vec![Step::Order { name: "build".into(), args }]);
                };
                args.extend(["at".into(), x.to_string(), y.to_string(), z.to_string()]);
                if self.clear_all {
                    args.push("clear-all".into());
                }
                once(format!("Build {plan} at {x}, {y}, {z}"), vec![Step::Order { name: "build".into(), args }])
            }
            "area" => {
                let Land { x, z, y } = self.land.ok_or("Mark out some land on the map first.")?;
                let mut args = vec![self.work.clone()];
                args.extend([x[0], z[0], x[1], z[1]].iter().map(i32::to_string));
                if self.work == "clear" {
                    args.extend(y.ok_or("Say between which heights to clear it.")?.iter().map(i32::to_string));
                }
                let words: Vec<&str> = args.iter().map(String::as_str).collect();
                let (work, land) = area::read(&words)?;
                let what = match work {
                    area::Work::Look => "Look over",
                    area::Work::Chop => "Chop the trees on",
                    area::Work::Harvest => "Harvest",
                    area::Work::Clear => "Clear",
                };
                let mut label = format!("{what} the land from {}, {} to {}, {}", land.min.x, land.min.z, land.max.x, land.max.z);
                if work == area::Work::Clear {
                    label += &format!(", between heights {} and {}", land.min.y, land.max.y);
                }
                once(label, vec![Step::Order { name: "area".into(), args }])
            }
            "gear" => match self.tier.as_str() {
                tier @ ("iron" | "diamond") => once(format!("Make {tier} gear"), vec![Step::order("gear", &[tier])]),
                _ => Err("Choose iron or diamond.".into()),
            },
            "give" => {
                let to = self.player()?;
                if self.item == "gear" {
                    return once(format!("Give spare gear to {to}"), vec![Step::order("give", &["gear", "64", to])]);
                }
                let ((id, label), count) = (self.item(items)?, whole(&self.count, "The amount", 1, 2304)?);
                once(format!("Give {count} {label} to {to}"), vec![Step::order("give", &[id, &count.to_string(), to])])
            }
            "chest" => match self.near()? {
                Some(near) => once(format!("Empty the bag into a chest near {near}"), vec![Step::order("deposit", &[near])]),
                None => once("Empty the bag into a chest nearby".into(), vec![Step::order("deposit", &[])]),
            },
            "light" => {
                let radius = whole(&self.radius, "How far", 1, MOST_RADIUS)?.to_string();
                match self.place()? {
                    None => once(format!("Light up {radius} blocks around it"), vec![Step::order("light", &[&radius])]),
                    Some([x, y, z]) => {
                        let args = [radius.clone(), "at".into(), x.to_string(), y.to_string(), z.to_string()].to_vec();
                        once(format!("Light up {radius} blocks around {x}, {y}, {z}"), vec![Step::Order { name: "light".into(), args }])
                    }
                }
            }
            "nether" => once("Go to the Nether".into(), vec![Step::order("nether", &[])]),
            "overworld" => once("Go back to the Overworld".into(), vec![Step::order("overworld", &[])]),
            "raid" => once("Fight off a raid".into(), vec![Step::order("raid", &[])]),
            "wither" => once("Fight the wither".into(), vec![Step::order("boss", &["wither"])]),
            "dragon" => once("Fight the ender dragon".into(), vec![Step::order("boss", &["dragon"])]),
            "portal" => match self.place()? {
                None => once("Build a portal nearby".into(), vec![Step::order("portal", &[])]),
                Some([x, y, z]) => {
                    let args = ["at".into(), x.to_string(), y.to_string(), z.to_string()].to_vec();
                    once(format!("Build a portal near {x}, {y}, {z}"), vec![Step::Order { name: "portal".into(), args }])
                }
            },
            "fill" => {
                let ((id, label), count) = (self.item(items)?, whole(&self.count, "The amount", 1, 2304)?);
                once(format!("Fill the chests up to {count} {label}"), vec![Step::order("fill", &[id, &count.to_string()])])
            }
            "store" => once("Put things away in the chests at home".into(), vec![Step::order("store", &[])]),
            "bring" => {
                let (to, (id, label), count) = (self.player()?, self.item(items)?, whole(&self.count, "The amount", 1, 2304)?);
                once(format!("Bring {to} {count} {label} from the chests"), vec![Step::order("bring", &[id, &count.to_string(), to])])
            }
            kind @ ("buy" | "sell") => {
                let ((id, label), count) = (self.item(items)?, self.total()?);
                let what = if kind == "buy" { "Buy" } else { "Sell" };
                once(format!("{what} {count} {label}"), vec![Step::order(kind, &[id, &count.to_string()])])
            }
            "villagers" => once("See what the villagers sell".into(), vec![Step::order("villagers", &[])]),
            "enchant" => {
                let (id, label) = self.item(items)?;
                match self.offer.as_str() {
                    "best" => once(format!("Enchant {label}"), vec![Step::order("enchant", &[id])]),
                    "cheap" => once(format!("Enchant {label}, as cheaply as it can"), vec![Step::order("enchant", &[id, "cheap"])]),
                    _ => Err("Choose the best or the cheapest.".into()),
                }
            }
            "repair" => once("Repair its gear".into(), vec![Step::order("repair", &[])]),
            "brew" => {
                let count = whole(&self.count, "The amount", 1, brew::MOST)?.to_string();
                let words = [self.potion.as_str(), &self.form, if self.splash { "splash" } else { "" }, &count];
                let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
                once(format!("Brew {}", brew::read(&words)?), vec![Step::order("brew", &words)])
            }
            "surface" => once("Dig up to the surface".into(), vec![Step::order("surface", &[])]),
            "spar" => {
                let foe = self.player()?;
                if !is_bot(foe) {
                    return Err("Bots only practise against other bots.".into());
                }
                if self.friendly {
                    return once(format!("Practice fight with {foe}"), vec![Step::order("duel", &[foe, "friendly"])]);
                }
                once(format!("Practice fight with {foe}, to the death"), vec![Step::order("duel", &[foe])])
            }
            _ => Err("Unknown job.".into()),
        }
    }
}

/// What a bot is busy with, whoever told it to.
pub fn busy_with(report: &Report) -> Option<String> {
    if let Some(job) = &report.job {
        return Some(job.clone());
    }
    match (&report.duel, &report.guarding, &report.following) {
        (Some(foe), ..) => Some(format!("duel with {foe}")),
        (_, Some(ward), _) => Some(format!("guarding {ward}")),
        (.., Some(leader)) => Some(format!("following {leader}")),
        _ => report.walking.then(|| "walking somewhere".into()),
    }
}

/// How many of an item it carries.
pub fn carrying(report: &Report, id: &str) -> i32 {
    report.items.iter().flatten().filter(|i| i.id == id).map(|i| i32::from(i.count)).sum()
}

// ---- Warnings ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Bad,
    Warn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Warning {
    pub level: Level,
    pub text: String,
}

fn is_food(id: &str) -> bool {
    name_is!(
        id,
        r"^(cooked_(beef|porkchop|mutton|chicken|salmon|rabbit|cod)|rabbit_stew|mushroom_stew|beetroot_soup|baked_potato|bread|apple|carrot|beef|porkchop|rabbit|mutton|cod|salmon|melon_slice|cookie|golden_carrot|pumpkin_pie|sweet_berries|glow_berries|beetroot|potato|dried_kelp|tropical_fish|golden_apple|enchanted_golden_apple)$"
    )
}

/// What someone looking after the bot should know. For a bot in the game.
pub fn warnings(report: &Report, is_stuck: bool) -> Vec<Warning> {
    let mut all = Vec::new();
    let mut warn = |level, text: String| all.push(Warning { level, text });
    if report.health <= 0.0 {
        return vec![Warning { level: Level::Bad, text: "Dead, coming back".into() }];
    }
    if is_stuck {
        warn(Level::Bad, "Stuck".into());
    }
    if report.health <= 8.0 {
        warn(Level::Bad, "Low health".into());
    }
    if report.hunger <= 6.0 {
        warn(Level::Bad, "Starving".into());
    }
    let bag: Vec<&Thing> = report.items.iter().flatten().collect();
    if !bag.iter().any(|i| is_food(i.id)) {
        warn(if report.hunger <= 12.0 { Level::Bad } else { Level::Warn }, "No food".into());
    }
    // Worn out: what it wears, and the best of each kind of tool it carries.
    let left = |i: &Thing| i.max - i.damage;
    let is_thin = |i: &Thing| i.max > 0 && f64::from(left(i)) < 0.15 * f64::from(i.max);
    let thin: Vec<&Thing> = report.armour.iter().flatten().filter(|i| is_thin(i)).collect();
    match thin[..] {
        [] => {}
        [one] => warn(Level::Warn, format!("{} nearly worn out", one.name)),
        _ => warn(Level::Warn, "Armour nearly worn out".into()),
    }
    for kind in ["sword", "pickaxe"] {
        let best = bag.iter().filter(|i| i.max > 0 && i.id.ends_with(kind)).max_by_key(|i| left(i));
        if let Some(best) = best.filter(|i| is_thin(i)) {
            warn(Level::Warn, format!("{} nearly worn out", best.name));
        }
    }
    if !bag.is_empty() && bag.len() == report.items.len() {
        warn(Level::Warn, "Bag full".into());
    }
    all
}

// ---- A job under way ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Location {
    pub server: String,
    pub dimension: i32,
}

pub const UNKNOWN_LOCATION: &str = "This schedule has no saved server and dimension. Make it again in the right world.";
pub const WRONG_LOCATION: &str = "This job is for another server or dimension.";

impl Location {
    pub fn matches(&self, server: &str, dimension: i32) -> bool {
        self.server == server && self.dimension == dimension
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub label: String,
    #[serde(default)]
    pub endless: bool,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub step: usize,
    /// Where the bot stood when it began.
    #[serde(default)]
    pub from: Option<Place>,
    /// How many of the item to collect it had when it began.
    #[serde(default)]
    pub had: Option<i32>,
    /// The schedule it's from.
    #[serde(default)]
    pub schedule: Option<u64>,
    /// Kept with the job so a restart, interruption or deleted schedule can't lose the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    /// What it's waiting for.
    #[serde(default)]
    pub note: String,
    /// What the last step ended with.
    #[serde(default)]
    pub last: String,
    /// The number of the order that carries out this step. None: it hasn't been given yet.
    #[serde(skip)]
    pub order: Option<u64>,
    #[serde(skip)]
    pub retry_at: Option<Instant>,
}

impl Job {
    pub fn new(id: u64, plan: Plan) -> Job {
        let Plan { label, endless, steps } = plan;
        Job {
            id,
            label,
            endless,
            steps,
            step: 0,
            from: None,
            had: None,
            schedule: None,
            location: None,
            note: String::new(),
            last: String::new(),
            order: None,
            retry_at: None,
        }
    }

    pub fn can_wait(&self) -> bool {
        self.steps.get(self.step).is_none_or(Step::can_wait)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn plan(value: Value) -> Result<Plan, String> {
        serde_json::from_value::<Wish>(value).unwrap().plan(&items(), |n| n == "Rex")
    }

    #[test]
    fn jobs_with_coordinates_need_a_world_on_the_schedule() {
        for mut wish in [
            json!({ "type": "guard", "radius": 10 }),
            json!({ "type": "light", "radius": 10 }),
            json!({ "type": "build", "plan": "house.schem" }),
            json!({ "type": "portal" }),
            json!({ "type": "goto" }),
            json!({ "type": "ride", "vehicle": "boat" }),
        ] {
            if let Ok(here) = plan(wish.clone()) {
                assert!(!here.steps.iter().any(Step::has_coordinates), "{wish}");
            }
            wish["x"] = json!(0);
            wish["y"] = json!(64);
            wish["z"] = json!(5);
            assert!(plan(wish.clone()).unwrap().steps.iter().any(Step::has_coordinates), "{wish}");
        }
        let area = plan(json!({ "type": "area", "work": "harvest", "land": { "x": [0, 2], "z": [0, 2] } })).unwrap();
        assert!(area.steps.iter().any(Step::has_coordinates));
    }

    #[test]
    fn wishes_become_orders() {
        let steps = |value: Value| plan(value).unwrap().steps;
        assert_eq!(steps(json!({ "type": "farm", "item": "iron_ingot", "endless": true })), [Step::order("farm", &["iron_ingot"])]);
        assert_eq!(
            steps(json!({ "type": "farm", "item": "dirt", "count": 5, "then": "chest" })),
            [Step::Collect { item: "dirt".into(), count: 5 }, Step::Return, Step::order("deposit", &[])]
        );
        assert_eq!(steps(json!({ "type": "goto", "x": "-12", "y": "", "z": "7" })), [Step::order("goto", &["-12", "7"])]);
        assert_eq!(steps(json!({ "type": "goto", "x": 1, "y": 64, "z": 7 })), [Step::order("goto", &["1", "64", "7"])]);
        assert_eq!(steps(json!({ "type": "enchant", "item": "dirt", "offer": "cheap" })), [Step::order("enchant", &["dirt", "cheap"])]);
        let brew = plan(json!({ "type": "brew", "potion": "swiftness", "form": "long", "splash": true, "count": 6 })).unwrap();
        assert_eq!(
            (brew.label.as_str(), brew.steps),
            ("Brew 6 long splash potions of swiftness", vec![Step::order("brew", &["swiftness", "long", "splash", "6"])])
        );
        assert!(plan(json!({ "type": "brew", "potion": "night vision", "form": "strong", "count": 3 })).is_err());
        assert_eq!(steps(json!({ "type": "ride", "vehicle": "boat", "x": "-12", "z": 7 })), [Step::order("ride", &["boat", "-12", "7"])]);
        assert_eq!(steps(json!({ "type": "settle" })), [Step::order("settle", &[])]);
        assert_eq!(steps(json!({ "type": "settle", "player": "Rex" })), [Step::order("settle", &["with", "Rex"])]);
        assert_eq!(steps(json!({ "type": "food" })), [Step::order("food", &[])]);
        assert_eq!(steps(json!({ "type": "fill", "item": "iron_ingot", "count": 128 })), [Step::order("fill", &["iron_ingot", "128"])]);
        assert_eq!(steps(json!({ "type": "store" })), [Step::order("store", &[])]);
        assert_eq!(steps(json!({ "type": "bring", "item": "torch", "count": 5, "player": "Alex" })), [Step::order("bring", &["torch", "5", "Alex"])]);
        assert_eq!(steps(json!({ "type": "sell", "item": "wheat", "count": 40 })), [Step::order("sell", &["wheat", "40"])]);
        assert_eq!(steps(json!({ "type": "spar", "player": "Rex", "friendly": true })), [Step::order("duel", &["Rex", "friendly"])]);
        assert_eq!(plan(json!({ "type": "give", "item": "dirt", "count": 3, "player": " Some One " })).unwrap().label, "Give 3 Dirt to Some One");
        assert_eq!(steps(json!({ "type": "build", "plan": "My hut.schem", "x": "", "y": "", "z": "" })), [Step::order("build", &["My hut.schem"])]);
        assert_eq!(
            steps(json!({ "type": "build", "plan": "hut.schem", "x": 1, "y": "64", "z": -3 })),
            [Step::order("build", &["hut.schem", "at", "1", "64", "-3"])]
        );
        assert_eq!(
            steps(json!({ "type": "build", "plan": "hut.schem", "x": 1, "y": "64", "z": -3, "clear_all": true })),
            [Step::order("build", &["hut.schem", "at", "1", "64", "-3", "clear-all"])]
        );
        assert_eq!(steps(json!({ "type": "light", "radius": 12, "x": "", "y": "", "z": "" })), [Step::order("light", &["12"])]);
        assert_eq!(
            steps(json!({ "type": "light", "radius": "12", "x": 1, "y": 64, "z": -3 })),
            [Step::order("light", &["12", "at", "1", "64", "-3"])]
        );
        let guard = plan(json!({ "type": "guard", "radius": 20, "x": "", "y": "", "z": "" })).unwrap();
        assert!(guard.endless && guard.steps == [Step::order("guard", &["home", "20"])]);
        assert_eq!(
            steps(json!({ "type": "guard", "radius": 20, "x": 1, "y": 64, "z": -3 })),
            [Step::order("guard", &["at", "1", "64", "-3", "20"])]
        );
    }

    #[test]
    fn land_from_the_map_becomes_an_order() {
        let look = plan(json!({ "type": "area", "work": "look", "land": { "x": [40, -8], "z": [3, 9] } })).unwrap();
        assert_eq!(look.steps, [Step::order("area", &["look", "40", "3", "-8", "9"])]);
        assert_eq!(look.label, "Look over the land from -8, 3 to 40, 9");
        let clear = plan(json!({ "type": "area", "work": "clear", "land": { "x": [0, 5], "z": [0, 5], "y": [64, 70] } })).unwrap();
        assert_eq!(clear.steps, [Step::order("area", &["clear", "0", "0", "5", "5", "64", "70"])]);
    }

    #[test]
    fn several_bots_get_a_strip_each() {
        let land = Land { x: [9, 0], z: [0, 4], y: None };
        let strips: Vec<[i32; 2]> = (0..3).map(|i| land.strip(i, 3).x).collect();
        assert_eq!(strips, [[0, 2], [3, 5], [6, 9]]);
        assert_eq!(land.strip(0, 3).z, [0, 4]);
        let dot = Land { x: [7, 7], z: [2, 2], y: None };
        assert_eq!(dot.strip(4, 5), dot);
        let all = Land { x: [i32::MIN, i32::MAX], z: [0, 0], y: None };
        assert_eq!(all.strip(1, 2).x, [0, i32::MAX]);
    }

    #[test]
    fn wishes_that_make_no_sense_are_turned_down() {
        for value in [
            json!({ "type": "farm", "item": "nonsense", "count": 1 }),
            json!({ "type": "farm", "item": "dirt", "count": 0 }),
            json!({ "type": "farm", "item": "dirt", "count": 1.5 }),
            json!({ "type": "follow", "player": " " }),
            json!({ "type": "goto", "x": "a", "z": 1 }),
            json!({ "type": "ride", "vehicle": "pig", "x": 1, "z": 1 }),
            json!({ "type": "goto", "x": 1, "y": 999, "z": 1 }),
            json!({ "type": "gear", "tier": "gold" }),
            json!({ "type": "spar", "player": "Somebody" }),
            json!({ "type": "dance" }),
            json!({ "type": "light", "radius": 99 }),
            json!({ "type": "light", "radius": 9, "x": 1 }),
            json!({ "type": "guard", "radius": 2 }),
            json!({ "type": "bring", "item": "torch", "count": 5 }),
            json!({ "type": "area", "work": "chop" }),
            json!({ "type": "area", "work": "chop", "land": { "x": [0, 500], "z": [0, 5] } }),
            json!({ "type": "area", "work": "clear", "land": { "x": [0, 5], "z": [0, 5] } }),
            json!({ "type": "build", "plan": "../config.json" }),
            json!({ "type": "build", "plan": "hut.schem", "x": 1 }),
        ] {
            assert!(plan(value.clone()).is_err(), "{value}");
        }
    }

    #[test]
    fn the_list_has_every_item_once() {
        let items = items();
        assert_eq!((items["iron_ingot"], items["dirt"]), ("Iron Ingot", "Dirt"));
        assert!(!items.contains_key("air") && !items.contains_key("lit_furnace"));
        let mut labels: Vec<_> = items.values().collect();
        labels.sort();
        labels.dedup();
        assert_eq!(labels.len(), items.len());
    }

    #[test]
    fn warns_of_what_matters() {
        let thing = |id: &'static str, max, damage| Some(Thing { name: id.into(), id, count: 1, max, damage });
        let mut report = Report { health: 20.0, hunger: 20.0, items: vec![None; 36], armour: vec![None; 4], ..Default::default() };
        let texts = |r: &Report| warnings(r, false).into_iter().map(|w| w.text).collect::<Vec<_>>();
        assert_eq!(texts(&report), ["No food"]);
        report.items[0] = thing("bread", 0, 0);
        report.items[1] = thing("iron_pickaxe", 250, 240);
        report.armour[2] = thing("iron_leggings", 225, 220);
        assert_eq!(texts(&report), ["iron_leggings nearly worn out", "iron_pickaxe nearly worn out"]);
        report.items[2] = thing("stone_pickaxe", 131, 0);
        report.items.iter_mut().skip(3).for_each(|i| *i = thing("dirt", 0, 0));
        assert_eq!(texts(&report), ["iron_leggings nearly worn out", "Bag full"]);
        report.health = 0.0;
        assert_eq!(texts(&report), ["Dead, coming back"]);
    }
}
