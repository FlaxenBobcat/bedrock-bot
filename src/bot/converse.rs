//! Talking with a bot in ordinary sentences. `talk` reads the words; this decides which bot answers, does what was asked
//! for one thing after another, and answers questions.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use super::Bot;
use super::life::End;
use super::orders::NO_HOME;
use super::talk::{self, Address, Doubt, Ears, Heard, Order, Question};
use crate::proto::Pos;

/// How long what someone says is taken for an answer to our question: a minute.
const ANSWER_WITHIN: i64 = 1200;
/// What fits in a line of chat and can still be read at a glance.
const MOST_SAID: usize = 240;
const WHO: &str = "I don't know who you are in the game. Use a player's name instead of \"me\" or \"here\".";
const KEEP_IT: &str = "I don't know your player name, so I'll keep it.";
const SKIP_IT: &str = "I don't know your player name, so I'll leave you out of it.";
const KEEP_HERE: &str = "I don't know your player name or where home is, so I'll keep it here.";
const SKIP_HOME: &str = "I don't know where home is, so I'll leave that out.";

/// What talking leaves behind, also for another connection.
#[derive(Default)]
pub struct Memory {
    agenda: RefCell<Agenda>,
    /// Our unanswered questions.
    open: RefCell<Vec<Open>>,
    /// Why we last stopped.
    pub stopped: RefCell<String>,
}

/// What's left to do of a sentence.
#[derive(Default)]
struct Agenda {
    rest: VecDeque<Order>,
    by: String,
    quiet: bool,
    /// The number of the order the step before began.
    order: u64,
    /// The chest that was near when it was said, for "get some wood and put it in the chest": by then we may be far off.
    chest: Option<Pos>,
}

struct Open {
    by: String,
    doubt: Doubt,
    until: i64,
}

/// What one step of a sentence comes to.
#[derive(Debug, PartialEq)]
enum Todo {
    /// The words of an order, and whom it's for.
    Order(Vec<String>, String),
    /// A question that came with the orders.
    Answer(Question),
    /// We have it already.
    Nothing,
}

fn todo(step: &[String], by: &str, has: impl Fn(&str) -> i32) -> Todo {
    let Some((name, args)) = step.split_first() else { return Todo::Nothing };
    let args: Vec<String> = args
        .iter()
        .map(|a| match a.as_str() {
            "@me" => by.to_owned(),
            "@home" => "home".to_owned(),
            _ => a.clone(),
        })
        .collect();
    match (name.as_str(), args.as_slice()) {
        ("fetch", [token, count]) => {
            let missing = count.parse::<i32>().unwrap_or_default() - has(token);
            if missing > 0 { Todo::Order(vec!["fetch".into(), token.clone(), missing.to_string()], by.into()) } else { Todo::Nothing }
        }
        ("ask", [what]) => Question::named(what).map_or(Todo::Nothing, Todo::Answer),
        // `come` is for whoever gives it, so it has to come from the one we're to go to.
        ("come", [who]) => Todo::Order(vec!["come".into()], who.clone()),
        _ => Todo::Order(std::iter::once(name.clone()).chain(args).collect(), by.into()),
    }
}

/// For an order from a page when we don't know which player wrote it: what's left once we drop everything that needs
/// to know, or a home we don't have. Also the sentence that says so.
fn without_me(orders: Vec<Order>, has_home: bool) -> (Vec<Order>, Option<&'static str>) {
    let sets_home = |o: &Order| o.first().is_some_and(|name| name == "home");
    let has_home = has_home || orders.iter().any(sets_home);
    let needs_home = |o: &Order| !has_home && o.iter().any(|a| a == "@home");
    let (dropped, left): (Vec<Order>, Vec<Order>) = orders.into_iter().partition(|o| needs_home(o) || o.iter().any(|a| a == "@me"));
    let kept = dropped.iter().any(|o| o[0] == "give");
    let note = match (dropped.iter().any(needs_home), kept) {
        _ if dropped.is_empty() => None,
        (true, true) => Some(KEEP_HERE),
        (true, false) => Some(SKIP_HOME),
        (false, true) if dropped.iter().all(|o| o[0] == "give") => Some(KEEP_IT),
        (false, _) => Some(SKIP_IT),
    };
    (left, note)
}

/// Why a sentence can't be done, so that we say so before we begin and not halfway.
fn trouble(orders: &[Order], mut has_home: bool) -> Option<&'static str> {
    for order in orders {
        if !has_home && order.iter().any(|a| a == "@home") {
            return Some(NO_HOME);
        }
        has_home |= order.first().is_some_and(|name| name == "home");
    }
    None
}

/// Whether it goes on until we're told to stop.
fn never_ends(order: &[String]) -> bool {
    match order.first().map(String::as_str) {
        Some("follow" | "guard") => true,
        Some("fish") => order.len() < 2,
        Some("farm") => order.len() < 3,
        _ => false,
    }
}

/// What goes on for good comes last, or nothing after it would ever be done.
fn arranged(orders: Vec<Order>) -> VecDeque<Order> {
    let (endless, ending): (Vec<Order>, Vec<Order>) = orders.into_iter().partition(|o| never_ends(o));
    ending.into_iter().chain(endless).collect()
}

/// Of the bots online, the first by name answers when nobody in particular is asked. HelperBot has a prefix to itself.
fn is_first(me: &str, bots: &[String], sender: &str) -> bool {
    let (me, sender) = (me.to_lowercase(), sender.to_lowercase());
    me == "helperbot" || !bots.iter().map(|b| b.to_lowercase()).any(|b| b < me && b != "helperbot" && b != sender)
}

pub(super) fn clipped(text: String) -> String {
    if text.chars().count() <= MOST_SAID {
        return text;
    }
    let start: String = text.chars().take(MOST_SAID).collect();
    format!("{} and more.", start.rsplit_once(", ").map_or(start.as_str(), |s| s.0))
}

impl Bot {
    /// Lets `talk` ask what it needs to know about the world.
    pub(super) fn listening<T>(&self, hear: impl FnOnce(&Ears) -> T) -> T {
        let planner = self.planner();
        let item = |words: &str| planner.as_ref().and_then(|p| p.token_for(words));
        let players: Vec<String> = self.roster.borrow().iter().map(|r| r.1.clone()).filter(|n| !self.is_my_name(n)).collect();
        hear(&Ears { item: &item, players: &players, places: &self.place_names() })
    }

    fn is_my_name(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case(&self.life.settings.username) || name.eq_ignore_ascii_case(&self.life.player())
    }

    /// Something said that isn't a command as `help` lists them. `quiet`: typed on a page or in a file. Gives false for
    /// what was typed as a command and makes no sense as a sentence either, so that the command can say how it goes.
    pub(super) fn converse(self: &Rc<Self>, sender: &str, message: &str, quiet: bool, is_command: bool) -> bool {
        let mine = [self.life.settings.username.clone(), self.life.player().to_string()];
        let by_bot = !quiet && self.life.friends.include(sender);
        let (address, rest) = self.listening(|ears| talk::address(message, &self.life.settings.command_prefix, &mine, ears.players, by_bot));
        if address == Address::Other {
            return true;
        }
        // On a page or in a file it can only be meant for us.
        let is_spoken_to = quiet || address != Address::NotAtAll;
        if !quiet && !self.life.listeners.include(sender) {
            if is_spoken_to {
                self.log(format!("Ignored an order from {sender}, who is not on the list of players to listen to."));
            }
            return true;
        }
        let open = self.take_question(sender);
        if let Some(open) = &open
            && let Some(heard) = self.listening(|ears| talk::answer(&open.doubt, &rest, ears))
        {
            self.act(heard, sender, message, quiet);
            return true;
        }
        if !is_spoken_to {
            self.life.talk.open.borrow_mut().extend(open);
            return true;
        }
        let heard = self.listening(|ears| talk::understand(&rest, ears));
        if is_command && matches!(heard, Heard::Unknown(_)) {
            return false;
        }
        // All of them stop, whoever was meant.
        let is_stop = matches!(&heard, Heard::Do(orders) if orders.iter().filter(|o| !talk::is_question(o)).all(|o| o[..] == ["stop"]));
        if address == Address::Nobody && !quiet && !is_stop && !self.answers_first(sender) {
            return true;
        }
        self.act(heard, sender, message, quiet);
        true
    }

    fn answers_first(&self, sender: &str) -> bool {
        let bots: Vec<String> = self.roster.borrow().iter().map(|r| r.1.clone()).filter(|n| self.life.friends.include(n)).collect();
        is_first(&self.life.player(), &bots, sender)
    }

    fn take_question(&self, by: &str) -> Option<Open> {
        let mut open = self.life.talk.open.borrow_mut();
        open.retain(|q| q.until > self.tick.get());
        let at = open.iter().position(|q| q.by.eq_ignore_ascii_case(by))?;
        Some(open.remove(at))
    }

    /// Asks someone whether we should do something for them, unless we're waiting for an answer from them already.
    pub fn offer(&self, to: &str, doubt: Doubt) -> bool {
        let tick = self.tick.get();
        if self.life.talk.open.borrow().iter().any(|q| q.until > tick && q.by.eq_ignore_ascii_case(to)) {
            return false;
        }
        self.say(doubt.question);
        self.life.talk.open.borrow_mut().push(Open { by: to.into(), doubt, until: tick + ANSWER_WITHIN });
        true
    }

    /// Forgets what we've asked someone, who has moved on.
    pub(super) fn drop_question(&self, by: &str) {
        self.take_question(by);
    }

    fn act(self: &Rc<Self>, heard: Heard, by: &str, message: &str, quiet: bool) {
        self.log(format!("Said by {by}: {message}"));
        self.life.quiet.set(quiet);
        match heard {
            // Noting a place takes no time, so whatever else was to be done stays to be done.
            Heard::Do(orders) if orders.iter().all(|o| talk::is_passing(o)) => {
                for step in &orders {
                    match todo(step, by, |token| self.count(token)) {
                        Todo::Order(words, whom) => {
                            let Some((name, args)) = words.split_first() else { continue };
                            self.order(name, &args.iter().map(String::as_str).collect::<Vec<_>>(), &whom);
                        }
                        Todo::Answer(question) => self.reply_to(question, by),
                        Todo::Nothing => {}
                    }
                }
            }
            Heard::Do(orders) => {
                let (orders, note) = if by.is_empty() { without_me(orders, self.home().is_some()) } else { (orders, None) };
                if orders.is_empty() {
                    return self.say(if note == Some(SKIP_HOME) { NO_HOME } else { WHO });
                }
                if let Some(why) = trouble(&orders, self.home().is_some()) {
                    return self.say(why);
                }
                let chest = self.find_chest(self.find_player(by).map_or(self.position.get(), |p| p.pos));
                *self.life.talk.agenda.borrow_mut() = Agenda { rest: arranged(orders), by: by.into(), quiet, order: 0, chest };
                self.next_step();
                if let Some(note) = note {
                    // Ahead of what's being done: a page only shows the last thing said.
                    let said = self.life.last_reply.take();
                    self.life.last_reply.replace(format!("{note} {said}").trim_end().to_owned());
                    self.log(note);
                }
            }
            Heard::Ask(question) => self.reply_to(question, by),
            Heard::Chat(reply) => self.say(reply),
            Heard::Unclear(doubt) => {
                self.say(doubt.question);
                let until = self.tick.get() + ANSWER_WITHIN;
                self.life.talk.open.borrow_mut().push(Open { by: by.into(), doubt, until });
            }
            Heard::Unknown(why) => self.say(why),
        }
    }

    /// Begins the next thing a sentence asked for.
    fn next_step(self: &Rc<Self>) {
        loop {
            let (step, by, quiet) = {
                let mut agenda = self.life.talk.agenda.borrow_mut();
                let Some(step) = agenda.rest.pop_front() else { return };
                (step, agenda.by.clone(), agenda.quiet)
            };
            self.life.quiet.set(quiet);
            match todo(&step, &by, |token| self.count(token)) {
                Todo::Nothing => {}
                Todo::Answer(question) => self.reply_to(question, &by),
                Todo::Order(words, whom) => {
                    let Some((name, args)) = words.split_first() else { continue };
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    // Nobody in the game is asking on a page, so a duel can't be accepted for a person from there.
                    let whom = if quiet && name == "duel" { "" } else { &whom };
                    let before = self.life.order();
                    self.order(name, &args, whom);
                    // A question is over when it's asked.
                    if self.life.order() != before {
                        self.life.talk.agenda.borrow_mut().order = self.life.order();
                        return;
                    }
                }
            }
        }
    }

    /// The chest that was near when the sentence was said that we're carrying out.
    pub(super) fn chest_meant(&self) -> Option<Pos> {
        let agenda = self.life.talk.agenda.borrow();
        agenda.chest.filter(|_| agenda.order == self.life.order())
    }

    /// Goes on with the rest of a sentence when the step before is over.
    pub(super) fn mind_agenda(self: &Rc<Self>) {
        if self.is_dead.get() || !self.is_here.get() || self.resume_at.get().is_some() {
            return;
        }
        let end = {
            let agenda = self.life.talk.agenda.borrow();
            if agenda.rest.is_empty() {
                return;
            }
            let progress = self.life.progress.borrow();
            // None: we've been told something else since.
            let end = if progress.order == agenda.order { progress.end.clone().map(Some) } else { Some(None) };
            let Some(end) = end else { return };
            end
        };
        match end {
            Some(End::Done(_)) => self.next_step(),
            Some(_) => self.leave_the_rest(),
            None => drop(self.life.talk.agenda.take()),
        }
    }

    /// A step failed. What was only asked is still answered.
    fn leave_the_rest(&self) {
        let Agenda { rest, by, quiet, .. } = self.life.talk.agenda.take();
        self.life.quiet.set(quiet);
        let (questions, orders): (Vec<Order>, Vec<Order>) = rest.into_iter().partition(|o| talk::is_question(o));
        if !orders.is_empty() {
            self.say("So I'll leave the rest.");
        }
        for step in &questions {
            if let Todo::Answer(question) = todo(step, &by, |token| self.count(token)) {
                self.reply_to(question, &by);
            }
        }
    }

    fn reply_to(&self, question: Question, by: &str) {
        match question {
            Question::Help => self.say_help(),
            question => self.say(self.answer_to(question, by)),
        }
    }

    fn answer_to(&self, question: Question, by: &str) -> String {
        match question {
            Question::Doing => self.doing(),
            Question::How => self.status_text(false),
            Question::Bag => clipped(self.bag.describe(true)),
            Question::Places => clipped(self.places_text()),
            Question::Why => self.why_stopped(),
            Question::Where => {
                let at = self.feet();
                let far = self.find_player(by).map(|p| {
                    let blocks = super::walk::distance(p.pos, self.position.get()).round();
                    format!(", {blocks} block{} from you", if blocks == 1.0 { "" } else { "s" })
                });
                format!("I'm at {}, {}, {}{}.", at.x, at.y, at.z, far.unwrap_or_default())
            }
            // It's said as a list of its own.
            Question::Help => String::new(),
        }
    }

    fn doing(&self) -> String {
        let task = self.describe_task();
        let now = match self.job_label().filter(|_| !self.is_dead.get()) {
            Some(job) if self.goal().is_some() => format!("I'm {job}, one of my own goals. {task}."),
            Some(job) => format!("Job: {job}. {task}."),
            None => format!("{task}."),
        };
        match self.life.talk.agenda.borrow().rest.len() {
            0 => now,
            more => format!("{now} Then {more} more."),
        }
    }

    fn why_stopped(&self) -> String {
        if let Some(goal) = self.why_this_goal() {
            return goal;
        }
        if self.is_working() || !self.course.is_idle() || self.course.following().is_some() {
            return format!("I haven't stopped. {}", self.doing());
        }
        let why = self.life.talk.stopped.borrow().clone();
        if why.is_empty() { "I haven't been given anything to do yet.".into() } else { why }
    }

    /// A sentence typed on a page, and what we answer.
    pub(super) fn tell(self: &Rc<Self>, text: &str) -> String {
        // Whoever types it is taken for the one player we listen to who's online.
        let online: Vec<String> = self.roster.borrow().iter().map(|r| r.1.clone()).collect();
        let mut listened = online.into_iter().filter(|n| self.life.listeners.include(n) && !self.life.friends.include(n));
        let by = listened.next().filter(|_| listened.next().is_none()).unwrap_or_default();
        self.life.quiet.set(true);
        self.life.last_reply.borrow_mut().clear();
        self.converse(&by, text, true, false);
        self.life.last_reply.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn order(text: &str, by: &str) -> Todo {
        Todo::Order(step(text), by.into())
    }

    #[test]
    fn a_step_becomes_an_order() {
        let has = |token: &str| if token == "log" { 6 } else { 0 };
        assert_eq!(todo(&step("fetch log 16"), "Alex", has), order("fetch log 10", "Alex"));
        assert_eq!(todo(&step("fetch log 4"), "Alex", has), Todo::Nothing);
        assert_eq!(todo(&step("give log 4 @me"), "Alex", has), order("give log 4 Alex", "Alex"));
        assert_eq!(todo(&step("come @me"), "Alex", has), order("come", "Alex"));
        assert_eq!(todo(&step("come Steve"), "Alex", has), order("come", "Steve"));
        assert_eq!(todo(&step("goto @home"), "Alex", has), order("goto home", "Alex"));
        assert_eq!(todo(&step("get log 4"), "", has), order("get log 4", ""));
    }

    #[test]
    fn what_cannot_be_done_is_said_at_once() {
        let said = |text: &str, has_home: bool| trouble(&text.split("; ").map(step).collect::<Vec<_>>(), has_home);
        assert_eq!(said("fetch log 16; goto @home; give log 16 @me", false), Some(NO_HOME));
        assert_eq!(said("fetch log 16; goto @home; give log 16 @me", true), None);
        assert_eq!(said("home; goto @home", false), None);
    }

    #[test]
    fn with_nobody_to_mean_by_me_things_are_kept() {
        let left = |text: &str| {
            let (orders, note) = without_me(text.split("; ").map(step).collect(), false);
            (orders.iter().map(|o| o.join(" ")).collect::<Vec<_>>().join("; "), note)
        };
        assert_eq!(left("fetch log 16; give log 16 @me"), ("fetch log 16".into(), Some(KEEP_IT)));
        assert_eq!(left("fetch log 16; goto @home; give log 16 @me"), ("fetch log 16".into(), Some(KEEP_HERE)));
        assert_eq!(left("get log 4; goto @home"), ("get log 4".into(), Some(SKIP_HOME)));
        assert_eq!(left("home; goto @home"), ("home; goto @home".into(), None), "home is set first");
        assert_eq!(left("get log 4; come @me"), ("get log 4".into(), Some(SKIP_IT)));
        assert_eq!(left("come @me"), (String::new(), Some(SKIP_IT)), "nothing left to do");
        assert_eq!(left("get log 4; give log 4 Alex"), ("get log 4; give log 4 Alex".into(), None));
    }

    #[test]
    fn a_question_waits_for_its_turn() {
        assert_eq!(todo(&step("ask where"), "Alex", |_| 0), Todo::Answer(Question::Where));
        assert_eq!(todo(&step("ask nonsense"), "Alex", |_| 0), Todo::Nothing);
    }

    #[test]
    fn what_never_ends_comes_last() {
        let arranged = arranged(vec![step("follow @me"), step("get log 4"), step("fish"), step("fish 3"), step("farm wheat"), step("come @me")]);
        let said: Vec<String> = arranged.iter().map(|o| o.join(" ")).collect();
        assert_eq!(said, ["get log 4", "fish 3", "come @me", "follow @me", "fish", "farm wheat"]);
    }

    #[test]
    fn one_bot_answers_for_all() {
        let bots: Vec<String> = ["TestBotB", "HelperBot", "TestBotA", "Zed"].map(String::from).into();
        assert!(is_first("TestBotA", &bots, "Alex"));
        assert!(!is_first("TestBotB", &bots, "Alex"));
        assert!(is_first("TestBotB", &bots, "testbota"), "the one who asks doesn't answer");
        assert!(is_first("HelperBot", &bots, "Alex"));
    }

    #[test]
    fn a_long_answer_is_cut_between_things() {
        assert_eq!(clipped("Holding: nothing.".into()), "Holding: nothing.");
        let long = clipped(format!("Carrying: {}.", vec!["cobblestone x64"; 30].join(", ")));
        assert!(long.chars().count() <= MOST_SAID + 10 && long.ends_with("cobblestone x64 and more."), "{long}");
    }
}
