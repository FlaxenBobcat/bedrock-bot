//! A bot that's on its own works through a list of goals, such as a home and then iron gear. Nothing is ticked off: each
//! time it takes the first one that isn't true in the world, so a home that's lost or a pickaxe that breaks is seen to
//! again. Whatever anyone orders comes first.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use serde_json::json;

use super::Bot;
use super::chests::is_chest;
use super::script::{unless, within};
use super::work::Outcome;

/// Ticks with nothing to do before we start after an order, and between one goal and the next.
const LEFT_ALONE: i64 = 2400;
const BETWEEN: i64 = 100;
/// Ticks between two looks.
const OFTEN: i64 = 40;
/// How long a goal is left alone when nothing came of it, in ticks. Meanwhile the next one on the list has its turn.
const FRUITLESS: i64 = 6000;
/// The longest we work on one before looking at the list again.
const LONGEST: u32 = 24000;
/// With less than this we look after ourselves first.
const HEALTHY: f64 = 14.0;
const FED: f64 = 8.0;
/// With so many slots of things for the chests we go and put them away.
const LOADED: usize = 12;
/// Farther from home than this, nights are spent on the way back.
const AT_HOME: f64 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Goal {
    Home,
    Meals,
    StoneTools,
    House,
    IronGear,
    Unload,
    SharedHome,
    Larder,
    Stock,
    DiamondGear,
}

/// In the order that they matter. Beds and more chests come after iron gear: they take a lot of wood and stone, all of which
/// goes faster with iron tools, and a bot in armour needn't stay in at night.
const LIST: [Goal; 10] = [
    Goal::Home,
    Goal::Meals,
    Goal::StoneTools,
    Goal::House,
    Goal::IronGear,
    Goal::Unload,
    Goal::SharedHome,
    Goal::Larder,
    Goal::Stock,
    Goal::DiamondGear,
];

impl Goal {
    fn told(self) -> &'static str {
        match self {
            Goal::Home => "being home for the night",
            Goal::Meals => "getting something to eat at home",
            Goal::StoneTools => "stone tools and a sword",
            Goal::House => "a house to begin with",
            Goal::SharedHome => "a home with a bed of its own",
            Goal::Unload => "putting things away at home",
            Goal::IronGear => "iron gear",
            Goal::Larder => "food for the chests",
            Goal::Stock => "chores and supplies at home",
            Goal::DiamondGear => "diamond gear",
        }
    }
}

#[derive(Default)]
pub struct Memory {
    /// The tick to look again.
    next: Cell<i64>,
    /// When we last ended one, and which order we'd had by then.
    last: Cell<Option<(i64, u64)>>,
    /// The one we're on, and the job's label for it.
    current: RefCell<Option<(Goal, String)>>,
    /// Those that came to nothing, and until when we leave them alone.
    rests: RefCell<BTreeMap<Goal, i64>>,
}

/// Whether the bot in this folder is on its own.
pub fn is_on(folder: &Path) -> bool {
    let text = fs::read_to_string(folder.join("goals.json")).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|v| v["on"] == true)
}

fn write_on(folder: &Path, on: bool) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    crate::replace_file(&folder.join("goals.json"), json!({ "on": on }).to_string())
}

/// The first goal to work on. `is_true`: whether it's so already.
fn first_open(list: &[Goal], rests: &BTreeMap<Goal, i64>, tick: i64, is_true: impl Fn(Goal) -> bool) -> Option<Goal> {
    list.iter().copied().find(|g| rests.get(g).is_none_or(|&until| until <= tick) && !is_true(*g))
}

impl Bot {
    /// `goals on`, `goals off`, or what they are.
    pub(super) fn order_goals(&self, args: &[&str]) {
        match args {
            [] => return self.say(self.goals_text()),
            ["on" | "off"] => {}
            _ => return self.usage("goals [on|off]"),
        }
        let on = args == ["on"];
        self.life.on_its_own.set(on);
        if let Err(e) = write_on(&self.life.settings.folder, on) {
            self.log(format!("I can't write down that my goals are {}: {e}", args[0]));
        }
        if on {
            self.life.stays_put.set(false);
            self.work.goals.rests.borrow_mut().clear();
            self.work.goals.last.set(Some((self.tick.get(), self.life.order())));
            // What we'd begun on for want of anything better can wait.
            if self.is_working() && !self.is_on_an_order() {
                self.end_job();
            }
            return self.say("I'll work on my own goals whenever I have no orders.");
        }
        if self.goal().is_some() {
            self.end_job();
        }
        self.say("I'll wait for orders from now on.");
    }

    /// The goal we're at work on.
    pub fn goal(&self) -> Option<&'static str> {
        let current = self.work.goals.current.borrow();
        let (goal, label) = current.as_ref()?;
        (self.job_label().as_deref() == Some(label)).then(|| goal.told())
    }

    /// Why we're doing what we're doing, if that's a goal of our own.
    pub(super) fn why_this_goal(&self) -> Option<String> {
        let goal = self.goal()?;
        Some(format!("I have no orders, so I'm working on the first of my own goals that isn't done yet: {goal}."))
    }

    fn goals_text(&self) -> String {
        if !self.life.on_its_own.get() {
            return "I wait for orders. Say \"goals on\" and I'll work on goals of my own when I have none.".into();
        }
        let open: Vec<&str> = self.goals_to_reach().into_iter().filter(|&g| !self.is_reached(g)).map(Goal::told).collect();
        match (self.goal(), open.is_empty()) {
            (Some(goal), _) => format!("I'm working on {goal}. Not done yet: {}.", open.join(", ")),
            (None, true) => "I've reached all of my goals for now.".into(),
            (None, false) => format!("Next on my own list: {}.", open.join(", ")),
        }
    }

    /// The list as it is for us: the one who looks after the food for many others does that before its own gear, and they don't at all.
    fn goals_to_reach(&self) -> Vec<Goal> {
        let mut list = LIST.to_vec();
        if self.cooks_for_many() {
            list.retain(|&g| g != Goal::Larder);
            let first = list.iter().position(|&g| g == Goal::IronGear).unwrap_or(0);
            list.insert(first, Goal::Larder);
        } else if self.has_cook() {
            list.retain(|&g| g != Goal::Larder);
        }
        list
    }

    /// Whether a goal is true now, as far as we can see. What's too far off to see is taken to be as we left it.
    fn is_reached(&self, goal: Goal) -> bool {
        let has = |material, kinds: &[&str]| kinds.iter().all(|k| self.has_at_least(material, k));
        let is_far = || self.home().is_some_and(|h| super::travel::apart(self.feet(), h) > AT_HOME);
        let has_home = self.home().is_some_and(|h| matches!(self.block_name(h), "" | "unknown") || is_chest(self.block_name(h)));
        match goal {
            // At night one walks about only with armour on.
            Goal::Home => !self.is_night() || !self.is_poorly_equipped() || !has_home || !is_far() || self.works_at_night(),
            Goal::Meals => !has_home || !self.should_eat_at_home(),
            Goal::StoneTools => has("stone", &["pickaxe", "axe", "sword"]),
            Goal::House => has_home,
            Goal::SharedHome => has_home && self.has_place_at_home(),
            Goal::Unload => !has_home || self.loot(None).len() < LOADED,
            Goal::IronGear => {
                let missing = self.gear_missing("iron", "iron");
                // Tools wear out while we finish our home, and stone ones do for that. Iron ones come after it.
                let can_wait = |token: &str| ["pickaxe", "axe", "shovel"].iter().any(|t| token.rsplit('_').next() == Some(t));
                missing.is_empty() || missing.iter().all(|m| can_wait(m.0)) && has("stone", &["pickaxe"]) && !self.is_reached(Goal::SharedHome)
            }
            Goal::Larder => !has_home || self.is_larder_full(),
            Goal::Stock => !has_home || !self.has_chores(),
            Goal::DiamondGear => self.gear_missing("diamond", "diamond").is_empty(),
        }
    }

    /// Whether we're on our own and still working towards a home and iron gear: what's only nice to have can wait until then,
    /// or until we get no further with those.
    pub(super) fn has_no_time_yet(&self) -> bool {
        let (rests, tick) = (self.work.goals.rests.borrow(), self.tick.get());
        let is_open = |g: &Goal| rests.get(g).is_none_or(|&until| until <= tick) && !self.is_reached(*g);
        self.life.on_its_own.get() && [Goal::House, Goal::IronGear, Goal::SharedHome].iter().any(is_open)
    }

    /// Whether to go on through the night without armour: on our own, with the tools to mine iron, and no iron gear yet.
    pub(super) fn works_at_night(&self) -> bool {
        let is_resting = self.work.goals.rests.borrow().get(&Goal::IronGear).is_some_and(|&until| until > self.tick.get());
        self.life.on_its_own.get() && !is_resting && self.is_poorly_equipped() && self.is_reached(Goal::StoneTools) && !self.is_reached(Goal::IronGear)
    }

    /// On its own and with nothing to do, starts on the next goal. Called every tick that there's no job. Returns whether
    /// it's on its own, and so finds its own work.
    pub(super) fn pursue_goals(self: &Rc<Self>) -> bool {
        if !self.life.on_its_own.get() {
            return false;
        }
        let (memory, tick) = (&self.work.goals, self.tick.get());
        if self.life.stays_put.get() || tick < memory.next.get() {
            return true;
        }
        memory.next.set(tick + OFTEN);
        if self.start_fresh() {
            return true;
        }
        // After an order whoever gave it may have another one.
        let goes_on = memory.last.get().is_none_or(|(_, then)| then == self.life.order());
        let is_idle = self.is_free() && self.duel_with().is_none() && self.idle_ticks() >= if goes_on { BETWEEN } else { LEFT_ALONE };
        let is_fit = self.health.get() >= HEALTHY && self.hunger.get() >= FED;
        if !is_idle || !is_fit || self.world.borrow().dimension != 0 {
            return true;
        }
        // Down in the rock the night makes no difference, and waiting for the day takes longer than dying does.
        let list = if self.works_at_night() && self.is_night() { vec![Goal::IronGear] } else { self.goals_to_reach() };
        let Some(goal) = first_open(&list, &memory.rests.borrow(), tick, |g| self.is_reached(g)) else {
            // Everything's done: there's always something to do about home.
            return false;
        };
        // Without armour the night is for sleeping, or for sitting it out.
        if !matches!(goal, Goal::Home | Goal::IronGear) && self.is_night() && self.is_poorly_equipped() {
            return true;
        }
        let label = format!("working on {}", goal.told());
        memory.current.replace(Some((goal, label.clone())));
        self.start_job(label, true, move |bot| async move {
            let is_over = || bot.tick.get() % OFTEN == 0 && (bot.is_past_help() || bot.is_needed_at_the_stove(goal));
            let result = within(LONGEST, unless(is_over, bot.work_on_goal(goal))).await.flatten();
            bot.mover.stop();
            bot.close_screen();
            bot.pack_up().await;
            let (memory, tick) = (&bot.work.goals, bot.tick.get());
            if let Some(Err(why)) = &result {
                bot.log(format!("My goal, {}, will have to wait: {why}", goal.told()));
            }
            if bot.is_reached(goal) {
                bot.log(format!("Reached a goal of mine: {}", goal.told()));
            // Each chore has a rest of its own.
            } else if result.is_some() && goal != Goal::Stock {
                memory.rests.borrow_mut().insert(goal, tick + FRUITLESS);
            }
            memory.last.set(Some((tick, bot.life.order())));
            Ok(())
        });
        true
    }

    /// Whether we've come to look after the food, with nothing to eat at home, while we're on something that can wait.
    fn is_needed_at_the_stove(&self, goal: Goal) -> bool {
        let can_wait = matches!(goal, Goal::Stock | Goal::DiamondGear) || goal == Goal::IronGear && self.cooks_for_many();
        can_wait && self.cooks_for_others() && !self.has_meals_at_home() && {
            let rests = self.work.goals.rests.borrow();
            rests.get(&Goal::Larder).is_none_or(|&until| until <= self.tick.get())
        }
    }

    async fn work_on_goal(self: &Rc<Self>, goal: Goal) -> Outcome {
        match goal {
            Goal::Home => return self.go_to_chests().await,
            Goal::Meals => return self.eat_at_home().await,
            Goal::Larder => return self.fill_larder().await,
            Goal::House => return self.settle_in(true).await,
            Goal::SharedHome => return self.settle_in(false).await,
            Goal::Stock => return self.help_at_home().await,
            Goal::Unload => {
                self.go_to_chests().await?;
                self.put_away(None).await;
                return Ok(());
            }
            _ => {}
        }
        // Nothing is taken from around home.
        let _away = self.home().map(|home| self.work.chores.keep_off(home));
        match goal {
            Goal::StoneTools => {
                let missing = ["stone_sword", "stone_pickaxe", "stone_axe"].into_iter().filter(|t| !self.has_at_least("stone", &t[6..]));
                self.obtain_all(missing.map(|t| (t, 1)).collect()).await
            }
            Goal::IronGear => self.gear("iron").await,
            Goal::DiamondGear => self.gear("diamond").await,
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_on_the_first_that_is_not_true() {
        let none = BTreeMap::new();
        let true_ones = |all: &'static [Goal]| move |g: Goal| all.contains(&g);
        assert_eq!(first_open(&LIST, &none, 0, true_ones(&[Goal::Home, Goal::Meals])), Some(Goal::StoneTools));
        assert_eq!(first_open(&LIST, &none, 0, true_ones(&[Goal::Home, Goal::Meals, Goal::StoneTools, Goal::Unload])), Some(Goal::House));
        // One that was reached before and isn't any more has its turn again.
        assert_eq!(first_open(&LIST, &none, 0, |g| g != Goal::StoneTools), Some(Goal::StoneTools));
        assert_eq!(first_open(&LIST, &none, 0, |_| true), None);
    }

    #[test]
    fn what_came_to_nothing_waits() {
        let rests = BTreeMap::from([(Goal::StoneTools, 100)]);
        let is_true = |g| matches!(g, Goal::Home | Goal::Meals);
        assert_eq!(first_open(&LIST, &rests, 50, is_true), Some(Goal::House));
        assert_eq!(first_open(&LIST, &rests, 100, is_true), Some(Goal::StoneTools));
    }

    #[test]
    fn is_remembered_in_its_folder() {
        let folder = std::env::temp_dir().join(format!("goals-{}", std::process::id()));
        assert!(!is_on(&folder), "off until it's turned on");
        write_on(&folder, true).unwrap();
        assert!(is_on(&folder));
        write_on(&folder, false).unwrap();
        assert!(!is_on(&folder));
        fs::remove_dir_all(folder).unwrap();
    }
}
