//! The orders a bot takes, from the game's chat, its page, the console or a file.

use std::rc::Rc;

use super::Bot;
use super::bag::spaced;
use super::chests::Farm;
use super::course::Target;
use super::entities::Player;
use super::fish::{NO_ROD, Tally};
use super::handover::kind_in;
use super::hands::REACH;
use super::life::End;
use super::planner::{Token, first_source, fits};
use super::talk;
use crate::proto::{Pos, pos, vec3};

/// Those that can be given on the bot's page.
pub const FROM_PANEL: [&str; 54] = [
    "duel", "skill", "deposit", "give", "return", "surface", "guard", "follow", "come", "goto", "stop", "mine", "gear", "move", "get", "plan",
    "farm", "home", "take", "harvest", "plant", "sleep", "fish", "build", "place", "lead", "stock", "bring", "store", "chests", "area", "pen",
    "breed", "light", "ride", "tame", "pets", "enchant", "repair", "brew", "nether", "overworld", "portal", "trades", "villagers", "buy", "sell",
    "food", "raid", "boss", "settle", "goals", "fill", "cook",
];

/// These only ask something, so whatever the bot is in the middle of goes on.
const QUESTIONS: [&str; 8] = ["help", "pos", "map", "status", "say", "plan", "stock", "trades"];

const MOST: i32 = 2304;

/// What `mine` calls things, where that differs from what comes out of the ground.
fn raw_material(word: &str) -> Option<Token> {
    Some(match word {
        "wood" | "log" | "logs" => "log",
        "cobble" | "cobblestone" | "stone" | "rock" => "rock",
        "coal" | "fuel" => "fuel",
        "iron" => "raw_iron",
        "gold" => "raw_gold",
        "copper" => "raw_copper",
        "diamonds" => "diamond",
        "lapis" => "lapis_lazuli",
        _ => return None,
    })
}

/// "iron pickaxe 2".
struct Wanted {
    token: Token,
    count: i32,
    label: String,
}

/// The words of a `give` order.
#[derive(Debug, PartialEq)]
struct Gift {
    what: String,
    count: i32,
    to: Option<String>,
}

/// `give <item> [count] [player]`. An item can have several words, and so can a player: the longest start that's a known
/// item is the item.
fn read_gift(args: &[&str], is_known: impl Fn(&str) -> bool) -> Gift {
    let name = |n: usize| args[..n].join("_").to_lowercase();
    let words = (2..=args.len()).rev().find(|&n| is_known(&name(n))).unwrap_or(args.len().min(1));
    let what = Some(name(words)).filter(|n| !n.is_empty()).unwrap_or_else(|| "gear".into());
    let (count, to) = args[words..].split_first().map_or(("", &[][..]), |(count, to)| (*count, to));
    let count = count.parse::<f64>().ok().filter(|c| *c >= 1.0).map_or(64, |c| c.min(MOST.into()) as i32);
    Gift { what, count, to: Some(to.join(" ")).filter(|t| !t.is_empty()) }
}

/// Plain numbers, and "~" or "~5" from where we are.
pub(super) fn coordinate(text: &str, here: f64) -> Option<f64> {
    let value = match text.strip_prefix('~') {
        Some("") => here,
        Some(more) => here + more.parse::<f64>().ok()?,
        None => text.parse().ok()?,
    };
    value.is_finite().then_some(value)
}

pub const NOT_HERE: &str = "The bot is not in the game right now.";
pub const HOME_ELSEWHERE: &str = "Home is on the other side of the portal. Tell me to go through it first.";
pub const NO_HOME: &str = "I don't know where home is. Stand by your chest and say \"this is home\".";
pub(super) const NO_NUMBERS: &str = "Those coordinates aren't numbers. Say something like goto 100 -200.";

impl Bot {
    /// What someone says in chat. "!duel" is for whoever has that prefix; "!Rex duel" or "#Rex duel" is for Rex only.
    /// Commands as `help` lists them are done as they always were. Anything else is talk.
    pub fn hear(self: &Rc<Self>, sender: &str, message: &str, quiet: bool) {
        let command = self.typed_command(message);
        if let Some((name, args)) = &command
            && self.listening(|ears| talk::is_exact(name, args, ears))
        {
            return self.obey(sender, message, name, args, quiet);
        }
        if !self.converse(sender, message, quiet, command.is_some())
            && let Some((name, args)) = command
        {
            self.obey(sender, message, &name, &args, quiet);
        }
    }

    /// The words of a message that's typed as a command for us.
    fn typed_command<'a>(&self, message: &'a str) -> Option<(String, Vec<&'a str>)> {
        let settings = &self.life.settings;
        let words: Vec<&'a str> = message.strip_prefix(['!', '#']).unwrap_or_default().split_whitespace().collect();
        let player = self.life.player();
        let is_named = words.first().is_some_and(|w| w.eq_ignore_ascii_case(&settings.username) || w.eq_ignore_ascii_case(&player));
        let words = match message.strip_prefix(&settings.command_prefix) {
            _ if is_named => words[1..].to_vec(),
            Some(rest) => rest.split_whitespace().collect(),
            None => return None,
        };
        let (name, args) = words.split_first()?;
        let name = name.to_lowercase();
        (FROM_PANEL.contains(&name.as_str()) || QUESTIONS.contains(&name.as_str())).then(|| (name, args.to_vec()))
    }

    fn obey(self: &Rc<Self>, sender: &str, message: &str, name: &str, args: &[&str], quiet: bool) {
        // From the file, which only its owner can write, there's no need to be on the list.
        if !quiet && !self.life.listeners.include(sender) {
            return self.log(format!("Ignored an order from {sender}, who is not on the list of players to listen to."));
        }
        self.log(format!("Command from {sender}: {message}"));
        self.drop_question(sender);
        self.life.quiet.set(quiet);
        self.order(name, args, sender);
    }

    /// An order from the page or the console. Returns what the bot would have said.
    pub fn order_from_panel(self: &Rc<Self>, name: &str, args: &[String]) -> Result<String, String> {
        // "tell" takes a whole sentence.
        if name != "tell" && !FROM_PANEL.contains(&name) {
            return Err("Unknown command".into());
        }
        if !self.is_here.get() {
            return Err(NOT_HERE.into());
        }
        let args: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.is_empty()).collect();
        if name == "tell" {
            self.log(format!("Panel: {}", args.join(" ")));
            return Ok(self.tell(&args.join(" ")));
        }
        let about = args.first().copied().unwrap_or_default();
        // Nobody in the game is asking, so a duel can't be accepted for a person from here.
        if name == "duel" && !self.find_player(about).is_some_and(|p| self.life.friends.include(&p.name)) {
            return Err("I only spar with other bots from here. People can ask me in chat.".into());
        }
        self.life.quiet.set(true);
        self.life.last_reply.borrow_mut().clear();
        self.log(format!("Panel: {name} {}", args.join(" ")).trim_end());
        self.order(name, &args, about);
        Ok(self.life.last_reply.take())
    }

    /// "!" for people in the game, nothing on the page.
    pub(super) fn usage(&self, text: &str) {
        self.refuse(format!("Usage: {}{text}", self.life.settings.command_prefix));
    }

    pub(super) fn refuse(&self, why: impl Into<String>) {
        self.say(why);
        self.life.conclude(self.life.order(), End::Failed(self.life.last_reply.borrow().clone()));
    }

    /// It may work later.
    pub(super) fn refuse_for_now(&self, why: impl Into<String>) {
        self.say(why);
        self.life.conclude(self.life.order(), End::NotYet(self.life.last_reply.borrow().clone()));
    }

    pub(super) fn order(self: &Rc<Self>, name: &str, args: &[&str], sender: &str) {
        let is_note = name == "place" && args.first() != Some(&"go") || name == "pen" || name == "settle" && args == ["list"] || name == "portal" && args.first() == Some(&"list");
        if QUESTIONS.contains(&name) || matches!(name, "skill" | "goals" | "cook") || is_note {
            return self.carry_out(name, args, sender);
        }
        self.life.unfinished.take();
        self.life.begin_order();
        self.life.stays_put.set(name == "stop");
        self.ordering.set(Some(self.life.order()));
        self.carry_out(name, args, sender);
        self.ordering.set(None);
        // Some orders are over at once.
        if !self.is_working() && self.is_free() && self.duel_with().is_none() {
            self.life.conclude(self.life.order(), End::Done(self.life.last_reply.borrow().clone()));
        }
    }

    fn carry_out(self: &Rc<Self>, name: &str, args: &[&str], sender: &str) {
        match name {
            "help" => self.say_help(),
            "pos" => self.say(format!("I'm at {}", self.place_text())),
            "map" => self.say_map(),
            "status" => self.say(self.status_text(self.life.quiet.get())),
            "say" if !args.is_empty() => self.announce(args.join(" ")),
            "say" => {}
            "move" => self.order_move_of(args, sender),
            "goto" => self.order_goto(args),
            "place" => self.order_place(args, sender),
            "lead" => self.order_lead(args, sender),
            "come" => match self.find_player(sender) {
                Some(p) => {
                    self.say(format!("Coming, {sender}!"));
                    let mut there = Target::beside(&p);
                    there.label = sender.into();
                    self.go_to(there);
                }
                None => {
                    self.refuse_for_now(format!("I can't see you, {sender}. Try {}goto with your coordinates.", self.life.settings.command_prefix))
                }
            },
            "follow" => self.order_follow(args.first().copied().unwrap_or(sender)),
            "guard" if super::sentry::is_place(args) => self.order_guard_place(args, sender),
            "guard" => self.order_guard(args.first().copied().unwrap_or(sender)),
            "gear" => self.order_gear(args),
            "mine" => self.order_mine(args),
            "get" => self.order_get(args),
            "plan" => match self.wanted(args, 1) {
                Some(w) => self.say(self.explain(w.token, w.count).unwrap_or_else(|why| why)),
                None => self.usage("plan <item> [how many]"),
            },
            "farm" => self.order_farm(args),
            "home" => self.order_home(args, sender),
            "take" => self.order_take(args, sender),
            "stock" => self.order_stock(args),
            "chests" => self.order_chests(),
            "store" => self.order_store(),
            "cook" => self.order_cook(args),
            "fill" => self.order_fill(args),
            "goals" => self.order_goals(args),
            "settle" => self.order_settle(args),
            "trades" => self.order_trades(args),
            "villagers" => self.order_villagers(),
            "buy" => self.order_trade(args, false),
            "sell" => self.order_trade(args, true),
            "bring" => self.order_bring(args, sender),
            "fetch" => self.order_fetch(args),
            "harvest" => {
                self.stand_down("starting a job");
                self.start_job("harvesting", true, |bot| async move { bot.harvest().await });
            }
            "food" => self.order_food(),
            "plant" => self.order_plant(args),
            "pen" => self.order_pen(args, sender),
            "breed" => self.order_breed(args),
            "tame" => self.order_tame(args),
            "pets" => self.order_pets(args),
            "fish" => self.order_fish(args),
            "build" => self.order_build(args, sender),
            "light" => self.order_light(args, sender),
            "area" => self.order_area(args),
            "nether" => self.order_cross(super::nether::NETHER),
            "overworld" => self.order_cross(super::nether::OVERWORLD),
            "portal" => self.order_portal(args, sender),
            "enchant" => self.order_enchant(args),
            "repair" => self.order_repair(args),
            "brew" => self.order_brew(args),
            "ride" => self.order_ride(args, sender),
            "raid" => self.order_raid(args, sender),
            "boss" => self.order_boss(args),
            "sleep" => {
                self.stand_down("starting a job");
                self.say("Good night.");
                self.start_job("sleeping", true, |bot| async move { bot.go_to_bed(super::beds::ALL_NIGHT).await });
            }
            "surface" => {
                self.say("Digging a way up. Follow me!");
                self.start_job("digging to the surface", true, |bot| async move { bot.surface().await });
            }
            "give" => self.order_give(args, sender),
            "return" => self.order_return(args, sender),
            "deposit" => {
                let who = [args.first().copied(), Some(sender)]
                    .into_iter()
                    .flatten()
                    .map(str::to_owned)
                    .chain(self.course.following())
                    .find(|n| self.find_player(n).is_some());
                self.start_job("putting things away", false, move |bot| {
                    let who = who.clone();
                    async move {
                        let near = who.and_then(|w| bot.find_player(&w)).map_or(bot.position.get(), |p| p.pos);
                        bot.deposit(near).await
                    }
                });
            }
            "duel" => self.order_duel(args, sender),
            "skill" => {
                self.is_skilled.set(args.first() != Some(&"off"));
                self.say(format!("Fighting {} crits and footwork.", if self.is_skilled.get() { "with" } else { "without" }));
            }
            "stop" => self.order_stop(),
            _ => {}
        }
    }

    fn place_text(&self) -> String {
        let p = self.position.get();
        format!("{:.1}, {:.1}, {:.1}", p.x, p.y, p.z)
    }

    pub(super) fn say_help(&self) {
        let p = &self.life.settings.command_prefix;
        let all = [
            "pos",
            "goto <x> <z> (or x y z)",
            "come",
            "follow",
            "mine <what> [count]",
            "get <item> [count]",
            "farm <item> [count]",
            "plan <item> [count]",
            "home",
            "place [add|go|forget <name>]",
            "lead <place> [player]",
            "take <item> [count]",
            "stock [item]",
            "bring <item> [count] [player]",
            "store",
            "cook [on|off]",
            "fill <item> <how many>",
            "goals [on|off]",
            "settle [with <bot>]",
            "settle leave|list",
            "trades [item]",
            "villagers",
            "buy <item> [count]",
            "sell <item> [count]",
            "chests",
            "harvest",
            "food",
            "fish [count]",
            "plant <crop>",
            "pen [forget]",
            "breed [animal] [pairs]",
            "tame [animal] [count]",
            "pets stay|follow",
            "build [plan] [at x y z]",
            "light [how far] [home]",
            "nether",
            "overworld",
            "portal [at x y z|go|list]",
            "area look|chop|harvest|clear <x> <z> <x> <z>",
            "enchant <item> [with <enchantment>]",
            "repair [item|armour|tools]",
            "brew <potion> [long|strong] [splash] [count]",
            "ride boat|horse|minecart [<x> <z> or a place]",
            "ride off",
            "sleep",
            "gear iron|diamond",
            "guard [player]",
            "guard home|here|at <x> <y> <z>|place <name> [how far]",
            "raid [start]",
            "boss wither [summon [at x y z]]",
            "boss dragon",
            "duel [bot]",
            "surface",
            "give gear|all (or <item> [count])",
            "return [player]",
            "deposit",
            "stop",
            "status",
            "map",
            "say <text>",
        ];
        self.say(format!("Commands: {p}{}", all.join(&format!(", {p}"))));
    }

    fn say_map(&self) {
        let (f, name) = (self.feet(), |p| Some(self.block_name(p)).filter(|n| !n.is_empty()).unwrap_or("unknown"));
        let under = pos(f.x, f.y - 1, f.z);
        let (stats, count) = {
            let world = self.world.borrow();
            (world.stats.to_string(), world.loaded())
        };
        self.log(format!("Map stats: {stats}"));
        self.say(format!("Mapped {count} chunks. Standing on {} at {}, {}, {}; feet in {}.", name(under), under.x, under.y, under.z, name(f)));
    }

    /// "iron pickaxe 2": what to get and how many.
    fn wanted(&self, args: &[&str], usual: i32) -> Option<Wanted> {
        let (last, rest) = args.split_last()?;
        let is_number = !rest.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
        let token = self.planner()?.token_for(&(if is_number { rest } else { args }).join("_"))?;
        let count = if is_number { last.parse::<i32>().unwrap_or(MOST).min(MOST) } else { usual };
        let label = if count > 0 { format!("{count} {}", spaced(token)) } else { spaced(token) };
        let mut asked = self.life.asked.borrow_mut();
        if !asked.contains(&token) {
            asked.push(token);
        }
        (count > 0 || !is_number).then_some(Wanted { token, count, label })
    }

    /// The same, for the chests.
    pub(super) fn wanted_for_chests(&self, args: &[&str]) -> Option<(Token, i32)> {
        self.wanted(args, 0).map(|w| (w.token, w.count))
    }

    // ---- Where to be ----

    fn order_goto(&self, args: &[&str]) {
        let me = self.position.get();
        let (x, y, z) = match args {
            ["home"] => return self.go_home(),
            [x, z] => (coordinate(x, me.x), None, coordinate(z, me.z)),
            [x, y, z, ..] => match coordinate(y, self.feet().y.into()) {
                Some(y) => (coordinate(x, me.x), Some(y.floor() as i32), coordinate(z, me.z)),
                None => return self.refuse(NO_NUMBERS),
            },
            _ => {
                let p = &self.life.settings.command_prefix;
                return self.refuse(format!("Usage: {p}goto <x> <z>  or  {p}goto <x> <y> <z>"));
            }
        };
        let (Some(x), Some(z)) = (x, z) else { return self.refuse(NO_NUMBERS) };
        let label = y.map_or(format!("{x:.1}, {z:.1}"), |y| format!("{x:.1}, {y}, {z:.1}"));
        self.say(format!("On my way to {label}."));
        self.stand_down("going somewhere else");
        self.go_to(Target::place(x, y, z, label));
    }

    fn go_home(&self) {
        let Some(chest) = self.home() else {
            return self.refuse(NO_HOME);
        };
        if self.is_home_elsewhere() {
            return self.refuse(HOME_ELSEWHERE);
        }
        self.say("On my way home.");
        self.stand_down("going somewhere else");
        self.go_to(Target::next_to(chest, "home"));
    }

    fn order_follow(&self, name: &str) {
        let Some(p) = self.find_player(name) else { return self.refuse_for_now(format!("I can't see {name}. They have to come closer.")) };
        self.stand_down("starting to follow");
        self.stop_job();
        let name = p.name;
        self.say(if self.life.quiet.get() {
            format!("Following {name}.")
        } else {
            format!("Following you, {name}. Type {}stop to make me stay.", self.life.settings.command_prefix)
        });
        self.follow(name);
    }

    fn order_guard(self: &Rc<Self>, name: &str) {
        let Some(p) = self.find_player(name) else { return self.refuse_for_now(format!("I can't find {name}. They have to come closer.")) };
        self.stop_walking("starting guard duty");
        self.stop_job();
        self.say(format!("Guarding {}.", p.name));
        self.guard(p.name);
    }

    fn order_stop(&self) {
        self.stop_duel();
        self.moves.stop();
        let had_ward = self.course.ward().is_some();
        let was_busy = self.is_working() || !self.course.is_idle() || had_ward;
        self.stop_job();
        self.stand_down("told to stop");
        self.life.talk.stopped.replace("You told me to stop.".into());
        self.say(if was_busy { "Stopped." } else { "I'm not walking anywhere." });
    }

    // ---- Jobs ----

    fn order_gear(self: &Rc<Self>, args: &[&str]) {
        let tier = match args.first().map(|a| a.to_lowercase()).as_deref() {
            None | Some("iron") => "iron",
            Some("diamond") => "diamond",
            _ => return self.usage("gear iron|diamond"),
        };
        self.stand_down("starting a job");
        self.say(format!("Making a full set of {tier} gear."));
        self.start_job(format!("{tier} gear"), false, move |bot| async move {
            bot.gear(tier).await?;
            bot.come_up().await;
            Ok(())
        });
    }

    /// Digs for something, however it's called: `mine iron 20`.
    fn order_mine(self: &Rc<Self>, args: &[&str]) {
        let word = args.first().map(|a| a.to_lowercase()).unwrap_or_default();
        let plain = raw_material(&word).filter(|_| args.len() <= 2).map(|token| (token, args.get(1).map_or(Some(16), |n| n.parse().ok()), word));
        let found = plain.or_else(|| self.wanted(args, 16).map(|w| (w.token, Some(w.count), spaced(w.token))));
        let Some((token, count, asked)) =
            found.and_then(|(t, n, a)| Some((t, n.filter(|n| (1..=640).contains(n))?, a))).filter(|f| first_source(f.0).is_some())
        else {
            return self.usage("mine <wood|cobble|coal|iron|copper|gold|redstone|lapis|diamond|emerald|sand|dirt|...> [how many]");
        };
        self.stand_down("starting a job");
        self.say(format!("Mining {count} {asked}."));
        let total = self.count(token) + count;
        self.start_job(format!("mining {count} {asked}"), false, move |bot| async move { bot.fetch_and_come_up(token, total).await });
    }

    /// Gets any item, from scratch if need be.
    fn order_get(self: &Rc<Self>, args: &[&str]) {
        let Some(Wanted { token, count, label }) = self.wanted(args, 1) else { return self.usage("get <item> [how many]") };
        let plan = match self.explain(token, count) {
            Ok(plan) => plan,
            Err(why) => return self.refuse(why),
        };
        self.stand_down("starting a job");
        self.say(format!("Getting {label}: {plan}."));
        let total = self.count(token) + count;
        self.start_job(format!("getting {label}"), false, move |bot| async move { bot.fetch_and_come_up(token, total).await });
    }

    /// What a sentence such as "get me some iron" comes to: out of the chests at home if it's there, or else like `get`.
    fn order_fetch(self: &Rc<Self>, args: &[&str]) {
        if !self.wanted(args, 1).is_some_and(|w| self.fetch_from_stock(w.token, w.count)) {
            self.order_get(args);
        }
    }

    /// Get this item, however it's done. With a number it stops there, otherwise it goes on until told to stop, filling
    /// the chest chosen with `home`.
    fn order_farm(self: &Rc<Self>, args: &[&str]) {
        if args.is_empty() {
            return self.usage("farm <item> [how many]");
        }
        let Some(Wanted { token, count, label }) = self.wanted(args, 0) else {
            return self.refuse(format!("I don't know what \"{}\" is. Use the game's name, such as oak_log.", args.join(" ")));
        };
        let plan = match self.explain(token, count.max(1)) {
            Ok(plan) => plan,
            Err(why) => return self.refuse(why),
        };
        let chest = self.home();
        self.stand_down("starting a job");
        let until = match chest {
            _ if count > 0 => String::new(),
            Some(c) => format!(" for the chest at {}, {}, {} until you say stop", c.x, c.y, c.z),
            None => " until you say stop or my bag is full".into(),
        };
        self.say(format!("Farming {label}{until}. Plan{}: {plan}.", if count > 0 { "" } else { " for the first one" }));
        let farm = Rc::new(Farm::default());
        self.start_job(format!("farming {label}"), false, move |bot| {
            let farm = farm.clone();
            async move { bot.farm(token, chest, count, farm).await }
        });
    }

    /// Chooses the chest to fill: the one nearest to whoever asks, or to x y z. "new": one we make and put down ourselves.
    fn order_home(self: &Rc<Self>, args: &[&str], sender: &str) {
        if args.first() == Some(&"new") {
            self.stand_down("starting a job");
            return self.start_job("setting up a chest", true, |bot| async move { bot.make_own_chest().await });
        }
        let me = self.position.get();
        let near = if let [x, y, z, ..] = args {
            let (Some(x), Some(y), Some(z)) = (coordinate(x, me.x), coordinate(y, me.y), coordinate(z, me.z)) else { return self.refuse(NO_NUMBERS) };
            vec3(x, y, z)
        } else {
            self.find_player(sender).map_or(me, |p| p.pos)
        };
        match self.choose_home(near) {
            Some(c) => self.say(format!("I'll use the chest at {}, {}, {}.", c.x, c.y, c.z)),
            None => self.refuse("I can't see a chest there. Stand by one and say home."),
        }
    }

    fn order_take(self: &Rc<Self>, args: &[&str], sender: &str) {
        let Some(Wanted { token, count, label }) = self.wanted(args, 64) else { return self.usage("take <item> [how many]") };
        let near = self.find_player(sender).map_or(self.position.get(), |p| p.pos);
        self.stand_down("starting a job");
        self.start_job(format!("taking {label}"), true, move |bot| async move {
            let got = bot.take(token, count, near).await?;
            bot.say(if got > 0 { format!("I took {got} {}.", spaced(token)) } else { "There is none in the chest.".into() });
            Ok(())
        });
    }

    /// `fish [how many]`: until told to stop without a number.
    fn order_fish(self: &Rc<Self>, args: &[&str]) {
        let count = match args.first().map(|n| n.parse::<u32>()) {
            None => None,
            Some(Ok(n @ 1..=640)) => Some(n),
            Some(_) => return self.usage("fish [how many]"),
        };
        // Better to say so now than after a long walk.
        if self.world.borrow().find(|k| k.name == "water", self.position.get(), 1).is_empty() {
            return self.refuse("I see no water to fish in. Take me to a lake or the sea first.");
        }
        if !self.can_rig() {
            return self.refuse(NO_ROD);
        }
        self.stand_down("starting a job");
        self.say(count.map_or("Going fishing until you say stop.".into(), |n| format!("Going fishing for {n} catches.")));
        let tally = Rc::new(Tally::new(count));
        self.start_job("fishing", false, move |bot| {
            let tally = tally.clone();
            async move { bot.go_fishing(tally).await }
        });
    }

    /// Starts a field by some water.
    fn order_plant(self: &Rc<Self>, args: &[&str]) {
        let Some(Wanted { token, count, .. }) = self.wanted(args, 8) else { return self.usage("plant wheat|carrot|potato|beetroot [how many]") };
        let seed = match token {
            "wheat" => "wheat_seeds",
            "beetroot" => "beetroot_seeds",
            other => other,
        };
        self.stand_down("starting a job");
        self.start_job(format!("planting {}", spaced(seed)), true, move |bot| async move { bot.plant(seed, count).await });
    }

    fn order_give(self: &Rc<Self>, args: &[&str], sender: &str) {
        let is_known = |n: &str| {
            matches!(n, "gear" | "all") || kind_in(n).is_some() || self.count(n) > 0 || self.planner().is_some_and(|p| p.token_for(n).is_some())
        };
        let Gift { what, count, to } = read_gift(args, is_known);
        let Some(to) = self.receiver(to, sender) else { return };
        // Put away since they last saw us with it.
        if let Some(token) = self.planner().and_then(|p| p.token_for(&what)).filter(|t| self.belongings().iter().all(|b| !fits(t, b.0)))
            && self.in_stock(token) > 0
        {
            return self.bring(token, count, to);
        }
        let wanted = super::handover::Wanted::read(&what, count);
        self.start_job(format!("giving {} to {to}", wanted.told()), true, move |bot| {
            let (wanted, to) = (wanted.clone(), to.clone());
            async move { bot.give(wanted, &to).await.map(drop) }
        });
    }

    /// Who gets what we hand over. Says so if there's nobody.
    fn receiver(&self, to: Option<String>, sender: &str) -> Option<String> {
        let is_found = |n: &str| self.find_player(n).is_some();
        let asked_for = to.clone().unwrap_or_else(|| sender.to_owned());
        let to = match &to {
            Some(to) => [Some(to.as_str()), to.split(' ').next()].into_iter().flatten().find(|n| is_found(n)).map(str::to_owned),
            None => Some(sender.to_owned()).filter(|n| is_found(n)).or_else(|| self.course.following().filter(|n| is_found(n))),
        };
        if to.is_none() {
            self.refuse_for_now(match asked_for.as_str() {
                "" => "Who should I give it to?".into(),
                who => format!("I can't see {who}. Come closer and ask again."),
            });
        }
        to
    }

    /// `bring <item> [count] [player]`: out of the chests at home.
    fn order_bring(self: &Rc<Self>, args: &[&str], sender: &str) {
        let planner = self.planner();
        let token_for = |n: &str| planner.as_ref().and_then(|p| p.token_for(n));
        let Gift { what, count, to } = read_gift(args, |n| token_for(n).is_some());
        let Some(token) = token_for(&what).filter(|_| !args.is_empty()) else { return self.usage("bring <item> [how many] [player]") };
        if let Some(to) = self.receiver(to, sender) {
            self.say(format!("Bringing {to} {} from the chests.", spaced(token)));
            self.bring(token, count, to);
        }
    }

    /// Hands over what we picked up when they died.
    fn order_return(self: &Rc<Self>, args: &[&str], sender: &str) {
        let to = args.first().map_or_else(|| sender.to_owned(), |a| (*a).to_owned());
        self.start_job(format!("giving {to} their things back"), true, move |bot| {
            let to = to.clone();
            async move { bot.give_back(&to).await }
        });
    }

    /// Another bot is handing something over: clears the area.
    pub fn make_way(self: &Rc<Self>) {
        let Some(name) = self.course.following().filter(|_| !self.is_working()) else { return };
        self.start_job("standing back", true, move |bot| {
            let name = name.clone();
            async move {
                bot.stand_back(&|| bot.find_player(&name).map(|p| p.pos), 240).await;
                Ok(())
            }
        });
    }

    // ---- Trying out the moves for a fight ----

    /// `move pillar 4`, `move bridge|wall <their x> <their z>`, `move high [rise]`, `move down <x> <y> <z>`,
    /// `move reach <x> <y> <z> <look x> <look z>`, `move clear <x> <y> <z>`, `move look <x> <y> <z>`.
    fn order_move_of(self: &Rc<Self>, args: &[&str], sender: &str) {
        let Some((&what, rest)) = args.split_first() else { return };
        if !self.life.quiet.get() && sender != what {
            return;
        }
        let n: Vec<f64> = rest.iter().filter_map(|a| a.parse().ok()).collect();
        let (one, two) = (n.first().copied(), n.first().copied().zip(n.get(1).copied()));
        let place = || Some(pos(*n.first()? as i32, *n.get(1)? as i32, *n.get(2)? as i32));
        let ok = match what {
            "clear" => place().is_some_and(|p| self.clear_up(p)),
            "look" => {
                if let Some(p) = place() {
                    for y in (p.y - 2..=p.y + 2).rev() {
                        let at = pos(p.x, y, p.z);
                        let text =
                            self.kind(at).map_or("unknown".into(), |k| format!("{}, open {}, solid {}, low {}", k.name, k.open, k.solid, k.low));
                        self.log(format!("Map: {},{y},{} {text}", p.x, p.z));
                    }
                }
                return;
            }
            "pillar" => self.pillar_up(one.unwrap_or(3.0) as usize),
            "bridge" => two.is_some_and(|from| self.bridge_away(from, n.get(2).map_or(6, |&l| l as i32))),
            "wall" => two.is_some_and(|from| self.block_off(from)),
            "high" => {
                let me = self.position.get();
                self.high_ground(&[vec3(me.x, me.y - crate::game::physics::EYE, me.z)], one.unwrap_or(2.0) as i32, 12.0)
            }
            "crouch" | "jump" => self.show_off(what == "jump"),
            "down" => place().is_some_and(|p| self.jump_down(p, 2)),
            "reach" => place().is_some_and(|p| self.reach(p, n.get(3).zip(n.get(4)).map(|(&x, &z)| vec3(x, p.y.into(), z)))),
            _ => false,
        };
        if ok && !rest.contains(&"loose") {
            self.order_move();
        }
        self.say(if ok { format!("Move {what}.") } else { format!("Can't {what} here.") });
    }

    /// Takes away one block of the kinds we build with, within reach.
    fn clear_up(self: &Rc<Self>, p: Pos) -> bool {
        if !matches!(self.block_name(p), "dirt" | "cobblestone") || self.distance_to(p) > REACH {
            return false;
        }
        self.start_job("clearing up", false, move |bot| async move {
            bot.dig(p).await;
            Ok(())
        });
        true
    }

    /// Who a name in an order means, for a duel: only people in view.
    pub fn sparring_partner(&self, name: &str) -> Option<Player> {
        self.find_player(name).filter(|p| !p.gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gift_is_read_word_by_word() {
        let known = ["gear", "dirt", "wood", "iron_ingot", "oak_log", "golden_apple", "enchanted_golden_apple", "diamond", "diamond_sword"];
        let reads = |text: &str, what: &str, count: i32, to: Option<&str>| {
            let args: Vec<&str> = text.split_whitespace().collect();
            assert_eq!(read_gift(&args, |n| known.contains(&n)), Gift { what: what.into(), count, to: to.map(Into::into) }, "give {text}");
        };
        reads("", "gear", 64, None);
        reads("Dirt", "dirt", 64, None);
        reads("dirt 0", "dirt", 64, None);
        reads("dirt 2.5", "dirt", 2, None);
        reads("dirt 5 007", "dirt", 5, Some("007"));
        reads("dirt all Steve", "dirt", 64, Some("Steve"));
        reads("gear please", "gear", 64, None);
        reads("nonsense 3 Steve", "nonsense", 3, Some("Steve"));
        reads("oak log", "oak_log", 64, None);
        reads("enchanted golden apple 2 Steve Two", "enchanted_golden_apple", 2, Some("Steve Two"));
        reads("diamond sword", "diamond_sword", 64, None);
        reads("diamond 3", "diamond", 3, None);
    }

    #[test]
    fn coordinates_can_be_from_here() {
        assert_eq!(coordinate("12.5", 3.0), Some(12.5));
        assert_eq!(coordinate("~", 3.0), Some(3.0));
        assert_eq!(coordinate("~-5", 3.0), Some(-2.0));
        assert_eq!(coordinate("inf", 3.0), None);
        assert_eq!(coordinate("x", 3.0), None);
    }
}
