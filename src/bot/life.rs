//! What a bot keeps when a connection ends: its settings and log, who its friends are, and what it was in the middle of.

use std::cell::{Cell, Ref, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::buildings::Register;
use super::chests::read_home;
use super::converse;
use super::course::Plans;
use super::household::Households;
use super::places::Places;
use super::stores::Stores;
use super::survey::Scout;
use super::trade::Traders;
use super::walls::Walls;
use super::work::Again;
use crate::net::identity::Passport;
use crate::path::router::Own;
use crate::proto::Pos;
use crate::skin::Skin;

/// Somewhere to leave alone: everything within `r` blocks of a place.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Area {
    pub x: f64,
    pub z: f64,
    pub r: f64,
}

/// What's in `config.json`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub offline: bool,
    /// Join again this long after losing the connection. 0: don't.
    pub reconnect_seconds: u64,
    /// How long the server gets to let us in.
    pub join_seconds: u64,
    pub auto_respawn: bool,
    pub command_prefix: String,
    /// Whether to fight, eat and pick things up unasked.
    pub survival: bool,
    /// Where the names of the other bots are.
    pub names_file: Option<PathBuf>,
    /// Whose `listenTo` says who may give orders in the game's chat, if not in this file.
    pub listen_file: Option<PathBuf>,
    pub sign_in_folder: Option<PathBuf>,
    pub skin_file: Option<PathBuf>,
    /// Where the buildings are written down. Bots of one program share it.
    pub buildings_file: Option<PathBuf>,
    /// The folder of building plans.
    pub plans_folder: Option<PathBuf>,
    #[serde(deserialize_with = "port_or_off")]
    pub panel_port: Option<u16>,
    pub keep_away: Vec<Area>,
    pub auto_food: bool,
    /// Whether to keep track of the chests around home and put things away there when there's nothing to do.
    pub auto_store: bool,
    /// Whether to harvest, light dark spots and restock the chests at home when there's nothing to do.
    pub auto_chores: bool,
    /// How many bots a home is for that they share. A few more squeeze in before some of them start another one.
    pub home_size: usize,
    /// Whether to work on our own gear when there's nothing to do.
    pub auto_gear: bool,
    /// Whether to tell players in the game's chat about danger they don't see.
    pub warn_players: bool,
    /// Whether to plant trees again where we've cut them.
    pub replant_trees: bool,
    /// Go only for ore that's been in view, as a player would, and dig a branch mine for the rest. Without it the bot
    /// walks straight to whatever ore is in the map it has, hidden or not.
    pub only_ore_in_sight: bool,
    /// Where the bot's own files go.
    #[serde(skip)]
    pub folder: PathBuf,
    /// Where to tell what the land looks like, if anyone wants to know.
    #[serde(skip)]
    pub scout: Option<Scout>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            host: "127.0.0.1".into(),
            port: 19132,
            username: "HelperBot".into(),
            offline: true,
            reconnect_seconds: 0,
            join_seconds: 45,
            auto_respawn: true,
            command_prefix: "!".into(),
            survival: true,
            names_file: None,
            listen_file: None,
            sign_in_folder: None,
            skin_file: None,
            buildings_file: None,
            plans_folder: None,
            panel_port: Some(8420),
            keep_away: Vec::new(),
            auto_food: true,
            auto_store: true,
            auto_chores: true,
            home_size: super::household::LARGEST,
            auto_gear: true,
            warn_players: true,
            replant_trees: true,
            only_ore_in_sight: true,
            folder: PathBuf::from("."),
            scout: None,
        }
    }
}

/// `false` in place of a port turns something off.
fn port_or_off<'a, D: Deserializer<'a>>(value: D) -> Result<Option<u16>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Port {
        Number(u16),
        Switch(bool),
    }
    Ok(match Port::deserialize(value)? {
        Port::Number(port) => Some(port),
        Port::Switch(on) => on.then_some(8420),
    })
}

impl Settings {
    pub fn read(file: &Path, folder: PathBuf) -> Result<Settings, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{} can't be read: {e}", file.display()))?;
        // Notepad likes to put a mark in front that no JSON may have.
        let settings: Settings =
            serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{} can't be read: {e}", file.display()))?;
        let listen_file = settings.listen_file.clone().or_else(|| Some(file.into()));
        // The folder "plans" beside the settings, unless they say otherwise.
        let plans_folder = settings.plans_folder.clone().or_else(|| Some(file.with_file_name("plans")));
        Ok(Settings { folder, listen_file, plans_folder, ..settings })
    }

    /// For a bot by itself: `BOT_CONFIG` names the settings, `BOT_COMMANDS` the bot's folder. Usually both are right here.
    pub fn from_environment() -> Result<Settings, String> {
        let folder = std::env::var_os("BOT_COMMANDS").map_or_else(|| PathBuf::from("."), PathBuf::from);
        let file = std::env::var_os("BOT_CONFIG").map_or_else(|| folder.join("config.json"), PathBuf::from);
        Settings::read(&file, folder)
    }

    pub fn homes_file(&self) -> PathBuf {
        self.folder.join("homes.json")
    }

    pub fn plans(&self) -> PathBuf {
        self.plans_folder.clone().unwrap_or_else(|| self.folder.join("plans"))
    }

    /// Which server we join, to tell places on one from places on another.
    pub fn server(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Where the bots of this program are listed.
    fn names_file_or_own(&self) -> PathBuf {
        self.names_file.clone().unwrap_or_else(|| self.folder.join("bots").join("names.json"))
    }

    /// The pens to look after are for all of them too.
    pub fn pens_file(&self) -> PathBuf {
        self.places_file().with_file_name("pens.json")
    }

    /// The places that have names are for every bot of the program, so they're kept with the bots' names.
    pub fn places_file(&self) -> PathBuf {
        self.names_file_or_own().with_file_name("places.json")
    }

    /// The portals go with the places.
    pub fn portals_file(&self) -> PathBuf {
        self.places_file().with_file_name("portals.json")
    }

    /// And so is what's in the chests.
    pub fn stores_file(&self) -> PathBuf {
        self.names_file_or_own().with_file_name("chests.json")
    }

    /// And who lives in which home.
    pub fn households_file(&self) -> PathBuf {
        self.places_file().with_file_name("households.json")
    }

    /// And what villagers sell.
    pub fn traders_file(&self) -> PathBuf {
        self.names_file_or_own().with_file_name("traders.json")
    }
}

// ---- The log ----

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    pub id: u64,
    pub time: String,
    pub text: String,
}

/// How many lines the panel gets to see.
const RECENT: usize = 200;

/// A bot's log. Others may look into it while the bot is at work.
pub struct Journal {
    lines: Mutex<VecDeque<Line>>,
    /// Where every line goes as well, such as the screen or a file.
    out: Box<dyn Fn(&str) + Send + Sync>,
}

impl Journal {
    pub fn new(out: impl Fn(&str) + Send + Sync + 'static) -> Arc<Journal> {
        Arc::new(Journal { lines: Mutex::default(), out: Box::new(out) })
    }

    pub fn log(&self, text: impl Into<String>) {
        let (time, text) = (chrono::Local::now().format("%H:%M:%S").to_string(), text.into());
        (self.out)(&format!("[{time}] {text}"));
        if ["Chunk ", "Server corrected", "Route to"].iter().any(|chatter| text.starts_with(chatter)) {
            return;
        }
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        let id = lines.back().map_or(1, |l| l.id + 1);
        if lines.len() == RECENT {
            lines.pop_front();
        }
        lines.push_back(Line { id, time, text });
    }

    pub fn recent(&self) -> Vec<Line> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
    }
}

// ---- Friends ----

/// Names that are bots' names even when nobody has said so.
pub fn is_usual_name(name: &str) -> bool {
    name_is!(name, r"^(HelperBot|Guard(One|Two|Three|Four|Five|Six|Seven|Eight)|TestBot\w*)$")
}

/// What a file says that others may change while we're running. We look again every other second at most.
#[derive(Default)]
pub(super) struct Watched<T> {
    file: Option<PathBuf>,
    content: RefCell<T>,
    looked: Cell<Option<Instant>>,
    changed: Cell<Option<SystemTime>>,
}

impl<T: Default> Watched<T> {
    pub(super) fn new(file: Option<PathBuf>) -> Self {
        Watched { file, ..Default::default() }
    }

    /// Looks again at the next question, such as after writing the file ourselves.
    pub(super) fn forget(&self) {
        self.looked.set(None);
        // A time no file has, so that it's read again even if it has since been deleted.
        self.changed.set(Some(SystemTime::UNIX_EPOCH));
    }

    /// `read` gets the file's text, or nothing if there's no such file. When it makes nothing of that, what we knew
    /// before still counts.
    pub(super) fn look(&self, read: impl Fn(&str) -> Option<T>) -> Ref<'_, T> {
        if let Some(file) = &self.file
            && self.looked.get().is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.looked.set(Some(Instant::now()));
            let changed = std::fs::metadata(file).and_then(|m| m.modified()).ok();
            if changed != self.changed.get()
                && let Some(content) = read(&std::fs::read_to_string(file).unwrap_or_default())
            {
                self.content.replace(content);
                self.changed.set(changed);
            }
        }
        self.content.borrow()
    }
}

/// Which players are bots of ours. They count as friends, and may be sparred with without asking. The console keeps the
/// names people give them in a file.
pub struct Friends(Watched<HashSet<String>>);

impl Friends {
    pub fn new(file: Option<PathBuf>) -> Friends {
        Friends(Watched::new(file))
    }

    pub fn include(&self, name: &str) -> bool {
        is_usual_name(name) || self.0.look(|text| serde_json::from_str(text).ok()).contains(name)
    }
}

// ---- Who may give orders in the game's chat ----

pub const MOST_LISTENED: usize = 50;

/// What's wrong with the name of a player to listen to.
pub fn player_trouble(name: &str) -> Option<&'static str> {
    let is_good = !name.trim().is_empty() && name.encode_utf16().count() <= 32 && !name_is!(name, r"[\p{C}§]");
    (!is_good).then_some("Type the player's name as it shows in the game, up to 32 characters.")
}

/// The names under `listenTo` in the settings. Anything else there counts for nobody.
pub fn listened_to(settings: &Map<String, Value>) -> Vec<String> {
    let names = settings.get("listenTo").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    names.filter(|n| player_trouble(n).is_none()).map(|n| n.trim().to_owned()).collect()
}

fn is_same_player(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The list with one player added or taken off. Doing it twice changes nothing more.
pub fn change_listened(mut names: Vec<String>, name: &str, on: bool) -> Vec<String> {
    if !on {
        names.retain(|n| !is_same_player(n, name));
    } else if !names.iter().any(|n| is_same_player(n, name)) {
        names.push(name.into());
    }
    names
}

/// The players whose orders in chat count. Nobody's do until the settings name them.
pub struct Listeners(Watched<Vec<String>>);

impl Listeners {
    fn new(file: Option<PathBuf>) -> Listeners {
        Listeners(Watched::new(file))
    }

    pub fn include(&self, name: &str) -> bool {
        // Settings that can't be read name nobody.
        let read = |text: &str| Some(serde_json::from_str(text.trim_start_matches('\u{feff}')).map(|s| listened_to(&s)).unwrap_or_default());
        self.0.look(read).iter().any(|n| is_same_player(n, name))
    }
}

// ---- Orders ----

/// How an order ended, and what there is to say about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Done(String),
    Failed(String),
    /// It couldn't even begin, but may later: someone isn't in sight, or the bot has only just joined.
    NotYet(String),
}

/// The latest order, by number, and how it ended if it has. It's for whoever gave it, to tell when it's over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub order: u64,
    pub end: Option<End>,
}

// ---- Signing in ----

/// What someone has to do to sign the bot in: open the page and type the code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SignIn {
    pub url: String,
    pub code: String,
}

// ---- All of it ----

/// What to take up again after a lost connection.
pub struct Unfinished {
    pub job: Option<Again>,
    pub plans: Plans,
}

pub struct Life {
    pub settings: Settings,
    pub journal: Arc<Journal>,
    pub friends: Friends,
    pub listeners: Listeners,
    /// Blocks we've put down ourselves on the way.
    pub own: RefCell<Own>,
    pub(super) building_worlds: super::build::share::BuildingWorlds,
    /// Those of them that we put up around ourselves to hide.
    pub(super) walls: Walls,
    pub buildings: Register,
    pub stores: Stores,
    pub traders: Traders,
    pub households: Households,
    /// Pens whose animals we breed and may eat.
    pub(super) pens: Watched<Places>,
    /// The chest to fill.
    pub home: Cell<Option<Pos>>,
    /// Orders came from the panel: that's where the answers go too, rather than into the game's chat.
    pub quiet: Cell<bool>,
    /// Whether we work on goals of our own when there are no orders.
    pub on_its_own: Cell<bool>,
    /// The last order was to stop, so we do no chores until the next one.
    pub stays_put: Cell<bool>,
    pub last_reply: RefCell<String>,
    /// What we've been told to get. That's not for us to throw away.
    pub asked: RefCell<Vec<super::planner::Token>>,
    pub unfinished: RefCell<Option<Unfinished>>,
    pub progress: RefCell<Progress>,
    /// Waiting for someone to sign in.
    pub sign_in: RefCell<Option<SignIn>>,
    /// Tries to join that came to nothing since we were last in the game.
    pub failures: Cell<u32>,
    /// What we're called in the game. A Microsoft account has a name of its own.
    player: RefCell<Rc<str>>,
    /// Who we are, as long as that's still good.
    pub passport: RefCell<Option<Rc<Passport>>>,
    /// Our own skin as we last wore it, and one that the server didn't take.
    pub worn_skin: RefCell<Option<Skin>>,
    pub refused_skin: RefCell<Option<Skin>>,
    pub talk: converse::Memory,
}

impl Life {
    pub fn new(settings: Settings, journal: Arc<Journal>) -> Life {
        let names_file = settings.names_file_or_own();
        Life {
            friends: Friends::new(Some(names_file)),
            buildings: Register::new(settings.buildings_file.clone().unwrap_or_else(|| settings.folder.join("buildings.json"))),
            stores: Stores::new(settings.stores_file()),
            traders: Traders::new(settings.traders_file()),
            households: Households::new(settings.households_file(), settings.server()),
            listeners: Listeners::new(settings.listen_file.clone()),
            pens: Watched::new(Some(settings.pens_file())),
            home: Cell::new(read_home(&settings.homes_file(), &settings.username)),
            journal,
            own: RefCell::default(),
            building_worlds: Default::default(),
            walls: Walls::default(),
            quiet: Cell::default(),
            on_its_own: Cell::new(super::goals::is_on(&settings.folder)),
            stays_put: Cell::default(),
            asked: RefCell::default(),
            last_reply: RefCell::default(),
            unfinished: RefCell::default(),
            progress: RefCell::default(),
            sign_in: RefCell::default(),
            failures: Cell::default(),
            player: RefCell::new(settings.username.as_str().into()),
            passport: RefCell::default(),
            settings,
            worn_skin: RefCell::default(),
            refused_skin: RefCell::default(),
            talk: converse::Memory::default(),
        }
    }

    pub fn log(&self, text: impl Into<String>) {
        self.journal.log(text);
    }

    pub fn player(&self) -> Rc<str> {
        self.player.borrow().clone()
    }

    pub fn take_passport(&self, passport: Rc<Passport>) {
        self.player.replace(passport.papers.name.as_str().into());
        self.passport.replace(Some(passport));
    }

    pub fn begin_order(&self) {
        let mut progress = self.progress.borrow_mut();
        *progress = Progress { order: progress.order + 1, end: None };
    }

    /// The number of the order we're on.
    pub fn order(&self) -> u64 {
        self.progress.borrow().order
    }

    /// An order is over. The first word on that counts, and another order may have come since.
    pub fn conclude(&self, order: u64, end: End) {
        let mut progress = self.progress.borrow_mut();
        if progress.order == order && progress.end.is_none() {
            if let End::Failed(why) | End::NotYet(why) = &end {
                self.talk.stopped.replace(why.clone());
            }
            progress.end = Some(end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_have_the_names_they_always_had() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap();
        let s = read(
            r#"{ "host": "mc.example", "port": 19140, "reconnectSeconds": 10, "keepAway": [{ "x": 0, "z": 5, "r": 50 }], "panelPort": false, "somethingElse": 1 }"#,
        );
        assert_eq!((s.host.as_str(), s.port, s.reconnect_seconds, s.panel_port), ("mc.example", 19140, 10, None));
        assert_eq!(s.keep_away[0].r, 50.0);
        assert_eq!(read(r#"{ "panelPort": 8431 }"#).panel_port, Some(8431));
        assert_eq!(read("{}").panel_port, Some(8420));
        assert!(read("{}").warn_players && !read(r#"{ "warnPlayers": false }"#).warn_players);
        assert!(read("{}").auto_gear && !read(r#"{ "autoGear": false }"#).auto_gear);
        assert!(read("{}").auto_chores && !read(r#"{ "autoChores": false }"#).auto_chores);
        assert!(read("{}").only_ore_in_sight && !read(r#"{ "onlyOreInSight": false }"#).only_ore_in_sight);
    }

    #[test]
    fn only_players_on_the_list_are_listened_to() {
        let read = |text: &str| listened_to(&serde_json::from_str(text).unwrap());
        for nobody in ["{}", r#"{ "listenTo": "Alex" }"#, r#"{ "listenTo": { "0": "Alex" } }"#, r#"{ "listenTo": true }"#] {
            assert!(read(nobody).is_empty(), "{nobody}");
        }
        let long = "x".repeat(33);
        assert_eq!(
            read(&format!(r#"{{ "listenTo": ["Alex", "", " ", 5, null, "{long}", "a\nb", "§cRed", " Steve Two "] }}"#)),
            ["Alex", "Steve Two"]
        );
        let names = change_listened(vec!["Alex".into()], "alex", true);
        assert_eq!(names, ["Alex"]);
        let names = change_listened(names, "Steve Two", true);
        assert_eq!(change_listened(names, "ALEX", false), ["Steve Two"]);

        let file = std::env::temp_dir().join(format!("bedrock-bot-listen-{}.json", std::process::id()));
        std::fs::write(&file, "\u{feff}{ \"listenTo\": [\"Alex\"] }").unwrap();
        let listeners = Listeners::new(Some(file.clone()));
        assert!(listeners.include("aLEX") && !listeners.include("Steve"));
        // Broken or gone: nobody.
        std::fs::remove_file(&file).unwrap();
        listeners.0.looked.set(None);
        assert!(!listeners.include("Alex"));
    }

    #[test]
    fn a_log_keeps_the_latest_lines_and_drops_chatter() {
        let journal = Journal::new(|_| ());
        journal.log("Route to: nowhere");
        (0..RECENT + 5).for_each(|i| journal.log(format!("line {i}")));
        let lines = journal.recent();
        assert_eq!((lines.len(), lines[0].text.as_str(), lines[RECENT - 1].id), (RECENT, "line 5", RECENT as u64 + 5));
    }
}
