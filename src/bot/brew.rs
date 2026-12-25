//! Brewing potions at a brewing stand that's already there. The ingredients and bottles come out of the bag or the chests
//! at home, and the water from nearby.
//!
//! A stand holds three bottles. Each ingredient takes 20 seconds, however many bottles there are.

use std::fmt;
use std::rc::Rc;

use super::Bot;
use super::bag::{Slot, open_place, spaced, table_place};
use super::escape::BUCKET_SLOT;
use super::hands::{REACH, side_facing};
use super::planner::{Liquid, Token};
use super::script::{Step, turn, until, wait};
use super::travel::apart;
use super::walk::middle;
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::Pos;
use crate::proto::packets::{Item, screen};
use crate::proto::send::{Change, Place, container};

/// The most bottles for one order.
pub const MOST: i32 = 12;
const AT_ONCE: i32 = 3;
/// Which slots of the stand hold what.
const INPUT: usize = 0;
const BOTTLES: std::ops::RangeInclusive<usize> = 1..=3;
const FUEL: usize = 4;
/// Ticks an ingredient takes, and how much longer we wait before we give up on it.
const BREW_TICKS: i64 = 400;
const LATE: i64 = 200;
/// Ticks within which a stand starts, if it takes the ingredient at all.
const START_TICKS: i64 = 60;
/// Ticks after which what lies in a stand that isn't working counts as left there, and how long we wait for our turn.
const ABANDONED: i64 = 600;
const LONGEST_WAIT: i64 = 12000;
/// The number and kind of everything in a stand.
type Inside = Vec<(i32, u32)>;

/// The numbers of the potions that others are made from.
const WATER: u32 = 0;
const AWKWARD: u32 = 4;

struct Recipe {
    name: &'static str,
    /// Other words for it.
    also: &'static str,
    /// What goes in after water, one after the other.
    path: &'static [Token],
    /// The game's number for the potion, for one that lasts longer, and for one that's stronger.
    number: u32,
    long: Option<u32>,
    strong: Option<u32>,
}

const fn recipe(name: &'static str, also: &'static str, path: &'static [Token], number: u32, long: Option<u32>, strong: Option<u32>) -> Recipe {
    Recipe { name, also, path, number, long, strong }
}

const WART: Token = "nether_wart";
const FERMENTED: Token = "fermented_spider_eye";

const RECIPES: [Recipe; 14] = [
    recipe("healing", "heal|health|instant health", &[WART, "glistering_melon_slice"], 21, None, Some(22)),
    recipe("regeneration", "regen", &[WART, "ghast_tear"], 28, Some(29), Some(30)),
    recipe("strength", "", &[WART, "blaze_powder"], 31, Some(32), Some(33)),
    recipe("swiftness", "speed", &[WART, "sugar"], 14, Some(15), Some(16)),
    recipe("fire resistance", "fire res", &[WART, "magma_cream"], 12, Some(13), None),
    recipe("night vision", "", &[WART, "golden_carrot"], 5, Some(6), None),
    recipe("water breathing", "", &[WART, "pufferfish"], 19, Some(20), None),
    recipe("slow falling", "", &[WART, "phantom_membrane"], 40, Some(41), None),
    recipe("leaping", "jump|jump boost", &[WART, "rabbit_foot"], 9, Some(10), Some(11)),
    recipe("invisibility", "", &[WART, "golden_carrot", FERMENTED], 7, Some(8), None),
    recipe("poison", "", &[WART, "spider_eye"], 25, Some(26), Some(27)),
    recipe("weakness", "", &[FERMENTED], 34, Some(35), None),
    recipe("harming", "harm|instant damage", &[WART, "glistering_melon_slice", FERMENTED], 23, None, Some(24)),
    recipe("slowness", "", &[WART, "sugar", FERMENTED], 17, Some(18), Some(42)),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Plain,
    Long,
    Strong,
}

/// The words of a `brew` order.
#[derive(Clone, Copy)]
pub struct Batch {
    recipe: &'static Recipe,
    form: Form,
    is_splash: bool,
    count: i32,
}

/// "3 long splash potions of swiftness"
impl fmt::Display for Batch {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let form = ["", "long ", "strong "][self.form as usize];
        let (splash, s) = (if self.is_splash { "splash " } else { "" }, if self.count == 1 { "" } else { "s" });
        write!(f, "{} {form}{splash}potion{s} of {}", self.count, self.recipe.name)
    }
}

impl Batch {
    /// What goes in, one after the other, from water on.
    fn steps(&self) -> Vec<Token> {
        let more = [("", false), ("redstone", true), ("glowstone_dust", true)][self.form as usize];
        let splash = ("gunpowder", self.is_splash);
        self.recipe.path.iter().copied().chain([more, splash].into_iter().filter(|m| m.1).map(|m| m.0)).collect()
    }

    /// The item it comes to, and its number.
    fn result(&self) -> (&'static str, u32) {
        let number = match self.form {
            Form::Plain => Some(self.recipe.number),
            Form::Long => self.recipe.long,
            Form::Strong => self.recipe.strong,
        };
        (if self.is_splash { "splash_potion" } else { "potion" }, number.unwrap_or(self.recipe.number))
    }

    /// How often the stand has to be filled.
    fn rounds(&self) -> i32 {
        (self.count + AT_ONCE - 1) / AT_ONCE
    }

    /// How many of each ingredient it takes, starting with this step.
    fn needs(&self, first: usize) -> Vec<(Token, i32)> {
        let mut needs: Vec<(Token, i32)> = Vec::new();
        for step in self.steps().into_iter().skip(first) {
            match needs.iter_mut().find(|n| n.0 == step) {
                Some(n) => n.1 += self.rounds(),
                None => needs.push((step, self.rounds())),
            }
        }
        needs
    }
}

/// Whether these words end in "potion".
pub(super) fn is_potion(words: &[String]) -> bool {
    words.last().is_some_and(|w| w == "potion" || w == "potions")
        || words.iter().any(|w| w == "potion" || w == "potions") && words.contains(&"of".into())
}

/// Reads "3 long swiftness potions", or says what's wrong with it.
pub fn read(args: &[&str]) -> Result<Batch, String> {
    const NUMBERS: [&str; 13] = ["", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    const SMALL: [&str; 14] = ["potion", "potions", "of", "a", "an", "the", "some", "me", "us", "my", "your", "please", "bottle", "bottles"];
    let (mut form, mut is_splash, mut count, mut name) = (Form::Plain, false, 3, Vec::new());
    for word in args.iter().flat_map(|a| a.split('_')).map(str::to_lowercase) {
        match word.as_str() {
            "long" | "longer" | "extended" => form = Form::Long,
            "strong" | "stronger" | "ii" => form = Form::Strong,
            "splash" => is_splash = true,
            w if SMALL.contains(&w) => {}
            w if !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()) => count = w.parse().unwrap_or(i32::MAX),
            w => match NUMBERS.iter().position(|n| *n == w) {
                Some(n) if n > 0 => count = n as i32,
                _ => name.push(word),
            },
        }
    }
    let name = name.join(" ");
    let Some(recipe) = RECIPES.iter().find(|r| r.name == name || r.also.split('|').any(|a| !a.is_empty() && a == name)) else {
        let all: Vec<&str> = RECIPES.iter().map(|r| r.name).collect();
        let what = if name.is_empty() { "Brew what?".into() } else { format!("I don't know a potion called \"{name}\".") };
        return Err(format!("{what} I can brew {}.", all.join(", ")));
    };
    if form == Form::Long && recipe.long.is_none() {
        return Err(format!("There's no long potion of {}.", recipe.name));
    }
    if form == Form::Strong && recipe.strong.is_none() {
        return Err(format!("There's no strong potion of {}.", recipe.name));
    }
    if !(1..=MOST).contains(&count) {
        return Err(format!("I can brew 1 to {MOST} potions at a time."));
    }
    Ok(Batch { recipe, form, is_splash, count })
}

/// "1 nether wart, 2 glass bottle"
fn listed(things: &[(Token, i32)]) -> String {
    things.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect::<Vec<_>>().join(", ")
}

impl Bot {
    /// `brew <potion> [long | strong] [splash] [how many]`
    pub(super) fn order_brew(self: &Rc<Self>, args: &[&str]) {
        let batch = match read(args) {
            Ok(batch) => batch,
            Err(why) => return self.refuse(why),
        };
        self.stand_down("starting a job");
        self.start_job(format!("brewing {batch}"), true, move |bot| async move { bot.brew(batch).await });
    }

    /// How many potions with this number we carry.
    fn bottles(&self, name: &str, number: u32) -> i32 {
        self.bag.items().iter().filter(|i| i.meta == number && self.bag.name_of(i) == name).map(|i| i32::from(i.count)).sum()
    }

    async fn brew(self: &Rc<Self>, batch: Batch) -> Outcome {
        let steps = batch.steps();
        // Awkward potions are what nether wart makes of water.
        let is_begun = steps[0] == WART && self.bottles("potion", AWKWARD) >= batch.count;
        let first = usize::from(is_begun);
        self.fetch_ingredients(&batch, first).await?;
        if !is_begun {
            self.fill_bottles(batch.count).await?;
        }
        let mut left = batch.count;
        while left > 0 {
            let n = left.min(AT_ONCE);
            self.brew_round(&steps[first..], if is_begun { AWKWARD } else { WATER }, n, batch.result()).await?;
            left -= n;
        }
        self.say(format!("I brewed {batch}."));
        Ok(())
    }

    /// Gets what we don't carry out of the chests at home, or says what's missing.
    async fn fetch_ingredients(self: &Rc<Self>, batch: &Batch, first: usize) -> Outcome {
        let mut needs = batch.needs(first);
        if first == 0 {
            needs.push(("glass_bottle", batch.count - self.bottles("potion", WATER)));
        }
        let short = |needs: &[(Token, i32)]| needs.iter().map(|&(t, n)| (t, n - self.count(t))).filter(|s| s.1 > 0).collect::<Vec<_>>();
        // The stand may still have fuel, so this one isn't a must.
        let fuel = 1 + needs.iter().filter(|n| n.0 == "blaze_powder").map(|n| n.1).sum::<i32>() - self.count("blaze_powder");
        if (!short(&needs).is_empty() || fuel > 0) && self.home().is_some() && self.chests_at_home().is_empty() {
            self.go_to_chests().await?;
            self.look_in_chests(0).await;
        }
        let missing: Vec<(Token, i32)> = short(&needs).into_iter().map(|(t, n)| (t, n - self.in_stock(t))).filter(|m| m.1 > 0).collect();
        if !missing.is_empty() {
            return GiveUp::because(format!("for {batch} I'm missing {}. Give me those, or put them in a chest at home", listed(&missing)));
        }
        // Water bottles don't stack, so each needs a slot of its own.
        let slots = needs.len() + 1 + if first == 0 { batch.count as usize } else { 0 };
        if self.bag.free_slots() < slots && self.home().is_some() {
            self.go_to_chests().await?;
            self.put_away(None).await;
        }
        let mut wanted = short(&needs);
        wanted.extend(Some(("blaze_powder", fuel)).filter(|f| f.1 > 0 && self.in_stock(f.0) > 0 && wanted.iter().all(|w| w.0 != f.0)));
        for (token, n) in wanted {
            self.go_to_chests().await?;
            // The powder to burn comes on top of what goes in the potion.
            let n = if token == "blaze_powder" { n.max(fuel) } else { n };
            self.take_from_stock(token, n).await;
        }
        let missing = short(&needs);
        if missing.is_empty() { Ok(()) } else { GiveUp::because(format!("I couldn't get {} out of the chests", listed(&missing))) }
    }

    /// Fills glass bottles until we have so many water bottles.
    async fn fill_bottles(self: &Rc<Self>, count: i32) -> Outcome {
        const FAR: f64 = 48.0;
        let mut misses = 0;
        while self.bottles("potion", WATER) < count {
            let room = self.bag.free_slots() as i32 + i32::from(self.count("glass_bottle") == 1);
            if room < 1 {
                self.drop_junk(&["glass_bottle", "potion"]).await?;
                continue;
            }
            self.now("Filling bottles with water");
            let here = self.feet();
            let Some(water) = self.source_of(Liquid::Water, |p| apart(p, here) <= FAR) else {
                return GiveUp::because("I see no water nearby to fill the bottles with. Take me to some, or give me water bottles");
            };
            let is_there = self.stroll_into_view(water).await || self.tread(Goal::in_reach_of(water, REACH - 1.0)).await;
            if !is_there || !self.fill_bottle(water).await {
                misses += 1;
                self.skip(water, 2400);
                if misses >= 4 {
                    return GiveUp::because("I couldn't fill a bottle with water");
                }
            }
        }
        Ok(())
    }

    async fn fill_bottle(&self, water: Pos) -> bool {
        let had = self.bottles("potion", WATER);
        let Some(slot) = self.bag.has("glass_bottle") else { return false };
        if !self.hold(slot, BUCKET_SLOT).await {
            return false;
        }
        turn(Step::look(self.face(middle(water)))).await;
        self.click(water, side_facing(water, self.position.get()));
        until(20, || self.bottles("potion", WATER) > had).await
    }

    /// Fills the stand once, and waits until every step is done.
    async fn brew_round(self: &Rc<Self>, steps: &[Token], from: u32, count: i32, result: (&str, u32)) -> Outcome {
        let stand = self.claim_stand(from).await?;
        for (i, step) in steps.iter().enumerate() {
            self.now(format!("Brewing: {} ({} of {})", spaced(step), i + 1, steps.len()));
            for slot in BOTTLES.take(if i == 0 { count as usize } else { 0 }).skip(1) {
                self.put_in_stand(stand, |i| i.meta == from && self.bag.name_of(i) == "potion", slot).await?;
            }
            self.brew_step(stand, step).await?;
        }
        self.reopen(stand).await?;
        let is_right = |i: &Item| (self.bag.name_of(i), i.meta) == result;
        let made = self.bag.container().iter().skip(1).take(3).filter(|i| is_right(i)).count();
        let had = self.bottles(result.0, result.1);
        self.close_screen();
        until(60, || self.bottles(result.0, result.1) >= had + made as i32).await;
        if made as i32 == count { Ok(()) } else { GiveUp::because(format!("only {made} of {count} bottles turned out right")) }
    }

    /// Puts an ingredient in, and waits until it's used up.
    async fn brew_step(self: &Rc<Self>, stand: Pos, ingredient: Token) -> Outcome {
        self.reopen(stand).await?;
        let fuel = || self.bag.dials()[1];
        if fuel() <= 0 && self.bag.container().get(FUEL).is_none_or(Item::is_empty) {
            if self.count("blaze_powder") == 0 {
                return GiveUp::because("the brewing stand is out of fuel, and I have no blaze powder for it. Give me one");
            }
            self.put_in_stand(stand, |i| self.bag.name_of(i) == "blaze_powder", FUEL).await?;
        }
        if self.count(ingredient) == 0 {
            return GiveUp::because(format!("I have no {} left. Give me some", spaced(ingredient)));
        }
        let bottles = || self.bag.container().iter().skip(1).take(3).map(|i| (i.id, i.meta)).collect::<Vec<_>>();
        let before = bottles();
        self.put_in_stand(stand, |i| self.bag.name_of(i) == ingredient, INPUT).await?;
        let began = self.tick.get();
        let _patient = self.work.watch.patiently();
        loop {
            // A meal or a fight can close it on us. The stand goes on by itself.
            self.reopen(stand).await?;
            let is_used = self.bag.container().get(INPUT).is_none_or(Item::is_empty);
            if is_used && bottles() != before {
                return Ok(());
            }
            let ticks = self.tick.get() - began;
            let is_idle = self.bag.dials()[0] <= 0 && !is_used;
            if ticks > BREW_TICKS + LATE || is_idle && (START_TICKS..BREW_TICKS / 2).contains(&ticks) {
                return GiveUp::because(format!("the brewing stand does nothing with {}", spaced(ingredient)));
            }
            wait(5).await;
        }
    }

    /// Opens the stand again if something has closed it.
    async fn reopen(self: &Rc<Self>, stand: Pos) -> Outcome {
        if self.bag.screen.get().is_some_and(|s| s.kind == screen::BREWING) {
            return Ok(());
        }
        // `open` closes whatever is open first, and that ends our claim to what's in the stand.
        self.walk_up_to(stand).await?;
        self.open(stand, screen::BREWING).await?;
        until(20, || !self.bag.container().is_empty()).await;
        self.bag.is_brewing.set(true);
        Ok(())
    }

    /// Opens an empty stand and puts the first bottle in. The server lets only one of us have that place, so whoever
    /// gets it has the stand, and the others leave alone what's in it.
    async fn claim_stand(self: &Rc<Self>, from: u32) -> Outcome<Pos> {
        for _ in 0..8 {
            let stand = self.open_empty_stand().await?;
            let first = *BOTTLES.start();
            let Some(slot) = self.bag.items().iter().position(|i| i.meta == from && self.bag.name_of(i) == "potion") else {
                return GiveUp::because("I've lost the bottles I need for this. Ask me again");
            };
            let bottle = Item { count: 1, ..self.bag.item(Slot::Bag(slot)) };
            let to = table_place(screen::BREWING, first, 0).expect("a stand has places for bottles");
            let change = Change::Put { count: 1, from: open_place(&self.bag, slot), to };
            if self.ask(vec![change], "the first bottle into the brewing stand".into(), Some(bottle)).await {
                // From here on what's in it is ours, and comes back when the screen closes.
                self.bag.is_brewing.set(true);
                return Ok(stand);
            }
            self.close_screen();
            wait(22).await;
        }
        GiveUp::because("somebody else keeps using the brewing stand. Ask me again later")
    }

    /// Opens the nearest stand with nothing in it. If somebody is brewing in all of them, it waits for its turn.
    async fn open_empty_stand(self: &Rc<Self>) -> Outcome<Pos> {
        // What was in each stand when we last looked, and since when.
        let mut busy: Vec<(Pos, Inside, i64)> = Vec::new();
        let began = self.tick.get();
        loop {
            let stand = match self.find_table("brewing_stand").await {
                Ok(stand) => stand,
                Err(why) => {
                    // The one we looked at the longest ago is next.
                    let Some((stand, _, since)) = busy.first().cloned() else { return Err(why) };
                    let now = self.tick.get();
                    if busy.iter().all(|b| now - b.2 > ABANDONED) || now - began > LONGEST_WAIT {
                        let Pos { x, y, z } = stand;
                        return GiveUp::because(if now - since > ABANDONED {
                            format!("there's something in the brewing stand at {x}, {y}, {z} already. Take it out first")
                        } else {
                            "somebody else keeps using the brewing stand. Ask me again later".into()
                        });
                    }
                    self.now("Waiting for the brewing stand");
                    let _patient = self.work.watch.patiently();
                    // Not everyone at the same moment.
                    wait(100 + (self.me.get() % 40) as u32).await;
                    stand
                }
            };
            self.now("Going to the brewing stand");
            self.walk_up_to(stand).await?;
            self.open(stand, screen::BREWING).await?;
            until(20, || !self.bag.container().is_empty()).await;
            let inside: Inside = self.bag.container().iter().take(FUEL).map(|i| (i.id, i.meta)).collect();
            if self.bag.container().iter().take(FUEL).all(Item::is_empty) {
                return Ok(stand);
            }
            let is_working = self.bag.dials()[0] > 0;
            self.close_screen();
            self.skip(stand, 2400);
            let now = self.tick.get();
            let old = busy.iter().position(|b| b.0 == stand).map(|i| busy.remove(i));
            let since = old.filter(|o| o.1 == inside && !is_working).map_or(now, |o| o.2);
            busy.push((stand, inside, since));
        }
    }

    /// Moves one of something in the bag into a slot of the stand.
    async fn put_in_stand(self: &Rc<Self>, stand: Pos, wanted: impl Fn(&Item) -> bool, to: usize) -> Outcome {
        for _ in 0..3 {
            self.reopen(stand).await?;
            until(80, || !self.bag.is_waiting()).await;
            // Things may have changed places in the bag since the last one.
            let from = self.bag.items().iter().position(&wanted);
            let Some(from) = from else { return GiveUp::because("I've lost something I need for this. Ask me again") };
            let item = Item { count: 1, ..self.bag.item(Slot::Bag(from)) };
            let place = if to == FUEL {
                Some(Place { kind: container::BREWING_FUEL, slot: to as u8, stack_id: 0 })
            } else {
                table_place(screen::BREWING, to, 0)
            };
            let Some(place) = place else { break };
            let change = Change::Put { count: 1, from: open_place(&self.bag, from), to: place };
            let what = format!("{} into the brewing stand", self.bag.name_of(&item));
            if self.ask(vec![change], what, Some(item)).await {
                return Ok(());
            }
            wait(22).await;
        }
        GiveUp::because("the brewing stand wouldn't take it. Ask me again")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(text: &str) -> Result<String, String> {
        read(&text.split_whitespace().collect::<Vec<_>>()).map(|b| b.to_string())
    }

    #[test]
    fn says_what_to_brew() {
        assert_eq!(reads("healing"), Ok("3 potions of healing".into()));
        assert_eq!(reads("a long swiftness potion"), Ok("3 long potions of swiftness".into()));
        assert_eq!(reads("6 strong splash potions of healing"), Ok("6 strong splash potions of healing".into()));
        assert_eq!(reads("one fire_resistance potion"), Ok("1 potion of fire resistance".into()));
        assert!(reads("long healing").unwrap_err().contains("no long"));
        assert!(reads("strong night vision").unwrap_err().contains("no strong"));
        assert!(reads("beer").unwrap_err().contains("beer"));
        assert!(reads("13 healing").is_err() && reads("0 healing").is_err() && reads("99999999999 healing").is_err() && reads("").is_err());
    }

    #[test]
    fn knows_what_goes_in() {
        let batch = |text: &str| read(&text.split_whitespace().collect::<Vec<_>>()).unwrap();
        let strong = batch("strong splash healing 6");
        assert_eq!(strong.steps(), [WART, "glistering_melon_slice", "glowstone_dust", "gunpowder"]);
        assert_eq!(strong.result(), ("splash_potion", 22));
        assert_eq!(strong.needs(1), [("glistering_melon_slice", 2), ("glowstone_dust", 2), ("gunpowder", 2)]);
        assert_eq!(batch("weakness 4").needs(0), [(FERMENTED, 2)]);
        assert_eq!(batch("long invisibility").result(), ("potion", 8));
    }
}
