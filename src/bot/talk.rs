//! Ordinary sentences, made into orders. Only words go in and orders come out: no bot and no world.
//!
//! `address` finds out who is spoken to, `understand` what they want, and `answer` what a reply to our own question
//! meant. Exact commands don't come here: `is_exact` tells them apart.
//!
//! An order is written as it would be typed. "@me" stands for whoever spoke and "@home" for the home chest, and
//! "fetch" means getting what's missing up to so many.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::build::shapes;
use super::handover::{any_of, kind_of};
use super::pens::animal_named;
use super::places::tidy_name;
use super::planner::Token;
use super::ride::vehicle_named;
use super::tame::tameable_named;
use super::trade::enchantment_named;
use crate::game::data::data;
use crate::path::vehicle::Vehicle;

#[cfg(test)]
mod tests;

/// Nobody needs more than this to say what they want.
const LONGEST: usize = 256;
/// So many things in one sentence at most.
const MOST_CLAUSES: usize = 5;
/// The most of anything that fits in a bag.
const MOST: i32 = 2304;

const NO_IDEA: &str = "I don't know that one. Say help to hear what I can do.";
const NO_TELEPORT: &str = "I can't teleport. Say \"come here\" and I'll walk.";
const NO_TRADING: &str = "Say what to trade: \"buy 6 bread\", or \"sell your wheat\".";
const BREW_WHAT: &str = "Brew what? Say something like \"brew 3 healing potions\".";
const ENCHANT_WHAT: &str = "Enchant what? Say something like \"enchant your pickaxe with fortune\".";
const NO_ATTACKING: &str = "I only fight what comes near. Try \"guard me\".";
const TOO_MUCH: &str = "That's a lot at once. Give me two or three things.";
const WHERE_TO: &str = "Where to? Say coordinates, \"here\" or \"home\".";

/// What the parser may ask about the world.
pub struct Ears<'a> {
    /// What the planner takes words for.
    pub item: &'a dyn Fn(&str) -> Option<Token>,
    /// The players we know of, as their names are written.
    pub players: &'a [String],
    /// The places that have names.
    pub places: &'a [String],
}

pub type Order = Vec<String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    Doing,
    How,
    /// What we carry.
    Bag,
    Why,
    Where,
    Places,
    Help,
}

impl Question {
    const WORDS: [(Question, &'static str); 7] = [
        (Question::Doing, "doing"),
        (Question::How, "how"),
        (Question::Bag, "bag"),
        (Question::Why, "why"),
        (Question::Where, "where"),
        (Question::Places, "places"),
        (Question::Help, "help"),
    ];

    /// How it's written in an order: "ask where".
    fn word(self) -> &'static str {
        Self::WORDS.iter().find(|w| w.0 == self).map_or("", |w| w.1)
    }

    pub fn named(word: &str) -> Option<Question> {
        Self::WORDS.iter().find(|w| w.1 == word).map(|w| w.0)
    }
}

/// Whether an order only asks something.
pub fn is_question(order: &[String]) -> bool {
    order.first().is_some_and(|name| name == "ask")
}

/// Whether an order is over at once and leaves alone whatever we're doing: a question, also about the chests, or a note
/// about a place.
pub fn is_passing(order: &[String]) -> bool {
    is_question(order)
        || order.first().is_some_and(|name| name == "stock" || name == "trades")
        || order.first().is_some_and(|name| name == "place") && order.get(1).is_none_or(|what| what != "go")
}

/// What kind of answer a question of ours is after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slot {
    Player,
    Place,
    Item,
    Crop,
    /// Yes or no to something we offered.
    Yes,
}

/// Something unclear, to ask about.
#[derive(Clone, Debug, PartialEq)]
pub struct Doubt {
    pub question: &'static str,
    /// The orders that came before the unclear part.
    before: Vec<Order>,
    /// The unclear part and what follows it, with {} where the answer goes.
    template: String,
    slot: Slot,
    /// What "yes" means.
    default: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Do(Vec<Order>),
    Ask(Question),
    Chat(&'static str),
    Unclear(Doubt),
    /// Why we can't, and what to say instead.
    Unknown(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    /// By our name.
    Me,
    /// All the bots.
    Everyone,
    /// An order, but to nobody in particular.
    Nobody,
    /// Somebody else.
    Other,
    /// Just talk.
    NotAtAll,
}

// ---- Who is spoken to ----

const GREETINGS: [&str; 6] = ["hey", "hi", "hello", "yo", "ok", "okay"];
const EVERYONE: [&str; 4] = ["everyone", "everybody", "bots", "guys"];
/// After these a name at the end is what's talked about, not who's spoken to.
const TAKES_A_NAME: [&str; 18] = [
    "follow", "protect", "guard", "defend", "to", "for", "give", "bring", "fight", "duel", "with", "at", "after", "find", "meet", "kill", "attack", "beat",
];

/// Also with a typing mistake in it: "folow Alex". Short words are too much alike to guess at.
fn takes_a_name(word: &str) -> bool {
    let word = bare(word);
    TAKES_A_NAME.iter().any(|w| *w == word || w.len() > 5 && word.starts_with(&w[..1]) && distance(w, &word) == 1)
}

fn bare(word: &str) -> String {
    word.trim_start_matches('@').trim_end_matches([',', ':', '!', '?', '.']).to_lowercase()
}

fn is_among(word: &str, names: &[String]) -> bool {
    let word = bare(word);
    names.iter().any(|n| n.to_lowercase() == word)
}

/// Who a message is for, and what's left of it without the name. `me` are our names, `others` everyone else's.
pub fn address(message: &str, prefix: &str, me: &[String], others: &[String], by_bot: bool) -> (Address, String) {
    let message = message.trim();
    let prefixed = message.strip_prefix(prefix).filter(|_| !prefix.is_empty());
    let body = prefixed.or_else(|| message.strip_prefix(['!', '#'])).unwrap_or(message);
    let words: Vec<&str> = body.split_whitespace().collect();
    let rest = |words: &[&str]| words.join(" ").trim_end_matches([',', ':']).to_owned();

    // At the start, maybe after a greeting.
    let greeted = words.len() > 1 && GREETINGS.contains(&bare(words[0]).as_str());
    let start = usize::from(greeted);
    if let Some(&first) = words.get(start) {
        let after = &words[start + 1..];
        let left = if after.is_empty() { rest(&words[..start]) } else { rest(after) };
        if is_among(first, me) {
            return (Address::Me, left);
        }
        if EVERYONE.contains(&bare(first).as_str()) && !after.is_empty() {
            return (Address::Everyone, left);
        }
        if bare(first) == "all" && after.first().is_some_and(|w| bare(w) == "bots") {
            return (Address::Everyone, rest(&after[1..]));
        }
        if is_among(first, others) {
            return (Address::Other, String::new());
        }
    }
    // At the end. Bots close their answers with a name, as in "Coming, Rex!", which asks nothing of anyone.
    if let [ahead @ .., before, last] = words.as_slice()
        && !by_bot
        && (before.ends_with(',') || !takes_a_name(before))
    {
        let left = || rest(&[ahead, &[*before]].concat());
        if is_among(last, me) {
            return (Address::Me, left());
        }
        if EVERYONE.contains(&bare(last).as_str()) {
            return (Address::Everyone, left());
        }
        if is_among(last, others) {
            return (Address::Other, String::new());
        }
    }
    match prefixed {
        Some(body) => (Address::Nobody, body.trim().to_owned()),
        None => (Address::NotAtAll, message.to_owned()),
    }
}

// ---- Words ----

/// Short forms, and slips too short to guess at.
const SPELLED_OUT: [(&str, &str); 41] = [
    ("hows", "how is"),
    ("r", "are"),
    ("u", "you"),
    ("ur", "your"),
    ("whats", "what is"),
    ("wheres", "where is"),
    ("whyd", "why did"),
    ("whered", "where did"),
    ("wru", "where are you"),
    ("wyd", "what are you doing"),
    ("pls", "please"),
    ("plz", "please"),
    ("plox", "please"),
    ("thx", "thanks"),
    ("ty", "thanks"),
    ("tysm", "thanks"),
    ("gimme", "give me"),
    ("lemme", "let me"),
    ("wanna", "want to"),
    ("dont", "do not"),
    ("thats", "that is"),
    ("id", "i would"),
    ("im", "i am"),
    ("gte", "get"),
    ("gt", "get"),
    ("cme", "come"),
    ("wod", "wood"),
    ("teh", "the"),
    ("mee", "me"),
    ("nvm", "never mind"),
    ("goin", "going"),
    ("cya", "see you"),
    ("pickax", "pickaxe"),
    ("armour", "armor"),
    ("bday", "birthday"),
    ("abit", "a bit"),
    ("alot", "a lot"),
    ("sum", "some"),
    ("rn", "right now"),
    ("cna", "can"),
    ("brign", "bring"),
];

/// Words we know, to tell a typing mistake from. The more usual come first.
const KNOWN: &str = "get come give bring grab fetch follow stop wait stay here home house me my the some and then of for from chest \
    mine dig chop cut tree trees farm keep getting mining chopping digging fish fishing catch sleep bed gear armor deposit empty bag \
    inventory take put store harvest crops plant sow surface fight duel spar guard protect defend help watch back safe kill hunt \
    teleport build trade enchant repair attack please thanks thank what where why how are you doing need want have can could would make craft \
    wall floor tower bridge stairs house base long wide high tall deep \
    find with along over meet walk head travel run return remember this set drop throw toss hand pass collect gather stack stacks \
    dozen few couple bunch lots loads half all every another more enough yes something anything there going your everything stuff \
    things items good job nice well done great work bot bye goodbye see hello never mind cancel wood log logs planks plank stick \
    sticks stone cobble cobblestone iron gold copper coal diamond diamonds emerald redstone lapis dirt sand gravel glass wool food \
    meat steak beef pork chicken mutton bread apple apples carrot carrots potato potatoes wheat seeds beetroot pickaxe pick axe \
    shovel sword hoe bow arrow arrows shield torch torches furnace smoker table crafting boat door bucket string cod salmon leather \
    feather flint obsidian ladder fence sign ingot ingots ore helmet chestplate leggings boots oak birch spruce jungle acacia cherry \
    mangrove wooden tool weapon cow cows pig pigs sheep chickens spider spiders status health position coords location busy happened \
    wrong give over was not now one two three four five six seven eight nine ten eleven twelve twenty hungry starving lead guide \
    show way forget places village chests storage stock loot breed pen pens animals pair pairs rabbit rabbits light area around \
    sell buy sells buys villager villagers trades \
    efficiency unbreaking fortune silk touch protection sharpness smite power mending looting knockback thorns \
    tame pet pets wolf wolves dog dogs cat cats parrot parrots horse horses donkey donkeys mule mules llama llamas \
    brew potion potions splash strong healing regeneration swiftness strength poison weakness leaping harming invisibility \
    ride horse minecart \
    settle raid raids raiders wither dragon ender boss summon fight off attack kill";

/// Everyday words that are no slip of the fingers, however close they are to one of ours.
const COMMON: &str = "about after again also always am an around as at back bad be because been before being best better between big \
    both but by came day did does doing done down each even ever find first from go going gone good got had has he her hers him his \
    how if in into is it its just know last left let lets like little long look looks looking made make man many may mean might \
    more most move moving much must name never new next night no not of off old on only or other our out own part people place put ran read \
    really right said same say says see seen she should show small so still such stuck stuff take tell than that the their them \
    then these they thing think those three through time tired to today too try two under until up us use very was way we went \
    were will wish won word work works would year yet attacked attacking lost dead dying died hurt soon later being coming stopped \
    stops waiting working worked left lets ready sorry weather rain cold hot fire lava call called name town city castle camp spawn \
    portal tower bridge library barn stable garden forest lake river hill mountain beach island temple outpost school church market \
    arena harbor port field cave shop \
    mending silk touch unbreaking fortune sharpness smite protection feather falling thorns respiration depth strider aqua affinity \
    knockback aspect looting efficiency power punch flame infinity luck lure frost walker impaling riptide loyalty channeling \
    multishot piercing quick charge soul speed swift sneak burst density breach lunge";

/// The words that the game's names are made of: "sugar cane".
static IN_ITEM_NAMES: LazyLock<HashSet<&str>> = LazyLock::new(|| data().items.iter().flat_map(|i| i.name.split('_')).collect());

/// How many letters have to be changed, added, dropped or swapped to get from one word to the other.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            rows[i][j] = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                rows[i][j] = rows[i][j].min(rows[i - 2][j - 2] + 1);
            }
        }
    }
    rows[a.len()][b.len()]
}

/// The word that was meant: itself if it means something, else the known word nearest to it.
fn corrected(word: &str, ears: &Ears) -> String {
    let allowed = match word.chars().count() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    let is_known = KNOWN.split_whitespace().chain(COMMON.split_whitespace()).any(|k| k == word)
        || allowed == 0
        || IN_ITEM_NAMES.contains(word)
        || !word.chars().all(char::is_alphabetic)
        || ears.players.iter().any(|p| p.split(' ').any(|part| part.eq_ignore_ascii_case(word)))
        || ears.places.iter().any(|p| p.split(' ').any(|part| part == word))
        || (ears.item)(word).is_some();
    if is_known {
        return word.into();
    }
    // Typing mistakes are rarely in the first letter.
    let near = KNOWN.split_whitespace().filter(|k| k.chars().next() == word.chars().next()).map(|k| (distance(word, k), k));
    near.filter(|n| n.0 <= allowed).min_by_key(|n| n.0).map_or_else(|| word.into(), |n| n.1.into())
}

fn is_number(word: &str) -> bool {
    word.strip_prefix('~').unwrap_or(word).parse::<f64>().is_ok() || word == "~"
}

/// What's said, as plain words. A "," stands wherever one thing ends.
fn words(text: &str, ears: &Ears) -> Vec<String> {
    let mut plain = String::new();
    let mut chars = text.chars().take(LONGEST).peekable();
    let mut before = ' ';
    while let Some(c) = chars.next() {
        match c {
            // A colour code.
            '§' => {
                chars.next();
            }
            '\'' | '’' => {}
            ',' | ';' | '&' => plain.push_str(" , "),
            '.' if !(before.is_ascii_digit() && chars.peek().is_some_and(char::is_ascii_digit)) => plain.push_str(" , "),
            '.' | '~' => plain.push(c),
            '-' if chars.peek().is_some_and(char::is_ascii_digit) => plain.push(c),
            c if c.is_alphanumeric() || c == '_' => plain.extend(c.to_lowercase()),
            _ => plain.push(' '),
        }
        before = c;
    }
    let mut all: Vec<String> = Vec::new();
    for word in plain.split_whitespace() {
        match SPELLED_OUT.iter().find(|s| s.0 == word) {
            Some(s) => all.extend(s.1.split(' ').map(str::to_owned)),
            None => all.push(corrected(word, ears)),
        }
    }
    // The commas in "100, 64, -200" are no ends.
    let mut i = 1;
    while i + 1 < all.len() {
        if all[i] == "," && is_number(&all[i - 1]) && is_number(&all[i + 1]) {
            all.remove(i);
        } else {
            i += 1;
        }
    }
    all
}

/// Whether the words start with this phrase. Returns the rest.
fn after<'a>(words: &'a [String], phrase: &str) -> Option<&'a [String]> {
    let mut rest = words;
    for part in phrase.split(' ') {
        let (first, more) = rest.split_first()?;
        if first != part {
            return None;
        }
        rest = more;
    }
    Some(rest)
}

fn before<'a>(words: &'a [String], phrase: &str) -> Option<&'a [String]> {
    let parts: Vec<&str> = phrase.split(' ').collect();
    let start = words.len().checked_sub(parts.len())?;
    words[start..].iter().zip(&parts).all(|(a, b)| a == b).then(|| &words[..start])
}

fn is_any(words: &[String], phrases: &[&str]) -> bool {
    phrases.iter().any(|p| after(words, p).is_some_and(<[String]>::is_empty))
}

const POLITE_FIRST: [&str; 32] = [
    "maybe",
    "would you mind",
    "lets",
    "let us",
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "hey",
    "yo",
    "ok",
    "okay",
    "also",
    "now",
    "just",
    "um",
    "uh",
    "so",
    "and",
    "then",
    "kindly",
    "quickly",
    "i want you to",
    "i need you to",
    "try to",
    "can someone",
    "could someone",
    "can somebody",
    "can anyone",
    "someone",
    "somebody",
];
const POLITE_LAST: [&str; 14] =
    ["please", "thanks", "thank you", "now", "ok", "okay", "mate", "dude", "bro", "quickly", "asap", "real quick", "right now", "quick"];

fn without_politeness(mut words: &[String]) -> &[String] {
    loop {
        if let Some(rest) = POLITE_FIRST.iter().find_map(|p| after(words, p)) {
            words = rest;
        } else if let Some(rest) = POLITE_LAST.iter().find_map(|p| before(words, p)) {
            words = rest;
        } else {
            return words;
        }
    }
}

/// The things said, one by one. "Flint and steel" is one thing.
fn clauses(words: &[String], ears: &Ears) -> Vec<Vec<String>> {
    let mut all = vec![Vec::new()];
    let mut i = 0;
    while i < words.len() {
        let word = words[i].as_str();
        let next = words.get(i + 1).map(String::as_str);
        let joined = words.get(i + 2).filter(|_| next == Some("and")).map(|last| format!("{word} and {last}"));
        if let Some(name) = joined.filter(|n| (ears.item)(&n.replace(' ', "_")).is_some()) {
            all.last_mut().expect("there is one").push(name.replace(' ', "_"));
            i += 3;
            continue;
        }
        if word == "go" && next == Some("and") {
            i += 2;
        } else if matches!(word, "," | "and") && is_size(&words[i + 1..]) {
            i += 1;
        } else if word == "after" && next == Some("that") {
            all.push(Vec::new());
            i += 2;
        } else if matches!(word, "," | "and" | "then" | "afterwards" | "plus") {
            all.push(Vec::new());
            i += 1;
        } else {
            all.last_mut().expect("there is one").push(word.into());
            i += 1;
        }
    }
    all.retain(|c| !c.is_empty());
    all
}

/// "5 wide", "12 blocks high": more about the thing before it.
fn is_size(words: &[String]) -> bool {
    let Some((Amount::Exactly(_), rest)) = amount_at(words) else { return false };
    let rest = after(rest, "blocks").or_else(|| after(rest, "block")).unwrap_or(rest);
    rest.first().is_some_and(|w| matches!(w.as_str(), "long" | "wide" | "high" | "tall" | "deep"))
}

// ---- Small talk and questions ----

fn small_talk(words: &[String]) -> Option<&'static str> {
    const TALK: [(&[&str], &str); 5] = [
        (&["hi", "hello", "hey", "yo", "sup", "hiya"], "Hi! Say help to hear what I can do."),
        (&["thanks", "thank you", "cheers", "thanks buddy", "thanks man", "thanks mate", "thanks bro", "thank you so much"], "You're welcome."),
        (&["good job", "good bot", "nice", "well done", "nice job", "good work", "great job", "awesome", "cool", "nice one"], "Thanks!"),
        (&["bye", "goodbye", "see you", "see ya", "good night", "goodnight"], "See you."),
        (&["you there", "are you there"], "Yes, I'm here."),
    ];
    TALK.iter().find(|t| is_any(words, t.0)).map(|t| t.1)
}

/// "tell me where you are"
const ASKING: [&str; 4] = ["tell me", "let me know", "say", "report"];

/// A question about what's in the chests at home: "what's in the chests", "how much iron do we have". The order for it.
fn stock_question(words: &[String], ears: &Ears) -> Option<Order> {
    const THERE: [&str; 17] = [
        "in the chest",
        "in the chests",
        "in your chest",
        "in your chests",
        "in our chest",
        "in our chests",
        "in my chest",
        "in my chests",
        "in all the chests",
        "in the storage",
        "in storage",
        "in our storage",
        "in stock",
        "at home",
        "in the house",
        "stored",
        "in the base",
    ];
    const ALL: [&str; 11] = [
        "what is",
        "what have we got",
        "what do we have",
        "what do you have",
        "what have you got",
        "what is there",
        "what there is",
        "what we have",
        "what",
        "show me what is",
        "list what is",
    ];
    const HOW_MUCH: [&str; 11] =
        ["how much", "how many", "do we have", "have we got", "is there", "are there", "do you have", "have you got", "got", "any", "is any"];
    const ENDS: [&str; 10] = ["do we have", "have we got", "do you have", "have you got", "is there", "are there", "we have", "is", "are", "left"];
    let words = ASKING.iter().find_map(|p| after(words, p)).unwrap_or(words);
    let there = THERE.iter().find_map(|p| before(words, p));
    let about = there.unwrap_or(words);
    if is_any(words, &["what have we got", "what do we have", "stock", "check the stock"]) || there.is_some() && is_any(about, &ALL) {
        return Some(order(&["stock"]));
    }
    let (start, mut thing) =
        HOW_MUCH.iter().find_map(|p| after(about, p).map(|rest| (*p, rest))).or_else(|| Some(("stock", after(about, "stock")?)))?;
    // What "you" have is in the bag, unless they say where.
    let mut is_ours = there.is_some() || start.contains("we") || start == "stock";
    while let Some((end, rest)) = ENDS.iter().find_map(|p| before(thing, p).map(|rest| (*p, rest))) {
        is_ours |= end.contains("we");
        thing = rest;
    }
    let thing = after(thing, "any").or_else(|| after(thing, "more")).unwrap_or(thing);
    item_of(starts_with_article(thing), ears).filter(|_| is_ours).map(|token| order(&["stock", token]))
}

/// "what do the villagers sell", "who sells bread": the order for it.
fn trade_question(words: &[String], ears: &Ears) -> Option<Order> {
    const ALL: [&str; 9] = [
        "what do the villagers sell",
        "what do the villagers buy",
        "what do the villagers have",
        "what do the villagers trade",
        "what can we buy",
        "what can you buy",
        "what can i buy",
        "what are the trades",
        "trades",
    ];
    const ABOUT: [&str; 6] = ["who sells", "who buys", "does anyone sell", "do the villagers sell", "does anyone buy", "trades"];
    let words = ASKING.iter().find_map(|p| after(words, p)).unwrap_or(words);
    if is_any(words, &ALL) {
        return Some(order(&["trades"]));
    }
    let thing = ABOUT.iter().find_map(|p| after(words, p)).map(starts_with_article)?;
    let thing = after(thing, "any").unwrap_or(thing);
    enchantment_named(&thing.join(" ")).or_else(|| item_of(thing, ears)).map(|token| order(&["trades", token]))
}

fn question(words: &[String]) -> Option<Question> {
    use Question::{Bag, Doing, Help, How, Places, Where, Why};
    let words = ASKING.iter().find_map(|p| after(words, p)).unwrap_or(words);
    // Anything that starts so. What we carry answers the last three.
    if after(words, "why").is_some() {
        return Some(Why);
    }
    const CARRIED: [&str; 7] = ["do you have", "have you got", "got any", "what do you have", "what have you got", "how much", "how many"];
    if CARRIED.iter().any(|p| after(words, p).is_some()) || after(words, "got").is_some_and(|r| r.len() == 1) {
        return Some(Bag);
    }
    const ASKED: [(Question, &[&str]); 7] = [
        (
            Doing,
            &[
                "what are you doing",
                "what you doing",
                "what are you up to",
                "what is up",
                "what is happening",
                "are you busy",
                "you busy",
                "busy",
                "what are you working on",
                "what is your task",
                "what are you doing right now",
                "doing",
                "what are you up too",
                "what you are doing",
                "what you are up to",
            ],
        ),
        (
            How,
            &[
                "how are you",
                "how are you doing",
                "how is it going",
                "how you doing",
                "are you ok",
                "are you okay",
                "are you good",
                "you good",
                "you ok",
                "you okay",
                "status",
                "health",
                "how is your health",
                "what is your health",
                "you alive",
                "are you alive",
                "how you are",
                "how you are doing",
                "your status",
                "your health",
            ],
        ),
        (
            Bag,
            &[
                "what do you have",
                "what have you got",
                "what is in your bag",
                "what is in your inventory",
                "what are you carrying",
                "what are you holding",
                "show me your bag",
                "inventory",
                "bag",
                "what you have",
                "what you got",
                "what you are carrying",
                "what you are holding",
            ],
        ),
        (Why, &["what happened", "what is wrong", "what went wrong", "what did you do", "did you die", "are you stuck"]),
        (
            Where,
            &[
                "where are you",
                "where is you",
                "where you",
                "where you at",
                "where are you at",
                "where did you go",
                "where have you been",
                "your coords",
                "coords",
                "coordinates",
                "position",
                "location",
                "pos",
                "where you are",
                "your position",
                "your location",
                "your coordinates",
            ],
        ),
        (
            Places,
            &[
                "places",
                "what places do you know",
                "which places do you know",
                "what places do you remember",
                "which places do you remember",
                "what places are there",
                "what places have you got",
                "where do you know",
                "list places",
                "list the places",
            ],
        ),
        (
            Help,
            &[
                "help",
                "what can you do",
                "what can you do for me",
                "commands",
                "what can you help with",
                "how do i use you",
                "what do you do",
                "who are you",
            ],
        ),
    ];
    ASKED.iter().find(|a| is_any(words, a.1)).map(|a| a.0)
}

// ---- What to do ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verb {
    Stop,
    Come,
    Goto,
    Home,
    SetHome,
    Remember,
    /// "this is the village".
    Here,
    Forget,
    Lead,
    Follow,
    Guard,
    /// Get something, and hand it over if asked for.
    Get {
        hand_over: bool,
    },
    GiveOwn,
    Take,
    Mine,
    Surface,
    Farm,
    Fish,
    Sleep,
    Gear,
    Deposit,
    Harvest,
    Plant,
    Pen,
    ForgetPen,
    Breed,
    Tame,
    PetsStay,
    PetsFollow,
    Duel,
    Hunt,
    Hungry,
    /// Food of any kind, for the bot to keep.
    Food,
    Plan,
    Teleport,
    Build,
    Trade,
    Buy,
    Sell,
    LookAtVillagers,
    Enchant,
    Repair,
    Brew,
    Attack,
    Shear,
    Light,
    /// On a boat, a horse or a minecart.
    Ride,
    GetOff,
    /// Put away what it doesn't need, in the chests at home.
    Store,
    Settle,
    /// Look in the chests at home again.
    LookInChests,
    /// Against the raiders of a village.
    Raid,
    StartRaid,
    SummonWither,
}

const GET: Verb = Verb::Get { hand_over: false };
const BRING: Verb = Verb::Get { hand_over: true };

/// How each thing is asked for. The longest phrase that fits counts.
const VERBS: [(Verb, &str); 55] = [
    (
        Verb::Stop,
        "stop|halt|wait|stay|freeze|cancel|never mind|nevermind|abort|quit|enough|that is enough|do not follow me|leave me alone|do not move|hold on|hold it",
    ),
    (
        Verb::Come,
        "come|come here|come to me|come over|come over here|get over here|over here|come back|walk to me|here|meet me|meet|come and find me|come find me|come get me|come and get me",
    ),
    (Verb::Goto, "go|go to|goto|walk to|head to|travel to|run to|get to|meet me at"),
    (
        Verb::Lead,
        "lead me|guide me|lead me to|take me to|guide me to|bring me to|walk me to|take us to|lead us to|guide us to|show me the way|show me the way to|show us the way to|lead the way|lead the way to|lead me home|take me home|guide me home|walk me home|lead us home|take us home",
    ),
    (
        Verb::Remember,
        "remember this place as|remember this spot as|remember this as|remember here as|remember it as|call this place|call this spot|call this|name this place|name this spot|save this place as|save this spot as|save this as|mark this place as|mark this spot as|mark this as",
    ),
    (Verb::Here, "this is|here is"),
    (Verb::Forget, "forget|forget about|forget the place|forget the spot|remove the place|delete the place"),
    (Verb::Home, "go home|go back home|come home|return home|head home|go back to base|go back to the house|come back home|walk home|run home"),
    (
        Verb::SetHome,
        "this is home|set home|set this as home|set this chest as home|this chest is home|remember this chest|home is here|this is the house|this is our house|this is my house|this is your home|remember this place|use this chest",
    ),
    (Verb::Follow, "follow|come with me|walk with me|stick with me|come along|tag along|stay with me|come with|walk with|stick with|stay with"),
    (Verb::Guard, "guard|protect|defend|look after me|look after us|look after|watch my back|keep me safe|cover me|help me|help us|come help me|i am being attacked|i am under attack"),
    (GET, "pick up|get|grab|fetch|collect|gather|find|make|craft|getting|smelt|cook"),
    (
        BRING,
        "get me|get us|grab me|fetch me|find me|make me|craft me|bring me|bring us|bring|give me|give us|give|i need|i want|i would like|need|want|can i have|could i have|can i get|could i get|may i have|pass me|hand me|i could use|let me have|getting me|bringing me|catch me|i want to have|i would like to have|want to have|i would love|i would love to have|i could do with|could do with|we are out of|i am out of|we need|we want|we could use|make us|craft us|fetch us|find us|grab us",
    ),
    (
        Verb::GiveOwn,
        "give me everything|give me everything you have|give me all you have|bring me your|bring me all your|give me your|give me all your|give me all of your|give me all|drop|drop your|drop all your|throw me|toss me|hand over",
    ),
    (Verb::Take, "take"),
    (Verb::Mine, "mine|dig|dig for|dig down to|dig down for|mine down to|chop|chop down|cut|cut down"),
    (
        Verb::Surface,
        "surface|come up|go up|get to the surface|go to the surface|dig up|dig out|get out of the cave|come up to the surface|dig your way up|go up to the surface",
    ),
    (Verb::Farm, "farm|keep getting|keep collecting|keep mining|keep gathering|keep farming|keep chopping"),
    (Verb::Fish, "fish|go fishing|do some fishing|go fish|fishing|catch|start fishing"),
    (Verb::Sleep, "sleep|go to sleep|go to bed|bedtime|bed time|take a nap|get some rest|get some sleep|nap|get in bed"),
    (Verb::Gear, "gear|gear up|suit up|armor up|get geared|get geared up|make gear|make armor|get armor|make yourself|make a set of|make a full set of|get a full set of"),
    (
        Verb::Deposit,
        "deposit|empty your bag|empty your inventory|store your stuff|store your things|store your items|put your stuff in|put your things in|put everything in|put it all in|put it all away|put them in|put it in|put it away|put your stuff away|dump your stuff|unload|store it",
    ),
    (Verb::Harvest, "harvest|pick the crops|collect the crops"),
    (Verb::Plant, "plant|sow|grow"),
    (
        Verb::Pen,
        "this is the pen|this is our pen|this is my pen|this is your pen|this is a pen|remember this pen|use this pen|look after this pen|look after these animals|look after the animals here",
    ),
    (
        Verb::ForgetPen,
        "forget the pen|forget this pen|forget our pen|forget about the pen|leave this pen alone|leave the pen alone|leave these animals alone",
    ),
    (Verb::Breed, "breed|go breed|start breeding|mate"),
    (Verb::Tame, "tame|tame me|tame us|go tame|find and tame|go and tame"),
    (
        Verb::PetsStay,
        "pets stay|pets sit|tell your pets to stay|tell your pets to sit|make your pets stay|make your pets sit|leave your pets here|keep your pets here",
    ),
    (
        Verb::PetsFollow,
        "pets follow|pets come|tell your pets to follow|tell your pets to come|make your pets follow|bring your pets|take your pets|take your pets along|bring your pets along",
    ),
    (Verb::Duel, "fight me|i want to fight|duel|duel me|spar|spar with me|practice fight|1v1|1v1 me|pvp|pvp me|fight"),
    (Verb::Hunt, "kill|hunt|slay"),
    (Verb::Hungry, "feed me|get me something to eat|bring me something to eat|i need something to eat|i am hungry|i am starving|hungry"),
    (
        Verb::Food,
        "stock up on food|look for food|look for some food|find and gather food|gather up food|find something to eat|get something to eat|look for something to eat",
    ),
    (
        Verb::Plan,
        "how do i get|how do you get|how do you make|how do i make|how would you get|how to get|how to make|what do you need for|what would it take to get|plan",
    ),
    (Verb::Teleport, "teleport|tp"),
    (Verb::Build, "build|build me"),
    (Verb::Trade, "trade"),
    (Verb::Buy, "buy|go buy|go and buy|buy me|buy us|go buy me"),
    (Verb::Sell, "sell|go sell|go and sell"),
    (
        Verb::LookAtVillagers,
        "look at the villagers|check the villagers|check the trades|look at the trades|trade with the villagers|trade with villagers|visit the villagers|villagers",
    ),
    (Verb::Enchant, "enchant"),
    (Verb::Repair, "repair|go repair|go and repair|fix|fix up|patch up|mend"),
    (Verb::Brew, "brew|brew up|brew me|brew us"),
    (Verb::Attack, "attack"),
    (Verb::Shear, "shear"),
    (
        Verb::Light,
        "light|light up|lighten up|put torches|put up torches|put down torches|put some torches|place torches|place some torches|put torches down",
    ),
    (
        Verb::Ride,
        "ride|go for a ride|get in the|get into the|get on the|get in a|get on a|get in my|get on my|get in your|get on your|hop in|hop on|jump in|jump on|sit in|sit on|take the boat|take a boat|take your boat|take my boat|take the horse|take a horse|take your horse|take my horse|take the minecart|take a minecart|go by boat|go by horse|go by minecart|sail",
    ),
    (
        Verb::GetOff,
        "get off|get out|get out of the boat|get out of the minecart|get out of the cart|get off the horse|get off the boat|get down from the horse|hop off|hop out|dismount|leave the boat",
    ),
    (
        Verb::Store,
        "store|put your loot away|put away your loot|put the loot away|put away the loot|store your loot|store the loot|stash your loot|stash your stuff|stash|put things away|put your stuff in the chests|put your things in the chests|put everything in the chests|put it in the chests|put them in the chests|put it all in the chests|put your loot in the chests|put your loot in the chest",
    ),
    (Verb::Settle, "settle|settle down|settle in|find a home|make a home|start a home|share a home|move in together|find yourselves a home|make yourselves a home"),
    (
        Verb::LookInChests,
        "check the chests|check the chest|check our chests|check my chests|check your chests|check all the chests|look in the chests|look in the chest|look in all the chests|look through the chests|chests|count the chests|check the storage",
    ),
    (
        Verb::Raid,
        "raid|fight the raid|fight off the raid|fight the raiders|fight off the raiders|kill the raiders|stop the raid|stop the raiders|beat the raid|defend the village|protect the village|save the village|help the village|defend the villagers|protect the villagers|save the villagers|defend against the raid",
    ),
    (Verb::StartRaid, "start a raid|start the raid|start raid|raid start|begin a raid|begin the raid|bring on a raid|set off a raid"),
    (Verb::SummonWither, "summon the wither|summon a wither|summon wither|spawn the wither|spawn a wither|make a wither|make the wither|build a wither|build the wither"),
];

fn verb_of(words: &[String]) -> Option<(Verb, &str, &[String])> {
    let all = VERBS.iter().flat_map(|(verb, phrases)| phrases.split('|').map(move |p| (*verb, p)));
    let fits = all.filter_map(|(verb, phrase)| after(words, phrase).map(|rest| (verb, phrase, rest)));
    fits.max_by_key(|f| words.len() - f.2.len())
}

/// How many are asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Amount {
    /// Nothing was said, or "some".
    Usual,
    Exactly(i32),
    All,
}

/// How many something is, if the words start with an amount, and the words after it.
fn amount_at(words: &[String]) -> Option<(Amount, &[String])> {
    use Amount::{All, Exactly, Usual};
    // "like 10", "about a stack"
    if let [first, rest @ ..] = words
        && matches!(first.as_str(), "like" | "about" | "around" | "maybe" | "roughly")
    {
        return amount_at(rest);
    }
    const PHRASES: [(&str, Amount); 35] = [
        ("a few stacks of", Exactly(256)),
        ("a couple of stacks of", Exactly(128)),
        ("a couple of", Exactly(2)),
        ("a couple", Exactly(2)),
        ("couple of", Exactly(2)),
        ("a few", Exactly(4)),
        ("few", Exactly(4)),
        ("a bit of", Usual),
        ("a bunch of", Exactly(64)),
        ("lots of", Exactly(64)),
        ("a lot of", Exactly(64)),
        ("loads of", Exactly(64)),
        ("plenty of", Exactly(64)),
        ("half a dozen", Exactly(6)),
        ("a dozen", Exactly(12)),
        ("dozen", Exactly(12)),
        ("half a stack of", Exactly(32)),
        ("half a stack", Exactly(32)),
        ("a full stack of", Exactly(64)),
        ("a stack of", Exactly(64)),
        ("a stack", Exactly(64)),
        ("stack of", Exactly(64)),
        ("some of the", Usual),
        ("some of your", Usual),
        ("some more", Usual),
        ("some", Usual),
        ("any", Usual),
        ("more", Usual),
        ("all of the", All),
        ("all of your", All),
        ("all the", All),
        ("all your", All),
        ("all", All),
        ("another", Exactly(1)),
        ("a single", Exactly(1)),
    ];
    if let Some((amount, rest)) = PHRASES.iter().find_map(|(p, a)| after(words, p).map(|rest| (*a, rest))) {
        return Some((amount, rest));
    }
    const NUMBERS: [&str; 13] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    let (first, rest) = words.split_first()?;
    let number = match first.as_str() {
        "a" | "an" => Some(1),
        "twenty" => Some(20),
        word => NUMBERS.iter().position(|n| *n == word).map(|n| n as i32).or_else(|| {
            let digits = word.strip_prefix('x').unwrap_or(word);
            let digits = digits.strip_suffix('x').unwrap_or(digits);
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().unwrap_or(MOST))
        }),
    }?;
    // "two stacks of dirt"
    let (stacks, rest) = match after(rest, "stacks of").or_else(|| after(rest, "stacks")).or_else(|| after(rest, "stack of")) {
        Some(rest) => (64, rest),
        None => (1, rest),
    };
    let total = number.saturating_mul(stacks).min(MOST);
    Some((if total > 0 { Exactly(total) } else { Usual }, rest))
}

/// How many to bring when nobody said.
fn usual(token: &str) -> i32 {
    const SINGLE: [&str; 18] = [
        "_pickaxe",
        "_axe",
        "_sword",
        "_shovel",
        "_hoe",
        "_helmet",
        "_chestplate",
        "_leggings",
        "_boots",
        "bed",
        "chest",
        "furnace",
        "smoker",
        "crafting_table",
        "boat",
        "door",
        "shield",
        "bow",
    ];
    match token {
        t if SINGLE.iter().any(|s| t.ends_with(s)) || t.ends_with("bucket") || t == "fishing_rod" => 1,
        "diamond" | "emerald" => 3,
        "apple" => 4,
        "cod" => 5,
        "rock" | "cobblestone" | "dirt" | "sand" | "gravel" => 32,
        "log" | "planks" | "torch" | "glass" | "coal" | "fuel" => 16,
        t if t.ends_with("_log") || t.ends_with("_planks") => 16,
        _ => 8,
    }
}

/// What a thing takes to make, for "enough wood for a chest": planks, ingots and stone.
const TAKES: [(&str, i32, i32, i32); 13] = [
    ("chest", 8, 8, 8),
    ("boat", 5, 5, 5),
    ("door", 6, 6, 6),
    ("crafting table", 4, 4, 4),
    ("table", 4, 4, 4),
    ("bed", 3, 3, 3),
    ("furnace", 8, 8, 8),
    ("pickaxe", 3, 3, 3),
    ("sword", 2, 2, 2),
    ("axe", 3, 3, 3),
    ("bucket", 3, 3, 3),
    ("armor", 24, 24, 24),
    ("house", 64, 64, 64),
];

fn starts_with_article(words: &[String]) -> &[String] {
    match words.first().map(String::as_str) {
        Some("a" | "an" | "the" | "my" | "your" | "our" | "new") => starts_with_article(&words[1..]),
        _ => words,
    }
}

/// A player named at the start of the words, and what's after the name.
fn player_at<'a>(words: &'a [String], ears: &Ears) -> Option<(String, &'a [String])> {
    ears.players.iter().find_map(|p| after(words, &p.to_lowercase()).map(|rest| (p.clone(), rest)))
}

/// A player, if the words are just a name.
fn player_named(words: &[String], ears: &Ears) -> Option<String> {
    let text = words.join(" ");
    let exact = ears.players.iter().find(|p| p.to_lowercase() == text);
    let close = || ears.players.iter().find(|p| text.len() >= 3 && p.to_lowercase().starts_with(&text));
    exact.or_else(close).cloned()
}

/// The item that the words name.
fn item_of(words: &[String], ears: &Ears) -> Option<Token> {
    let words = starts_with_article(words);
    let mut text = words.join(" ");
    text = match text.as_str() {
        "stone" => "rock".into(),
        "wood planks" | "wooden planks" => "planks".into(),
        "cobble stone" => "cobblestone".into(),
        "work bench" | "crafting bench" => "crafting table".into(),
        "fish" => "cod".into(),
        "rod" => "fishing rod".into(),
        "bucket of water" => "water bucket".into(),
        "bucket of milk" => "milk bucket".into(),
        "bucket of lava" => "lava bucket".into(),
        "pick" | "picks" => "pickaxe".into(),
        _ => text,
    };
    if let [.., kind, last] = words {
        // "oak wood" means the logs, not the block with bark all round.
        if last == "wood" && kind != "of" {
            text = format!("{kind} log");
        } else if last == "pick" || last == "picks" {
            text = format!("{kind} pickaxe");
        }
    }
    (!text.is_empty()).then(|| (ears.item)(&text)).flatten()
}

/// What comes out of the furnace.
fn cooked(raw: Token) -> Token {
    match raw {
        "beef" => "cooked_beef",
        "porkchop" => "cooked_porkchop",
        "chicken" => "cooked_chicken",
        "mutton" => "cooked_mutton",
        "rabbit" => "cooked_rabbit",
        "cod" => "cooked_cod",
        "salmon" => "cooked_salmon",
        "potato" => "baked_potato",
        other => other,
    }
}

fn crop_of(words: &[String]) -> Option<&'static str> {
    Some(match starts_with_article(words).join(" ").as_str() {
        "wheat" | "seeds" | "wheat seeds" => "wheat",
        "carrot" | "carrots" => "carrot",
        "potato" | "potatoes" => "potato",
        "beetroot" | "beetroots" | "beetroot seeds" => "beetroot",
        _ => return None,
    })
}

/// Where someone wants us.
enum Place {
    Me,
    Home,
    There,
    Surface,
    Bed,
    Coordinates(Vec<String>),
    Player(String),
    Named(String),
}

/// The last word of what's plainly a place.
const PLACE_WORDS: &str = "village farm base mine house castle camp port harbor town city shop spawn portal field cave tower bridge library \
    barn stable garden forest lake river hill mountain beach island temple outpost school church market arena spot quarry station dock";

fn unknown_place(words: &[String]) -> String {
    match tidy_name(&words.join(" ")) {
        Ok(name) => {
            format!("I don't know where \"{name}\" is. Stand there and say \"remember this place as {name}\", or give me coordinates.")
        }
        Err(_) => "I don't know where that is. Give me coordinates, or say \"come here\".".into(),
    }
}

fn place_of(mut words: &[String], ears: &Ears) -> Option<Place> {
    while let Some("at" | "to" | "by") = words.first().map(String::as_str) {
        words = &words[1..];
    }
    const HOMES: [&str; 12] =
        ["home", "house", "the house", "my house", "our house", "your house", "base", "the base", "my base", "our base", "back home", "the home"];
    if words.is_empty() {
        return None;
    }
    // "x 40 z -20"
    let numbers: Vec<String> = words.iter().filter(|w| !matches!(w.as_str(), "x" | "y" | "z")).cloned().collect();
    if is_any(words, &HOMES) {
        Some(Place::Home)
    } else if is_any(words, &["here", "me", "over here", "where i am", "my place"]) {
        Some(Place::Me)
    } else if is_any(words, &["there", "over there", "that place", "it"]) {
        Some(Place::There)
    } else if is_any(words, &["surface", "the surface", "the top"]) {
        Some(Place::Surface)
    } else if is_any(words, &["bed", "sleep", "your bed"]) {
        Some(Place::Bed)
    } else if (2..=3).contains(&numbers.len()) && numbers.iter().all(|w| is_number(w)) {
        Some(Place::Coordinates(numbers))
    } else {
        // A player by their whole name, then a place, then the start of a player's name.
        let text = words.join(" ");
        let exact = ears.players.iter().find(|p| p.to_lowercase() == text).cloned().map(Place::Player);
        let named = || tidy_name(&text).ok().filter(|name| ears.places.contains(name)).map(Place::Named);
        exact.or_else(named).or_else(|| player_named(words, ears).map(Place::Player))
    }
}

// ---- Putting it together ----

fn order(words: &[&str]) -> Order {
    words.iter().map(|w| w.to_string()).collect()
}

/// "me a house": "house"
fn without_article(words: &[String]) -> &[String] {
    let small = |w: &String| matches!(w.as_str(), "me" | "us" | "yourself" | "a" | "an" | "the" | "my" | "our" | "your" | "some");
    &words[words.iter().take_while(|w| small(w)).count()..]
}

/// "to the nether", "back to the overworld", "through the portal": the order that goes there.
fn other_side(words: &[String]) -> Option<&'static [&'static str]> {
    let is_small = |w: &&String| matches!(w.as_str(), "to" | "into" | "in" | "back" | "the" | "a" | "again" | "from" | "please");
    let left: Vec<&str> = words.iter().filter(|w| !is_small(w)).map(String::as_str).collect();
    let is_leaving = words.iter().any(|w| w == "from");
    match left[..] {
        ["nether"] if is_leaving => Some(&["overworld"]),
        ["nether"] => Some(&["nether"]),
        ["overworld"] | ["normal", "world"] if !is_leaving => Some(&["overworld"]),
        ["through", "portal"] | ["through", "nether", "portal"] => Some(&["portal", "go"]),
        _ => None,
    }
}

/// "the ender dragon with me"
fn boss_in(words: &[String]) -> Option<&'static str> {
    let is_small = |w: &str| matches!(w, "the" | "a" | "that" | "this" | "ender" | "boss" | "with" | "for" | "me" | "us" | "now");
    let left: Vec<&str> = words.iter().map(String::as_str).filter(|w| !is_small(w)).collect();
    match left[..] {
        ["wither"] => Some("wither"),
        ["dragon" | "enderdragon"] => Some("dragon"),
        _ => None,
    }
}

/// "me a nether portal here"
fn is_a_portal(words: &[String]) -> bool {
    let left: Vec<&String> = without_article(words).iter().filter(|w| !matches!(w.as_str(), "here" | "nether" | "for" | "me" | "us")).collect();
    left.len() == 1 && left[0] == "portal"
}

/// "a tower 10 high and 5 wide out of oak": the order for a simple shape. None: there's more to it, or no shape.
fn shape_in(words: &[String]) -> Option<Order> {
    // What comes after each of the two sizes, and the sizes if nobody says any.
    type Sizes = (&'static str, [&'static str; 2], &'static [i32]);
    const SHAPES: [(&str, Sizes); 7] = [
        ("wall", ("wall", ["long wide", "high tall"], &[10, 3])),
        ("floor|platform", ("floor", ["wide", "long deep"], &[5, 5])),
        ("tower", ("tower", ["wide", "high tall"], &[5, 8])),
        ("bridge", ("bridge", ["long", "wide"], &[10])),
        ("stairs|staircase", ("stairs", ["high tall long steps", "wide"], &[5])),
        ("house|hut|cabin|shelter", ("house", ["", ""], &[])),
        ("base|home", ("base", ["", ""], &[])),
    ];
    let (words, place) = match words {
        [rest @ .., at, x, y, z] if at == "at" && [x, y, z].iter().all(|n| is_number(n)) => (rest, vec![at.clone(), x.clone(), y.clone(), z.clone()]),
        _ => (words, Vec::new()),
    };
    // "10x3"
    let words: Vec<&str> = words
        .iter()
        .flat_map(|w| w.split_once('x').filter(|(a, b)| is_number(a) && is_number(b)).map_or(vec![w.as_str()], |(a, b)| vec![a, b]))
        .collect();
    let mut shape = None;
    let mut sizes: Vec<(i32, &str)> = Vec::new();
    let mut material = Vec::new();
    for word in words {
        let found = SHAPES.iter().find(|s| s.0.split('|').any(|name| name == word)).map(|s| s.1);
        let is_size = || SHAPES.iter().any(|s| s.1.1.iter().any(|names| names.split(' ').any(|n| n == word)));
        match word {
            _ if found.is_some() && shape.is_none() => shape = found,
            "me" | "us" | "yourself" | "a" | "an" | "the" | "my" | "our" | "your" | "some" | "here" | "there" | "over" | "of" | "out" | "from"
            | "made" | "with" | "using" | "and" | "by" | "x" | "that" | "is" | "block" | "blocks" | "simple" | "starter" => {}
            _ if let Some((Amount::Exactly(n), [])) = amount_at(&[word.to_owned()]) => sizes.push((n, "")),
            _ if is_size() && !sizes.is_empty() => {
                sizes.last_mut()?.1 = word;
            }
            _ => material.push(word),
        }
    }
    let (name, names, usual) = shape?;
    let made_of = match material.join("_").as_str() {
        "" => None,
        "wooden" => Some("wood".to_owned()),
        // Smooth stone would have to be smelted. Whoever wants that writes the command.
        "stone" => Some("cobblestone".to_owned()),
        other if shapes::block_of(Some(other), "oak").is_ok() => Some(other.to_owned()),
        _ => return None,
    };
    let mut order = order(&[name]);
    let mut slots = [None; 2];
    for (n, called) in sizes {
        let slot = match names.iter().position(|names| names.split(' ').any(|n| n == called)) {
            Some(slot) if !called.is_empty() => slot,
            _ => slots.iter().position(Option::is_none)?,
        };
        slots[slot] = Some(n);
    }
    let first = slots[0].or(usual.first().copied());
    let sizes = [first, slots[1].or(usual.get(1).copied())];
    order.insert(0, "build".into());
    order.extend(sizes.iter().flatten().map(ToString::to_string));
    order.extend(made_of);
    order.extend(place);
    Some(order)
}

enum Trouble {
    Ask { question: &'static str, template: String, slot: Slot, default: Option<&'static str> },
    Cannot(String),
}

fn ask<T>(question: &'static str, template: impl Into<String>, slot: Slot, default: Option<&'static str>) -> Result<T, Trouble> {
    Err(Trouble::Ask { question, template: template.into(), slot, default })
}

fn cannot<T>(why: impl Into<String>) -> Result<T, Trouble> {
    Err(Trouble::Cannot(why.into()))
}

/// The orders as they build up.
#[derive(Default)]
struct Plan {
    orders: Vec<Order>,
    /// Hand-overs that wait for their turn.
    owed: Vec<Order>,
    /// What we're to get without handing it over, by where it is in the orders.
    got: Vec<(usize, Token, i32)>,
    /// The verb of the last thing, for "and stone".
    verb: Option<Verb>,
}

impl Plan {
    /// Adds an order. What we've fetched is handed over first, unless we're to meet them at home.
    fn push(&mut self, order: Order) {
        let is_meeting = order == ["goto", "@home"];
        if !is_meeting {
            self.orders.append(&mut self.owed);
        }
        self.orders.push(order);
    }

    fn hand_over(&mut self, token: &str, count: i32, to: &str) {
        self.orders.push(order(&["fetch", token, &count.to_string()]));
        self.owed.push(order(&["give", token, &count.to_string(), to]));
    }

    /// "... and give it to me": what we were only to get is to be handed over after all.
    fn owe_what_we_got(&mut self, to: &str) -> bool {
        // What we were to hand to one now goes to the other.
        let had_owed = !self.owed.is_empty();
        for give in &mut self.owed {
            if let Some(last) = give.last_mut() {
                to.clone_into(last);
            }
        }
        let got = std::mem::take(&mut self.got);
        for &(at, token, count) in &got {
            self.orders[at] = order(&["fetch", token, &count.to_string()]);
            self.owed.push(order(&["give", token, &count.to_string(), to]));
        }
        had_owed || !got.is_empty()
    }

    fn finish(mut self) -> Vec<Order> {
        self.orders.append(&mut self.owed);
        self.orders.dedup();
        self.orders
    }

    /// `nicely`: it came with a "please" or the like, so a thing by itself is asking for it.
    fn add(&mut self, clause: &[String], nicely: bool, ears: &Ears) -> Result<(), Trouble> {
        let mut found = verb_of(clause);
        // "go mine some iron"
        if let Some((Verb::Goto, "go", rest)) = found
            && let Some(next) = verb_of(rest).filter(|n| !matches!(n.0, Verb::Come | Verb::Goto))
        {
            found = Some(next);
        }
        // "help me kill the wither"
        if let Some((Verb::Guard, phrase, rest)) = found
            && phrase.starts_with("help ")
            && let Some(next) = verb_of(rest)
            && (next.0 == Verb::Raid || matches!(next.0, Verb::Duel | Verb::Hunt) && boss_in(next.2).is_some())
        {
            found = Some(next);
        }
        // "light blue wool please"
        if found.is_some_and(|f| f.0 == Verb::Light) && clause.len() > 1 && item_of(clause, ears).is_some() {
            found = None;
        }
        let (verb, phrase, rest) = match found {
            Some(found) => found,
            // "get wood and stone", "8 torches, 4 bread"
            None => {
                let is_thing = item_of(amount_at(clause).map_or(clause, |a| a.1), ears).is_some();
                match self.verb {
                    Some(verb @ (Verb::Get { .. } | Verb::Mine)) if is_thing => (verb, "", clause),
                    // "wood please", "more wood"
                    None if is_thing && (nicely || clause.first().is_some_and(|w| w == "more" || w == "some")) => (BRING, "", clause),
                    _ => return cannot(NO_IDEA),
                }
            }
        };
        self.verb = Some(verb);
        let rest = rest.iter().position(|w| w == "until" || w == "till").map_or(rest, |at| &rest[..at]);
        match verb {
            Verb::Stop => self.push(order(&["stop"])),
            Verb::SetHome => self.push(order(&["home"])),
            Verb::Remember => self.note("add", rest, "Say what to call it, such as \"remember this place as the village\".")?,
            Verb::Here => self.here_is(rest)?,
            Verb::Forget if is_any(rest, &["it", "that", "about it"]) => self.push(order(&["stop"])),
            Verb::Forget => self.note("forget", rest, "Forget what? Say \"forget the village\".")?,
            Verb::Lead => self.lead(phrase, rest, ears)?,
            Verb::Food => self.push(order(&["food"])),
            Verb::Harvest => self.push(order(&["harvest"])),
            Verb::Deposit => self.push(order(&["deposit"])),
            Verb::Store => self.push(order(&["store"])),
            Verb::Settle => self.push(order(&["settle"])),
            Verb::LookInChests => self.push(order(&["chests"])),
            Verb::Sleep => self.push(order(&["sleep"])),
            Verb::Surface => self.push(order(&["surface"])),
            Verb::Home => match rest {
                // "go home by horse"
                [how, vehicle] if matches!(how.as_str(), "by" | "on" | "in") && vehicle_named(vehicle).is_some() => {
                    self.ride("ride", &[vehicle.clone(), "to".into(), "home".into()], ears)?;
                }
                _ => self.push(order(&["goto", "@home"])),
            },
            Verb::Come | Verb::Goto => self.go(verb, phrase, rest, ears)?,
            Verb::Follow => self.stay_with("follow", "Follow who?", rest, ears)?,
            // "help me fight this creeper": whatever it is, it's us who need the help.
            Verb::Guard if phrase.starts_with("help ") => self.push(order(&["guard", "@me"])),
            Verb::Guard => self.guard(rest, ears)?,
            Verb::Get { .. } if phrase.starts_with("make") && is_a_portal(rest) => self.push(order(&["portal"])),
            // "make me a healing potion"
            Verb::Get { .. } if phrase.starts_with("make") && super::brew::is_potion(rest) => self.push([order(&["brew"]), rest.to_vec()].concat()),
            Verb::Get { hand_over } => match self.get(hand_over, phrase, rest, ears) {
                // "make me a house"
                Err(why) if phrase.starts_with("make") => self.push(shape_in(rest).ok_or(why)?),
                done => done?,
            },
            Verb::Build => self.build(rest, ears),
            Verb::Light => self.light(rest, ears)?,
            Verb::Ride => self.ride(phrase, rest, ears)?,
            Verb::GetOff => self.push(order(&["ride", "off"])),
            Verb::GiveOwn => self.give_own(rest, "@me", ears)?,
            Verb::Take => self.take(rest, ears)?,
            Verb::Mine => self.mine(rest, ears)?,
            Verb::Farm => self.farm(rest, ears)?,
            Verb::Fish => self.fish(rest)?,
            Verb::Gear => self.gear(phrase, rest, ears)?,
            Verb::Plant => self.plant(rest)?,
            Verb::Pen => self.push(order(&["pen"])),
            Verb::ForgetPen => self.push(order(&["pen", "forget"])),
            Verb::Breed => self.breed(rest)?,
            Verb::Tame => self.tame(rest)?,
            Verb::PetsStay => self.push(order(&["pets", "stay"])),
            Verb::PetsFollow => self.push(order(&["pets", "follow"])),
            Verb::Duel | Verb::Hunt | Verb::Attack if let Some(boss) = boss_in(rest) => self.push(order(&["boss", boss])),
            Verb::Duel => self.duel(rest, ears)?,
            Verb::Hunt => self.hunt(rest)?,
            Verb::Raid => self.push(order(&["raid"])),
            Verb::StartRaid => self.push(order(&["raid", "start"])),
            Verb::SummonWither => self.push(order(&["boss", "wither", "summon"])),
            Verb::Hungry => self.hand_over("cooked_meat", 8, "@me"),
            Verb::Plan => {
                let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
                let Some(token) = item_of(rest, ears) else { return cannot(NO_IDEA) };
                let count = if let Amount::Exactly(n) = amount { n } else { 1 };
                self.push(order(&["plan", token, &count.to_string()]));
            }
            Verb::Teleport => return cannot(NO_TELEPORT),
            Verb::Trade => return cannot(NO_TRADING),
            Verb::Buy | Verb::Sell => self.trade(verb == Verb::Sell, phrase, rest, ears)?,
            Verb::LookAtVillagers => self.push(order(&["villagers"])),
            Verb::Brew if without_article(rest).is_empty() => return cannot(BREW_WHAT),
            Verb::Brew => self.push([order(&["brew"]), rest.to_vec()].concat()),
            Verb::Enchant if without_article(rest).is_empty() => return cannot(ENCHANT_WHAT),
            Verb::Enchant => self.push([order(&["enchant"]), rest.to_vec()].concat()),
            Verb::Repair => self.push([order(&["repair"]), rest.to_vec()].concat()),
            Verb::Attack => return cannot(NO_ATTACKING),
            Verb::Shear => {
                let count = if let Some((Amount::Exactly(n), _)) = amount_at(rest) { n } else { usual("wool") };
                self.push(order(&["get", "wool", &count.to_string()]));
            }
        }
        Ok(())
    }

    fn go(&mut self, verb: Verb, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        // "meet me at home with some wood"
        let mut rest = rest;
        if let Some(at) = rest.iter().position(|w| w == "with") {
            self.get(true, "bring", &rest[at + 1..], ears)?;
            rest = &rest[..at];
        }
        if let Some(through) = other_side(rest) {
            self.push(order(through));
            return Ok(());
        }
        // "go to the village by boat"
        if let [to @ .., how, vehicle] = rest
            && matches!(how.as_str(), "by" | "on" | "in")
            && let Some(vehicle) = vehicle_named(vehicle)
        {
            let there = to.iter().skip_while(|w| *w == "to").cloned();
            let words: Vec<String> = [vehicle.name().to_owned(), "to".into()].into_iter().chain(there).collect();
            return self.ride("ride", &words, ears);
        }
        let place = place_of(rest, ears);
        let come = |who: &str| order(&["come", who]);
        let order = match place {
            Some(Place::Home) => order(&["goto", "@home"]),
            Some(Place::Me) => come("@me"),
            Some(Place::There) => return ask(WHERE_TO, "go to {}", Slot::Place, None),
            Some(Place::Surface) => order(&["surface"]),
            Some(Place::Bed) => order(&["sleep"]),
            Some(Place::Coordinates(at)) => std::iter::once("goto".into()).chain(at).collect(),
            Some(Place::Player(name)) => come(&name),
            Some(Place::Named(name)) => order(&["place", "go", &name]),
            None if verb == Verb::Come || phrase == "meet me at" && rest.is_empty() => come("@me"),
            None if rest.is_empty() => return ask(WHERE_TO, "go to {}", Slot::Place, None),
            None => return cannot(unknown_place(rest)),
        };
        self.push(order);
        Ok(())
    }

    /// "ride the horse to the village", "take the boat to 100 -200", "get in the boat"
    fn ride(&mut self, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const SMALL: [&str; 9] = ["in", "on", "with", "me", "us", "here", "there", "now", "that"];
        let at = rest.iter().position(|w| w == "to").unwrap_or(rest.len());
        let (what, place) = rest.split_at(at);
        let mut words = phrase.split(' ').chain(what.iter().map(String::as_str));
        let vehicle = words.find_map(vehicle_named).or_else(|| (phrase == "sail").then_some(Vehicle::Boat));
        let Some(vehicle) = vehicle else {
            return cannot("I can ride a boat, a horse or a minecart. Say something like \"ride the horse to the village\".");
        };
        // "ride the boat 100 -200"
        let after = what.iter().position(|w| vehicle_named(w).is_some()).map_or(what, |i| &what[i + 1..]);
        let place = if place.is_empty() { after } else { place };
        let place: &[String] = if place.iter().all(|w| SMALL.contains(&w.as_str())) { &[] } else { place };
        let mut ride = order(&["ride", vehicle.name()]);
        match place_of(place, ears) {
            Some(Place::Home) => ride.push("@home".into()),
            Some(Place::Me) => ride.push("@me".into()),
            Some(Place::Coordinates(at)) => ride.extend(at),
            Some(Place::Player(name) | Place::Named(name)) => ride.push(name),
            Some(Place::There) => return ask(WHERE_TO, format!("ride {} to {{}}", vehicle.name()), Slot::Place, None),
            None if place.is_empty() => {}
            _ => return cannot(unknown_place(place)),
        }
        self.push(ride);
        Ok(())
    }

    fn lead(&mut self, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        let place = if phrase.ends_with("home") { Some(Place::Home) } else { place_of(rest, ears) };
        let to = match place {
            Some(Place::Home) => "@home".to_owned(),
            Some(Place::Named(name)) => name,
            Some(Place::There) => return ask(WHERE_TO, "lead me to {}", Slot::Place, None),
            None if rest.is_empty() => return ask(WHERE_TO, "lead me to {}", Slot::Place, None),
            None => return cannot(unknown_place(rest)),
            Some(_) => return cannot("I can show you the way home or to a place I know, such as \"lead me to the village\"."),
        };
        self.push(order(&["lead", &to, "@me"]));
        Ok(())
    }

    /// Notes or forgets a place by the name in the words.
    fn note(&mut self, what: &str, words: &[String], without_a_name: &str) -> Result<(), Trouble> {
        if words.is_empty() {
            return cannot(without_a_name);
        }
        // A name that will not do goes on as it is, so that the order can say why.
        let said = words.join(" ");
        self.push(order(&["place", what, &tidy_name(&said).unwrap_or(said)]));
        Ok(())
    }

    /// "this is the village": only for what sounds like a place, since people say "this is ..." about all sorts.
    fn here_is(&mut self, rest: &[String]) -> Result<(), Trouble> {
        let name = tidy_name(&rest.join(" ")).unwrap_or_default();
        let words: Vec<&str> = name.split(' ').collect();
        let sounds_like_one = words.len() <= 3 && words.last().is_some_and(|last| PLACE_WORDS.split_whitespace().any(|p| p == *last));
        // "this is mine" says whose something is.
        if !sounds_like_one || rest == ["mine"] {
            return cannot(NO_IDEA);
        }
        self.push(order(&["place", "add", &name]));
        Ok(())
    }

    /// "guard me", "guard the house", "protect our base"
    fn guard(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const HERE: [&str; 9] =
            ["here", "this place", "this area", "this spot", "this base", "this house", "this", "the place", "the area"];
        if is_any(rest, &HERE) {
            self.push(order(&["guard", "here"]));
            return Ok(());
        }
        match place_of(rest, ears) {
            Some(Place::Home) => self.push(order(&["guard", "@home"])),
            Some(Place::Named(name)) => {
                self.push([order(&["guard", "place"]), name.split(' ').map(str::to_owned).collect()].concat());
            }
            Some(Place::Coordinates(at)) if at.len() == 3 => self.push([order(&["guard", "at"]), at].concat()),
            Some(Place::Coordinates(_)) => return cannot("Give me the height as well, such as \"guard 100 64 -200\"."),
            _ if matches!(rest.first().map(String::as_str), Some("the" | "a" | "our" | "my" | "this")) => {
                return cannot(unknown_place(without_article(rest)));
            }
            _ => self.stay_with("guard", "Guard who?", rest, ears)?,
        }
        Ok(())
    }

    fn stay_with(&mut self, what: &'static str, question: &'static str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        let who = match rest.first().map(String::as_str) {
            Some("the" | "a" | "our" | "my" | "this") => return cannot("I follow people, not places or things. Say \"follow me\"."),
            None | Some("me" | "us" | "here") => "@me".into(),
            Some("him" | "her" | "them" | "it") => return ask(question, format!("{what} {{}}"), Slot::Player, None),
            Some(word) => player_named(rest, ears).unwrap_or_else(|| word.into()),
        };
        self.push(order(&[what, &who]));
        Ok(())
    }

    fn get(&mut self, hand_over: bool, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        let mut rest = rest;
        let mut to = hand_over.then(|| "@me".to_owned());
        // "get some iron from the chest"
        const CHESTS: [&str; 6] = ["from the chest", "out of the chest", "from a chest", "from your chest", "from chest", "from the chests"];
        let in_chest = CHESTS.iter().find_map(|c| before(rest, c));
        rest = in_chest.unwrap_or(rest);
        // "bring Alex some bread", "get wood for me", "give it to Alex"
        if let Some((name, more)) = player_at(rest, ears) {
            (to, rest) = (Some(name), more);
        } else if phrase == "bring" || phrase == "give" {
            rest = after(rest, "me").or_else(|| after(rest, "us")).unwrap_or(rest);
        }
        const TO_ME: [&str; 7] = ["for me", "to me", "over here", "to here", "here", "for us", "to us"];
        if let Some(more) = TO_ME.iter().find_map(|p| before(rest, p)) {
            (to, rest) = (Some("@me".into()), more);
        }
        for player in ears.players {
            let name = player.to_lowercase();
            if let Some(more) = before(rest, &format!("to {name}")).or_else(|| before(rest, &format!("for {name}"))) {
                (to, rest) = (Some(player.clone()), more);
            }
        }
        rest = before(rest, "back").unwrap_or(rest);
        // "bring me wood to the house"
        const AT_HOME: [&str; 9] = ["at the house", "at home", "to the house", "to home", "at base", "to base", "to the base", "at the base", "home"];
        let at_home = AT_HOME.iter().find_map(|p| before(rest, p));
        rest = at_home.unwrap_or(rest);
        if let Some(name) = to.as_deref() {
            // "give me my things": what we picked up for them.
            const THEIRS: [&str; 7] = ["my stuff", "my things", "my items", "my loot", "my gear", "my drops", "my belongings"];
            if is_any(rest, &THEIRS) {
                self.push(order(&["return", name]));
                return Ok(());
            }
            // "give Alex your sword", "give me everything": what we have, rather than what we'd fetch.
            const ALL: [&str; 6] = ["everything", "everything you have", "all you have", "all", "all of it", "your stuff"];
            let is_ours = rest.iter().take(4).any(|w| w == "your");
            if is_ours || is_any(rest, &ALL) {
                return self.give_own(rest, name, ears);
            }
        }
        if is_any(rest, &["it", "them", "that", "it all", "them all", "those"]) {
            let to = to.unwrap_or_else(|| "@me".into());
            return if self.owe_what_we_got(&to) { Ok(()) } else { ask("Get what?", "get me {}", Slot::Item, None) };
        }

        // How to ask again, with the answer in the gap.
        let again = match to.as_deref() {
            None => "get {}".to_owned(),
            Some("@me") => "get me {}".to_owned(),
            Some(name) => format!("bring {name} {{}}"),
        };
        // "enough wood for a chest", "wool for a bed"
        let for_a_thing =
            rest.iter().position(|w| w == "for").filter(|&at| TAKES.iter().any(|t| starts_with_article(&rest[at + 1..]).join(" ").ends_with(t.0)));
        if let Some(more) = after(rest, "enough").or_else(|| for_a_thing.map(|_| rest)) {
            return self.enough_for(more, to.as_deref(), ears);
        }
        let (amount, mut rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let mut count = match amount {
            Amount::Exactly(n) => Some(n),
            _ => None,
        };
        if let [more @ .., last] = rest
            && !more.is_empty()
            && let Some((Amount::Exactly(n), [])) = amount_at(std::slice::from_ref(last))
        {
            (count, rest) = (Some(n), more);
        }
        let rest = starts_with_article(rest);
        let filled = |thing: &str| again.replace("{}", thing);
        let is_gear = rest.last().is_some_and(|w| w == "gear" || w == "armor");
        if is_gear && rest.iter().all(|w| ["full", "set", "of", "suit", "a", "iron", "diamond", "gear", "armor", "some"].contains(&w.as_str())) {
            let tier = if rest.iter().any(|w| w == "diamond") { "diamond" } else { "iron" };
            self.push(match to {
                Some(name) => order(&["give", "gear", "1", &name]),
                None => order(&["gear", tier]),
            });
            return Ok(());
        }
        match rest.join(" ").as_str() {
            "" | "something" | "anything" | "stuff" | "things" => return ask("Get what?", again, Slot::Item, None),
            "ore" | "ores" => return ask("Which ore: iron, coal or copper?", filled("{} ore"), Slot::Item, Some("iron")),
            "tool" | "tools" => return ask("Which tool: pickaxe, axe, shovel or sword?", filled("a {}"), Slot::Item, Some("pickaxe")),
            "weapon" => return ask("Which weapon: a sword or a bow?", filled("a {}"), Slot::Item, Some("sword")),
            _ => {}
        }
        let Some(token) = item_of(rest, ears) else {
            return cannot(format!("I don't know what \"{}\" is. Use its name in the game.", rest.join(" ")));
        };
        let token = if phrase == "cook" { cooked(token) } else { token };
        if in_chest.is_some() {
            match to {
                // "bring me iron from the chests"
                Some(name) => self.push(order(&["bring", token, &count.unwrap_or_else(|| usual(token)).to_string(), &name])),
                None => self.push(order(&["take", token, &count.unwrap_or(64).to_string()])),
            }
            return Ok(());
        }
        // "gather some food" is any kind, and as much as is worth a trip. For somebody else it's a meal.
        if rest.join(" ") == "food" && count.is_none() && to.is_none() {
            self.push(order(&["food"]));
            self.got.push((self.orders.len() - 1, token, usual(token)));
            return Ok(());
        }
        // "a steak" is one, "steak" is a meal or a few.
        let count = count.unwrap_or_else(|| usual(token));
        match to {
            Some(name) => {
                if !self.owed.is_empty() && self.orders.last().is_some_and(|o| o[0] != "fetch") {
                    self.orders.append(&mut self.owed);
                }
                self.hand_over(token, count, &name);
                if at_home.is_some() {
                    self.push(order(&["goto", "@home"]));
                }
            }
            None => {
                self.push(order(&["get", token, &count.to_string()]));
                self.got.push((self.orders.len() - 1, token, count));
            }
        }
        Ok(())
    }

    /// "enough wood for a chest".
    fn enough_for(&mut self, words: &[String], to: Option<&str>, ears: &Ears) -> Result<(), Trouble> {
        let Some(at) = words.iter().position(|w| w == "for") else { return ask("Enough for what?", "get enough for {}", Slot::Item, None) };
        let (material, thing) = (&words[..at], starts_with_article(&words[at + 1..]).join(" "));
        let token = if material.is_empty() { Some("log") } else { item_of(material, ears) };
        let Some(token) = token else { return cannot(format!("I don't know what \"{}\" is. Use its name in the game.", material.join(" "))) };
        let takes = TAKES.iter().find(|t| thing == t.0 || thing.ends_with(&format!(" {}", t.0)));
        let count = match takes {
            Some(&(_, planks, ..)) if token == "log" || token.ends_with("_log") => (planks + 3) / 4,
            Some(&(_, planks, ingots, stone)) => match token {
                t if t.ends_with("_ingot") || t == "diamond" => ingots,
                "rock" | "cobblestone" => stone,
                _ => planks,
            },
            None => usual(token),
        };
        match to {
            Some(name) => self.hand_over(token, count, name),
            None => self.push(order(&["get", token, &count.to_string()])),
        }
        Ok(())
    }

    /// "give me your wood", "drop your stuff": what it has, no more.
    fn give_own(&mut self, rest: &[String], to: &str, ears: &Ears) -> Result<(), Trouble> {
        // "some of your bread", "all of your iron", "your spare sword"
        if rest.first().is_some_and(|w| w == "half") {
            return cannot("I can't work out half of something. Say how many, such as \"give me 10 bread\".");
        }
        let (amount, rest) = match rest.iter().position(|w| w == "your") {
            Some(at) => (amount_at(&rest[..at]).map(|a| a.0), &rest[at + 1..]),
            None => amount_at(rest).map_or((None, rest), |a| (Some(a.0), a.1)),
        };
        let rest = match rest.first().map(String::as_str) {
            Some("spare" | "extra" | "old") if rest.len() > 1 && rest[1] != "gear" => &rest[1..],
            _ => rest,
        };
        let what = rest.join(" ");
        let kind = match rest {
            [word] => kind_of(word),
            _ => None,
        };
        let token = match what.as_str() {
            "it" | "that" | "them" => return ask("Drop what?", "drop {}", Slot::Item, None),
            "gear" | "armor" | "spare gear" => "gear".to_owned(),
            "" | "everything" | "everything you have" | "all you have" | "all" | "all of it" | "stuff" | "things" | "items" => "all".to_owned(),
            _ => match kind.map(any_of).or_else(|| item_of(rest, ears).map(str::to_owned)) {
                Some(token) => token,
                None => return cannot(format!("I don't know what \"{what}\" is. Use its name in the game.")),
            },
        };
        // "your sword" and "your iron pickaxe" are one of them, "your bread" is all of it.
        let is_single = token.rsplit('_').next().is_some_and(|last| kind_of(last).is_some()) && !what.ends_with("swords");
        let count = match amount {
            _ if token == "gear" || token == "all" => 1,
            Some(Amount::Exactly(n)) => n,
            None if is_single => 1,
            _ => MOST,
        };
        self.push(order(&["give", &token, &count.to_string(), to]));
        Ok(())
    }

    fn take(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const CHESTS: [&str; 6] = ["from the chest", "out of the chest", "from a chest", "from your chest", "from chest", "from the chests"];
        let rest = CHESTS.iter().find_map(|c| before(rest, c)).unwrap_or(rest);
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let Some(token) = item_of(rest, ears) else { return ask("Take what?", "take {}", Slot::Item, None) };
        let count = if let Amount::Exactly(n) = amount { n } else { 64 };
        self.push(order(&["take", token, &count.to_string()]));
        Ok(())
    }

    fn mine(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        // "dig me some dirt", "mine some coal for me": that's to be handed over.
        let for_me = after(rest, "me").or_else(|| before(rest, "for me")).or_else(|| before(rest, "for us"));
        if let Some(what) = for_me {
            return self.get(true, "bring", what, ears);
        }
        let (amount, mut rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let mut count = if let Amount::Exactly(n) = amount { n } else { 16 };
        if let [more @ .., last] = rest
            && let Ok(n) = last.parse::<i32>()
        {
            (count, rest) = (n, more);
        }
        let what = match rest {
            [first, more @ ..] if matches!(first.as_str(), "that" | "this" | "those" | "these") => more.join(" "),
            _ => starts_with_article(rest).join(" "),
        };
        // A tree is about five logs.
        if let Amount::Exactly(trees) = amount
            && matches!(what.as_str(), "tree" | "trees")
        {
            count = trees.saturating_mul(5);
        }
        let word = match what.as_str() {
            "" | "something" => return ask("Mine what?", "mine {}", Slot::Item, None),
            "wood" | "log" | "logs" | "tree" | "trees" => "wood",
            "stone" | "cobble" | "cobblestone" | "rock" => "stone",
            "iron" | "iron ore" => "iron",
            "gold" | "gold ore" => "gold",
            "copper" | "copper ore" => "copper",
            "coal" | "coal ore" => "coal",
            "diamond" | "diamonds" | "diamond ore" => "diamond",
            "ore" | "ores" => return ask("Which ore: iron, coal or copper?", "mine {}", Slot::Item, Some("iron")),
            _ => match item_of(rest, ears) {
                Some(token) => token,
                None => return cannot(format!("I don't know what \"{what}\" is. Use its name in the game.")),
            },
        };
        self.push(order(&["mine", word, &count.clamp(1, 640).to_string()]));
        Ok(())
    }

    fn farm(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        let rest = before(rest, "for me").or_else(|| before(rest, "for us")).unwrap_or(rest);
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let Some(token) = item_of(rest, ears) else { return ask("Farm what?", "farm {}", Slot::Item, None) };
        let mut farm = order(&["farm", token]);
        if let Amount::Exactly(n) = amount {
            farm.push(n.to_string());
        }
        self.push(farm);
        Ok(())
    }

    /// "buy me 6 bread", "sell all your wheat to the villagers", "buy a mending book"
    fn trade(&mut self, is_sale: bool, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const WHERE: [&str; 9] = [
            "from the villagers",
            "from the villager",
            "from a villager",
            "from villagers",
            "to the villagers",
            "to the villager",
            "to a villager",
            "to villagers",
            "for emeralds",
        ];
        let rest = WHERE.iter().find_map(|w| before(rest, w)).unwrap_or(rest);
        let for_me = before(rest, "for me").or_else(|| before(rest, "for us"));
        let to_hand_over = !is_sale && (for_me.is_some() || phrase.ends_with(" me") || phrase.ends_with(" us"));
        let (amount, rest) = amount_at(for_me.unwrap_or(rest)).unwrap_or((Amount::Usual, for_me.unwrap_or(rest)));
        let magic = enchantment_named(&starts_with_article(rest).join(" ")).filter(|_| !is_sale);
        let Some(token) = magic.or_else(|| item_of(rest, ears)) else {
            let (question, template) = if is_sale { ("Sell what?", "sell {}") } else { ("Buy what?", "buy {}") };
            return ask(question, template, Slot::Item, None);
        };
        let count = match amount {
            Amount::Exactly(n) => Some(n),
            _ if to_hand_over && magic.is_none() => Some(usual(token)),
            _ => None,
        };
        let count = count.map(|n| n.to_string());
        let mut trade = order(&[if is_sale { "sell" } else { "buy" }, token]);
        trade.extend(count.clone());
        self.push(trade);
        if to_hand_over {
            let what = if magic.is_some() { "enchanted_book" } else { token };
            self.owed.push(order(&["give", what, count.as_deref().unwrap_or("1"), "@me"]));
        }
        Ok(())
    }

    /// "breed two pairs of cows", "breed the animals"
    fn breed(&mut self, rest: &[String]) -> Result<(), Trouble> {
        const SMALL: &str = "a the some our my your more of pair pairs animals animal livestock in pen for food them me us";
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let left: Vec<&String> = rest.iter().filter(|w| !SMALL.split(' ').any(|s| s == *w)).collect();
        let mut breed = order(&["breed"]);
        match left[..] {
            [] => {}
            [one] if let Some(kind) = animal_named(one) => breed.push(kind.into()),
            _ => return cannot("I can breed cows, sheep, pigs, chickens and rabbits, one kind at a time."),
        }
        if let Amount::Exactly(n) = amount {
            breed.push(n.clamp(1, 20).to_string());
        }
        self.push(breed);
        Ok(())
    }

    /// "tame a wolf", "tame two of those horses for me"
    fn tame(&mut self, rest: &[String]) -> Result<(), Trouble> {
        const SMALL: &str = "a an the some that this those these wild stray of for me us here animal animals one pet";
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let left: Vec<&String> = rest.iter().filter(|w| !SMALL.split(' ').any(|s| s == *w)).collect();
        let mut tame = order(&["tame"]);
        match left[..] {
            [] => {}
            [one] if let Some(kind) = tameable_named(one) => {
                tame.push(kind.into());
                if let Amount::Exactly(n) = amount {
                    tame.push(n.clamp(1, super::tame::MOST as i32).to_string());
                }
            }
            _ => return cannot("I can tame wolves, cats, parrots, horses, donkeys, mules and llamas, one kind at a time."),
        }
        self.push(tame);
        Ok(())
    }

    fn fish(&mut self, rest: &[String]) -> Result<(), Trouble> {
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let is_fish = rest.first().is_none_or(|w| matches!(w.as_str(), "fish" | "fishes" | "for" | "cod" | "salmon" | "a" | "some"));
        if !is_fish {
            return cannot(NO_IDEA);
        }
        let mut fish = order(&["fish"]);
        if let Amount::Exactly(n) = amount {
            fish.push(n.min(640).to_string());
        }
        self.push(fish);
        Ok(())
    }

    fn gear(&mut self, phrase: &str, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const GEAR: [&str; 8] = ["gear", "armor", "set", "kit", "tools", "iron", "diamond", "up"];
        if phrase == "make yourself" && !rest.iter().any(|w| GEAR.contains(&w.as_str())) {
            return self.get(false, "make", rest, ears);
        }
        let tier = if rest.iter().any(|w| w == "diamond") { "diamond" } else { "iron" };
        self.push(order(&["gear", tier]));
        Ok(())
    }

    /// A shape, something that's made rather than built ("build me a chest"), or else the name of a plan.
    fn build(&mut self, rest: &[String], ears: &Ears) {
        if let Some(shape) = shape_in(rest) {
            return self.push(shape);
        }
        if is_a_portal(rest) {
            return self.push(order(&["portal"]));
        }
        let plan = without_article(rest);
        if plan.is_empty() || is_any(plan, &["something", "anything"]) {
            self.push(order(&["build"]));
        } else if self.get(false, "build", rest, ears).is_err() {
            self.push([order(&["build"]), plan.to_vec()].concat());
        }
    }

    /// "the area", "20 blocks around the village"
    fn light(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        const SMALL: &str =
            " in at to of on up all blocks block within around about everything area place spot this that dark so no monsters mobs spawn can ";
        let far = rest.iter().find(|w| is_number(w));
        let is_small = |w: &&String| far == Some(*w) || SMALL.contains(&format!(" {w} "));
        let words: Vec<String> = rest.iter().filter(|w| !is_small(w)).cloned().collect();
        let place = without_article(&words);
        let mut light = order(&["light"]);
        light.extend(far.cloned());
        match place_of(place, ears) {
            Some(Place::Home) => light.push("home".into()),
            Some(Place::Named(name)) => {
                self.push(order(&["place", "go", &name]));
                light.push("there".into());
            }
            None if !place.is_empty() => return cannot(unknown_place(place)),
            None | Some(Place::Me | Place::There) => {}
            Some(_) => return cannot(NO_IDEA),
        }
        self.push(light);
        Ok(())
    }

    fn plant(&mut self, rest: &[String]) -> Result<(), Trouble> {
        const WHICH: &str = "Plant what: wheat, carrots, potatoes or beetroot?";
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let Some(crop) = crop_of(rest) else {
            return match rest.join(" ").as_str() {
                "" | "something" | "anything" | "crops" | "stuff" => ask(WHICH, "plant {}", Slot::Crop, Some("wheat")),
                _ => cannot("I can only plant wheat, carrots, potatoes or beetroot."),
            };
        };
        let count = if let Amount::Exactly(n) = amount { n } else { 8 };
        self.push(order(&["plant", crop, &count.to_string()]));
        Ok(())
    }

    fn duel(&mut self, rest: &[String], ears: &Ears) -> Result<(), Trouble> {
        let mut duel = order(&["duel"]);
        let to_death = rest.iter().any(|w| w == "death");
        let rest = before(rest, "to the death").unwrap_or(rest);
        if let Some(name) = player_named(rest, ears) {
            duel.push(name);
        } else if !(rest.is_empty() || is_any(rest, &["me", "friendly", "with me"])) {
            return cannot(NO_ATTACKING);
        }
        if to_death {
            duel.push("death".into());
        }
        self.push(duel);
        Ok(())
    }

    /// "kill some cows" is asking for what they give.
    fn hunt(&mut self, rest: &[String]) -> Result<(), Trouble> {
        const PREY: [(&str, &str); 10] = [
            ("cow", "beef"),
            ("cows", "beef"),
            ("pig", "porkchop"),
            ("pigs", "porkchop"),
            ("sheep", "mutton"),
            ("chicken", "chicken"),
            ("chickens", "chicken"),
            ("spider", "string"),
            ("spiders", "string"),
            ("rabbit", "rabbit"),
        ];
        let (amount, rest) = amount_at(rest).unwrap_or((Amount::Usual, rest));
        let animal = starts_with_article(rest).first().and_then(|w| PREY.iter().find(|p| p.0 == w));
        let Some(&(_, drop)) = animal else { return cannot(NO_ATTACKING) };
        let count = if let Amount::Exactly(n) = amount { n } else { usual(drop) };
        self.push(order(&["get", drop, &count.to_string()]));
        Ok(())
    }
}

// ---- The whole of it ----

/// What a sentence asks for. The address is already taken off.
pub fn understand(text: &str, ears: &Ears) -> Heard {
    let words = words(text, ears);
    let clauses = clauses(&words, ears);
    if clauses.is_empty() {
        return Heard::Chat("Yes?");
    }
    if clauses.len() > MOST_CLAUSES {
        return Heard::Unknown(TOO_MUCH.into());
    }
    let mut plan = Plan::default();
    let mut talk = None;
    for (i, clause) in clauses.iter().enumerate() {
        if let Some(reply) = small_talk(clause) {
            talk.get_or_insert(Heard::Chat(reply));
            continue;
        }
        // "you ok" is a question before it loses the "ok".
        let plain = without_politeness(clause);
        if let Some(order) = [clause, plain].into_iter().find_map(|c| stock_question(c, ears).or_else(|| trade_question(c, ears))) {
            plan.push(order);
            continue;
        }
        if let Some(asked) = question(clause).or_else(|| question(plain)) {
            talk.get_or_insert(Heard::Ask(asked));
            // Among other things it's answered when its turn comes.
            plan.push(order(&["ask", asked.word()]));
            continue;
        }
        if plain.is_empty() {
            continue;
        }
        match plan.add(plain, plain.len() < clause.len(), ears) {
            Ok(()) => {}
            Err(Trouble::Cannot(why)) => return Heard::Unknown(why),
            Err(Trouble::Ask { question, mut template, slot, default }) => {
                for later in &clauses[i + 1..] {
                    template = format!("{template} , {}", later.join(" "));
                }
                return Heard::Unclear(Doubt { question, before: plan.finish(), template, slot, default });
            }
        }
    }
    let orders = plan.finish();
    if orders.iter().all(|o| is_question(o)) { talk.unwrap_or_else(|| Heard::Unknown(NO_IDEA.into())) } else { Heard::Do(orders) }
}

impl Doubt {
    /// Asks whether to do something: "yes" means these orders.
    pub fn offer(question: &'static str, order: Order) -> Doubt {
        Doubt { question, before: vec![order], template: String::new(), slot: Slot::Yes, default: None }
    }
}

/// What a reply to our question asks for. None: it isn't an answer to it.
pub fn answer(doubt: &Doubt, reply: &str, ears: &Ears) -> Option<Heard> {
    let all = words(reply, ears);
    let all: Vec<String> = all.into_iter().filter(|w| w != ",").collect();
    if is_any(&all, &["no", "never mind", "nevermind", "cancel", "no thanks", "forget it", "stop", "nothing"]) {
        return Some(Heard::Chat("Okay."));
    }
    let is_yes = is_any(&all, &["yes", "yeah", "yep", "yes please", "sure", "ok", "okay", "y", "please"]);
    if doubt.slot == Slot::Yes {
        return is_yes.then(|| Heard::Do(doubt.before.clone()));
    }
    let mut said = if is_yes { vec![doubt.default?.to_owned()] } else { without_politeness(&all).to_vec() };
    if doubt.template.contains("{} ore") && said.last().is_some_and(|w| w == "ore") {
        said.pop();
    }
    let fits = match doubt.slot {
        Slot::Player => is_any(&said, &["me"]) || player_named(&said, ears).is_some(),
        Slot::Place => place_of(&said, ears).is_some_and(|p| !matches!(p, Place::There)),
        Slot::Item => item_of(amount_at(&said).map_or(&said[..], |a| a.1), ears).is_some(),
        Slot::Crop => crop_of(amount_at(&said).map_or(&said[..], |a| a.1)).is_some(),
        Slot::Yes => false,
    };
    if !fits {
        return None;
    }
    match understand(&doubt.template.replace("{}", &said.join(" ")), ears) {
        Heard::Do(orders) => Some(Heard::Do(doubt.before.iter().cloned().chain(orders).collect())),
        _ => None,
    }
}

// ---- Exact commands ----

/// Whether this is a command written as `help` lists them. Those do what they always did.
pub fn is_exact(name: &str, args: &[&str], ears: &Ears) -> bool {
    let number = |a: &str| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit());
    let coordinate = |a: &&str| is_number(a);
    let player = |a: &str| player_named(&[a.to_lowercase()], ears).is_some();
    // "iron pickaxe 2"
    let counted = |args: &[&str]| {
        let words = match args.split_last() {
            Some((last, rest)) if number(last) && !rest.is_empty() => rest,
            _ => args,
        };
        !words.is_empty() && (ears.item)(&words.join("_").to_lowercase()).is_some()
    };
    match name.to_lowercase().as_str() {
        "help" | "pos" | "map" | "status" | "surface" | "harvest" | "food" | "sleep" | "stop" | "store" | "chests" | "villagers" => args.is_empty(),
        "say" | "move" | "area" => true,
        "enchant" | "brew" => !args.is_empty(),
        "repair" => true,
        "skill" | "goals" | "cook" => matches!(args, [] | ["on" | "off"]),
        "guard" if super::sentry::is_place(args) => super::sentry::is_order(args),
        "come" | "follow" | "guard" | "deposit" => match args {
            [] => true,
            [who] => player(who),
            _ => false,
        },
        "gear" => matches!(args, [] | ["iron" | "diamond"]),
        "settle" => matches!(args, [] | ["leave" | "list"] | ["with", _, ..]),
        "pen" => matches!(args, [] | ["forget"]),
        "breed" => match args {
            [] => true,
            [one] => number(one) || animal_named(one).is_some(),
            [kind, n] => animal_named(kind).is_some() && number(n),
            _ => false,
        },
        "tame" => match args {
            [] => true,
            [kind] => tameable_named(kind).is_some(),
            [kind, n] => tameable_named(kind).is_some() && number(n),
            _ => false,
        },
        "pets" => matches!(args, ["stay" | "sit" | "follow" | "come"]),
        "build" => {
            !args.iter().any(|a| matches!(*a, "me" | "us" | "a" | "an" | "the" | "some" | "by" | "of" | "long" | "high" | "wide" | "tall" | "deep"))
        }
        "light" => super::lighting::is_order(args),
        "nether" | "overworld" => args.is_empty(),
        "portal" => super::nether::is_order(args),
        "raid" => matches!(args, [] | ["start"]),
        "boss" => super::boss::is_order(args),
        "ride" => match args {
            [vehicle, to @ ..] if vehicle_named(vehicle).is_some() => {
                let there = to.join(" ");
                to.is_empty()
                    || (2..=3).contains(&to.len()) && to.iter().all(coordinate)
                    || there == "home"
                    || player(&there)
                    || tidy_name(&there).is_ok_and(|name| ears.places.contains(&name))
            }
            _ => matches!(args, ["off"]),
        },
        "goto" => args.len() >= 2 && args.iter().all(coordinate),
        "home" => matches!(args, [] | ["new"]) || args.len() == 3 && args.iter().all(coordinate),
        "place" => matches!(args, [] | ["list"] | ["add" | "go" | "forget", _, ..]),
        "lead" => (1..=args.len()).any(|n| {
            let words = args[..n].join(" ");
            words.eq_ignore_ascii_case("home") || tidy_name(&words).is_ok_and(|name| ears.places.contains(&name))
        }),
        "stock" => args.is_empty() || counted(args),
        "trades" => args.is_empty() || enchantment_named(&args.join(" ")).is_some() || counted(args),
        "buy" => {
            let words = args.split_last().filter(|(n, rest)| number(n) && !rest.is_empty()).map_or(args, |a| a.1);
            enchantment_named(&words.join(" ")).is_some() || counted(args)
        }
        "get" | "take" | "sell" | "plan" | "mine" | "farm" | "plant" => counted(args),
        "fish" => match args {
            [] => true,
            [n] => number(n),
            _ => false,
        },
        "bring" if args.is_empty() || args[0].eq_ignore_ascii_case("gear") => false,
        "give" | "bring" => {
            let is_thing = |n: usize| args[..n].join("_").eq_ignore_ascii_case("gear") || (ears.item)(&args[..n].join("_")).is_some();
            let words = (1..=args.len()).rev().find(|&n| is_thing(n));
            args.is_empty()
                || words.is_some_and(|n| {
                    let rest = &args[n..];
                    let rest = if rest.first().is_some_and(|a| number(a) || *a == "all") { &rest[1..] } else { rest };
                    rest.is_empty() || player_named(&[rest.join(" ").to_lowercase()], ears).is_some()
                })
        }
        "duel" => args.iter().all(|a| matches!(*a, "death" | "friendly") || player(a)),
        _ => false,
    }
}
