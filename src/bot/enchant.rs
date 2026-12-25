//! Enchanting gear at an enchanting table that's already there. The item and the lapis lazuli come out of the bag or the
//! chests at home, and the levels are the ones we have.
//!
//! A table keeps nothing: what's still on it when the screen closes is lost. `close_screen` takes it back.

use std::rc::Rc;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, armour_of, enchantments, lasting, open_place, spaced, table_place};
use super::planner::{Token, tool_level};
use super::script::{until, wait};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::Pos;
use crate::proto::packets::{Item, Offer, screen};
use crate::proto::send::{Change, Place, container};

/// How far we look for a table, in blocks.
const FAR: f64 = 48.0;
/// The most lapis lazuli an offer takes.
const LAPIS: i32 = 3;
/// Ticks to wait for the table's offers. They come within half a second, or not at all.
const PATIENCE: u32 = 40;
/// How often to try if something interrupts us at the table.
const TRIES: u32 = 4;

/// By the numbers the game has for them, with the highest level of each.
const NAMES: [(&str, u8); 42] = [
    ("protection", 4),
    ("fire protection", 4),
    ("feather falling", 4),
    ("blast protection", 4),
    ("projectile protection", 4),
    ("thorns", 3),
    ("respiration", 3),
    ("depth strider", 3),
    ("aqua affinity", 1),
    ("sharpness", 5),
    ("smite", 5),
    ("bane of arthropods", 5),
    ("knockback", 2),
    ("fire aspect", 2),
    ("looting", 3),
    ("efficiency", 5),
    ("silk touch", 1),
    ("unbreaking", 3),
    ("fortune", 3),
    ("power", 5),
    ("punch", 2),
    ("flame", 1),
    ("infinity", 1),
    ("luck of the sea", 3),
    ("lure", 3),
    ("frost walker", 2),
    ("mending", 1),
    ("curse of binding", 1),
    ("curse of vanishing", 1),
    ("impaling", 5),
    ("riptide", 3),
    ("loyalty", 3),
    ("channeling", 1),
    ("multishot", 1),
    ("piercing", 4),
    ("quick charge", 3),
    ("soul speed", 3),
    ("swift sneak", 3),
    ("wind burst", 3),
    ("density", 5),
    ("breach", 4),
    ("lunge", 3),
];

/// What a table takes, by the last word of its name.
const KINDS: [&str; 15] =
    ["helmet", "chestplate", "leggings", "boots", "sword", "pickaxe", "axe", "shovel", "hoe", "bow", "crossbow", "trident", "mace", "spear", "book"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wish {
    /// The offer for the highest level.
    Best,
    Cheapest,
    With(u8),
}

/// The words of an `enchant` order.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    /// "diamond_pickaxe", or a kind such as "pickaxe". "armor" is any piece of it.
    what: Token,
    wish: Wish,
}

/// "fortune 3 and unbreaking 3"
fn named(all: impl IntoIterator<Item = (i64, i32)>) -> String {
    let name = |(id, level): (i64, i32)| match usize::try_from(id).ok().and_then(|id| NAMES.get(id)) {
        Some((name, 1)) => (*name).to_owned(),
        Some((name, _)) => format!("{name} {level}"),
        None => format!("enchantment {id}"),
    };
    let mut names: Vec<String> = all.into_iter().map(name).collect();
    let last = names.pop().unwrap_or_default();
    if names.is_empty() { last } else { format!("{} and {last}", names.join(", ")) }
}

fn of(offer: &Offer) -> String {
    named(offer.enchantments.iter().map(|&(id, level)| (id.into(), level.into())))
}

fn is_kind(kind: &str, name: &str) -> bool {
    name.strip_suffix(kind).is_some_and(|rest| rest.is_empty() || rest.ends_with('_'))
}

/// Whether an item is what was asked for.
fn suits(what: &str, name: &str) -> bool {
    match what {
        "armor" => KINDS[..4].iter().any(|k| is_kind(k, name)),
        _ if KINDS.contains(&what) => is_kind(what, name) && !(what == "book" && name != "book"),
        _ => name == what,
    }
}

/// The better the material, the more it's worth.
fn worth(name: &str) -> f64 {
    let kind = name.rsplit_once('_').map_or("", |n| n.1);
    armour_of(name).map_or_else(|| tool_level(name, kind).into(), |a| a.1)
}

/// Reads "my diamond pickaxe with fortune", or says what's wrong with it.
fn read(args: &[&str]) -> Result<Request, String> {
    const SMALL: [&str; 12] = ["a", "an", "the", "my", "your", "our", "this", "that", "please", "some", "for", "me"];
    const HOW: &str = "Say something like enchant diamond pickaxe with fortune.";
    let words: Vec<String> = args.iter().flat_map(|a| a.split('_')).map(str::to_lowercase).filter(|w| !SMALL.contains(&w.as_str())).collect();
    let (what, how) = words.iter().position(|w| w == "with").map_or((&words[..], None), |at| (&words[..at], Some(&words[at + 1..])));
    let id_of = |words: &[String]| {
        // Whatever level they ask for: the table decides that.
        let is_level = |w: &String| matches!(w.as_str(), "1" | "2" | "3" | "4" | "5" | "i" | "ii" | "iii" | "iv" | "v");
        let words = words.split_last().filter(|(last, rest)| is_level(last) && !rest.is_empty()).map_or(words, |(_, rest)| rest);
        let name = words.join(" ");
        NAMES.iter().position(|n| n.0 == name).map(|id| id as u8)
    };
    let wish_in = |words: &[String]| match words.join(" ").as_str() {
        "best" | "the best" => Some(Wish::Best),
        "cheap" | "cheapest" | "cheaply" => Some(Wish::Cheapest),
        _ => id_of(words).map(Wish::With),
    };
    let (what, wish) = match how {
        Some(how) => (what, wish_in(how).ok_or_else(|| format!("I don't know an enchantment called \"{}\". {HOW}", how.join(" ")))?),
        None => (1..what.len()).find_map(|n| Some((&what[..n], wish_in(&what[n..])?))).unwrap_or((what, Wish::Best)),
    };
    let what = match what.join("_").as_str() {
        "" => return Err(format!("Enchant what? {HOW}")),
        "armour" | "armor" | "gear" => "armor".into(),
        name => name.strip_prefix("minecraft:").unwrap_or(name).to_owned(),
    };
    if what != "armor" && !KINDS.iter().any(|k| is_kind(k, what.trim_end_matches('s')) || is_kind(k, &what)) || what == "enchanted_book" {
        return Err(format!("An enchanting table doesn't take \"{}\". It takes tools, weapons, armour and books.", spaced(&what)));
    }
    let what = match what.strip_suffix('s').filter(|w| KINDS.iter().any(|k| is_kind(k, w))) {
        Some(one) => one.to_owned(),
        None => what,
    };
    Ok(Request { what: lasting(&what), wish })
}

/// Whether we can pay for an offer: it asks for a level to have, and takes one to three of our levels and as much lapis.
fn can_pay(number: usize, offer: &Offer, level: i32, lapis: i32) -> bool {
    let price = number as i32 + 1;
    level >= offer.level.max(price) && lapis >= price
}

/// The offer to take, by number.
fn choose(offers: &[Offer], wish: Wish, level: i32, lapis: i32) -> Option<usize> {
    let payable = offers.iter().enumerate().filter(|&(i, o)| can_pay(i, o, level, lapis));
    match wish {
        Wish::Best => payable.max_by_key(|(_, o)| o.level).map(|o| o.0),
        Wish::Cheapest => payable.min_by_key(|(i, _)| *i).map(|o| o.0),
        Wish::With(id) => {
            let level_of = |o: &Offer| o.enchantments.iter().find(|e| e.0 == id).map(|e| e.1);
            payable.filter_map(|(i, o)| Some((level_of(o)?, std::cmp::Reverse(i)))).max().map(|best| best.1.0)
        }
    }
}

/// Why none of the offers will do.
fn no_choice(offers: &[Offer], wish: Wish, level: i32, lapis: i32) -> String {
    let has = |o: &&Offer| if let Wish::With(id) = wish { o.enchantments.iter().any(|e| e.0 == id) } else { true };
    let Some((number, offer)) = offers.iter().enumerate().find(|(_, o)| has(o)) else {
        let all: Vec<String> = offers.iter().map(of).collect();
        return format!(
            "the table doesn't offer that now, only {}. The offers change once something has been enchanted, such as a book",
            all.join("; or ")
        );
    };
    let price = number as i32 + 1;
    if level < offer.level.max(price) {
        return format!("that takes level {}, and I'm at level {level}", offer.level.max(price));
    }
    format!("that takes {price} lapis lazuli, and I have {lapis}")
}

impl Bot {
    /// `enchant <item> [best | cheap | with <enchantment>]`
    pub(super) fn order_enchant(self: &Rc<Self>, args: &[&str]) {
        let request = match read(args) {
            Ok(request) => request,
            Err(why) => return self.refuse(why),
        };
        if self.senses.level.get() < 1 {
            return self.refuse("I have no experience levels, and enchanting takes some. I get them by fighting mobs, mining ore and smelting.");
        }
        self.stand_down("starting a job");
        self.start_job(format!("enchanting {}", spaced(request.what)), true, move |bot| async move { bot.enchant(request).await });
    }

    /// Our best item of what was asked for that has no enchantments yet, wherever we have it.
    fn to_enchant(&self, what: Token) -> Option<Slot> {
        let slots = (0..BAG_SIZE).map(Slot::Bag).chain((0..4).map(Slot::Armour));
        let will_do = |slot: &Slot| suits(what, self.bag.name_in(*slot)) && enchantments(&self.bag.item(*slot)).is_empty();
        slots.filter(will_do).max_by(|a, b| worth(self.bag.name_in(*a)).total_cmp(&worth(self.bag.name_in(*b))))
    }

    /// The nearest block of a kind that we use, such as an enchanting table: around here, or else around home.
    pub(super) async fn find_table(self: &Rc<Self>, name: &'static str) -> Outcome<Pos> {
        let near = || {
            let found = self.world.borrow().find(|k| k.name == name, self.position.get(), 8);
            found.into_iter().find(|&(p, away)| away <= FAR && self.may_go(p)).map(|f| f.0)
        };
        if near().is_none() && self.home().is_some() {
            self.go_to_chests().await?;
        }
        near().map_or_else(|| GiveUp::because(format!("I see no {} within {FAR} blocks. Take me to one", spaced(name))), Ok)
    }

    /// Walks up to a block that we use. It's in somebody's house, so nothing gets dug on the way.
    pub(super) async fn walk_up_to(self: &Rc<Self>, p: Pos) -> Outcome {
        if self.stroll_into_view(p).await || self.tread(Goal::beside(p)).await {
            return Ok(());
        }
        GiveUp::because(format!("I can't get to the {} without digging. Clear the way", spaced(self.block_name(p))))
    }

    async fn enchant(self: &Rc<Self>, Request { what, wish }: Request) -> Outcome {
        self.fetch_supplies(what).await?;
        let table = self.find_table("enchanting_table").await?;
        self.make_room(&[what, "lapis_lazuli"]).await?;
        self.now("Going to the enchanting table");
        self.walk_up_to(table).await?;
        self.now("Enchanting");
        let mut result = GiveUp::because("something kept getting in the way at the enchanting table. Ask me again");
        for _ in 0..TRIES {
            self.undress(what).await?;
            self.open(table, screen::ENCHANTING).await?;
            result = self.use_table(what, wish).await;
            // A meal or a fight can close the table on us. Everything is back in the bag then, so we try again.
            if result.is_ok() || self.bag.screen.get().is_some() {
                break;
            }
            wait(30).await;
        }
        // This takes back whatever is still on the table.
        self.close_screen();
        wait(22).await;
        self.refresh_bag();
        wait(10).await;
        let done = result?;
        // The server has the last word on what it became.
        let all = enchantments(&self.bag.item(Slot::Bag(done.slot)));
        let got = if all.is_empty() { of(&done.offer) } else { named(all) };
        let s = if done.price == 1 { "" } else { "s" };
        self.say(format!(
            "I enchanted the {} with {got}. That took {} level{s} and {} lapis lazuli, so I'm at level {} now.",
            spaced(done.name),
            done.price,
            done.price,
            self.senses.level.get()
        ));
        Ok(())
    }

    /// Gets the item and the lapis lazuli out of the chests at home, as far as we don't have them.
    async fn fetch_supplies(self: &Rc<Self>, what: Token) -> Outcome {
        let has_item = self.to_enchant(what).is_some();
        let short = LAPIS - self.count("lapis_lazuli");
        if (!has_item || short > 0) && self.home().is_some() {
            if self.chests_at_home().is_empty() {
                self.go_to_chests().await?;
                self.look_in_chests(0).await;
            }
            let stored: Vec<String> = self.chests_at_home().into_iter().flat_map(|c| c.items.into_keys()).filter(|n| suits(what, n)).collect();
            let best = stored.iter().map(|n| lasting(n)).max_by(|a, b| worth(a).total_cmp(&worth(b)));
            if let Some(name) = best.filter(|_| !has_item) {
                self.go_to_chests().await?;
                self.take_from_stock(name, 1).await;
            }
            if short > 0 && self.in_stock("lapis_lazuli") > 0 {
                self.go_to_chests().await?;
                self.take_from_stock("lapis_lazuli", short).await;
            }
            // What came out of a chest is only known in full once the server has sent our bag again.
            self.refresh_bag();
            wait(22).await;
        }
        let name = if what == "armor" { "armour".into() } else { spaced(what) };
        if self.to_enchant(what).is_none() {
            let has_any = (0..BAG_SIZE).map(Slot::Bag).chain((0..4).map(Slot::Armour)).any(|s| suits(what, self.bag.name_in(s)));
            return GiveUp::because(if has_any {
                format!("my {name} is enchanted already, and a table can't add to that")
            } else {
                format!("I have no {name}, and I know of none in the chests at home. Give me one")
            });
        }
        if self.count("lapis_lazuli") == 0 {
            return GiveUp::because("I have no lapis lazuli, and I know of none in the chests at home. Give me 3");
        }
        Ok(())
    }

    /// Takes the item off if we're wearing it. It goes back on by itself once we're done.
    async fn undress(&self, what: Token) -> Outcome {
        let Some(worn @ Slot::Armour(_)) = self.to_enchant(what) else { return Ok(()) };
        until(80, || !self.bag.is_waiting()).await;
        let Some(free) = self.bag.free_slot() else { return Err(GiveUp::Full) };
        let name = spaced(self.bag.name_in(worn));
        self.move_item(worn, Slot::Bag(free), format!("took off the {name}"));
        if until(80, || !self.bag.is_waiting() && self.bag.name_in(worn).is_empty()).await {
            return Ok(());
        }
        GiveUp::because(format!("I couldn't take off my {name}. Ask me again"))
    }

    /// Puts the item and the lapis lazuli on the open table, and takes one of its offers.
    async fn use_table(&self, what: Token, wish: Wish) -> Outcome<Enchanted> {
        const REFUSED: &str = "the enchanting table wouldn't take it. Ask me again";
        until(80, || !self.bag.is_waiting()).await;
        self.bag.on_offers(Vec::new());
        // Things may have changed places since we looked.
        let (Some(Slot::Bag(slot)), Some(lapis)) = (self.to_enchant(what), self.bag.has("lapis_lazuli")) else {
            return GiveUp::because(REFUSED);
        };
        let (item, stone) = (Item { count: 1, ..self.bag.item(Slot::Bag(slot)) }, self.bag.item(Slot::Bag(lapis)));
        let name = self.bag.name_of(&item);
        let on = |slot| table_place(screen::ENCHANTING, slot, 0).expect("a table has these two");
        if !self
            .ask(vec![Change::Put { count: 1, from: open_place(&self.bag, slot), to: on(0) }], format!("{name} on the table"), Some(item.clone()))
            .await
        {
            return GiveUp::because(REFUSED);
        }
        let count = stone.count.min(LAPIS as u16) as u8;
        let change = Change::Put { count, from: open_place(&self.bag, lapis), to: on(1) };
        if !self.ask(vec![change], format!("{count} lapis_lazuli on the table"), Some(stone)).await {
            return GiveUp::because(REFUSED);
        }
        if !until(PATIENCE, || !self.bag.offers().is_empty()).await {
            return GiveUp::because(format!("the table has nothing to offer for the {}", spaced(name)));
        }
        let (offers, level) = (self.bag.offers(), self.senses.level.get());
        let told: Vec<String> = offers.iter().map(|o| format!("level {}: {}", o.level, of(o))).collect();
        self.log(format!("The table offers {}", told.join("; ")));
        let Some(number) = choose(&offers, wish, level, count.into()) else {
            return GiveUp::because(no_choice(&offers, wish, level, count.into()));
        };
        let (offer, price) = (offers[number].clone(), number as i32 + 1);
        let Some(to) = self.bag.free_slot() else { return Err(GiveUp::Full) };
        let on_table = |slot: usize| {
            let stack_id = self.bag.container().get(slot).and_then(|i| i.stack_id).unwrap_or(0);
            table_place(screen::ENCHANTING, slot, stack_id).expect("a table has these two")
        };
        let result = Place { kind: container::CREATED, slot: 50, stack_id: self.bag.next_id() };
        let changes = vec![
            Change::Enchant { offer: offer.id },
            Change::Consume { count: 1, from: on_table(0) },
            Change::Consume { count: price as u8, from: on_table(1) },
            Change::Put { count: 1, from: result, to: open_place(&self.bag, to) },
        ];
        if !self.ask(changes, format!("enchanted {name}"), Some(item)).await {
            return GiveUp::because("the enchanting table refused. Ask me again");
        }
        until(20, || self.senses.level.get() != level).await;
        Ok(Enchanted { slot: to, name, offer, price })
    }
}

/// What came of it.
struct Enchanted {
    slot: usize,
    name: &'static str,
    offer: Offer,
    price: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(text: &str) -> Result<(&'static str, Wish), String> {
        read(&text.split_whitespace().collect::<Vec<_>>()).map(|r| (r.what, r.wish))
    }

    #[test]
    fn says_what_to_enchant_and_with_what() {
        assert_eq!(reads("diamond_pickaxe"), Ok(("diamond_pickaxe", Wish::Best)));
        assert_eq!(reads("my Diamond Pickaxe with Silk Touch"), Ok(("diamond_pickaxe", Wish::With(16))));
        assert_eq!(reads("pickaxe silk_touch"), Ok(("pickaxe", Wish::With(16))));
        assert_eq!(reads("your sword cheap"), Ok(("sword", Wish::Cheapest)));
        assert_eq!(reads("boots with feather falling iv"), Ok(("boots", Wish::With(2))));
        assert_eq!(reads("books"), Ok(("book", Wish::Best)));
        assert_eq!(reads("your armour"), Ok(("armor", Wish::Best)));
        assert!(reads("sword with laser").unwrap_err().contains("laser"));
        assert!(reads("dirt").unwrap_err().contains("doesn't take"));
        assert!(reads("the").is_err() && reads("").is_err() && reads("enchanted book").is_err());
    }

    #[test]
    fn a_kind_is_told_from_the_end_of_the_name() {
        assert!(suits("pickaxe", "iron_pickaxe") && suits("axe", "iron_axe") && !suits("axe", "iron_pickaxe"));
        assert!(suits("bow", "bow") && !suits("bow", "crossbow") && !suits("book", "enchanted_book"));
        assert!(suits("armor", "iron_boots") && !suits("armor", "iron_sword"));
    }

    fn offers() -> [Offer; 3] {
        let offer = |level, enchantments: &[(u8, u8)], id| Offer { level, enchantments: enchantments.to_vec(), id };
        [offer(7, &[(15, 1)], 1), offer(16, &[(16, 1), (17, 2)], 2), offer(30, &[(18, 2), (17, 3), (15, 4)], 3)]
    }

    #[test]
    fn takes_the_best_offer_it_can_pay_for() {
        assert_eq!(choose(&offers(), Wish::Best, 30, 3), Some(2));
        assert_eq!(choose(&offers(), Wish::Best, 29, 3), Some(1));
        assert_eq!(choose(&offers(), Wish::Best, 30, 1), Some(0), "the others take more lapis lazuli");
        assert_eq!(choose(&offers(), Wish::Cheapest, 30, 3), Some(0));
        assert_eq!(choose(&offers(), Wish::Best, 6, 3), None);
        assert_eq!(choose(&offers(), Wish::With(17), 30, 3), Some(2), "the higher level of the two");
        assert_eq!(choose(&offers(), Wish::With(16), 30, 3), Some(1));
        assert_eq!(choose(&offers(), Wish::With(9), 30, 3), None);
    }

    #[test]
    fn says_why_no_offer_will_do() {
        assert_eq!(no_choice(&offers(), Wish::Best, 5, 3), "that takes level 7, and I'm at level 5");
        assert_eq!(no_choice(&offers(), Wish::With(18), 30, 2), "that takes 3 lapis lazuli, and I have 2");
        assert!(no_choice(&offers(), Wish::With(9), 30, 3).contains("silk touch and unbreaking 2"));
    }
}
