//! Places with names, such as "village". They're kept beside the bots' names, so that every bot of a program knows them
//! and still does after a restart. Also going to one, and showing someone the way there.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::Bot;
use super::course::Target;
use super::life::End;
use super::orders::{HOME_ELSEWHERE, NO_HOME};
use super::script::Step;
use super::walk::{feet_of, flat};
use crate::proto::{Vec3, pos};

const MOST_PLACES: usize = 50;
const LONGEST_NAME: usize = 30;
/// Words that already mean somewhere, or nothing in particular.
const TAKEN: [&str; 13] = ["home", "house", "base", "here", "there", "me", "it", "this", "that", "bed", "surface", "place", "spot"];

/// Showing someone the way, we wait when they're this far behind, and go on when they're this near again.
const TOO_FAR: f64 = 9.0;
const CAUGHT_UP: f64 = 5.0;
/// Ticks of waiting for someone before we give up on them, and of showing the way at all.
const LOST_AFTER: i64 = 1800;
const LONGEST_LEAD: i64 = 30 * 1200;
/// No more often than this do we say that we'll wait.
const SAY_AGAIN: i64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub dimension: i32,
}

pub type Places = BTreeMap<String, Spot>;

/// What's in the file: the places of each server, as the same spot in another world is another place.
type Atlas = BTreeMap<String, Places>;

/// One change at a time: the bots of one program share the file.
static FILE: Mutex<()> = Mutex::new(());

/// The name to keep a place by: "the old Village" is "old village".
pub fn tidy_name(said: &str) -> Result<String, String> {
    let lower = said.to_lowercase();
    let clean = lower.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).collect::<String>());
    let is_article = |w: &String| matches!(w.as_str(), "the" | "a" | "an" | "my" | "your" | "our");
    let words: Vec<String> = clean.filter(|w| !w.is_empty()).skip_while(is_article).collect();
    let name = words.join(" ");
    if name.is_empty() {
        return Err("Say what to call it, such as \"remember this place as the village\".".into());
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(format!("That name is too long. Keep it to {LONGEST_NAME} letters."));
    }
    let is_number = words.iter().all(|w| w.parse::<f64>().is_ok());
    if is_number || TAKEN.contains(&name.as_str()) { Err(format!("\"{name}\" won't do as a name. Pick another one.")) } else { Ok(name) }
}

/// Every place that's known on a server.
pub fn read(file: &Path, server: &str) -> Result<Places, String> {
    Ok(read_all(file)?.remove(server).unwrap_or_default())
}

/// The places of a server in the text of a file. None if it makes no sense.
pub(super) fn parse(text: &str, server: &str) -> Option<Places> {
    if text.is_empty() { Some(Places::new()) } else { Some(serde_json::from_str::<Atlas>(text).ok()?.remove(server).unwrap_or_default()) }
}

/// No file yet means none.
fn read_all(file: &Path) -> Result<Atlas, String> {
    let unreadable = |why: String| format!("I can't read my list of places: {why}");
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| unreadable(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Atlas::new()),
        Err(e) => Err(unreadable(e.to_string())),
    }
}

/// A list that can't be read is left as it is, rather than written over.
fn change<T>(file: &Path, server: &str, change: impl FnOnce(&mut Places) -> Result<T, String>) -> Result<T, String> {
    let _one_at_a_time = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read_all(file)?;
    let done = change(all.entry(server.into()).or_default())?;
    let text = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    let written = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(file, text));
    written.map_err(|e| format!("I can't write down my places: {e}"))?;
    Ok(done)
}

pub fn remember(file: &Path, server: &str, name: &str, spot: Spot) -> Result<(), String> {
    change(file, server, |places| {
        if places.len() >= MOST_PLACES && !places.contains_key(name) {
            return Err(format!("I already know {MOST_PLACES} places. Tell me to forget one first."));
        }
        places.insert(name.into(), spot);
        Ok(())
    })
}

/// Whether there was such a place.
pub fn forget(file: &Path, server: &str, name: &str) -> Result<bool, String> {
    change(file, server, |places| Ok(places.remove(name).is_some()))
}

/// "home, farm and village".
fn listed(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// `lead <place> [player]`: the longest start that's a place is the place, and the rest is who.
fn split_lead(args: &[&str], is_place: impl Fn(&str) -> bool) -> Option<(String, Option<String>)> {
    let longest = (1..=args.len()).rev().find(|&n| is_place(&args[..n].join(" ")));
    let n = longest.unwrap_or(args.len().min(1));
    (n > 0).then(|| (args[..n].join(" "), Some(args[n..].join(" ")).filter(|who| !who.is_empty())))
}

/// Whether someone we're showing the way has fallen behind. Running ahead of us, they haven't.
fn is_behind(waiting: bool, me: Vec3, them: Option<Vec3>, goal: (f64, f64)) -> bool {
    let Some(them) = them else { return true };
    let to_go = |p: Vec3| (p.x - goal.0).hypot(p.z - goal.1);
    flat(them, me) > if waiting { CAUGHT_UP } else { TOO_FAR } && to_go(them) > to_go(me)
}

impl Bot {
    fn places(&self) -> Result<Places, String> {
        read(&self.life.settings.places_file(), &self.life.settings.server())
    }

    pub(super) fn place_names(&self) -> Vec<String> {
        self.places().unwrap_or_default().into_keys().collect()
    }

    pub(super) fn places_text(&self) -> String {
        let places = match self.places() {
            Ok(places) => places,
            Err(why) => return why,
        };
        let home = self.home().map(|_| "home".to_owned());
        let names: Vec<String> = home.into_iter().chain(places.into_keys()).collect();
        if names.is_empty() {
            "I don't know any places yet. Stand at one and say \"remember this place as the village\".".into()
        } else {
            format!("I know {}.", listed(&names))
        }
    }

    pub(super) fn order_place(&self, args: &[&str], sender: &str) {
        match args {
            [] | ["list"] => self.say(super::converse::clipped(self.places_text())),
            ["add", name @ ..] => self.add_place(&name.join(" "), sender),
            ["go", name @ ..] => self.go_to_place(&name.join(" ")),
            ["forget", name @ ..] => self.forget_place(&name.join(" ")),
            // Said rather than refused: a refusal would count against whatever we're doing.
            _ => self.say(format!("Usage: {}place [list], place add|go|forget <name>", self.life.settings.command_prefix)),
        }
    }

    /// Noting a place leaves whatever we're doing alone, so this only ever says how it went.
    fn add_place(&self, said: &str, sender: &str) {
        // Where they stand, not where we do. Typed on a page or in a file, there's only us.
        let at = if self.life.quiet.get() { Some(self.feet()) } else { self.player_in_view(sender).map(|p| feet_of(p.pos)) };
        let Some(at) = at else {
            return self.say(format!("I can't see you, {sender}, so I don't know where that is. Say it again when I'm with you."));
        };
        let spot = Spot { x: at.x, y: at.y, z: at.z, dimension: self.world.borrow().dimension };
        let settings = &self.life.settings;
        match tidy_name(said).and_then(|name| remember(&settings.places_file(), &settings.server(), &name, spot).map(|()| name)) {
            Ok(name) => self.say(format!("I'll remember this place as {name}.")),
            Err(why) => self.say(why),
        }
    }

    fn forget_place(&self, said: &str) {
        if said == "home" {
            return self.say("That's where my chest is. Say \"this is home\" at another chest to change it.");
        }
        let settings = &self.life.settings;
        match tidy_name(said).and_then(|name| Ok((forget(&settings.places_file(), &settings.server(), &name)?, name))) {
            Ok((true, name)) => self.say(format!("I've forgotten {name}.")),
            Ok((false, name)) => self.say(format!("I don't know a place called {name}.")),
            Err(why) => self.say(why),
        }
    }

    /// Where to walk for a place, by the name someone gave it.
    pub(super) fn destination(&self, said: &str) -> Result<Target, String> {
        if said == "home" && self.is_home_elsewhere() {
            return Err(HOME_ELSEWHERE.into());
        }
        if said == "home" {
            return self.home().map(|chest| Target::next_to(chest, "home")).ok_or_else(|| NO_HOME.into());
        }
        let name = tidy_name(said)?;
        let unknown = || format!("I don't know a place called {name}. Say \"remember this place as {name}\" when we're there.");
        let spot = *self.places()?.get(&name).ok_or_else(unknown)?;
        if spot.dimension != self.world.borrow().dimension {
            return Err(format!("{name} is in another dimension. Tell me to go through the portal first."));
        }
        Ok(Target::next_to(pos(spot.x, spot.y, spot.z), name))
    }

    fn go_to_place(&self, said: &str) {
        match self.destination(said) {
            Ok(target) => {
                self.say(format!("On my way to {}.", target.label));
                self.stand_down("going somewhere else");
                self.go_to(target);
            }
            Err(why) => self.refuse(why),
        }
    }

    pub(super) fn order_lead(&self, args: &[&str], sender: &str) {
        let known = self.place_names();
        let is_place = |words: &str| words == "home" || tidy_name(words).is_ok_and(|name| known.contains(&name));
        let Some((place, who)) = split_lead(args, is_place) else { return self.usage("lead <place> [player]") };
        let target = match self.destination(&place) {
            Ok(target) => target,
            Err(why) => return self.refuse(why),
        };
        let who = who.unwrap_or_else(|| sender.into());
        let Some(p) = self.find_player(&who).filter(|p| !p.gone) else {
            return self.refuse_for_now(format!("I can't see {who}. Come to me, and I'll show the way."));
        };
        self.stand_down("showing the way");
        self.say(format!("Follow me to {}, {}!", target.label, p.name));
        self.go_to(target);
        self.course.lead(p.name, self.tick.get());
    }

    /// Showing someone the way: the step for standing and looking back at them while they're behind.
    pub(super) fn wait_for_them(&self, t: &Target) -> Option<Step> {
        let who = self.course.leading()?;
        let tick = self.tick.get();
        if tick - self.course.led_since.get() > LONGEST_LEAD {
            return Some(self.give_up_leading(format!("This is taking too long, {who}, so I'll stop here.")));
        }
        if self.is_mid_jump() {
            return None;
        }
        let (me, them) = (self.position.get(), self.player_in_view(&who).map(|p| p.pos));
        let waited = self.course.waiting.get();
        // At the place itself it isn't enough that they're ahead: they have to be here.
        let wait = if self.is_at(t) { them.is_none_or(|p| flat(p, me) > CAUGHT_UP) } else { is_behind(waited.is_some(), me, them, (t.x, t.z)) };
        if !wait {
            self.course.waiting.set(None);
            return None;
        }
        match waited {
            None => {
                self.course.waiting.set(Some(tick));
                self.mover.stop();
                if tick - self.course.said_wait.get() >= SAY_AGAIN {
                    self.course.said_wait.set(tick);
                    self.say(format!("I'll wait for you, {who}."));
                }
            }
            Some(since) if tick - since > LOST_AFTER => {
                return Some(self.give_up_leading(format!("I've lost you, {who}. Ask me again when you're back.")));
            }
            Some(_) => {}
        }
        Some(Step { look: them.map(|p| self.face(p)), ..Default::default() })
    }

    fn give_up_leading(&self, why: String) -> Step {
        self.say(why.clone());
        self.life.conclude(self.course.order.get(), End::Failed(why.clone()));
        self.life.talk.stopped.replace(why);
        self.stop_walking("gave up showing the way");
        Step::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    #[test]
    fn a_name_is_kept_without_the_and_my() {
        assert_eq!(tidy_name("the Village"), Ok("village".into()));
        assert_eq!(tidy_name("  my  old farm "), Ok("old farm".into()));
        assert_eq!(tidy_name("mine"), Ok("mine".into()));
        assert_eq!(tidy_name("Alex's castle!"), Ok("alexs castle".into()));
    }

    #[test]
    fn some_names_will_not_do() {
        for name in ["", "the", "home", "my house", "here", "100 -200"] {
            assert!(tidy_name(name).is_err(), "{name}");
        }
        assert!(tidy_name(&"a very long name ".repeat(3)).is_err());
    }

    const HERE: &str = "one.test:19132";

    fn scratch(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("places-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder.join("bots").join("places.json")
    }

    #[test]
    fn places_are_kept_until_forgotten() {
        let file = scratch("kept");
        assert_eq!(read(&file, HERE), Ok(Places::new()), "no file yet");
        let spot = Spot { x: 1, y: 64, z: -3, dimension: 0 };
        remember(&file, HERE, "village", spot).unwrap();
        remember(&file, HERE, "village", Spot { x: 2, ..spot }).unwrap();
        remember(&file, HERE, "farm", spot).unwrap();
        assert_eq!(read(&file, HERE).unwrap().get("village"), Some(&Spot { x: 2, ..spot }));
        assert_eq!(forget(&file, HERE, "village"), Ok(true));
        assert_eq!(forget(&file, HERE, "village"), Ok(false));
        assert_eq!(read(&file, HERE).unwrap().into_keys().collect::<Vec<_>>(), ["farm"]);
    }

    #[test]
    fn each_server_has_its_own_places() {
        let file = scratch("servers");
        let spot = Spot { x: 1, y: 64, z: -3, dimension: 0 };
        remember(&file, HERE, "village", spot).unwrap();
        assert_eq!(read(&file, "other.test:19132"), Ok(Places::new()));
        remember(&file, "other.test:19132", "village", Spot { x: 500, ..spot }).unwrap();
        assert_eq!(read(&file, HERE).unwrap()["village"], spot);
    }

    #[test]
    fn only_so_many_places() {
        let file = scratch("many");
        let spot = Spot { x: 0, y: 0, z: 0, dimension: 0 };
        for i in 0..MOST_PLACES {
            remember(&file, HERE, &format!("camp {i}"), spot).unwrap();
        }
        assert!(remember(&file, HERE, "one more", spot).is_err());
        assert!(remember(&file, HERE, "camp 1", spot).is_ok(), "moving one is fine");
    }

    #[test]
    fn a_broken_list_is_not_written_over() {
        let file = scratch("broken");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "not a list").unwrap();
        assert!(remember(&file, HERE, "village", Spot { x: 0, y: 0, z: 0, dimension: 0 }).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "not a list");
    }

    #[test]
    fn names_read_as_a_sentence() {
        let names = |n: &[&str]| listed(&n.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&["home"]), "home");
        assert_eq!(names(&["home", "farm", "village"]), "home, farm and village");
    }

    #[test]
    fn the_place_comes_first_and_then_who() {
        let known = |w: &str| w == "old mine" || w == "village";
        assert_eq!(split_lead(&["village"], known), Some(("village".into(), None)));
        assert_eq!(split_lead(&["old", "mine", "Steve", "Two"], known), Some(("old mine".into(), Some("Steve Two".into()))));
        assert_eq!(split_lead(&["nowhere", "Alex"], known), Some(("nowhere".into(), Some("Alex".into()))));
        assert_eq!(split_lead(&[], known), None);
    }

    #[test]
    fn waits_only_for_those_behind() {
        let at = |x: f64| vec3(x, 64.0, 0.0);
        let goal = (100.0, 0.0);
        assert!(!is_behind(false, at(20.0), Some(at(13.0)), goal), "near enough");
        assert!(is_behind(false, at(20.0), Some(at(5.0)), goal));
        assert!(is_behind(true, at(20.0), Some(at(13.0)), goal), "until they've caught up");
        assert!(!is_behind(true, at(20.0), Some(at(16.0)), goal));
        assert!(!is_behind(false, at(20.0), Some(at(40.0)), goal), "ahead of us");
        assert!(is_behind(false, at(20.0), None, goal), "out of sight");
    }
}
