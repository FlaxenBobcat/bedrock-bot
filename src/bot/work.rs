//! Running jobs. A job is a script; each tick the bot asks it for the next step, so it simply pauses while the bot
//! fights or eats.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::Weak;
use std::time::Instant;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::hands::GONE_AFTER;
use super::life::End;
use super::planner::Token;
use super::script::{Next, Script, Step, until, wait};
use super::travel::apart;
use super::walk::feet_of;
use crate::game::blueprint::Blueprint;
use crate::mistake;
use crate::path::ladders::Ladder;
use crate::proto::packets::Item;
use crate::proto::{Pos, Vec3};

/// A job can't go on, for a reason worth telling.
#[derive(Clone, Debug, PartialEq)]
pub enum GiveUp {
    /// There's no room left in the bag.
    Full,
    /// We've said why already.
    Told,
    Because(String),
    /// These can't be had from the ground, or from animals. There may be other ways to get them.
    OutOf {
        why: String,
        gather: Vec<Token>,
        hunt: Vec<Token>,
    },
}

impl GiveUp {
    pub fn because<T>(why: impl Into<String>) -> Result<T, GiveUp> {
        Err(GiveUp::Because(why.into()))
    }
}

impl std::fmt::Display for GiveUp {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            GiveUp::Full => "my inventory is full",
            GiveUp::Told => "I said why",
            GiveUp::Because(why) | GiveUp::OutOf { why, .. } => why,
        })
    }
}

pub type Outcome<T = ()> = Result<T, GiveUp>;

type Make = Rc<dyn Fn(Rc<Bot>) -> Script<Outcome>>;

/// What it takes to begin a job from the top, also for another connection of the same bot.
#[derive(Clone)]
pub struct Again {
    label: Rc<str>,
    /// A small errand: only its failure is worth announcing.
    quiet: bool,
    /// A long job that says for itself how it went: quiet, but gone on with after a lost connection.
    keeps: bool,
    make: Make,
    /// The order it carries out, by number.
    order: Option<u64>,
}

struct Job {
    again: Again,
    run: Option<Script<Outcome>>,
    began: Instant,
}

/// Deaths count for this long.
const LATELY: i64 = 12000;

/// Whether we've died around there more than once.
fn is_deadly(deaths: &[(Pos, i64)], place: Pos) -> bool {
    deaths.iter().filter(|d| apart(d.0, place) < 32.0).count() > 1
}

/// The ticks between the bag being emptied and our hearing of the death that did it, at the very most.
const JUST_NOW: i64 = 100;

/// Whether there was anything to drop when we died: the bag may have been emptied already.
fn had_things(last_carried: i64, now: i64) -> bool {
    last_carried > 0 && now - last_carried <= JUST_NOW
}

/// About how far we get in a tick, with the odd detour.
const PACE: f64 = 0.15;

/// Whether things dropped `ago` ticks ago can still lie there by the time we've walked `away` blocks.
fn can_still_be_there(ago: i64, away: f64) -> bool {
    (ago as f64) + away / PACE < GONE_AFTER as f64
}

/// What jobs remember.
#[derive(Default)]
pub struct Work {
    job: RefCell<Option<Job>>,
    status: RefCell<String>,
    /// Blocks that couldn't be reached, and the tick to try again.
    pub skip: RefCell<FxHashMap<Pos, i64>>,
    /// The same for things lying about.
    pub lost: RefCell<FxHashMap<u64, i64>>,
    /// So many of the blocks we carry aren't for building with just now.
    pub(super) keep: Cell<u32>,
    /// The last tick there was anything in the bag. The server empties it before it says that we've died.
    carried: Cell<i64>,
    /// The crafting table we've put down ourselves.
    pub table: Cell<Option<Pos>>,
    /// Baby animals, by their unique ids.
    pub young: RefCell<FxHashSet<i64>>,
    /// Sheep without their wool, and animals that belong to someone, by their runtime ids.
    pub shorn: RefCell<FxHashSet<u64>>,
    pub owned: RefCell<FxHashSet<u64>>,
    /// The time of day, and the tick we heard it.
    pub time: Cell<Option<(i32, i64)>>,
    /// Whether it's always the same time, and which of the world's clocks we go by.
    pub(super) is_time_still: Cell<bool>,
    pub(super) clock: Cell<Option<u64>>,
    /// Where and when we died lately, and what of.
    deaths: RefCell<Vec<(Pos, i64)>>,
    pub(super) cause: RefCell<String>,
    pub gather: super::gather::Memory,
    pub(super) pens: super::pens::Memory,
    pub(super) trading: super::trade::Memory,
    pub(super) pets: super::tame::Memory,
    pub(super) horn: super::raid::Horn,
    /// What building has taught about which click gives which block.
    pub lessons: RefCell<super::build::aim::Lessons>,
    pub(super) watch: super::watch::Watch,
    pub(super) house: super::housekeeping::House,
    /// What we're building with next, and how many of it: not to be thrown away or put in a chest.
    pub(super) needed: RefCell<Vec<(Token, i32)>>,
    /// What we last made room for, so not to be thrown away on the way.
    pub(super) after: RefCell<Vec<Token>>,
    /// The tick from which we may look again for something to throw away before we dig.
    pub(super) shed_next: Cell<i64>,
    /// What may be dug on the way in the building we're at work on.
    pub(super) opens: RefCell<Option<crate::path::router::Opens>>,
    /// What may be broken even of what's finished, when there's no other way out.
    pub(super) breaks: RefCell<Option<crate::path::router::Opens>>,
    /// Whether we're on the way to what's left of a building, and may turn round when others will do for it.
    pub(super) turns_round: Cell<bool>,
    /// Where the chests by the building site are.
    pub(super) yard: Cell<Option<Pos>>,
    pub(super) chores: super::chores::Chores,
    pub(super) sentry: super::sentry::Memory,
    pub(super) upgrade: super::upgrade::Memory,
    pub(super) goals: super::goals::Memory,
    pub(super) fresh: super::fresh::Memory,
    pub(super) greet: super::greet::Memory,
    pub(super) alongside: super::alongside::Memory,
    pub(super) backoff: super::backoff::Memory,
    pub(super) repairs: super::repair::Memory,
    pub(super) stumps: super::trees::Stumps,
    /// The tick to look again for something to throw away.
    pub(super) clutter_next: Cell<i64>,
    /// The tick from which a builder with a full bag may go to the chests by the site again.
    pub(super) store_next: Cell<i64>,
    /// What we've put down to stand on or to walk over, and haven't taken back yet.
    pub(super) steps: RefCell<Vec<Pos>>,
    /// The ladders around us, and when we looked.
    pub(super) climbs: RefCell<(i64, Rc<[Ladder]>)>,
    /// What the bots here put down that the plan doesn't want, and when we looked.
    pub(super) loose: RefCell<(i64, Rc<FxHashSet<Pos>>)>,
    /// The plan we're building and its lowest corner, to tell those from what belongs there.
    pub(super) plan: RefCell<(Weak<Blueprint>, Pos)>,
    /// The tick from which we may take the shared stairs again.
    pub(super) stairs_next: Cell<i64>,
    /// The tick from which we may try again to get to the layers we build at.
    pub(super) level_next: Cell<i64>,
    /// The block we've begun to dig, and from which side.
    pub(super) digging: Cell<Option<(Pos, i32)>>,
    /// The last spot whose light we have seen to.
    pub(super) light_seen: Cell<Option<Pos>>,
    /// We're lighting a whole area, by a plan.
    pub(super) lighting: Cell<bool>,
}

impl Bot {
    pub fn is_working(&self) -> bool {
        self.work.job.borrow().is_some()
    }

    pub fn job_label(&self) -> Option<Rc<str>> {
        self.work.job.borrow().as_ref().map(|j| j.again.label.clone())
    }

    /// Whether somebody told us to do the job we're on.
    pub(super) fn is_on_an_order(&self) -> bool {
        self.work.job.borrow().as_ref().is_some_and(|j| j.again.order.is_some())
    }

    /// Whether what we do is up to us. On a job of our own we may well be on our way somewhere.
    pub(super) fn has_no_orders(&self) -> bool {
        if self.is_working() { !self.is_on_an_order() } else { self.is_free() }
    }

    /// How long the job has been going on.
    pub fn job_seconds(&self) -> u64 {
        self.work.job.borrow().as_ref().map_or(0, |j| j.began.elapsed().as_secs())
    }

    /// What the job is doing right now.
    pub fn job_status(&self) -> String {
        self.work.status.borrow().clone()
    }

    pub fn start_job<F>(self: &Rc<Self>, label: impl Into<String>, quiet: bool, make: impl Fn(Rc<Bot>) -> F + 'static)
    where
        F: Future<Output = Outcome> + 'static,
    {
        self.begin(label.into(), quiet, false, make);
    }

    /// A long job that reports how it went by itself.
    pub fn start_task<F>(self: &Rc<Self>, label: impl Into<String>, make: impl Fn(Rc<Bot>) -> F + 'static)
    where
        F: Future<Output = Outcome> + 'static,
    {
        self.begin(label.into(), true, true, make);
    }

    fn begin<F>(self: &Rc<Self>, label: String, quiet: bool, keeps: bool, make: impl Fn(Rc<Bot>) -> F + 'static)
    where
        F: Future<Output = Outcome> + 'static,
    {
        let make: Make = Rc::new(move |bot| Script::new(make(bot)));
        // Getting ready to guard someone isn't all of that order.
        let order = self.ordering.get().filter(|_| self.course.ward().is_none());
        self.start_again(Again { label: label.into(), quiet, keeps, make, order });
    }

    pub fn start_again(self: &Rc<Self>, again: Again) {
        self.end_job();
        self.get_up();
        self.work.skip.borrow_mut().clear();
        let run = Some((again.make)(self.clone()));
        *self.work.job.borrow_mut() = Some(Job { again, run, began: Instant::now() });
    }

    /// Does an errand, and then goes on with whatever job there was, from the top.
    pub fn first<F>(self: &Rc<Self>, label: impl Into<String>, errand: impl Fn(Rc<Bot>) -> F + 'static)
    where
        F: Future<Output = Outcome> + 'static,
    {
        let Some(job) = self.work.job.take() else { return self.start_job(label, false, errand) };
        let make = job.again.make.clone();
        // The script tidies up after itself when it goes, so it has to be out of its cell by then.
        drop(job.run);
        self.mover.stop();
        self.moves.stop();
        self.close_screen();
        let bot = self.clone();
        let run = Script::new(async move {
            // The errand says how it went itself.
            let _ = errand(bot.clone()).await;
            make(bot).await
        });
        *self.work.job.borrow_mut() = Some(Job { run: Some(run), ..job });
    }

    /// Ends the job, and gives what it takes to go on with it in the next connection. Small errands aren't worth that.
    pub fn take_job(&self) -> Option<Again> {
        let again = self.work.job.borrow().as_ref().map(|j| j.again.clone()).filter(|a| !a.quiet || a.keeps);
        self.end_job();
        again
    }

    pub(super) fn end_job(&self) {
        self.work.watch.reset();
        // The script tidies up after itself when it goes, so it has to be out of its cell by then.
        let job = self.work.job.take();
        drop(job);
        self.work.gather.farming.set(false);
        self.work.gather.dressing.set(false);
        self.work.gather.pick.set(0);
        self.work.needed.take();
        self.work.yard.set(None);
    }

    pub fn stop_job(&self) {
        self.end_job();
        self.work.status.borrow_mut().clear();
        self.close_screen();
    }

    /// Begins the job again from the top, keeping what it has learned about what to leave alone.
    pub(super) fn start_over(self: &Rc<Self>) {
        let Some(job) = self.work.job.take() else { return };
        let make = job.again.make.clone();
        drop(job.run);
        self.close_screen();
        self.mover.stop();
        let run = make(self.clone());
        *self.work.job.borrow_mut() = Some(Job { run: Some(run), ..job });
    }

    /// Called every tick.
    pub fn note_bag(&self) {
        if self.bag.items().iter().any(|i| !i.is_empty()) {
            self.work.carried.set(self.tick.get());
        }
    }

    /// After dying everything has changed: begins the job again from the top.
    pub fn restart_job(self: &Rc<Self>, died_at: Vec3) {
        self.work.table.set(None);
        let place = feet_of(died_at);
        self.work.deaths.borrow_mut().push((place, self.tick.get()));
        self.note_bag();
        let lost = had_things(self.work.carried.get(), self.tick.get()).then_some(place);
        let died = self.tick.get();
        let dimension = self.world.borrow().dimension;
        let fetch = move |bot: Rc<Bot>| async move {
            until(200, || bot.health.get() > 0.0).await;
            wait(20).await;
            // With "keep inventory" on there's nothing to go back for.
            if let Some(place) = lost.filter(|_| bot.world.borrow().dimension == dimension)
                && bot.bag.items().iter().all(Item::is_empty)
            {
                bot.go_back_for(place, died).await;
            }
        };
        let Some(job) = self.work.job.take() else {
            // Whoever dies while following someone or doing nothing wants its things back as well.
            if lost.is_some() && self.life.settings.auto_respawn {
                self.start_job("fetching my things", true, move |bot| async move {
                    fetch(bot).await;
                    Ok(())
                });
            }
            return;
        };
        let make = job.again.make.clone();
        let bot = self.clone();
        drop(job.run);
        let run = Script::new(async move {
            fetch(bot.clone()).await;
            make(bot).await
        });
        *self.work.job.borrow_mut() = Some(Job { run: Some(run), ..job });
    }

    /// Fetches what we lost when we died, but doesn't walk into the same thing again, nor after things that are gone.
    async fn go_back_for(self: &Rc<Self>, place: Pos, died: i64) {
        let cause = self.work.cause.borrow().clone();
        // Nothing is left of what fell into lava.
        if cause.contains("lava") {
            return;
        }
        if self.is_night() {
            self.make_sword().await;
        }
        let now = self.tick.get();
        self.work.deaths.borrow_mut().retain(|d| now - d.1 < LATELY);
        if self.is_night() && is_deadly(&self.work.deaths.borrow(), place) {
            return self.log("Not going back for my things in the dark: I've died there twice");
        }
        if !can_still_be_there(self.tick.get() - died, apart(self.feet(), place)) {
            return self.say("My things will be gone by now, so I don't go back for them.");
        }
        self.recover(place).await;
    }

    /// The job's step for this tick. None: there's no job.
    pub fn work_step(self: &Rc<Self>) -> Option<Step> {
        // Before worse gear is thrown away or put in a chest: somebody may be glad of it.
        if !self.is_working() && !self.is_riding() && !self.share_with_bots() {
            self.look_after_needs();
        }
        if !self.is_working() && !self.is_riding() {
            // On our own, the goals say when it's time for what.
            if !self.pursue_goals() {
                self.do_chores();
                if !self.is_working() && !self.life.on_its_own.get() {
                    self.improve_gear();
                }
            }
        }
        if self.is_working()
            && let Some(step) = self.watch_job()
        {
            return Some(step);
        }
        let mut run = self.work.job.borrow_mut().as_mut()?.run.take()?;
        let result = mistake::catch(|| run.step());
        let (Again { label, quiet, order, .. }, began) = self.work.job.borrow().as_ref().map(|j| (j.again.clone(), j.began))?;
        let end = match result {
            Ok(Next::Step(step)) => {
                if let Some(job) = &mut *self.work.job.borrow_mut() {
                    job.run = Some(run);
                }
                return Some(step);
            }
            Ok(Next::Done(Ok(()))) if quiet => {
                End::Done(Some(self.life.last_reply.borrow().clone()).filter(|r| !r.is_empty()).unwrap_or_else(|| format!("Finished {label}.")))
            }
            Ok(Next::Done(Ok(()))) => {
                let s = began.elapsed().as_secs();
                let time = if s >= 60 { format!("{}m {}s", s / 60, s % 60) } else { format!("{s}s") };
                self.say(format!("Done: {label} ({time})."));
                End::Done(self.life.last_reply.borrow().clone())
            }
            Ok(Next::Done(Err(GiveUp::Told))) => End::Failed(self.life.last_reply.borrow().clone()),
            Ok(Next::Done(Err(why))) => return Some(self.give_up_job(why)),
            Err(why) => {
                self.log(format!("In {label}: {why}"));
                self.say(format!("I had to give up on {label}: a mistake in my program. Ask me again."));
                End::Failed("a mistake in the bot's program".into())
            }
        };
        let is_news = !quiet || matches!(end, End::Failed(_));
        Some(self.finish_job(order, end, is_news))
    }

    fn finish_job(&self, order: Option<u64>, end: End, is_news: bool) -> Step {
        if let Some(order) = order {
            self.life.conclude(order, end);
        }
        if is_news {
            self.life.talk.stopped.replace(self.life.last_reply.borrow().clone());
        }
        self.stop_job();
        Step::default()
    }

    /// Ends the job that couldn't be done, and says why.
    pub(super) fn give_up_job(&self, why: GiveUp) -> Step {
        let Some((label, order)) = self.work.job.borrow().as_ref().map(|j| (j.again.label.clone(), j.again.order)) else { return Step::default() };
        let why = why.to_string();
        let stop = if why.ends_with(['.', '!', '?']) { "" } else { "." };
        self.say(format!("I had to give up on {label}: {why}{stop}"));
        self.finish_job(order, End::Failed(why), true)
    }

    /// Says what the job is doing now, in the log and on the panel.
    pub fn now(&self, status: impl Into<String>) {
        let status = status.into();
        if *self.work.status.borrow() != status {
            self.log(format!("Job: {status}"));
            *self.work.status.borrow_mut() = status;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn a_bag_emptied_by_the_death_still_counts_as_full() {
        assert!(had_things(1000, 1000), "not emptied yet");
        assert!(had_things(999, 1001), "emptied just before we heard of it");
        assert!(!had_things(1000, 5000), "we had nothing for a long time");
        assert!(!had_things(0, 50), "we never had anything");
    }

    #[test]
    fn dropped_things_are_only_worth_going_for_in_time() {
        assert!(can_still_be_there(100, 200.0));
        assert!(!can_still_be_there(100, 2000.0), "too far off");
        assert!(!can_still_be_there(6000, 0.0), "gone");
    }

    #[test]
    fn a_place_is_deadly_the_second_time() {
        let here = pos(100, 64, 100);
        assert!(!is_deadly(&[(here, 0)], here));
        assert!(!is_deadly(&[(here, 0), (pos(300, 64, 100), 900)], here), "the other one was somewhere else");
        assert!(is_deadly(&[(here, 0), (pos(110, 70, 90), 900)], here));
    }
}
