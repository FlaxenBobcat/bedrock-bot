//! The console: all the bots on one page. It starts and stops them and gives them jobs.
//!
//! The bots run inside this program. What each of them is to do is saved, and those that were in the game when the program
//! ended come back when it starts again.

pub mod check;
pub mod jobs;
mod map;
pub mod member;
mod preview;
mod schedule;
mod server;
mod solid;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Write;
use std::net::Ipv4Addr;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex as SyncMutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, Notify, Semaphore, oneshot};
use tokio::task::LocalSet;
use tokio::time::{interval, sleep, timeout};

use self::check::{Crowd, check, crowd};
use self::jobs::{Items, Job, Plan, Wish};
use self::map::Atlas;
use self::member::{Finished, Member, Result as Ending, Running, State};
use self::preview::Previews;
use self::schedule::Schedule;
use crate::bot::build::plans;
use crate::bot::household::{Households, LARGEST};
use crate::bot::life::{Journal, Line, MOST_LISTENED, Settings, change_listened, is_usual_name, listened_to, player_trouble};
use crate::bot::report::{Place, Thing};
use crate::bot::run::Order;
use crate::fleet::Fleet;
use crate::net::identity::GAME_VERSION;
use crate::pictures::Pictures;
use crate::skin::{Arms, Skin};

const USUAL_PORT: u16 = 8440;

/// How many bots may run at once, unless `maxBots` in the settings says otherwise.
const USUAL_MOST_BOTS: usize = 48;
/// Catches a slip of the keyboard. No server we know of takes as many.
const HIGHEST_MOST_BOTS: usize = 500;
const LONGEST_QUEUE: usize = 30;
/// So many bots may be on their way into the game at once: the server sends each of them the world around it.
const JOINING_AT_ONCE: usize = 4;
/// Between one bot starting and the next.
const START_GAP: Duration = Duration::from_millis(250);
/// A bot that isn't in the game by then no longer counts as on its way.
const JOINING_TIME: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How often the map takes in what the bots have seen.
const MAP_EVERY: Duration = Duration::from_secs(2);
/// A bot that doesn't answer for so long is looked at again the next time.
const PATIENCE: Duration = Duration::from_millis(2500);
/// How long all bots together get to leave.
const FAREWELL: Duration = Duration::from_secs(15);
const RECONNECT_SECONDS: u64 = 10;
/// How often the server is asked how many are playing, while someone has the page open.
const COUNT_EVERY: Duration = Duration::from_secs(5);
/// The page asks for news every second or so. If it hasn't for this long, nobody is looking.
const UNWATCHED: Duration = Duration::from_secs(15);
/// How long starting a bot waits to hear whether there's a place left.
const COUNT_TIME: Duration = Duration::from_secs(1);

const NAMES: [&str; 9] = ["HelperBot", "GuardOne", "GuardTwo", "GuardThree", "GuardFour", "GuardFive", "GuardSix", "GuardSeven", "GuardEight"];

/// Names to offer for new bots.
fn usual_names(most: usize) -> impl Iterator<Item = String> {
    NAMES
        .iter()
        .map(|n| n.to_string())
        .chain(["TestBotNine", "TestBotTen", "TestBotEleven"].map(Into::into))
        .chain((13..=most.max(USUAL_MOST_BOTS)).map(|n| format!("TestBot{n}")))
}

/// How many bots may run at once. A number that makes no sense doesn't count.
fn most_bots(settings: &Map<String, Value>) -> usize {
    let most = settings.get("maxBots").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    most.filter(|n| (1..=HIGHEST_MOST_BOTS).contains(n)).unwrap_or(USUAL_MOST_BOTS)
}

/// What's wrong with a name for a new bot. (It's also the name of a folder.)
fn name_trouble(name: &str) -> Option<&'static str> {
    if !name_is!(name, r"^[A-Za-z][A-Za-z0-9_]{2,15}$") {
        return Some("A name needs 3 to 16 letters, numbers or underscores, starting with a letter. No spaces.");
    }
    name_is!(name, r"(?i)^(con|prn|aux|nul|com\d|lpt\d)$").then_some("Windows doesn't allow that name. Choose another.")
}

/// Something the page asked for can't be done.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    status: u16,
    why: String,
    /// The server looks full, but trying is allowed.
    is_full: bool,
}

fn refuse<T>(status: u16, why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal { status, why: why.into(), is_full: false })
}

type Reply = Result<Value, Refusal>;

/// Where everything is kept. Usually in the folder the program is started from.
pub struct Paths {
    /// Which server to join, and other settings for all bots.
    pub config: PathBuf,
    /// A folder for each bot, and the console's own notes.
    pub bots: PathBuf,
    pub sign_in: PathBuf,
}

impl Paths {
    /// Finds out right away if nothing can be saved, rather than when the first bot joins.
    fn check(&self) -> Result<(), String> {
        let probe = self.bots.join("test.tmp");
        fs::create_dir_all(&self.bots).and_then(|()| fs::write(&probe, "")).and_then(|()| fs::remove_file(&probe)).map_err(|e| {
            format!("Can't write to {}: {e}. The folder has to belong to whoever runs this program, also in a container.", self.bots.display())
        })
    }
}

/// How the console is set up from outside.
pub struct Setup {
    pub paths: Paths,
    /// For its page: the first of these that's free.
    pub ports: RangeInclusive<u16>,
    /// Which server to join, if that's not for the page to say.
    pub fixed: Option<Map<String, Value>>,
    /// In a container, where other computers open the page: names it has besides those of a home network.
    pub outside: Option<Vec<String>>,
}

impl Setup {
    pub fn from_environment() -> Result<Setup, String> {
        let text = |name: &str| std::env::var(name).ok().filter(|t| !t.trim().is_empty());
        let port =
            |name: &str, usual: u16| text(name).map_or(Ok(usual), |t| t.trim().parse().map_err(|_| format!("{name} has to be a port number.")));
        let path = |name: &str, usual: &str| std::env::var_os(name).map_or_else(|| PathBuf::from(usual), PathBuf::from);
        let fixed = match text("MC_HOST") {
            Some(host) => Some(Map::from_iter([("host".into(), json!(host.trim())), ("port".into(), json!(port("MC_PORT", 19132)?))])),
            None => None,
        };
        let names = || text("PANEL_HOSTS").unwrap_or_default().split(',').map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()).collect();
        let outside = (fixed.is_some() || text("CONSOLE_OUTSIDE").is_some()).then(names);
        let paths = Paths {
            config: path("CONSOLE_CONFIG", "config.json"),
            bots: path("CONSOLE_DATA", "bots"),
            sign_in: path("CONSOLE_SIGN_IN", "auth-cache"),
        };
        let port = port("CONSOLE_PORT", USUAL_PORT)?;
        Ok(Setup { paths, ports: port..=port, fixed, outside })
    }

    async fn listen(&self) -> Result<(TcpListener, u16), String> {
        // From inside a container, only the outside is of use.
        let from = if self.outside.is_some() { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        let mut last = String::from("There's no port for the console's page.");
        for port in self.ports.clone() {
            match TcpListener::bind((from, port)).await {
                Ok(listener) => return Ok((listener, port)),
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    last = format!("Port {port} is taken. Is the console already open? See http://localhost:{port}");
                }
                Err(e) => last = format!("The console can't open port {port}: {e}"),
            }
        }
        Err(last)
    }
}

/// Runs the console until it's told to end. `begun` gets it and the port of its page as soon as that can be opened.
pub fn run(setup: Setup, begun: impl FnOnce(&Rc<Console>, u16)) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    LocalSet::new().block_on(&runtime, async {
        let (listener, port) = setup.listen().await?;
        setup.paths.check()?;
        let console = Console::new(setup.paths, setup.fixed, setup.outside.is_some());
        console.log(format!("Console: http://localhost:{port}"));
        tokio::task::spawn_local(server::serve(console.clone(), listener, setup.outside));
        tokio::task::spawn_local(console.clone().keep_map());
        tokio::task::spawn_local(console.clone().keep_count());
        console.bring_back();
        tokio::task::spawn_local(console.clone().keep_schedules());
        begun(&console, port);
        tokio::select! {
            () = crate::told_to_end() => {
                console.log("Closing.");
                console.close().await;
            }
            // Its last answer still has to get out.
            () = console.closed.notified() => sleep(Duration::from_millis(300)).await,
        }
        Ok(())
    })
}

pub struct Console {
    paths: Paths,
    /// The settings are given from outside, so the page can't change them.
    fixed: Option<Map<String, Value>>,
    /// Started and stopped from outside, as in a container.
    is_outside: bool,
    fleet: Fleet,
    items: Items,
    pictures: Pictures,
    atlas: Arc<Atlas>,
    previews: Arc<Previews>,
    members: RefCell<BTreeMap<String, Rc<Member>>>,
    schedules: RefCell<Vec<Schedule>>,
    /// What the server said last about how many are playing.
    counted: RefCell<Option<Counted>>,
    /// Time to ask the server again.
    count_now: Notify,
    /// When a page last asked for news.
    watched: Cell<Option<Instant>>,
    next_id: Cell<u64>,
    /// A place for each of the bots that may be joining, and the turn to start the next one.
    joining: Semaphore,
    launching: Mutex<()>,
    is_saving: Cell<bool>,
    is_closing: Cell<bool>,
    /// Pages open now, and when there last was one.
    windows: Cell<usize>,
    pub closed: Notify,
}

struct Counted {
    /// Which server it was: the settings may have changed since.
    host: String,
    port: u16,
    /// Nothing if it didn't answer.
    crowd: Option<Crowd>,
    /// It left a question unanswered since then.
    has_missed: bool,
}

/// What `console.json` holds.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    next_id: u64,
    bots: Vec<SavedBot>,
    schedules: Vec<Value>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { next_id: 1, bots: Vec::new(), schedules: Vec::new() }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedBot {
    name: String,
    wanted: bool,
    #[serde(deserialize_with = "if_readable")]
    current: Option<Job>,
    #[serde(deserialize_with = "if_readable")]
    queue: VecDeque<Job>,
    held: bool,
    #[serde(deserialize_with = "if_readable")]
    history: VecDeque<Finished>,
    #[serde(deserialize_with = "if_readable")]
    due: VecDeque<Job>,
    visiting: bool,
    #[serde(deserialize_with = "if_readable")]
    runs: BTreeMap<u64, Finished>,
}

/// Jobs that another version wrote down are left out rather than losing the whole file.
fn if_readable<'a, D: Deserializer<'a>, T: Default + serde::de::DeserializeOwned>(value: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(value)?).unwrap_or_default())
}

#[derive(Serialize)]
struct Person {
    name: String,
    at: Option<Place>,
    dimension: i32,
    /// In view, not just somewhere on the server.
    seen: bool,
    bot: bool,
}

impl Console {
    pub fn new(paths: Paths, fixed: Option<Map<String, Value>>, is_outside: bool) -> Rc<Console> {
        let console = Rc::new(Console {
            pictures: Pictures::new(&paths.bots),
            atlas: Atlas::new(&paths.bots),
            previews: Arc::default(),
            paths,
            fixed,
            is_outside,
            fleet: Fleet::default(),
            items: jobs::items(),
            members: RefCell::default(),
            schedules: RefCell::default(),
            counted: RefCell::default(),
            count_now: Notify::new(),
            watched: Cell::default(),
            next_id: Cell::default(),
            joining: Semaphore::new(JOINING_AT_ONCE),
            launching: Mutex::default(),
            is_saving: Cell::default(),
            is_closing: Cell::default(),
            windows: Cell::default(),
            closed: Notify::new(),
        });
        console.load();
        console
    }

    pub fn log(&self, text: impl AsRef<str>) {
        println!("[{}] {}", chrono::Local::now().format("%H:%M:%S"), text.as_ref());
    }

    // ---- What's saved ----

    fn notes(&self) -> PathBuf {
        self.paths.bots.join("console.json")
    }

    fn load(&self) {
        let saved: Saved = match fs::read_to_string(self.notes()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                self.log(format!("Could not read {}: {e}", self.notes().display()));
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        self.next_id.set(saved.next_id);
        for bot in saved.bots.into_iter().filter(|b| name_trouble(&b.name).is_none()) {
            let member = Member::new(&bot.name);
            {
                let mut s = member.state.borrow_mut();
                (s.wanted, s.current, s.queue, s.is_held, s.history) = (bot.wanted, bot.current, bot.queue, bot.held, bot.history);
                (s.due, s.is_visiting, s.runs) = (bot.due, bot.visiting, bot.runs);
            }
            self.members.borrow_mut().insert(bot.name, Rc::new(member));
        }
        self.all().iter().for_each(|m| self.dress(&m.name));
        self.schedules.replace(schedule::still_good(saved.schedules, |name| self.member(name).is_ok()));
    }

    fn save(self: &Rc<Self>) {
        if self.is_saving.replace(true) {
            return;
        }
        let console = self.clone();
        tokio::task::spawn_local(async move {
            sleep(Duration::from_millis(300)).await;
            console.save_now();
        });
    }

    fn save_now(&self) {
        self.is_saving.set(false);
        let note = |m: &Rc<Member>| {
            let s = m.state.borrow();
            SavedBot {
                name: m.name.clone(),
                wanted: s.wanted,
                current: s.current.clone(),
                queue: s.queue.clone(),
                held: s.is_held,
                history: s.history.clone(),
                due: s.due.clone(),
                visiting: s.is_visiting,
                runs: s.runs.clone(),
            }
        };
        let schedules = self.schedules.borrow().iter().map(|s| json!(s)).collect();
        let saved = Saved { next_id: self.next_id.get(), bots: self.all().iter().map(note).collect(), schedules };
        let text = serde_json::to_string_pretty(&saved).expect("our notes have a JSON form");
        if let Err(e) = fs::create_dir_all(&self.paths.bots).and_then(|()| crate::replace_file(&self.notes(), &text)) {
            self.log(format!("Could not save the queues: {e}"));
        }
    }

    /// The bots read this, to know each other as friends.
    fn names_file(&self) -> PathBuf {
        self.paths.bots.join("names.json")
    }

    fn share_names(&self) {
        let names: BTreeSet<String> = self.all().iter().flat_map(|m| [m.name.clone(), m.player.borrow().clone()]).collect();
        let names = json!(names);
        if let Err(e) = fs::create_dir_all(&self.paths.bots).and_then(|()| crate::replace_file(&self.names_file(), names.to_string())) {
            self.log(format!("Could not save the bots' names: {e}"));
        }
    }

    // ---- The bots ----

    fn all(&self) -> Vec<Rc<Member>> {
        self.members.borrow().values().cloned().collect()
    }

    fn member(&self, name: &str) -> Result<Rc<Member>, Refusal> {
        self.members.borrow().get(name).cloned().map_or_else(|| refuse(404, "No such bot."), Ok)
    }

    fn is_bot(&self, name: &str) -> bool {
        is_usual_name(name) || self.members.borrow().contains_key(name)
    }

    /// Bots that run or are about to.
    fn running(&self) -> Vec<Rc<Member>> {
        self.all().into_iter().filter(|m| m.is_up()).collect()
    }

    /// Everyone in the game, if we can tell. A bot's list can still hold people who have left since it joined, but someone
    /// who is here is on every bot's list.
    fn online(&self) -> Option<BTreeSet<String>> {
        let members = self.all();
        let mut lists = Vec::new();
        let mut names = BTreeSet::new();
        for m in &members {
            let s = m.state.borrow();
            if let Some(report) = s.report.as_ref().filter(|r| r.online) {
                names.insert(m.name.clone());
                lists.push(report.roster.clone());
            }
        }
        let (first, others) = lists.split_first()?;
        let is_away = |n: &String| members.iter().any(|m| m.name == *n && !m.state.borrow().is_online());
        names.extend(first.iter().filter(|n| others.iter().all(|l| l.contains(n)) && !is_away(n)).cloned());
        Some(names)
    }

    /// The settings for all bots, as they stand in the file.
    fn settings(&self) -> Result<Map<String, Value>, Refusal> {
        let unreadable = |e: String| refuse(409, format!("{} can't be read: {e}", self.paths.config.display()));
        let text = match (fs::read_to_string(&self.paths.config), &self.fixed) {
            (Ok(text), _) => text,
            (Err(e), Some(fixed)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(fixed.clone()),
            (Err(e), None) if e.kind() == std::io::ErrorKind::NotFound => return refuse(409, "Open Settings first and say which server to join."),
            (Err(e), _) => return unreadable(e.to_string()),
        };
        let mut settings: Map<String, Value> = serde_json::from_str(text.trim_start_matches('\u{feff}')).or_else(|e| unreadable(e.to_string()))?;
        settings.extend(self.fixed.clone().unwrap_or_default());
        Ok(settings)
    }

    /// Starts those that were in the game when the console ended.
    pub fn bring_back(self: &Rc<Self>) {
        for member in self.all() {
            if member.state.borrow().wanted {
                self.log(format!("{} comes back", member.name));
                member.state.borrow_mut().is_starting = true;
                tokio::task::spawn_local(self.clone().launch(member, true));
            }
        }
    }

    // ---- How many are playing ----

    /// The server the bots join.
    fn address(&self) -> Option<(String, u16)> {
        let settings: Settings = serde_json::from_value(Value::Object(self.settings().ok()?)).ok()?;
        Some((settings.host, settings.port))
    }

    /// Asks the server how many are playing, for as long as the console runs.
    async fn keep_count(self: Rc<Self>) {
        loop {
            if self.watched.get().is_some_and(|t| t.elapsed() < UNWATCHED) {
                self.count().await;
            }
            tokio::select! {
                () = sleep(COUNT_EVERY) => {}
                () = self.count_now.notified() => {}
            }
        }
    }

    async fn count(&self) -> Option<Crowd> {
        let (host, port) = self.address()?;
        let crowd = crowd(&host, port).await;
        self.note_count(host, port, crowd);
        crowd
    }

    fn note_count(&self, host: String, port: u16, crowd: Option<Crowd>) {
        let mut counted = self.counted.borrow_mut();
        // A busy server can miss a question. While bots are in the game, only the second one counts. They take a while to
        // notice that it's gone, so they aren't believed for longer.
        if let Some(last) = counted.as_mut().filter(|c| c.host == host && c.port == port && c.crowd.is_some() && !c.has_missed)
            && crowd.is_none()
            && self.online().is_some()
        {
            last.has_missed = true;
            return;
        }
        *counted = Some(Counted { host, port, crowd, has_missed: false });
    }

    /// A page is looking. If none was, the numbers are old.
    fn watch(&self) {
        if self.watched.replace(Some(Instant::now())).is_none_or(|t| t.elapsed() >= UNWATCHED) {
            self.count_now.notify_one();
        }
    }

    /// What the page shows about the server.
    fn server_now(&self, online: Option<usize>) -> Value {
        let Some((host, port)) = self.address() else { return json!({ "state": "unset" }) };
        let counted = self.counted.borrow();
        let crowd = counted.as_ref().filter(|c| c.host == host && c.port == port).map(|c| c.crowd);
        let online = online.and_then(|n| u32::try_from(n).ok());
        match crowd {
            Some(Some(crowd)) => json!({ "state": "on", "used": crowd.used.or(online), "max": crowd.max }),
            Some(None) => json!({ "state": "off" }),
            None if online.is_some() => json!({ "state": "on", "used": online, "max": null }),
            None => json!({ "state": "looking" }),
        }
    }

    async fn start(self: &Rc<Self>, name: &str, anyway: bool) -> Result<(), Refusal> {
        // If the server is off, joining says so.
        let crowd = if anyway { None } else { timeout(COUNT_TIME, self.count()).await.ok().flatten() };
        if let Some(trouble) = name_trouble(name) {
            return refuse(400, trouble);
        }
        let known = self.members.borrow().keys().find(|n| n.eq_ignore_ascii_case(name)).cloned();
        if let Some(same) = known.as_ref().filter(|n| *n != name) {
            return refuse(400, format!("There's already a bot called {same}."));
        }
        let online = self.online();
        // A bot with a person's name would throw them out, and count them as a bot.
        if known.is_none() && online.as_ref().is_some_and(|o| o.iter().any(|n| n.eq_ignore_ascii_case(name))) {
            return refuse(400, format!("{name} is already in the game. Choose another name."));
        }
        if self.is_closing.get() {
            return refuse(409, "The console is closing.");
        }
        let running = self.running();
        if running.iter().any(|m| m.name == name) {
            return refuse(409, format!("{name} is already running."));
        }
        let most = most_bots(&self.settings()?);
        if running.len() >= most {
            return refuse(409, format!("{most} is the most bots that may run at once. Stop one first, or change that in Settings."));
        }
        if let Some(Crowd { used: Some(used), max: Some(max) }) = crowd {
            // Those on their way in count too.
            let here = online.map_or(0, |o| o.len()).max(used as usize);
            let taken = here + running.iter().filter(|m| !m.state.borrow().is_online()).count();
            if taken >= max as usize {
                let why = format!("The server looks full: {taken} of {max} places are taken. Stop a bot first, or try anyway.");
                return Err(Refusal { status: 409, why, is_full: true });
            }
        }
        let member = self.members.borrow_mut().entry(name.into()).or_insert_with(|| Rc::new(Member::new(name))).clone();
        if known.is_none() {
            self.share_names();
        }
        self.dress(name);
        member.state.borrow_mut().is_starting = true;
        tokio::task::spawn_local(self.clone().launch(member, false));
        Ok(())
    }

    /// Lets a bot join when it's its turn. One that `comes back` keeps trying, for the server may only just be starting too.
    async fn launch(self: Rc<Self>, member: Rc<Member>, comes_back: bool) {
        let _place = self.joining.acquire().await;
        let turn = self.launching.lock().await;
        // It may have been told to leave while it was waiting.
        if self.is_closing.get() || !member.state.borrow().is_starting {
            return;
        }
        let result = self.launch_now(&member, comes_back).await;
        member.state.borrow_mut().is_starting = false;
        let is_started = match result {
            Ok(ended) => {
                self.log(format!("Started {}", member.name));
                tokio::task::spawn_local(self.clone().look_after(member.clone(), ended));
                true
            }
            Err(why) => {
                self.log(format!("{} did not start: {why}", member.name));
                let mut s = member.state.borrow_mut();
                s.drop_due(&why);
                s.failed = Some(why);
                false
            }
        };
        self.save();
        if is_started {
            sleep(START_GAP).await;
            drop(turn);
            let _ = timeout(JOINING_TIME, async {
                while member.state.borrow().running.is_some() && !member.state.borrow().is_online() {
                    sleep(Duration::from_millis(100)).await;
                }
            })
            .await;
        }
    }

    async fn launch_now(&self, member: &Member, comes_back: bool) -> Result<oneshot::Receiver<()>, String> {
        let settings = self.settings_for(&member.name)?;
        if !comes_back {
            // Look first: it says at once what's wrong.
            let found = check(&settings.host, settings.port, settings.offline).await;
            if !found.ok && !found.is_full {
                return Err(found.text);
            }
        }
        let home = &settings.folder;
        let file = fs::create_dir_all(home)
            .and_then(|()| fs::File::create(home.join("bot.log")))
            .map_err(|e| format!("Can't write to {}: {e}", home.display()))?;
        let file = SyncMutex::new(file);
        let journal = Journal::new(move |line| {
            // A full disk shouldn't end the bot.
            let _ = file.lock().unwrap_or_else(|e| e.into_inner()).write_all(format!("{line}\n").as_bytes());
        });
        let server = settings.server();
        let (handle, ended) = self.fleet.start(settings, journal.clone());
        let mut s = member.state.borrow_mut();
        s.running = Some(Running { handle, server, joined: None, is_leaving: false });
        s.journal = Some(journal);
        s.failed = None;
        s.wanted = true;
        Ok(ended)
    }

    fn settings_for(&self, name: &str) -> Result<Settings, String> {
        let mut base = self.settings().map_err(|e| e.why)?;
        base.insert("username".into(), name.into());
        base.insert("panelPort".into(), false.into());
        base.insert("namesFile".into(), json!(self.names_file()));
        base.insert("listenFile".into(), json!(self.paths.config));
        base.insert("skinFile".into(), json!(self.skin_file(name)));
        base.insert("buildingsFile".into(), json!(self.paths.bots.join("buildings.json")));
        base.entry("plansFolder").or_insert_with(|| json!(self.paths.config.with_file_name("plans")));
        base.entry("signInFolder").or_insert_with(|| json!(self.paths.sign_in));
        base.entry("reconnectSeconds").or_insert(RECONNECT_SECONDS.into());
        // Only HelperBot answers to "!" in chat, or they'd all obey at once.
        if name != "HelperBot" {
            base.insert("commandPrefix".into(), "#".into());
        }
        let settings: Settings = serde_json::from_value(Value::Object(base)).map_err(|e| format!("The settings make no sense: {e}"))?;
        let scout = Some(self.atlas.scout(&settings.server()));
        Ok(Settings { folder: self.paths.bots.join(name), scout, ..settings })
    }

    /// Looks at a bot every second, for as long as it runs.
    async fn look_after(self: Rc<Self>, member: Rc<Member>, mut ended: oneshot::Receiver<()>) {
        let mut looks = interval(LOOK_EVERY);
        looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let broke_down = loop {
            tokio::select! {
                biased;
                word = &mut ended => break word.is_err(),
                _ = looks.tick() => {
                    let _turn = member.turn.lock().await;
                    if self.look_at(&member).await {
                        self.advance(&member).await;
                    }
                }
            }
        };
        let _turn = member.turn.lock().await;
        let is_to_return = {
            let mut s = member.state.borrow_mut();
            let is_to_return = broke_down && s.wanted && !self.is_closing.get();
            s.is_gone(&member.name, is_to_return || self.is_closing.get());
            s.is_starting |= is_to_return;
            is_to_return
        };
        if is_to_return {
            self.log(format!("The thread of {} broke down. The bot comes back.", member.name));
            tokio::task::spawn_local(self.clone().launch(member.clone(), true));
        }
        self.save();
    }

    /// Asks the bot how it is. Returns whether it answered.
    async fn look_at(&self, member: &Member) -> bool {
        let Some(handle) = member.state.borrow().handle() else { return false };
        let Ok(Some(report)) = timeout(PATIENCE, handle.state()).await else { return false };
        let is_new = *member.player.borrow() != report.player;
        if is_new {
            member.player.replace(report.player.clone());
        }
        member.state.borrow_mut().take_report(report, Instant::now());
        if is_new {
            self.share_names();
        }
        true
    }

    /// Has its job ended, and what's next?
    async fn advance(self: &Rc<Self>, member: &Member) {
        loop {
            let (order, handle) = {
                let mut s = member.state.borrow_mut();
                let sum_up = |s: &State| (s.queue.len(), s.due.len(), s.history.front().map(|h| h.at), s.current.as_ref().map(|j| j.step));
                let before = sum_up(&s);
                let order = s.next_order(Instant::now());
                if order.is_some() || before != sum_up(&s) {
                    self.save();
                }
                (order, s.handle())
            };
            if order.is_none() && member.state.borrow().is_done_visiting() {
                self.log(format!("{} has done its job and leaves again", member.name));
                return self.say_goodbye(member).await;
            }
            let (Some((name, args)), Some(handle)) = (order, handle) else { return };
            let answer = handle.command(name, args).await;
            member.state.borrow_mut().take_answer(answer, Instant::now());
        }
    }

    /// Drops what the bot is doing, whoever ordered it.
    async fn halt(&self, member: &Member) {
        let handle = {
            let s = member.state.borrow();
            s.handle().filter(|_| s.is_online() && (s.current.is_some() || s.otherwise().is_some()))
        };
        if let Some(handle) = handle {
            let _ = handle.command("stop", Vec::new()).await;
            self.look_at(member).await;
        }
    }

    // ---- What the page can ask for ----

    /// Does something to each of the bots, and says for which it failed.
    async fn each<F: Future<Output = Result<(), Refusal>>>(&self, bots: &[Rc<Member>], what: impl Fn(Rc<Member>) -> F) -> Reply {
        let mut errors = Vec::new();
        for member in bots {
            let _turn = member.turn.lock().await;
            if let Err(refusal) = what(member.clone()).await {
                errors.push(refusal.why);
            }
        }
        let error = (!errors.is_empty()).then(|| errors.join(" "));
        Ok(json!({ "done": bots.len() - errors.len(), "error": error }))
    }

    /// What each of the bots has to do for one job.
    fn plans_for(&self, bots: &[Rc<Member>], wish: &Wish) -> Result<Vec<(String, Plan)>, Refusal> {
        if wish.kind == "spar" && bots.len() != 2 {
            return refuse(400, "Choose exactly two bots for a practice fight.");
        }
        let count = bots.len() as i32;
        let mut plans = Vec::new();
        for (i, member) in bots.iter().enumerate() {
            let mut own = wish.clone();
            if wish.kind == "spar" {
                own.player = bots[1 - i].name.clone();
            }
            if own.player == member.name {
                return refuse(400, format!("{} can't do that with itself.", member.name));
            }
            if wish.kind == "farm" && wish.split && !wish.endless {
                let total = wish.total().or_else(|why| refuse(400, why))?;
                if total < count {
                    return refuse(400, format!("{total} can't be shared between {count} bots."));
                }
                own.count = (total / count + i32::from((i as i32) < total % count)).into();
            }
            own.land = wish.land.map(|l| l.strip(i as i32, count));
            let plan = own.plan(&self.items, |n| self.is_bot(n)).or_else(|why| refuse(400, why))?;
            plans.push((member.name.clone(), plan));
        }
        Ok(plans)
    }

    /// Plans the job for all bots before any of them is told.
    async fn give_jobs(self: &Rc<Self>, bots: Vec<Rc<Member>>, wish: Wish, now: bool) -> Reply {
        let number = || self.next_id.replace(self.next_id.get() + 1);
        let jobs: BTreeMap<String, Job> = self.plans_for(&bots, &wish)?.into_iter().map(|(bot, plan)| (bot, Job::new(number(), plan))).collect();
        self.each(&bots, async |member| {
            let job = jobs[&member.name].clone();
            // Somebody has more for it to do, so it doesn't leave by itself.
            member.state.borrow_mut().is_visiting = false;
            if now {
                self.halt(&member).await;
                let mut s = member.state.borrow_mut();
                s.finish(Ending::Stopped, "Replaced by another job.");
                s.is_held = false;
                s.current = Some(job);
            } else {
                let mut s = member.state.borrow_mut();
                if s.queue.len() >= LONGEST_QUEUE {
                    return refuse(400, format!("{} already has {LONGEST_QUEUE} jobs waiting.", member.name));
                }
                s.queue.push_back(job);
            }
            self.save();
            self.advance(&member).await;
            Ok(())
        })
        .await
    }

    /// Ends the job, not the bot. Whatever is queued waits for a go-ahead.
    async fn stop_jobs(self: &Rc<Self>, bots: &[Rc<Member>]) -> Reply {
        self.each(bots, async |member| {
            self.halt(&member).await;
            let mut s = member.state.borrow_mut();
            s.finish(Ending::Stopped, "You stopped it.");
            s.drop_due("You stopped the bot.");
            s.is_held = !s.queue.is_empty();
            self.save();
            Ok(())
        })
        .await
    }

    /// On to the next job in the queue.
    async fn skip_jobs(self: &Rc<Self>, bots: &[Rc<Member>]) -> Reply {
        self.each(bots, async |member| {
            if member.state.borrow().queue.is_empty() && member.state.borrow().due.is_empty() {
                return refuse(400, format!("{} has nothing queued.", member.name));
            }
            self.halt(&member).await;
            {
                let mut s = member.state.borrow_mut();
                s.finish(Ending::Stopped, "Skipped.");
                s.is_held = false;
            }
            self.save();
            self.advance(&member).await;
            Ok(())
        })
        .await
    }

    async fn clear_queues(self: &Rc<Self>, bots: &[Rc<Member>]) -> Reply {
        self.each(bots, async |member| {
            let mut s = member.state.borrow_mut();
            s.queue.clear();
            s.drop_due("You cleared the queue.");
            s.is_held = false;
            self.save();
            Ok(())
        })
        .await
    }

    async fn unqueue(self: &Rc<Self>, bots: &[Rc<Member>], id: u64) -> Reply {
        self.each(bots, async |member| {
            let mut s = member.state.borrow_mut();
            let before = s.queue.len() + s.due.len();
            s.queue.retain(|j| j.id != id);
            s.due.retain(|j| j.id != id);
            if s.queue.len() + s.due.len() == before {
                return refuse(409, "That job has already started or gone.");
            }
            s.is_held &= !s.queue.is_empty();
            self.save();
            Ok(())
        })
        .await
    }

    async fn turn(&self, bots: &[Rc<Member>], what: &str, on: bool) -> Reply {
        self.each(bots, async |member| {
            let handle = member.state.borrow().handle();
            let answer = match handle {
                Some(handle) => handle.command(what, vec![if on { "on" } else { "off" }.into()]).await,
                None => Err(format!("{} isn't in the game.", member.name)),
            };
            answer.map(|_| ()).or_else(|why| refuse(409, why))
        })
        .await
    }

    /// A sentence for each of the bots, as if said to them, and what they answer.
    async fn tell(&self, bots: &[Rc<Member>], text: &str) -> Reply {
        let text = text.trim();
        if text.is_empty() {
            return refuse(400, "Type what they should do.");
        }
        let mut replies = Vec::new();
        for member in bots {
            let _turn = member.turn.lock().await;
            let handle = member.state.borrow().handle();
            let Some(handle) = handle else {
                replies.push(format!("{} isn't in the game.", member.name));
                continue;
            };
            match handle.command("tell", vec![text.into()]).await {
                // The sentence was meant for another of them.
                Ok((reply, _)) if reply.is_empty() => {}
                Ok((reply, _)) => replies.push(format!("{}: {reply}", member.name)),
                Err(why) => replies.push(format!("{}: {why}", member.name)),
            }
        }
        Ok(json!({ "replies": replies }))
    }

    async fn leave(self: &Rc<Self>, bots: &[Rc<Member>]) -> Reply {
        self.each(bots, async |member| {
            if !member.is_up() {
                return refuse(409, format!("{} isn't running.", member.name));
            }
            self.say_goodbye(&member).await;
            Ok(())
        })
        .await
    }

    async fn say_goodbye(self: &Rc<Self>, member: &Member) {
        let handle = {
            let mut s = member.state.borrow_mut();
            s.wanted = false;
            s.is_starting = false;
            s.finish(Ending::Stopped, "The bot left the server.");
            s.drop_due("The bot left the server.");
            s.is_held = !s.queue.is_empty();
            if let Some(running) = &mut s.running {
                running.is_leaving = true;
            }
            s.handle()
        };
        if let Some(handle) = handle {
            let _ = handle.orders.send(Order::Leave).await;
        }
        self.save();
    }

    /// Off the list. Its folder stays.
    async fn remove(self: &Rc<Self>, bots: &[Rc<Member>]) -> Reply {
        let reply = self
            .each(bots, async |member| {
                if member.is_up() {
                    return refuse(409, format!("{} is still running.", member.name));
                }
                self.members.borrow_mut().remove(&member.name);
                self.unschedule(&member.name);
                Ok(())
            })
            .await;
        self.share_names();
        self.save();
        reply
    }

    // ---- Building plans ----

    /// Where the bots of this console find their plans.
    fn plans_folder(&self) -> PathBuf {
        let set = self.settings().ok().and_then(|s| Some(PathBuf::from(s.get("plansFolder")?.as_str()?)));
        set.unwrap_or_else(|| self.paths.config.with_file_name("plans"))
    }

    fn plan_names(&self) -> Reply {
        Ok(json!({ "names": plans::names(&self.plans_folder()) }))
    }

    /// Keeps a plan from the page, or tells about one.
    async fn take_plan(&self, sent: Vec<u8>) -> Reply {
        let told = plans::answer(self.plans_folder(), sent).await;
        told.unwrap_or_else(|| Err("Not understood".into())).or_else(|why| refuse(400, why))
    }

    /// Gets a plan ready to be shown on the map.
    async fn preview(&self, name: String) -> Reply {
        let (previews, folder) = (self.previews.clone(), self.plans_folder());
        let told = tokio::task::spawn_blocking(move || previews.open(&folder, &name)).await;
        told.unwrap_or_else(|_| Err("reading that plan went wrong".into())).or_else(|why| refuse(400, format!("I can't show that: {why}.")))
    }

    /// A picture of a plan from above: "123/all.png", or "123/7.png" for the layer that has 7 under it.
    async fn plan_picture(&self, path: &str) -> Option<Vec<u8>> {
        let (id, layer) = path.strip_suffix(".png")?.split_once('/')?;
        let (id, layer) = (id.parse().ok()?, if layer == "all" { None } else { Some(layer.parse().ok()?) });
        let previews = self.previews.clone();
        tokio::task::spawn_blocking(move || previews.picture(id, layer)).await.ok()?
    }

    /// The outsides of a plan, for the 3D view.
    async fn plan_faces(&self, id: &str) -> Result<Vec<u8>, Refusal> {
        let (id, previews) = (id.parse().ok(), self.previews.clone());
        let Some(id) = id else { return refuse(404, "Not found") };
        let faces = tokio::task::spawn_blocking(move || previews.faces(id)).await.or_else(|e| refuse(500, e.to_string()))?;
        match faces {
            Some(Some(faces)) => Ok(faces),
            Some(None) => refuse(400, "That plan has too many blocks for the 3D view. The map from above still shows it."),
            None => refuse(404, "Not found"),
        }
    }

    // ---- The map ----

    /// Takes in what the bots see, for as long as the console runs.
    async fn keep_map(self: Rc<Self>) {
        let mut has_failed = false;
        loop {
            sleep(MAP_EVERY).await;
            self.previews.tidy();
            has_failed = self.keep_up_map(false).await.is_err_and(|why| {
                if !has_failed {
                    self.log(why);
                }
                true
            });
        }
    }

    async fn keep_up_map(&self, at_once: bool) -> Result<(), String> {
        let atlas = self.atlas.clone();
        tokio::task::spawn_blocking(move || atlas.keep_up(at_once)).await.unwrap_or_else(|e| Err(format!("The map: {e}")))
    }

    /// The server whose land the page shows.
    fn server(&self) -> Result<String, Refusal> {
        let settings = Settings::deserialize(Value::Object(self.settings()?));
        settings.map(|s| s.server()).or_else(|e| refuse(409, format!("The settings make no sense: {e}")))
    }

    /// What the page asks about the land, such as "squares/0" or "ground/0/10/-5/20/9".
    /// The homes that bots share on this server.
    fn shared_homes(&self) -> Reply {
        let homes = Households::new(self.paths.bots.join("households.json"), self.server()?);
        let homes: Vec<Value> = homes.all().homes.iter().map(|h| h.shown()).collect();
        Ok(json!({ "homes": homes }))
    }

    async fn land(&self, path: &str) -> Reply {
        let (what, rest) = path.split_once('/').unwrap_or((path, ""));
        let numbers: Option<Vec<i32>> = rest.split('/').map(|n| n.parse().ok()).collect();
        let (atlas, server) = (self.atlas.clone(), self.server()?);
        let work: Box<dyn FnOnce() -> Value + Send> = match (what, numbers.as_deref()) {
            ("squares", Some(&[dimension])) => Box::new(move || atlas.squares(&server, dimension)),
            ("ground", Some(&[dimension, x0, z0, x1, z1])) if is_small(x0, x1) && is_small(z0, z1) => {
                Box::new(move || atlas.ground(&server, dimension, (x0, z0), (x1, z1)))
            }
            _ => return refuse(400, "Not understood"),
        };
        tokio::task::spawn_blocking(work).await.or_else(|e| refuse(500, e.to_string()))
    }

    /// A picture of the land: "0/1/-3.2.png" is the square at -3, 2 of the overworld, with a pixel for each block.
    async fn land_picture(&self, path: &str) -> Option<Vec<u8>> {
        let mut parts = path.strip_suffix(".png")?.split('/');
        let dimension = parts.next()?.parse().ok()?;
        let is_small = match parts.next()? {
            "1" => false,
            "4" => true,
            _ => return None,
        };
        let (x, z) = parts.next()?.split_once('.')?;
        // (further out there's no land)
        let place = |n: &str| n.parse::<i32>().ok().filter(|n| n.abs() < 1 << 20);
        let (x, z, atlas, server) = (place(x)?, place(z)?, self.atlas.clone(), self.server().ok()?);
        let paint = move || if is_small { atlas.small_picture(&server, dimension, x, z) } else { atlas.picture(&server, dimension, x, z) };
        tokio::task::spawn_blocking(paint).await.ok()?
    }

    /// The heights and colours of a piece of land, for the 3D view: "0/-64/32/300/280/1" is that of
    /// the overworld from -64, 32 on, 300 columns to the east and 280 to the south. The last number is how far apart they are.
    async fn relief(&self, path: &str) -> Option<Vec<u8>> {
        let numbers: Option<Vec<i32>> = path.split('/').map(|n| n.parse().ok()).collect();
        let [dimension, x, z, wide, deep, step] = numbers?.try_into().ok()?;
        let is_fine = |from: i32, long: i32| from.abs() < 1 << 28 && (1..=map::WIDEST_RELIEF).contains(&long);
        if !is_fine(x, wide) || !is_fine(z, deep) || !(1..=64).contains(&step) {
            return None;
        }
        let (atlas, server) = (self.atlas.clone(), self.server().ok()?);
        tokio::task::spawn_blocking(move || atlas.relief(&server, dimension, (x, z), (wide, deep), step)).await.ok()
    }

    async fn wipe_map(&self) -> Reply {
        let (atlas, server) = (self.atlas.clone(), self.server()?);
        let wiped = tokio::task::spawn_blocking(move || atlas.wipe(&server)).await.map_err(|e| e.to_string());
        wiped.and_then(|w| w.map_err(|e| e.to_string())).or_else(|e| refuse(500, format!("Can't wipe the map: {e}")))?;
        Ok(json!({ "done": 1 }))
    }

    // ---- Skins ----

    fn skin_file(&self, name: &str) -> PathBuf {
        self.paths.bots.join(name).join("skin.json")
    }

    /// Gives a bot without a skin one of the program's, so that they don't all look the same.
    fn dress(&self, name: &str) {
        let file = self.skin_file(name);
        if file.exists() {
            return;
        }
        let others: Vec<Skin> = self.all().iter().filter_map(|m| Skin::read(&self.skin_file(&m.name)).ok()?).collect();
        if let Err(why) = Self::keep_skin(Skin::least_worn(&others), &file) {
            self.log(format!("Can't give {name} a skin of its own: {why}"));
        }
    }

    fn keep_skin(skin: &Skin, file: &Path) -> std::io::Result<()> {
        file.parent().map_or(Ok(()), fs::create_dir_all)?;
        skin.save(file)
    }

    /// The picture for the page.
    fn skin_of(&self, name: &str) -> Reply {
        let skin = Skin::read(&self.skin_file(&self.member(name)?.name)).or_else(|why| refuse(400, why))?;
        Ok(skin.as_ref().unwrap_or(&Skin::all_built_in()[0]).for_page())
    }

    /// The id changes with every new skin. "waiting": the bot joined before this one was chosen.
    fn skin_info(&self, member: &Member) -> Value {
        let Ok(at) = fs::metadata(self.skin_file(&member.name)).and_then(|m| m.modified()) else { return json!({ "id": 0, "waiting": false }) };
        let joined = member.state.borrow().running.as_ref().and_then(|r| r.joined);
        let id = at.duration_since(UNIX_EPOCH).map_or(1, |t| t.as_millis() as u64);
        json!({ "id": id, "waiting": joined.is_some_and(|j| at > j.1) })
    }

    /// One of the built-in skins, a new picture, or other arms for it. Others see it when the bot joins the next time.
    fn set_skin(&self, wish: SkinWish) -> Reply {
        let file = self.skin_file(&self.member(&wish.bot)?.name);
        let skin = match (wish.png, Skin::read(&file)) {
            _ if let Some(name) = &wish.built_in => match Skin::built_in(name) {
                Some(skin) => skin.clone(),
                None => return refuse(400, "There's no such skin."),
            },
            (Some(png), _) => {
                let png = base64::engine::general_purpose::STANDARD.decode(png).unwrap_or_default();
                Skin::from_png(&png, wish.arms).or_else(|why| refuse(400, why))?
            }
            (None, Ok(Some(mut skin))) if skin.built_in.is_none() => {
                skin.arms = wish.arms.unwrap_or(skin.arms);
                skin
            }
            (None, Ok(_)) => return refuse(409, format!("{} wears a built-in skin. Choose a picture first.", wish.bot)),
            (None, Err(why)) => return refuse(400, why),
        };
        Self::keep_skin(&skin, &file).or_else(|e| refuse(500, e.to_string()))?;
        Ok(json!({ "done": 1, "arms": skin.arms }))
    }

    // ---- What the page shows ----

    fn overview(&self) -> Value {
        let online = self.online();
        let here = online.clone().unwrap_or_default();
        let members = self.all();
        let is_ours = |name: &str| members.iter().any(|m| m.name == name && m.state.borrow().is_online());
        let mut people: BTreeMap<String, Person> = BTreeMap::new();
        for m in &members {
            let s = m.state.borrow();
            for (r, p) in s.report.iter().filter(|r| r.online).flat_map(|r| r.players.iter().map(move |p| (r, p))) {
                if !here.contains(&p.name) || is_ours(&p.name) {
                    continue;
                }
                // Whoever has them in view knows best.
                if people.get(&p.name).is_none_or(|old| p.seen && !old.seen) {
                    people.insert(
                        p.name.clone(),
                        Person { name: p.name.clone(), at: Some(p.at), dimension: r.dimension, seen: p.seen, bot: self.is_bot(&p.name) },
                    );
                }
            }
        }
        for name in here.iter().filter(|n| !members.iter().any(|m| m.name == **n)) {
            people.entry(name.clone()).or_insert_with(|| Person { name: name.clone(), at: None, dimension: 0, seen: false, bot: self.is_bot(name) });
        }
        let mut people: Vec<Person> = people.into_values().collect();
        people.sort_by_key(|p| p.bot);
        let place = |name: &str| NAMES.iter().position(|n| *n == name).unwrap_or(NAMES.len());
        let mut bots: Vec<_> = members.iter().map(|m| m.brief()).collect();
        bots.sort_by(|a, b| place(&a.name).cmp(&place(&b.name)).then_with(|| natural(&a.name, &b.name)));
        let settings = self.settings();
        let most = settings.as_ref().map_or(USUAL_MOST_BOTS, most_bots);
        let free: Vec<String> = usual_names(most).filter(|n| !here.contains(n) && !members.iter().any(|m| m.name == *n)).take(12).collect();
        json!({
            "bots": bots,
            "people": people,
            "listeners": settings.as_ref().map(listened_to).unwrap_or_default(),
            "server": self.server_now(online.map(|o| o.len())),
            "schedules": self.shown_schedules(),
            "clock": chrono::Local::now().format("%H:%M").to_string(),
            "free": free,
            "maxBots": most,
            "ready": settings.is_ok(),
            "fixed": self.fixed.is_some(),
            "outside": self.is_outside,
        })
    }

    fn details(&self, name: &str) -> Reply {
        let member = self.member(name)?;
        let mut details = json!(member.brief());
        let s = member.state.borrow();
        let report = s.report.as_ref();
        let log = match &s.journal {
            Some(journal) => journal.recent(),
            // Not since the console started: the end of its log file says what happened.
            None => {
                let text = fs::read_to_string(self.paths.bots.join(name).join("bot.log")).unwrap_or_default();
                let lines: Vec<&str> = text.lines().collect();
                let last = lines.iter().skip(lines.len().saturating_sub(60));
                last.enumerate().map(|(i, l)| Line { id: i as u64 + 1, time: String::new(), text: l.to_string() }).collect()
            }
        };
        let nothing: Vec<Option<Thing>> = vec![None; 4];
        let more = json!({
            "skin": self.skin_info(&member),
            "absorption": report.map_or(0.0, |r| r.absorption),
            "held_slot": report.map_or(0, |r| r.held),
            "armour": report.map_or(&nothing, |r| &r.armour),
            "offhand": report.and_then(|r| r.offhand.as_ref()),
            "items": report.map(|r| &r.items[..]).unwrap_or_default(),
            "log": log,
        });
        if let (Value::Object(details), Value::Object(more)) = (&mut details, more) {
            details.extend(more);
        }
        Ok(details)
    }

    // ---- Settings and quitting ----

    fn shown_settings(&self) -> Value {
        let settings = self.settings();
        let is_ready = settings.is_ok();
        let settings = settings.unwrap_or_default();
        let most = most_bots(&settings);
        let or = |key: &str, usual: Value| settings.get(key).cloned().unwrap_or(usual);
        json!({
            "host": or("host", "".into()), "port": or("port", 19132.into()), "offline": or("offline", true.into()),
            "ready": is_ready, "version": GAME_VERSION,
            "onlyOreInSight": or("onlyOreInSight", Settings::default().only_ore_in_sight.into()),
            "autoChores": or("autoChores", Settings::default().auto_chores.into()),
            "homeSize": or("homeSize", LARGEST.into()), "largestHome": LARGEST,
            "autoGear": or("autoGear", Settings::default().auto_gear.into()),
            "warnPlayers": or("warnPlayers", Settings::default().warn_players.into()),
            "maxBots": most, "highestMaxBots": HIGHEST_MOST_BOTS,
        })
    }

    fn save_settings(&self, settings: &Map<String, Value>) -> Result<(), Refusal> {
        let text = serde_json::to_string_pretty(settings).expect("settings have a JSON form");
        let folder = self.paths.config.parent().filter(|p| !p.as_os_str().is_empty());
        let saved = folder.map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(&self.paths.config, &text));
        saved.or_else(|e| refuse(500, format!("Can't save the settings: {e}")))
    }

    /// Whether the bots take orders from someone in the game's chat. They read it from the same file.
    fn set_listener(&self, name: &str, on: bool) -> Reply {
        if let Some(trouble) = player_trouble(name) {
            return refuse(400, trouble);
        }
        let mut settings = self.settings()?;
        let names = change_listened(listened_to(&settings), name.trim(), on);
        if names.len() > MOST_LISTENED {
            return refuse(400, format!("The bots can listen to {MOST_LISTENED} players at most."));
        }
        settings.insert("listenTo".into(), json!(names));
        self.save_settings(&settings)?;
        Ok(json!({ "done": 1 }))
    }

    /// A setting that's on or off, such as whether the bots only mine ore they've seen. Those already running keep to what
    /// they started with.
    fn set_choice(&self, key: &str, on: bool) -> Reply {
        let mut settings = self.settings()?;
        settings.insert(key.into(), on.into());
        self.save_settings(&settings)?;
        Ok(json!({ "done": 1, "restart": !self.running().is_empty() }))
    }

    /// How many bots may run at once. Those already running stay, even if they are more.
    fn set_most_bots(&self, most: f64) -> Reply {
        if most.fract() != 0.0 || !(1.0..=HIGHEST_MOST_BOTS as f64).contains(&most) {
            return refuse(400, format!("It has to be a whole number from 1 to {HIGHEST_MOST_BOTS}."));
        }
        let mut settings = self.settings()?;
        settings.insert("maxBots".into(), json!(most as usize));
        self.save_settings(&settings)?;
        Ok(json!({ "done": 1 }))
    }

    /// How many bots a home is for that they share.
    fn set_home_size(&self, size: f64) -> Reply {
        if size.fract() != 0.0 || !(1.0..=LARGEST as f64).contains(&size) {
            return refuse(400, format!("It has to be a whole number from 1 to {LARGEST}."));
        }
        let mut settings = self.settings()?;
        settings.insert("homeSize".into(), json!(size as usize));
        self.save_settings(&settings)?;
        Ok(json!({ "done": 1, "restart": !self.running().is_empty() }))
    }

    fn change_settings(self: &Rc<Self>, server: Server) -> Reply {
        if self.fixed.is_some() {
            return refuse(409, "The server is set from outside this program.");
        }
        let Server { host, port, offline } = server;
        let old = self.settings().unwrap_or_default();
        let mut new = old.clone();
        new.extend([("host".into(), json!(host)), ("port".into(), json!(port)), ("offline".into(), json!(offline))]);
        self.save_settings(&new)?;
        self.count_now.notify_one();
        let has_moved = !old.is_empty() && ["host", "port", "offline"].iter().any(|k| old.get(*k) != new.get(*k));
        Ok(json!({ "done": 1, "restart": has_moved && !self.running().is_empty() }))
    }

    /// All bots say goodbye to the server first. Otherwise it could keep them online, and refuse to let them back in.
    pub async fn close(self: &Rc<Self>) {
        if self.is_closing.replace(true) {
            return self.closed.notified().await;
        }
        for member in self.running() {
            let mut s = member.state.borrow_mut();
            if let Some(running) = &mut s.running {
                running.is_leaving = true;
                let _ = running.handle.orders.try_send(Order::Leave);
            }
        }
        let gone = async {
            while self.all().iter().any(|m| m.state.borrow().running.is_some()) {
                sleep(Duration::from_millis(100)).await;
            }
        };
        if timeout(FAREWELL, gone).await.is_err() {
            self.log("Some bots took too long to leave.");
        }
        self.save_now();
        if let Err(why) = self.keep_up_map(true).await {
            self.log(why);
        }
        self.closed.notify_waiters();
    }
}

impl Member {
    fn is_up(&self) -> bool {
        let s = self.state.borrow();
        s.running.is_some() || s.is_starting
    }
}

/// Whether the page may ask about land this wide.
fn is_small(from: i32, to: i32) -> bool {
    from <= to && i64::from(to) - i64::from(from) < i64::from(map::WIDEST)
}

/// "TestBot9" comes before "TestBot10".
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let name = s.trim_end_matches(|c: char| c.is_ascii_digit());
        (name.to_lowercase(), s[name.len()..].parse::<u64>().unwrap_or(0))
    };
    split(a).cmp(&split(b))
}

/// Which server to join, as the page sends it.
struct Server {
    host: String,
    port: u16,
    offline: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SkinWish {
    bot: String,
    arms: Option<Arms>,
    png: Option<String>,
    built_in: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_fit_for_players_and_folders() {
        for good in ["Rex", "HelperBot", "a_1", "SixteenLettersOk"] {
            assert_eq!(name_trouble(good), None, "{good}");
        }
        for bad in ["", "Re", "9lives", "two words", "..", "SeventeenLettersX", "con", "Com1", "Zoë"] {
            assert!(name_trouble(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn numbers_in_names_count_as_numbers() {
        let mut names = vec!["TestBot13", "TestBot9", "Rex", "testBot10"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["Rex", "TestBot9", "testBot10", "TestBot13"]);
    }

    #[test]
    fn notes_of_the_first_version_can_be_read() {
        let text = r#"{ "maxPlayers": 30, "nextId": 7, "bots": [{ "name": "Rex", "home": "x", "pid": 12, "current": null, "held": true,
            "queue": [{ "id": 6, "label": "Old", "steps": [{ "kind": "work", "name": "farm", "args": ["dirt"] }] }],
            "history": [{ "label": "Farm 5 Dirt", "result": "done", "message": "Done.", "at": 1766400000000 }] }] }"#;
        let saved: Saved = serde_json::from_str(text).unwrap();
        assert_eq!((saved.next_id, saved.bots[0].queue.len(), saved.bots[0].history.len()), (7, 0, 1));
        assert!(!saved.bots[0].wanted);
    }

    #[test]
    fn the_page_hears_how_many_are_playing() {
        let paths = Paths { config: "no-such-config.json".into(), bots: "no-such-folder".into(), sign_in: "no-such-folder".into() };
        let server = |host: &str| Some(Map::from_iter([("host".into(), json!(host)), ("port".into(), json!(19132))]));
        let console = Console::new(paths, server("mc.test"), true);
        assert_eq!(console.server_now(None), json!({ "state": "looking" }));
        let hear = |host: &str, crowd| console.note_count(host.into(), 19132, crowd);
        hear("mc.test", Some(Crowd { used: Some(3), max: Some(17) }));
        assert_eq!(console.server_now(Some(2)), json!({ "state": "on", "used": 3, "max": 17 }));
        hear("mc.test", Some(Crowd::default()));
        assert_eq!(console.server_now(Some(2)), json!({ "state": "on", "used": 2, "max": null }), "it doesn't tell, the bots do");
        hear("mc.test", None);
        assert_eq!(console.server_now(Some(2)), json!({ "state": "off" }), "the bots are slow to notice");
        hear("other.test", Some(Crowd { used: Some(3), max: Some(17) }));
        assert_eq!(console.server_now(None), json!({ "state": "looking" }), "those numbers are another server's");
    }

    #[test]
    fn a_choice_about_ore_is_kept() {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-ore-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let paths = Paths { config: folder.join("config.json"), bots: folder.join("bots"), sign_in: folder.join("sign-in") };
        let write = |text: &str| fs::write(folder.join("config.json"), text).unwrap();
        write(r#"{ "host": "mc.test" }"#);
        let console = Console::new(paths, None, false);
        let is_on = || (console.shown_settings()["onlyOreInSight"] == true, console.settings_for("Rex").unwrap().only_ore_in_sight);
        assert_eq!(is_on(), (true, true), "on for whoever never chose");
        write(r#"{ "host": "mc.test", "onlyOreInSight": false, "autoFood": false }"#);
        assert_eq!(is_on(), (false, false), "an older choice counts");
        let server = Server { host: "other.test".into(), port: 19132, offline: true };
        assert!(console.change_settings(server).is_ok());
        assert_eq!(is_on(), (false, false), "another server doesn't change it");
        assert!(console.set_choice("onlyOreInSight", true).is_ok());
        assert_eq!(is_on(), (true, true));
        assert!(console.shown_settings()["autoChores"] == true && console.set_choice("autoChores", false).is_ok());
        assert!(!console.settings_for("Rex").unwrap().auto_chores);
        assert!(console.shown_settings()["warnPlayers"] == true && console.set_choice("warnPlayers", false).is_ok());
        assert!(!console.settings_for("Rex").unwrap().warn_players);
        assert_eq!(console.settings().ok().unwrap()["autoFood"], false, "the rest stays");
        let _ = fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn the_most_bots_can_be_changed() {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-most-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let paths = Paths { config: folder.join("config.json"), bots: folder.join("bots"), sign_in: folder.join("sign-in") };
        let write = |text: &str| fs::write(folder.join("config.json"), text).unwrap();
        write(r#"{ "host": "mc.test", "autoFood": false }"#);
        let console = Console::new(paths, None, false);
        let most = || console.shown_settings()["maxBots"].clone();
        assert_eq!(most(), USUAL_MOST_BOTS, "for whoever never chose");
        for wrong in [0.0, -3.0, 2.5, f64::NAN, HIGHEST_MOST_BOTS as f64 + 1.0] {
            assert_eq!(console.set_most_bots(wrong).unwrap_err().status, 400, "{wrong}");
        }
        assert!(console.set_most_bots(100.0).is_ok());
        assert_eq!((most(), console.settings().ok().unwrap()["autoFood"].clone()), (json!(100), json!(false)), "the rest stays");
        assert_eq!(usual_names(100).last().unwrap(), "TestBot100");

        // Two are running already, more than may from now on.
        assert!(console.set_most_bots(1.0).is_ok());
        for name in ["Rex", "Max"] {
            let member = Rc::new(Member::new(name));
            member.state.borrow_mut().is_starting = true;
            console.members.borrow_mut().insert(name.into(), member);
        }
        let refusal = console.start("Bob", true).await.unwrap_err();
        assert!(refusal.status == 409 && refusal.why.starts_with("1 is the most"), "{refusal:?}");
        assert_eq!(console.running().len(), 2, "they stay");
        for nonsense in ["0", "-1", "2.5", "\"many\"", "100000"] {
            write(&format!(r#"{{ "host": "mc.test", "maxBots": {nonsense} }}"#));
            assert_eq!(most(), USUAL_MOST_BOTS, "{nonsense}");
        }
        let _ = fs::remove_dir_all(folder);
    }
}
