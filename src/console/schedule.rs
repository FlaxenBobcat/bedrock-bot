//! Jobs on a schedule: what the bots do by themselves at set times, or every so often.
//!
//! A schedule keeps the steps for each of its bots. When it's time, a bot that's busy does them as soon as it's free, ahead
//! of its queue. Times are by the clock of the computer that the console runs on.

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::sleep;

use super::jobs::{Job, Location, Plan, Step, UNKNOWN_LOCATION, WRONG_LOCATION, Wish};
use super::member::Member;
use super::{Console, Refusal, Reply, refuse};

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// So many schedules are more than anybody can keep apart.
const MOST: usize = 50;
/// The shortest and the longest time between two runs, in minutes.
const SHORTEST: u32 = 5;
const LONGEST: u32 = 7 * DAY as u32;
const MOST_TIMES: usize = 24;
/// Minutes in a day.
const DAY: u16 = 1440;
/// A set time that passed longer ago than this, in seconds, while the console wasn't running: too late for it.
const TOO_LATE: i64 = 900;
const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    /// Every so many minutes.
    Every(u32),
    /// At these times, in minutes since midnight, on these days. Monday is 0.
    At { times: Vec<u16>, days: Vec<u8> },
}

/// "a", "a and b", "a, b and c".
fn both(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// When a time on the clock comes, in seconds since 1970.
fn by_our_clock(at: NaiveDateTime) -> Option<i64> {
    Local.from_local_datetime(&at).earliest().map(|t| t.timestamp())
}

impl Timing {
    /// Puts it in order, or says what's wrong with it.
    fn checked(self) -> Result<Timing, String> {
        match self {
            Timing::Every(minutes) if (SHORTEST..=LONGEST).contains(&minutes) => Ok(Timing::Every(minutes)),
            Timing::Every(_) => Err(format!("It has to be from {SHORTEST} minutes to {} days.", LONGEST / u32::from(DAY))),
            Timing::At { mut times, mut days } => {
                times.sort_unstable();
                times.dedup();
                days.sort_unstable();
                days.dedup();
                if times.is_empty() || times.len() > MOST_TIMES || times.iter().any(|t| *t >= DAY) {
                    return Err(format!("Give it a time of day, and no more than {MOST_TIMES} of them."));
                }
                if days.is_empty() || days.iter().any(|d| usize::from(*d) >= DAY_NAMES.len()) {
                    return Err("Choose a day.".into());
                }
                Ok(Timing::At { times, days })
            }
        }
    }

    /// The first time after `now`. `today`: the date and time on the clock now. `when`: when a time on the clock comes.
    fn after(&self, now: i64, today: NaiveDateTime, when: impl Fn(NaiveDateTime) -> Option<i64>) -> i64 {
        let (times, days) = match self {
            Timing::Every(minutes) => return now + i64::from(*minutes) * 60,
            Timing::At { times, days } => (times, days),
        };
        let on_day = |ahead: u64| {
            let day = today.date().checked_add_days(Days::new(ahead))?;
            if !days.contains(&(day.weekday().num_days_from_monday() as u8)) {
                return None;
            }
            let at = |t: &u16| day.and_time(NaiveTime::MIN) + TimeDelta::minutes(i64::from(*t));
            // When the clocks go forward there's an hour that never comes. Then it's the hour after.
            times.iter().filter_map(|t| when(at(t)).or_else(|| when(at(t) + TimeDelta::hours(1)))).filter(|t| *t > now).min()
        };
        (0..=8).find_map(on_day).unwrap_or(now + 60 * i64::from(DAY))
    }

    fn next(&self, now: DateTime<Local>) -> i64 {
        self.after(now.timestamp(), now.naive_local(), by_our_clock)
    }

    /// The first time after `now`, when the last was meant to be at `last`.
    fn next_from(&self, last: i64, now: DateTime<Local>) -> i64 {
        match self {
            // A second lost here and there would add up.
            Timing::Every(minutes) if last + i64::from(*minutes) * 60 > now.timestamp() => last + i64::from(*minutes) * 60,
            _ => self.next(now),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Timing::Every(minutes) => {
                let (count, unit) = match minutes {
                    m if m % u32::from(DAY) == 0 => (m / u32::from(DAY), "day"),
                    m if m % 60 == 0 => (m / 60, "hour"),
                    m => (*m, "minute"),
                };
                if count == 1 { format!("Every {unit}") } else { format!("Every {count} {unit}s") }
            }
            Timing::At { times, days } => {
                let times: Vec<String> = times.iter().map(|t| format!("{:02}:{:02}", t / 60, t % 60)).collect();
                let days = match days[..] {
                    [0, 1, 2, 3, 4, 5, 6] => "Every day".into(),
                    [0, 1, 2, 3, 4] => "Monday to Friday".into(),
                    _ => both(&days.iter().filter_map(|d| DAY_NAMES.get(usize::from(*d))).map(|d| d.to_string()).collect::<Vec<_>>()),
                };
                format!("{days} at {}", both(&times))
            }
        }
    }
}

/// "today 08:00", "tomorrow 08:00", "Friday 08:00" or "3 Jan 08:00".
fn day_and_time(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let day = match (at.date() - now.date()).num_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        2..=6 => at.format("%A").to_string(),
        _ => at.format("%-d %b").to_string(),
    };
    format!("{day} {}", at.format("%H:%M"))
}

fn tell_time(at: i64, now: DateTime<Local>) -> String {
    Local.timestamp_opt(at, 0).earliest().map(|t| day_and_time(t.naive_local(), now.naive_local())).unwrap_or_default()
}

/// What one of the bots does.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub bot: String,
    plan: Plan,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub id: u64,
    #[serde(default)]
    location: Option<Location>,
    label: String,
    tasks: Vec<Task>,
    timing: Timing,
    /// Goes before a job that the bot is on, if that can be carried on with afterwards.
    first: bool,
    /// Has the bot join the server for it, and leave again.
    join: bool,
    on: bool,
    /// The next time, in seconds since 1970.
    next: i64,
}

/// What the page says about when and how.
#[derive(Clone, Debug, Deserialize)]
pub struct Rules {
    timing: Timing,
    dimension: Option<i32>,
    #[serde(default)]
    first: bool,
    #[serde(default)]
    join: bool,
}

impl Console {
    /// Starts jobs when it's time for them, for as long as the console runs.
    pub(super) async fn keep_schedules(self: Rc<Self>) {
        while !self.is_closing.get() {
            self.run_schedules(Local::now());
            sleep(LOOK_EVERY).await;
        }
    }

    fn run_schedules(self: &Rc<Self>, now: DateTime<Local>) {
        let mut due = Vec::new();
        for s in self.schedules.borrow_mut().iter_mut().filter(|s| s.on) {
            if s.next > now.timestamp() {
                // (somebody may have put the clock back)
                s.next = s.next.min(s.timing.next(now));
                continue;
            }
            let is_too_late = now.timestamp() - s.next > TOO_LATE && matches!(s.timing, Timing::At { .. });
            s.next = s.timing.next_from(s.next, now);
            due.push((s.clone(), is_too_late));
        }
        if due.is_empty() {
            return;
        }
        for (schedule, is_too_late) in due {
            for task in &schedule.tasks {
                let Ok(member) = self.member(&task.bot) else { continue };
                if is_too_late {
                    member.state.borrow_mut().skipped(schedule.id, &schedule.label, "The console wasn't running at that time.");
                    continue;
                }
                let (console, schedule, plan) = (self.clone(), schedule.clone(), task.plan.clone());
                // One bot that's slow to answer doesn't hold up the others.
                tokio::task::spawn_local(async move {
                    if let Err(why) = console.run_task(&member, &schedule, plan).await {
                        console.log(format!("{} skipped a job on its schedule ({}): {why}", member.name, schedule.label));
                    }
                });
            }
        }
        self.save();
    }

    /// It's time for a bot to do its job. Says why if it can't.
    async fn run_task(self: &Rc<Self>, member: &Rc<Member>, schedule: &Schedule, plan: Plan) -> Result<(), String> {
        let _turn = member.turn.lock().await;
        // It's still at it since the last time.
        if member.state.borrow().is_on_schedule(schedule.id) {
            return Ok(());
        }
        let result = self.begin_task(member, schedule, plan).await;
        if let Err(why) = &result {
            member.state.borrow_mut().skipped(schedule.id, &schedule.label, why);
        }
        self.save();
        result
    }

    async fn begin_task(self: &Rc<Self>, member: &Rc<Member>, schedule: &Schedule, plan: Plan) -> Result<(), String> {
        // Check before joining or stopping another job. State::next_order checks again after any wait.
        if plan.steps.iter().any(Step::has_coordinates) {
            let location = schedule.location.as_ref().ok_or(UNKNOWN_LOCATION)?;
            let state = member.state.borrow();
            if location.server != self.server().map_err(|e| e.why)?
                || state.running.as_ref().is_some_and(|r| r.server != location.server)
                || state.report.as_ref().is_some_and(|r| r.online && r.dimension != location.dimension)
            {
                return Err(WRONG_LOCATION.into());
            }
        }
        let id = self.next_id.replace(self.next_id.get() + 1);
        let job = Job { schedule: Some(schedule.id), location: schedule.location.clone(), ..Job::new(id, plan) };
        if member.state.borrow().running.as_ref().is_some_and(|r| r.is_leaving) {
            return Err("It was just leaving the server.".into());
        }
        if !member.is_up() {
            if !schedule.join {
                return Err("It wasn't in the game.".into());
            }
            self.start(&member.name, false).await.map_err(|refusal| refusal.why)?;
            let mut s = member.state.borrow_mut();
            s.is_visiting = true;
            s.due.push_back(job);
            return Ok(());
        }
        if schedule.first && member.state.borrow().current.as_ref().is_some_and(Job::can_wait) {
            self.halt(member).await;
            member.state.borrow_mut().interrupt_with(job);
        } else {
            member.state.borrow_mut().due.push_back(job);
        }
        self.advance(member).await;
        Ok(())
    }

    // ---- What the page can ask for ----

    fn change_schedule<T>(self: &Rc<Self>, id: u64, change: impl FnOnce(&mut Schedule) -> T) -> Result<T, Refusal> {
        let changed = self.schedules.borrow_mut().iter_mut().find(|s| s.id == id).map(change);
        self.save();
        changed.map_or_else(|| refuse(404, "That schedule is gone."), Ok)
    }

    /// A job for these bots from now on.
    pub(super) fn add_schedule(self: &Rc<Self>, bots: &[Rc<Member>], wish: &Wish, rules: Rules) -> Reply {
        let timing = rules.timing.checked().or_else(|why| refuse(400, why))?;
        if self.schedules.borrow().len() >= MOST {
            return refuse(400, format!("{MOST} schedules is the most. Remove one first."));
        }
        let plans = self.plans_for(bots, wish)?;
        let location = if plans.iter().any(|(_, p)| p.steps.iter().any(Step::has_coordinates)) {
            let Some(dimension @ 0..=2) = rules.dimension else {
                return refuse(400, "Choose the dimension for those coordinates.");
            };
            Some(Location { server: self.server()?, dimension })
        } else {
            None
        };
        // What it's called before it's shared out.
        let label = match &plans[..] {
            [(_, only)] => only.label.clone(),
            _ if wish.kind == "spar" => "Practice fight with each other".into(),
            _ => wish.plan(&self.items, |n| self.is_bot(n)).or_else(|why| refuse(400, why))?.label,
        };
        let (id, now) = (self.next_id.replace(self.next_id.get() + 1), Local::now());
        let next = timing.next(now);
        let tasks = plans.into_iter().map(|(bot, plan)| Task { bot, plan }).collect();
        self.schedules.borrow_mut().push(Schedule { id, location, label, tasks, timing, first: rules.first, join: rules.join, on: true, next });
        self.save();
        Ok(json!({ "done": 1, "next": tell_time(next, now) }))
    }

    /// The same job, at other times.
    pub(super) fn set_schedule(self: &Rc<Self>, id: u64, rules: Rules) -> Reply {
        let timing = rules.timing.checked().or_else(|why| refuse(400, why))?;
        let now = Local::now();
        let next = self.change_schedule(id, |s| {
            if s.timing != timing {
                s.next = timing.next(now);
            }
            (s.timing, s.first, s.join) = (timing, rules.first, rules.join);
            s.next
        })?;
        Ok(json!({ "done": 1, "next": tell_time(next, now) }))
    }

    pub(super) fn pause_schedule(self: &Rc<Self>, id: u64, on: bool) -> Reply {
        self.change_schedule(id, |s| {
            if on && !s.on {
                s.next = s.timing.next(Local::now());
            }
            s.on = on;
        })?;
        Ok(json!({ "done": 1 }))
    }

    /// Does it now as well. The next time stays as it is.
    pub(super) async fn run_schedule_now(self: &Rc<Self>, id: u64) -> Reply {
        let schedule = self.change_schedule(id, |s| s.clone())?;
        let (mut done, mut errors) = (0, Vec::new());
        for task in &schedule.tasks {
            let Ok(member) = self.member(&task.bot) else { continue };
            match self.run_task(&member, &schedule, task.plan.clone()).await {
                Ok(()) => done += 1,
                Err(why) => errors.push(format!("{}: {why}", task.bot)),
            }
        }
        Ok(json!({ "done": done, "error": (!errors.is_empty()).then(|| errors.join(" ")) }))
    }

    /// A job that has begun goes on.
    pub(super) fn remove_schedule(self: &Rc<Self>, id: u64) -> Reply {
        self.change_schedule(id, |_| ())?;
        self.schedules.borrow_mut().retain(|s| s.id != id);
        for member in self.all() {
            let mut s = member.state.borrow_mut();
            s.due.retain(|j| j.schedule != Some(id));
            s.runs.remove(&id);
        }
        Ok(json!({ "done": 1 }))
    }

    /// A bot is off the list, so nothing is planned for it any more.
    pub(super) fn unschedule(&self, name: &str) {
        let mut schedules = self.schedules.borrow_mut();
        schedules.iter_mut().for_each(|s| s.tasks.retain(|t| t.bot != name));
        schedules.retain(|s| !s.tasks.is_empty());
    }

    pub(super) fn shown_schedules(&self) -> Vec<Value> {
        let now = Local::now();
        let show_bot = |id: u64, name: &str| {
            let Ok(member) = self.member(name) else { return json!({ "name": name }) };
            let s = member.state.borrow();
            let doing = match &s.current {
                Some(job) if job.schedule == Some(id) => Some("running"),
                _ => s.is_on_schedule(id).then_some("waiting"),
            };
            let last = s.runs.get(&id).map(|r| json!({ "result": r.result, "message": r.message, "at": tell_time((r.at / 1000) as i64, now) }));
            json!({ "name": name, "doing": doing, "last": last })
        };
        let show = |s: &Schedule| {
            json!({
                "id": s.id, "label": s.label, "when": s.timing.describe(), "timing": s.timing, "first": s.first, "join": s.join,
                "dimension": s.location.as_ref().map(|location| location.dimension),
                "on": s.on, "next": tell_time(s.next, now), "bots": s.tasks.iter().map(|t| show_bot(s.id, &t.bot)).collect::<Vec<_>>(),
            })
        };
        self.schedules.borrow().iter().map(show).collect()
    }
}

/// What the schedules held when the console ended, with only the bots there are.
pub(super) fn still_good(schedules: Vec<Value>, is_bot: impl Fn(&str) -> bool) -> Vec<Schedule> {
    let mut good: Vec<Schedule> = schedules.into_iter().filter_map(|s| serde_json::from_value(s).ok()).collect();
    good.iter_mut().for_each(|s| s.tasks.retain(|t| is_bot(&t.bot)));
    good.retain(|s| !s.tasks.is_empty() && s.timing.clone().checked().is_ok());
    good
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use chrono::NaiveDate;
    use serde_json::Map;

    use super::super::Paths;
    use super::*;

    /// A clock where no hour is ever left out.
    fn plain(at: NaiveDateTime) -> Option<i64> {
        Some(at.and_utc().timestamp())
    }

    /// 25 December 2026 is a Friday.
    fn friday(hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 25).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn at(times: &[u16], days: &[u8]) -> Timing {
        Timing::At { times: times.to_vec(), days: days.to_vec() }.checked().unwrap()
    }

    #[test]
    fn finds_the_next_time() {
        let next = |timing: &Timing, now: NaiveDateTime| timing.after(plain(now).unwrap(), now, plain) - plain(now).unwrap();
        let hour = 3600;
        let twice = at(&[1200, 480], &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(next(&twice, friday(7, 0)), hour);
        assert_eq!(next(&twice, friday(8, 0)), 12 * hour, "not the same time again");
        assert_eq!(next(&twice, friday(21, 0)), 11 * hour, "tomorrow");
        assert_eq!(next(&at(&[480], &[4]), friday(8, 0)), 7 * 24 * hour, "only on Fridays");
        assert_eq!(next(&at(&[480], &[0]), friday(8, 0)), 3 * 24 * hour);
        assert_eq!(next(&Timing::Every(90), friday(8, 0)), 5400);
    }

    #[test]
    fn an_hour_that_the_clocks_skip_comes_later() {
        let skips = |at: NaiveDateTime| {
            let gap = friday(2, 0)..friday(3, 0);
            let shift = if at < gap.start { 0 } else { 3600 };
            (!gap.contains(&at)).then(|| at.and_utc().timestamp() - shift)
        };
        let now = friday(1, 0);
        assert_eq!(at(&[150], &[4]).after(skips(now).unwrap(), now, skips), skips(friday(3, 30)).unwrap());
    }

    #[test]
    fn every_so_often_does_not_drift() {
        let now = Local::now();
        let time = now.timestamp();
        assert_eq!(Timing::Every(10).next_from(time - 5, now), time + 595);
        assert_eq!(Timing::Every(10).next_from(time - 5000, now), time + 600, "after a long break it starts anew");
    }

    #[test]
    fn says_when_in_words() {
        for (timing, text) in [
            (Timing::Every(45), "Every 45 minutes"),
            (Timing::Every(60), "Every hour"),
            (Timing::Every(180), "Every 3 hours"),
            (Timing::Every(1440), "Every day"),
            (at(&[1200, 485], &[6, 5, 4, 3, 2, 1, 0]), "Every day at 08:05 and 20:00"),
            (at(&[0], &[0, 1, 2, 3, 4]), "Monday to Friday at 00:00"),
            (at(&[600], &[5, 0, 2]), "Monday, Wednesday and Saturday at 10:00"),
        ] {
            assert_eq!(timing.describe(), text);
        }
        let now = friday(12, 0);
        let days = [(0, "today 12:00"), (1, "tomorrow 12:00"), (3, "Monday 12:00"), (-1, "yesterday 12:00"), (7, "1 Jan 12:00")];
        for (ahead, text) in days {
            assert_eq!(day_and_time(now + TimeDelta::days(ahead), now), text);
        }
    }

    #[test]
    fn times_that_make_no_sense_are_turned_down() {
        let at = |times: Vec<u16>, days: Vec<u8>| Timing::At { times, days };
        for wrong in [
            Timing::Every(0),
            Timing::Every(4),
            Timing::Every(u32::MAX),
            at(vec![], vec![1]),
            at(vec![1440], vec![1]),
            at(vec![5], vec![7]),
            at(vec![5], vec![]),
        ] {
            assert!(wrong.clone().checked().is_err(), "{wrong:?}");
        }
    }

    /// A console with two bots that aren't in the game.
    fn console(folder: &std::path::Path) -> Rc<Console> {
        let paths = Paths { config: folder.join("config.json"), bots: folder.join("bots"), sign_in: folder.join("sign-in") };
        let server = Map::from_iter([("host".into(), json!("mc.test")), ("port".into(), json!(19132))]);
        Console::new(paths, Some(server), true)
    }

    fn rules(value: Value) -> Rules {
        serde_json::from_value(value).unwrap()
    }

    #[tokio::test]
    async fn a_map_schedule_remembers_its_world_before_trying_to_join() {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-map-schedule-{}", std::process::id()));
        let run = async {
            let first = console(&folder);
            let bot = Rc::new(Member::new("Rex"));
            first.members.borrow_mut().insert(bot.name.clone(), bot.clone());
            let wish = serde_json::from_value(json!({ "type": "goto", "x": 4, "z": 2 })).unwrap();
            let add = |dimension: Value| {
                let rules = rules(json!({ "timing": { "every": 30 }, "dimension": dimension }));
                first.add_schedule(std::slice::from_ref(&bot), &wish, rules)
            };
            assert!(add(Value::Null).is_err() && add(json!(3)).is_err());
            assert!(add(json!(1)).is_ok());
            first.save_now();
            let next = console(&folder);
            let mut schedule = next.schedules.borrow()[0].clone();
            assert!(schedule.location.as_ref().unwrap().matches("mc.test:19132", 1));
            let plan = schedule.tasks[0].plan.clone();
            schedule.location.as_mut().unwrap().server = "other.test:19132".into();
            assert_eq!(next.begin_task(&bot, &schedule, plan.clone()).await.unwrap_err(), WRONG_LOCATION);
            schedule.location = None;
            assert_eq!(next.begin_task(&bot, &schedule, plan).await.unwrap_err(), UNKNOWN_LOCATION);
        };
        tokio::task::LocalSet::new().run_until(run).await;
        let _ = fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn a_schedule_is_kept_and_runs_on_time() {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-schedule-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let run = async {
            let first = console(&folder);
            let bots: Vec<Rc<Member>> = ["Rex", "Max"].map(|n| Rc::new(Member::new(n))).to_vec();
            first.members.replace(BTreeMap::from_iter(bots.iter().map(|b| (b.name.clone(), b.clone()))));
            let wish: Wish = serde_json::from_value(json!({ "type": "farm", "item": "dirt", "count": 5, "split": true })).unwrap();
            assert!(first.add_schedule(&bots, &wish, rules(json!({ "timing": { "every": 1 } }))).is_err());
            assert!(first.add_schedule(&bots, &wish, rules(json!({ "timing": { "every": 60 } }))).is_ok());
            assert!(first.add_schedule(&bots[..1], &wish, rules(json!({ "timing": { "at": { "times": [480], "days": [0, 1] } } }))).is_ok());
            first.save_now();

            // It starts again, and still knows them.
            let console = console(&folder);
            let shown = console.shown_schedules();
            assert_eq!((shown.len(), &shown[0]["label"], &shown[0]["when"]), (2, &json!("Farm 5 Dirt"), &json!("Every hour")));
            let labels: Vec<String> = console.schedules.borrow()[0].tasks.iter().map(|t| t.plan.label.clone()).collect();
            assert_eq!(labels, ["Farm 3 Dirt", "Farm 2 Dirt"], "each has its share");

            // Nothing happens before it's time.
            let now = Local::now();
            console.run_schedules(now);
            assert!(console.member("Rex").unwrap().state.borrow().runs.is_empty());

            // An hour later Max is on its way into the game, and Rex isn't there.
            console.member("Max").unwrap().state.borrow_mut().is_starting = true;
            console.run_schedules(now + TimeDelta::seconds(3601));
            sleep(Duration::from_millis(20)).await;
            let id = console.schedules.borrow()[0].id;
            let rex = console.member("Rex").unwrap();
            assert_eq!(rex.state.borrow().runs[&id].message, "It wasn't in the game.");
            let max = console.member("Max").unwrap();
            assert_eq!(max.state.borrow().due[0].label, "Farm 2 Dirt");
            console.run_schedules(now + TimeDelta::seconds(7300));
            sleep(Duration::from_millis(20)).await;
            assert_eq!(max.state.borrow().due.len(), 1, "it hasn't got round to the last one yet");

            // A set time that passed long ago isn't made up for, and a paused one isn't run.
            let set = console.schedules.borrow()[1].id;
            console.schedules.borrow_mut()[1].next = now.timestamp() - TOO_LATE - 5;
            console.run_schedules(now);
            assert_eq!(rex.state.borrow().runs[&set].message, "The console wasn't running at that time.");
            assert!(console.schedules.borrow()[1].next > now.timestamp());
            assert!(console.pause_schedule(set, false).is_ok());
            rex.state.borrow_mut().runs.clear();
            console.run_schedules(now + TimeDelta::days(8));
            assert!(!rex.state.borrow().runs.contains_key(&set));

            // Taking a bot off the list leaves the others'.
            console.unschedule("Rex");
            assert_eq!(console.shown_schedules().len(), 1);
            assert!(console.remove_schedule(id).is_ok() && max.state.borrow().due.is_empty());
            assert_eq!(console.remove_schedule(id).unwrap_err().status, 404);
        };
        tokio::task::LocalSet::new().run_until(run).await;
        let _ = fs::remove_dir_all(folder);
    }
}
