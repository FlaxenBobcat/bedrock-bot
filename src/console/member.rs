//! A bot as the console knows it, and how its queue moves along.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::check::explain;
use super::jobs::{Job, Step, UNKNOWN_LOCATION, WRONG_LOCATION, Warning, busy_with, carrying, warnings};
use crate::bot::life::{End, Journal, SignIn};
use crate::bot::orders::NOT_HERE;
use crate::bot::report::{Place, Report};
use crate::bot::run::Answer;
use crate::panel::{GONE, Handle};

/// After joining, a bot gets this long to load its map before it's given orders.
const SETTLE_IN: Duration = Duration::from_secs(5);
/// Before an order that couldn't begin is given again, and before one that nobody took is.
const RETRY: Duration = Duration::from_secs(10);
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// Standing in one place for so long while it's meant to be walking: something's wrong.
const STANDS_STILL: Duration = Duration::from_secs(20);
/// How many finished jobs to remember.
const HISTORY: usize = 8;

const OVERRULED: &str = "It was given another order from the game or its own page.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Result {
    Done,
    Failed,
    Stopped,
    /// It was planned, but never began.
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finished {
    pub label: String,
    pub result: Result,
    pub message: String,
    /// When, in milliseconds since 1970.
    pub at: u64,
}

/// While its program runs.
pub struct Running {
    pub handle: Handle,
    /// Settings can change while this bot is still on the old server.
    pub server: String,
    /// Since when it has been in the game.
    pub joined: Option<(Instant, SystemTime)>,
    pub is_leaving: bool,
}

#[derive(Default)]
pub struct State {
    pub running: Option<Running>,
    /// Waiting for its turn to join.
    pub is_starting: bool,
    /// It was started and not told to leave, so it comes back when the console does.
    pub wanted: bool,
    /// Why it isn't running.
    pub failed: Option<String>,
    pub report: Option<Report>,
    /// What it has written since the console started, also after it has left.
    pub journal: Option<Arc<Journal>>,
    /// Where it stands and since when, for as long as it's meant to be walking.
    stands: Option<(Option<Place>, Instant)>,

    pub current: Option<Job>,
    pub queue: VecDeque<Job>,
    /// Jobs from schedules whose time has come. They go before the queue, also when that's on hold.
    pub due: VecDeque<Job>,
    /// It only joined for a job on a schedule, and leaves after it.
    pub is_visiting: bool,
    /// How each schedule's job went the last time.
    pub runs: BTreeMap<u64, Finished>,
    /// The queue waits for a go-ahead.
    pub is_held: bool,
    pub history: VecDeque<Finished>,
}

pub struct Member {
    pub name: String,
    /// What it's called in the game. A Microsoft account has a name of its own.
    pub player: RefCell<String>,
    /// Held while something is done with the bot, so that a click can't land in the middle of a step.
    pub turn: Mutex<()>,
    pub state: RefCell<State>,
}

impl Finished {
    fn now(label: &str, result: Result, message: impl Into<String>) -> Finished {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
        Finished { label: label.into(), result, message: message.into(), at }
    }
}

impl State {
    pub fn is_online(&self) -> bool {
        self.report.as_ref().is_some_and(|r| r.online)
    }

    pub fn handle(&self) -> Option<Handle> {
        self.running.as_ref().map(|r| r.handle.clone())
    }

    /// What it's doing that we didn't order.
    pub fn otherwise(&self) -> Option<String> {
        self.report.as_ref().filter(|r| r.online && self.current.is_none()).and_then(busy_with)
    }

    /// Takes note of what the bot says about itself.
    pub fn take_report(&mut self, report: Report, now: Instant) {
        if let Some(running) = &mut self.running {
            running.joined = report.online.then(|| running.joined.unwrap_or_else(|| (now, SystemTime::now())));
        }
        let is_going = report.online && (report.walking || report.task.starts_with("Following "));
        self.stands = is_going.then(|| self.stands.filter(|s| s.0 == report.position).unwrap_or((report.position, now)));
        self.report = Some(report);
    }

    /// The bot has ended. `comes_back`: right away, or when the console starts the next time.
    pub fn is_gone(&mut self, name: &str, comes_back: bool) {
        let was_leaving = self.running.take().is_some_and(|r| r.is_leaving);
        self.report = None;
        if let Some(job) = &mut self.current {
            job.order = None;
        }
        if !comes_back {
            self.drop_due("The bot left the server.");
        }
        if !was_leaving && !comes_back {
            let lines = self.journal.as_ref().map(|j| j.recent()).unwrap_or_default();
            let why = lines.iter().rev().find(|l| l.text.starts_with("Disconnected: "));
            self.failed =
                Some(why.map_or("It stopped by itself. Its log may say why.".into(), |l| explain(&l.text, name).replace(" It keeps trying.", "")));
            self.wanted = false;
        }
    }

    pub fn finish(&mut self, result: Result, message: impl Into<String>) {
        let Some(job) = self.current.take() else { return };
        let finished = Finished::now(&job.label, result, message);
        if let Some(id) = job.schedule {
            self.runs.insert(id, finished.clone());
        }
        self.history.push_front(finished);
        self.history.truncate(HISTORY);
    }

    // ---- Jobs from schedules ----

    /// Whether it's doing that schedule's job, or still has to.
    pub fn is_on_schedule(&self, id: u64) -> bool {
        self.current.iter().chain(&self.due).chain(&self.queue).any(|j| j.schedule == Some(id))
    }

    /// A schedule's job that never began.
    pub fn skipped(&mut self, schedule: u64, label: &str, why: &str) {
        self.runs.insert(schedule, Finished::now(label, Result::Skipped, why));
    }

    /// Those that wait for the bot aren't done this time.
    pub fn drop_due(&mut self, why: &str) {
        self.is_visiting = false;
        for job in std::mem::take(&mut self.due) {
            if let Some(id) = job.schedule {
                self.skipped(id, &job.label, why);
            }
        }
    }

    /// Run the interruption before the job it stopped, even if both are scheduled.
    pub fn interrupt_with(&mut self, first: Job) {
        if let Some(mut job) = self.current.take() {
            (job.order, job.retry_at) = (None, None);
            job.note.clear();
            if job.schedule.is_some() { self.due.push_front(job) } else { self.queue.push_front(job) }
        }
        self.due.push_front(first);
    }

    /// It came for a job on a schedule, and that's done.
    pub fn is_done_visiting(&self) -> bool {
        let is_free = self.report.as_ref().is_some_and(|r| r.online && busy_with(r).is_none());
        self.is_visiting && is_free && self.current.is_none() && self.due.is_empty() && (self.is_held || self.queue.is_empty())
    }

    /// Looks how the current job is doing and moves on: to its next step, or to the next job. Returns the order to give.
    pub fn next_order(&mut self, now: Instant) -> Option<(String, Vec<String>)> {
        let report = self.report.clone().filter(|r| r.online)?;
        if now - self.running.as_ref()?.joined?.0 < SETTLE_IN {
            return None;
        }
        loop {
            let Some(job) = &mut self.current else {
                if busy_with(&report).is_some() {
                    return None;
                }
                let next = self.due.pop_front().or_else(|| if self.is_held { None } else { self.queue.pop_front() });
                self.current = Some(next?);
                continue;
            };
            if let Some(order) = job.order {
                if report.progress.order > order {
                    // Somebody took over: don't spring the next job on them.
                    self.is_held = !self.queue.is_empty();
                    self.finish(Result::Stopped, OVERRULED);
                    self.drop_due(OVERRULED);
                    return None;
                }
                match report.progress.end.clone()? {
                    End::Done(text) => {
                        job.last = text;
                        job.order = None;
                        job.step += 1;
                    }
                    End::Failed(why) => {
                        self.finish(Result::Failed, why);
                        continue;
                    }
                    End::NotYet(why) => {
                        job.order = None;
                        job.retry_at = Some(now + RETRY);
                        job.note = format!("{why} Trying again.");
                        return None;
                    }
                }
            }
            let Some(step) = job.steps.get(job.step) else {
                let last = std::mem::take(&mut job.last);
                self.finish(Result::Done, last);
                continue;
            };
            if job.retry_at.is_some_and(|at| at > now) {
                return None;
            }
            if job.schedule.is_some() && step.has_coordinates() {
                let Some(location) = &job.location else {
                    self.finish(Result::Skipped, UNKNOWN_LOCATION);
                    continue;
                };
                if !location.matches(&self.running.as_ref()?.server, report.dimension) {
                    self.finish(Result::Skipped, WRONG_LOCATION);
                    continue;
                }
            }
            let from = *job.from.get_or_insert(report.position?);
            return Some(match step {
                Step::Order { name, args } => (name.clone(), args.clone()),
                Step::Return => ("goto".into(), [from.x, from.y, from.z].iter().map(i32::to_string).collect()),
                Step::Collect { item, count } => {
                    let have = carrying(&report, item);
                    let missing = count - (have - *job.had.get_or_insert(have)).max(0);
                    if missing <= 0 {
                        job.step += 1;
                        continue;
                    }
                    ("get".into(), vec![item.clone(), missing.to_string()])
                }
            });
        }
    }

    /// What the bot said to that order.
    pub fn take_answer(&mut self, answer: Answer, now: Instant) {
        let Some(job) = &mut self.current else { return };
        match answer {
            Ok((_, progress)) => {
                job.order = Some(progress.order);
                job.note.clear();
                if let Some(report) = &mut self.report {
                    report.progress = progress;
                }
            }
            Err(why) if why == NOT_HERE || why == GONE => job.retry_at = Some(now + ASK_AGAIN),
            Err(why) => self.finish(Result::Failed, why),
        }
    }
}

// ---- What the page sees ----

#[derive(Serialize)]
pub struct JobBrief {
    id: u64,
    label: String,
    endless: bool,
    /// From a schedule.
    scheduled: bool,
    step: usize,
    steps: usize,
    note: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Brief {
    pub name: String,
    pub status: &'static str,
    pub problem: Option<String>,
    sign_in: Option<SignIn>,
    task: String,
    health: Option<f64>,
    hunger: Option<f64>,
    position: Option<Place>,
    dimension: Option<i32>,
    skilled: Option<bool>,
    /// Whether it works on goals of its own, and the one it's on.
    on_its_own: Option<bool>,
    /// Whether it looks after the food at home.
    cook: Option<bool>,
    goal: Option<&'static str>,
    warnings: Vec<Warning>,
    current: Option<JobBrief>,
    queue: Vec<JobBrief>,
    held: bool,
    otherwise: Option<String>,
    history: Vec<Finished>,
}

impl Member {
    pub fn new(name: &str) -> Member {
        Member { name: name.into(), player: RefCell::new(name.into()), turn: Mutex::default(), state: RefCell::default() }
    }

    pub fn brief(&self) -> Brief {
        let s = &*self.state.borrow();
        let here = s.report.as_ref().filter(|r| r.online);
        let status = match &s.running {
            Some(r) if r.is_leaving => "leaving",
            Some(_) if here.is_some() => "online",
            Some(_) => "joining",
            None if s.is_starting => "starting",
            None => "off",
        };
        let problem = || match &s.journal {
            _ if s.running.is_none() => s.failed.clone().filter(|_| !s.is_starting),
            // The last thing that kept it out, unless that was before it last got in.
            Some(journal) => {
                let lines = journal.recent();
                let last = lines.iter().rev().take_while(|l| !l.text.starts_with("Spawned.")).find(|l| l.text.starts_with("Disconnected: "));
                last.map(|l| explain(&l.text, &self.name))
            }
            None => None,
        };
        let stands_still = s.stands.is_some_and(|(_, since)| since.elapsed() > STANDS_STILL);
        let job = |j: &Job| JobBrief {
            id: j.id,
            label: j.label.clone(),
            endless: j.endless,
            scheduled: j.schedule.is_some(),
            step: j.step,
            steps: j.steps.len(),
            note: if here.is_some() { j.note.clone() } else { "Waiting for the bot to get into the game.".into() },
        };
        Brief {
            name: self.name.clone(),
            status,
            problem: if here.is_some() { None } else { problem() },
            sign_in: s.report.as_ref().and_then(|r| r.sign_in.clone()),
            task: here.map(|r| r.task.clone()).unwrap_or_default(),
            health: here.map(|r| r.health),
            hunger: here.map(|r| r.hunger),
            position: here.and_then(|r| r.position),
            dimension: here.map(|r| r.dimension),
            skilled: here.map(|r| r.skilled),
            on_its_own: here.map(|r| r.on_its_own),
            cook: here.and_then(|r| r.cook),
            goal: here.and_then(|r| r.goal),
            warnings: here.map(|r| warnings(r, r.stuck || stands_still)).unwrap_or_default(),
            current: s.current.as_ref().map(job),
            queue: s.due.iter().chain(&s.queue).map(job).collect(),
            held: s.is_held,
            otherwise: s.otherwise(),
            history: s.history.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;
    use crate::bot::life::Progress;
    use crate::bot::report::Thing;
    use crate::console::jobs::{Wish, items};

    /// A bot in the game, long enough to take orders, and the time it is.
    fn bot() -> (State, Instant) {
        let handle = Handle { orders: mpsc::channel(1).0, journal: Journal::new(|_| ()) };
        let running = Running { handle, server: "mc.test:19132".into(), joined: None, is_leaving: false };
        let mut state = State { running: Some(running), ..Default::default() };
        let now = Instant::now();
        state.take_report(report(), now);
        (state, now + SETTLE_IN)
    }

    fn report() -> Report {
        Report { online: true, position: Some(Place { x: 1, y: 64, z: -3 }), items: vec![None; 36], ..Default::default() }
    }

    fn job(id: u64, value: serde_json::Value) -> Job {
        Job::new(id, serde_json::from_value::<Wish>(value).unwrap().plan(&items(), |_| true).unwrap())
    }

    fn dirt(count: u16) -> Option<Thing> {
        Some(Thing { name: "Dirt".into(), id: "dirt", count, ..Default::default() })
    }

    fn taken(order: u64) -> Answer {
        Ok(("Fine.".into(), Progress { order, end: None }))
    }

    fn ends(state: &mut State, end: End) {
        state.report.as_mut().unwrap().progress.end = Some(end);
    }

    fn text(order: Option<(String, Vec<String>)>) -> String {
        order.map(|(name, args)| [&[name][..], &args].concat().join(" ")).unwrap_or_default()
    }

    #[test]
    fn a_job_goes_step_by_step_and_then_comes_the_next() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "farm", "item": "dirt", "count": 5, "then": "chest" })));
        s.queue.push_back(job(2, json!({ "type": "surface" })));
        assert_eq!(text(s.next_order(now)), "get dirt 5");
        s.take_answer(taken(7), now);
        assert_eq!(s.next_order(now), None);
        ends(&mut s, End::Done("Done: getting 5 dirt (3s).".into()));
        assert_eq!(text(s.next_order(now)), "goto 1 64 -3");
        s.take_answer(taken(8), now);
        ends(&mut s, End::Done("Arrived.".into()));
        assert_eq!(text(s.next_order(now)), "deposit");
        s.take_answer(taken(9), now);
        ends(&mut s, End::Done("All in the chest.".into()));
        assert_eq!(text(s.next_order(now)), "surface");
        assert_eq!((s.history[0].result, s.history[0].message.as_str()), (Result::Done, "All in the chest."));
    }

    #[test]
    fn only_fetches_what_is_missing_after_an_interruption() {
        let (mut s, now) = bot();
        s.report.as_mut().unwrap().items[0] = dirt(10);
        s.queue.push_back(job(1, json!({ "type": "farm", "item": "dirt", "count": 5 })));
        assert_eq!(text(s.next_order(now)), "get dirt 5");
        s.take_answer(taken(1), now);
        // The bot's program ends in the middle of it, and starts anew.
        let running = s.running.take();
        s.is_gone("Rex", true);
        s.running = running;
        s.take_report(Report { items: vec![dirt(13)], ..report() }, now);
        assert_eq!(text(s.next_order(now)), "get dirt 2");
        s.take_answer(Err(NOT_HERE.into()), now);
        assert_eq!(s.next_order(now), None);
        s.report.as_mut().unwrap().items = vec![dirt(15)];
        assert_eq!(s.next_order(now + ASK_AGAIN), None);
        assert_eq!(s.history[0].result, Result::Done);
    }

    #[test]
    fn someone_elses_order_ends_the_job_and_holds_the_queue() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "follow", "player": "Someone" })));
        s.queue.push_back(job(2, json!({ "type": "surface" })));
        assert_eq!(text(s.next_order(now)), "follow Someone");
        s.take_answer(taken(3), now);
        s.report.as_mut().unwrap().progress = Progress { order: 4, end: None };
        assert_eq!(s.next_order(now), None);
        assert_eq!((s.history[0].result, s.is_held, s.queue.len()), (Result::Stopped, true, 1));
        assert_eq!(s.next_order(now), None);
    }

    #[test]
    fn tries_again_later_when_someone_is_out_of_sight() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "come", "player": "Someone" })));
        s.next_order(now);
        s.take_answer(Ok(("I can't see you.".into(), Progress { order: 1, end: Some(End::NotYet("I can't see you.".into())) })), now);
        assert_eq!(s.next_order(now), None);
        assert_eq!(s.current.as_ref().unwrap().note, "I can't see you. Trying again.");
        assert_eq!(text(s.next_order(now + RETRY)), "come Someone");
    }

    #[test]
    fn waits_while_the_bot_is_busy_or_only_just_there() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "surface" })));
        assert_eq!(s.next_order(now - Duration::from_secs(1)), None);
        s.report.as_mut().unwrap().job = Some("stocking up on food".into());
        assert_eq!(s.next_order(now), None);
        assert!(s.otherwise().is_some());
        s.report.as_mut().unwrap().job = None;
        s.is_held = true;
        assert_eq!(s.next_order(now), None);
        s.is_held = false;
        assert_eq!(text(s.next_order(now)), "surface");
        s.take_answer(taken(1), now);
        ends(&mut s, End::Failed("I could not find a safe way up from here".into()));
        assert_eq!(s.next_order(now), None);
        assert_eq!(s.history[0].result, Result::Failed);
    }

    fn scheduled(id: u64, schedule: u64, value: serde_json::Value) -> Job {
        Job { schedule: Some(schedule), ..job(id, value) }
    }

    #[test]
    fn queued_land_work_is_checked_after_a_restart_or_dimension_change() {
        let mut work = scheduled(1, 9, json!({ "type": "area", "work": "clear", "land": { "x": [0, 5], "z": [0, 5], "y": [64, 70] } }));
        let (mut s, now) = bot();
        s.due.push_back(work.clone());
        assert_eq!(s.next_order(now), None, "older jobs don't say which world");
        assert_eq!(s.runs[&9].message, UNKNOWN_LOCATION);

        work.location = Some(crate::console::jobs::Location { server: "mc.test:19132".into(), dimension: 0 });
        let saved = serde_json::to_value(&work).unwrap();
        for (server, dimension) in [("other.test:19132", 0), ("mc.test:19132", 1)] {
            let (mut s, now) = bot();
            s.running.as_mut().unwrap().server = server.into();
            s.report.as_mut().unwrap().dimension = dimension;
            s.current = Some(serde_json::from_value(saved.clone()).unwrap());
            assert_eq!(s.next_order(now), None);
            assert_eq!(s.runs[&9].result, Result::Skipped);
            assert_eq!(s.runs[&9].message, WRONG_LOCATION);
        }
        s.due.push_back(work);
        assert_eq!(text(s.next_order(now)), "area clear 0 0 5 5 64 70");
    }

    #[test]
    fn a_scheduled_job_goes_before_the_queue_even_on_hold() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "follow", "player": "Someone" })));
        s.due.push_back(scheduled(2, 9, json!({ "type": "surface" })));
        s.is_held = true;
        assert_eq!(text(s.next_order(now)), "surface");
        s.take_answer(taken(1), now);
        ends(&mut s, End::Done("Up.".into()));
        assert_eq!(s.next_order(now), None);
        assert_eq!((s.runs[&9].result, s.queue.len(), s.is_on_schedule(9)), (Result::Done, 1, false));
    }

    #[test]
    fn a_job_that_was_put_off_goes_on_afterwards() {
        let (mut s, now) = bot();
        s.queue.push_back(job(1, json!({ "type": "farm", "item": "dirt", "count": 5 })));
        assert_eq!(text(s.next_order(now)), "get dirt 5");
        s.take_answer(taken(1), now);
        assert!(s.current.as_ref().unwrap().can_wait());
        assert!(!job(5, json!({ "type": "buy", "item": "bread", "count": 5 })).can_wait(), "it would buy them twice");
        s.report.as_mut().unwrap().items[0] = dirt(2);
        s.interrupt_with(scheduled(2, 9, json!({ "type": "surface" })));
        assert_eq!(text(s.next_order(now)), "surface");
        s.take_answer(taken(3), now);
        ends(&mut s, End::Failed("No way up.".into()));
        assert_eq!(text(s.next_order(now)), "get dirt 3");
        assert_eq!(s.runs[&9].result, Result::Failed);
    }

    #[test]
    fn a_scheduled_job_can_interrupt_an_endless_scheduled_job() {
        let (mut s, now) = bot();
        s.due.push_back(scheduled(1, 8, json!({ "type": "farm", "item": "dirt", "endless": true })));
        assert_eq!(text(s.next_order(now)), "farm dirt");
        s.take_answer(taken(1), now);
        s.interrupt_with(scheduled(2, 9, json!({ "type": "surface" })));
        assert_eq!(text(s.next_order(now)), "surface");
        s.take_answer(taken(3), now);
        ends(&mut s, End::Done("Up.".into()));
        assert_eq!(text(s.next_order(now)), "farm dirt");
        assert!(s.is_on_schedule(8) && !s.is_on_schedule(9) && s.due.is_empty());
    }

    #[test]
    fn someone_elses_order_also_drops_what_was_due() {
        let (mut s, now) = bot();
        s.is_visiting = true;
        s.due.push_back(scheduled(1, 8, json!({ "type": "surface" })));
        s.due.push_back(scheduled(2, 9, json!({ "type": "store" })));
        s.next_order(now);
        s.take_answer(taken(1), now);
        s.report.as_mut().unwrap().progress = Progress { order: 2, end: None };
        assert_eq!(s.next_order(now), None);
        assert_eq!((s.runs[&8].result, s.runs[&9].result, s.due.len()), (Result::Stopped, Result::Skipped, 0));
        assert!(!s.is_done_visiting(), "whoever gave that order still wants it here");
    }

    #[test]
    fn a_visitor_is_done_once_its_job_is() {
        let (mut s, now) = bot();
        s.is_visiting = true;
        s.due.push_back(scheduled(1, 8, json!({ "type": "surface" })));
        assert!(!s.is_done_visiting());
        s.next_order(now);
        s.take_answer(taken(1), now);
        assert!(!s.is_done_visiting());
        ends(&mut s, End::Done("Up.".into()));
        assert_eq!(s.next_order(now), None);
        assert!(s.is_done_visiting());
    }
}
