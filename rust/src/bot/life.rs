//! What a bot keeps when a connection ends: its settings and log, who its friends are, and what it was in the middle of.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Deserializer, Serialize};

use super::chests::read_home;
use super::course::Plans;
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
    pub auto_respawn: bool,
    pub command_prefix: String,
    /// Whether to fight, eat and pick things up unasked.
    pub survival: bool,
    /// Where the names of the other bots are.
    pub names_file: Option<PathBuf>,
    pub sign_in_folder: Option<PathBuf>,
    pub skin_file: Option<PathBuf>,
    #[serde(deserialize_with = "port_or_off")]
    pub panel_port: Option<u16>,
    pub keep_away: Vec<Area>,
    pub auto_food: bool,
    /// Where the bot's own files go.
    #[serde(skip)]
    pub folder: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            host: "127.0.0.1".into(),
            port: 19132,
            username: "HelperBot".into(),
            offline: true,
            reconnect_seconds: 0,
            auto_respawn: true,
            command_prefix: "!".into(),
            survival: true,
            names_file: None,
            sign_in_folder: None,
            skin_file: None,
            panel_port: Some(8420),
            keep_away: Vec::new(),
            auto_food: true,
            folder: PathBuf::from("."),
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
        Ok(Settings { folder, ..settings })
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

/// Which players are bots of ours. They count as friends, and may be sparred with without asking. The console keeps the
/// names people give them in a file.
#[derive(Default)]
pub struct Friends {
    file: Option<PathBuf>,
    names: RefCell<HashSet<String>>,
    looked: Cell<Option<Instant>>,
    changed: Cell<Option<SystemTime>>,
}

impl Friends {
    pub fn new(file: Option<PathBuf>) -> Friends {
        Friends { file, ..Default::default() }
    }

    pub fn include(&self, name: &str) -> bool {
        if is_usual_name(name) {
            return true;
        }
        self.look_again();
        self.names.borrow().contains(name)
    }

    fn look_again(&self) {
        let Some(file) = &self.file else { return };
        if self.looked.get().is_some_and(|at| at.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.looked.set(Some(Instant::now()));
        let changed = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        if changed == self.changed.get() {
            return;
        }
        // Half written: keep what we had.
        if let Some(names) = std::fs::read(file).ok().and_then(|t| serde_json::from_slice(&t).ok()) {
            self.names.replace(names);
            self.changed.set(changed);
        }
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
    /// Blocks we've put down ourselves on the way.
    pub own: RefCell<Own>,
    /// The chest to fill.
    pub home: Cell<Option<Pos>>,
    /// Orders came from the panel: that's where the answers go too, rather than into the game's chat.
    pub quiet: Cell<bool>,
    pub last_reply: RefCell<String>,
    pub unfinished: RefCell<Option<Unfinished>>,
    pub progress: RefCell<Progress>,
    /// Waiting for someone to sign in.
    pub sign_in: RefCell<Option<SignIn>>,
    /// What we're called in the game. A Microsoft account has a name of its own.
    player: RefCell<Rc<str>>,
    /// Who we are, as long as that's still good.
    pub passport: RefCell<Option<Rc<Passport>>>,
    /// Our own skin as we last wore it, and one that the server didn't take.
    pub worn_skin: RefCell<Option<Skin>>,
    pub refused_skin: RefCell<Option<Skin>>,
}

impl Life {
    pub fn new(settings: Settings, journal: Arc<Journal>) -> Life {
        let names_file = settings.names_file.clone().unwrap_or_else(|| settings.folder.join("bots").join("names.json"));
        Life {
            friends: Friends::new(Some(names_file)),
            home: Cell::new(read_home(&settings.homes_file(), &settings.username)),
            journal,
            own: RefCell::default(),
            quiet: Cell::default(),
            last_reply: RefCell::default(),
            unfinished: RefCell::default(),
            progress: RefCell::default(),
            sign_in: RefCell::default(),
            player: RefCell::new(settings.username.as_str().into()),
            passport: RefCell::default(),
            settings,
            worn_skin: RefCell::default(),
            refused_skin: RefCell::default(),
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
