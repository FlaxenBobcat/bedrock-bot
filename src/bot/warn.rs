//! Warning a player we're with, or listen to, about danger that we can see and they can't: a mob coming up behind them,
//! lava they're backing into. In the game's chat, and seldom enough that it's still read.
//!
//! With many bots around only one speaks up. They take turns in the order of their names, and whoever hears another bot's
//! warning keeps quiet. So it also works between bots that don't run in the same program.

use std::cell::RefCell;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::spaced;
use super::entities::{Entity, LONG_AGO, Player};
use super::fight::{is_hostile, is_neutral, is_too_strong, shoots};
use super::walk::{distance, feet_of, flat};
use crate::game::physics::EYE;
use crate::proto::{Pos, Vec3, pos, vec3};

/// How every warning begins. The other bots listen for it.
const WATCH_OUT: &str = "Watch out, ";

/// Ticks between two looks around.
const EVERY: i64 = 5;
/// We look out for players this close to us.
const RANGE: f64 = 24.0;
/// Each bot gives those before it so many ticks to say it first.
const TURN: i64 = 15;
/// A player isn't warned again for so long, or if it's urgent, for so long.
const PAUSE: i64 = 1200;
const URGENT_PAUSE: i64 = 200;
/// And not about the same thing for so long.
const NOT_AGAIN: i64 = 2400;

/// How close something has to be to a player: a mob that has to walk up to them, a creeper, one that shoots, and one that
/// nobody should be near.
const WALKS: f64 = 8.0;
const CREEPS: f64 = 10.0;
const SHOOTS: f64 = 16.0;
const TOO_STRONG: f64 = 20.0;
/// The same for lit TNT, and the ticks after which whoever lit it has walked off.
const TNT: f64 = 5.0;
const TNT_LIT: i64 = 30;
/// Lava so many blocks ahead of someone who moves at least this fast, in blocks a tick.
const LAVA: i32 = 3;
const MOVING: f64 = 0.04;

/// Degrees to either side that a player has in view, and from which on something is behind them.
const IN_VIEW: f64 = 55.0;
const BEHIND: f64 = 120.0;

/// What there is to be warned about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Thing {
    /// By its unique id.
    Mob(i64),
    Lava,
}

/// Where something is, as the player looks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Front,
    Left,
    Right,
    Behind,
    Above,
}

impl Way {
    /// From someone's eyes to the feet of something. `yaw`: which way they look, if we know.
    fn of(eyes: Vec3, yaw: Option<f64>, at: Vec3) -> Option<Way> {
        let (dx, dz) = (at.x - eyes.x, at.z - eyes.z);
        if at.y - eyes.y > dx.hypot(dz).max(2.0) {
            return Some(Way::Above);
        }
        let turned = turned(yaw?, dx, dz);
        Some(match turned.abs() {
            a if a <= IN_VIEW => Way::Front,
            a if a >= BEHIND => Way::Behind,
            _ if turned > 0.0 => Way::Right,
            _ => Way::Left,
        })
    }

    fn words(way: Option<Way>) -> &'static str {
        match way {
            None => "near you",
            Some(Way::Front) => "in front of you",
            Some(Way::Left) => "to your left",
            Some(Way::Right) => "to your right",
            Some(Way::Behind) => "behind you",
            Some(Way::Above) => "above you",
        }
    }
}

/// How far to the right someone would have to turn to look that way, in degrees from -180 to 180.
fn turned(yaw: f64, dx: f64, dz: f64) -> f64 {
    let there = (-dx).atan2(dz).to_degrees();
    (there - yaw + 180.0).rem_euclid(360.0) - 180.0
}

/// Something that threatens a player who doesn't see it.
#[derive(Clone, Debug, PartialEq)]
struct Threat {
    thing: Thing,
    /// "creeper"
    name: String,
    is_urgent: bool,
    /// About to go off.
    is_lit: bool,
    way: Option<Way>,
    far: f64,
}

/// What people call a mob, where that isn't its name in the game's data.
fn called(kind: &str) -> String {
    spaced(match kind {
        "zombie_villager_v2" => "zombie_villager",
        "zombie_pigman" => "zombified_piglin",
        "evocation_illager" => "evoker",
        kind => kind,
    })
}

fn with_article(name: &str) -> String {
    let an = name.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {name}", if an { "an" } else { "a" })
}

/// The warning, when the worst comes first.
fn warning(player: &str, threats: &[Threat]) -> Option<String> {
    let worst = threats.first()?;
    let way = Way::words(worst.way);
    let same_way = threats.iter().filter(|t| t.way == worst.way).count();
    let what = match worst.thing {
        Thing::Lava => format!("lava {way}"),
        Thing::Mob(_) if worst.name == "tnt" => format!("lit TNT {way}"),
        Thing::Mob(_) if worst.is_lit => format!("the {} {way} is about to blow up", worst.name),
        Thing::Mob(_) if !worst.is_urgent && same_way > 1 => format!("{same_way} mobs {way}"),
        Thing::Mob(_) => format!("{} {way}", with_article(&worst.name)),
    };
    Some(format!("{WATCH_OUT}{player}: {what}!"))
}

/// What another bot has warned about, if that's what it said to this player.
fn heard<'a>(message: &'a str, player: &str) -> Option<&'a str> {
    message.strip_prefix(WATCH_OUT)?.strip_prefix(player)?.strip_prefix(": ")
}

/// Whether a warning was about this.
fn is_about(what: &str, threat: &Threat) -> bool {
    match threat.thing {
        Thing::Lava => what.starts_with("lava "),
        Thing::Mob(_) if threat.name == "tnt" => what.starts_with("lit TNT "),
        Thing::Mob(_) => what.contains(&format!(" {} ", threat.name)) || !threat.is_urgent && what.contains(" mobs "),
    }
}

/// What we remember about warning one player.
struct Memory {
    /// When they were last warned, and last about something urgent.
    warned: i64,
    urgent: i64,
    /// When they were told about what.
    told: FxHashMap<Thing, i64>,
    /// Since when we've had something to say.
    since: Option<i64>,
    /// Where they were when we last looked.
    was: Option<(Vec3, i64)>,
}

impl Default for Memory {
    fn default() -> Self {
        Memory { warned: LONG_AGO, urgent: LONG_AGO, told: FxHashMap::default(), since: None, was: None }
    }
}

impl Memory {
    /// Whether something is worth saying now, going by what they've heard already.
    fn is_news(&self, threat: &Threat, tick: i64) -> bool {
        let is_new = self.told.get(&threat.thing).is_none_or(|&at| tick - at >= NOT_AGAIN);
        is_new && if threat.is_urgent { tick - self.urgent >= URGENT_PAUSE } else { tick - self.warned >= PAUSE }
    }

    /// Someone has warned them, us or another bot.
    fn note<'a>(&mut self, about: impl Iterator<Item = &'a Threat>, is_urgent: bool, tick: i64) {
        self.warned = tick;
        if is_urgent {
            self.urgent = tick;
        }
        self.since = None;
        self.told.retain(|_, at| tick - *at < NOT_AGAIN);
        self.told.extend(about.map(|t| (t.thing, tick)));
    }

    /// Whether it's our turn to speak, with so many bots before us.
    fn is_our_turn(&mut self, before: usize, tick: i64) -> bool {
        tick - *self.since.get_or_insert(tick) >= before as i64 * TURN
    }
}

/// By the players' names.
#[derive(Default)]
pub(super) struct Warnings(RefCell<FxHashMap<String, Memory>>);

impl Bot {
    /// Looks around for the players with us, and warns one who's in danger without seeing it.
    pub(super) fn warn_players(&self) {
        let tick = self.tick.get();
        if tick % EVERY != 0 || !self.life.settings.warn_players || !self.is_here.get() || self.is_dead.get() || self.survival.duel().is_some() {
            return;
        }
        let me = self.position.get();
        let near = |p: &&Player| !p.gone && distance(p.pos, me) <= RANGE;
        let players: Vec<Player> = self.players.borrow().iter().filter(near).cloned().collect();
        for player in
            players.iter().filter(|p| self.is_with(&p.name) && !self.life.friends.include(&p.name) && p.id.is_some_and(|id| self.is_alive(id)))
        {
            let moved = self.pace_of(player);
            let mut threats = self.threats_to(player, moved);
            let mut all = self.warnings.0.borrow_mut();
            let known = all.entry(player.name.clone()).or_default();
            threats.retain(|t| known.is_news(t, tick));
            let Some(worst) = threats.first() else {
                known.since = None;
                continue;
            };
            let is_urgent = worst.is_urgent;
            let name = self.life.player();
            let before = players.iter().filter(|p| *p.name < *name && self.life.friends.include(&p.name) && distance(p.pos, player.pos) <= RANGE);
            if !known.is_our_turn(before.count(), tick) {
                continue;
            }
            let text = warning(&player.name, &threats);
            // Those behind the worst in line go without saying, unless they're worse than what we said.
            known.note(threats.iter().enumerate().filter(|(i, t)| *i == 0 || !t.is_urgent).map(|(_, t)| t), is_urgent, tick);
            drop(all);
            if let Some(text) = text {
                self.announce(text);
            }
        }
    }

    /// Another bot was first to warn someone.
    pub(super) fn hear_warning(&self, sender: &str, message: &str) {
        if !message.starts_with(WATCH_OUT) || !self.life.friends.include(sender) {
            return;
        }
        let tick = self.tick.get();
        let players = self.players.borrow().clone();
        let Some((player, what)) = players.iter().filter(|p| !p.gone).find_map(|p| heard(message, &p.name).map(|what| (p, what))) else { return };
        let threats = self.threats_to(player, None);
        let about: Vec<&Threat> = threats.iter().filter(|t| is_about(what, t)).collect();
        // What we can't see from here was urgent if it's not one of the usual mobs.
        let is_urgent = what.starts_with("lava ") || what.starts_with("lit TNT ") || what.contains("creeper") || about.iter().any(|t| t.is_urgent);
        let mut all = self.warnings.0.borrow_mut();
        let known = all.entry(player.name.clone()).or_default();
        known.note(about.into_iter(), is_urgent, tick);
        if what.starts_with("lava ") {
            known.told.insert(Thing::Lava, tick);
        }
    }

    fn is_alive(&self, id: u64) -> bool {
        self.senses.other(id).is_none_or(|o| o.health > 0.0)
    }

    /// How a player moves, in blocks a tick, since we last looked.
    fn pace_of(&self, player: &Player) -> Option<Vec3> {
        let tick = self.tick.get();
        let mut all = self.warnings.0.borrow_mut();
        let (was, then) = all.entry(player.name.clone()).or_default().was.replace((player.pos, tick))?;
        let ticks = (tick - then) as f64;
        // (Longer ago, they were out of sight. And whoever is further off than anyone runs has been teleported.)
        let pace = vec3((player.pos.x - was.x) / ticks, (player.pos.y - was.y) / ticks, (player.pos.z - was.z) / ticks);
        (tick - then <= 2 * EVERY && pace.x.hypot(pace.z) < 1.0).then_some(pace)
    }

    /// What threatens a player that we see and they don't, the worst first.
    fn threats_to(&self, player: &Player, pace: Option<Vec3>) -> Vec<Threat> {
        let mut threats: Vec<Threat> = self.entities.borrow().iter().filter_map(|(&id, e)| self.threat_of(id, e, player)).collect();
        threats.extend(pace.and_then(|pace| self.lava_behind(player, pace)));
        threats.sort_by(|a, b| (b.is_lit, b.is_urgent).cmp(&(a.is_lit, a.is_urgent)).then(a.far.total_cmp(&b.far)));
        threats
    }

    fn threat_of(&self, id: u64, e: &Entity, player: &Player) -> Option<Threat> {
        let far = distance(vec3(e.pos.x, e.pos.y + EYE, e.pos.z), player.pos);
        let is_after = e.mind.after.is_some_and(|a| a.0 == player.unique);
        let is_lit = e.kind == "creeper" && e.mind.is_lit();
        let range = match e.kind {
            "tnt" if self.tick.get() - e.born >= TNT_LIT => TNT,
            "warden" | "elder_guardian" => TOO_STRONG,
            "creeper" if is_after || is_lit => CREEPS,
            // Somebody's own wolf only comes along.
            kind if is_after && (is_hostile(kind) || is_neutral(kind) && !self.work.owned.borrow().contains(&id)) => {
                if shoots(kind) || kind == "phantom" { SHOOTS } else { WALKS }
            }
            _ => return None,
        };
        if far > range {
            return None;
        }
        // What's behind a wall can't get at them yet.
        let is_open = self.can_see_from(player.pos, e.pos);
        let way = Way::of(player.pos, player.yaw, e.pos);
        // We hear a creeper hiss without seeing it.
        if !is_open || way == Some(Way::Front) || !is_lit && !self.can_see(e.pos) {
            return None;
        }
        let is_urgent = e.kind == "creeper" || e.kind == "tnt" || is_too_strong(e.kind) && e.kind != "iron_golem";
        Some(Threat { thing: Thing::Mob(e.unique), name: called(e.kind), is_urgent, is_lit, way, far })
    }

    /// Lava that a player is about to back into, or to walk into sideways.
    fn lava_behind(&self, player: &Player, pace: Vec3) -> Option<Threat> {
        let feet = vec3(player.pos.x, player.pos.y - EYE, player.pos.z);
        let at = lava_ahead(feet, pace, |p| {
            let world = self.world.borrow();
            match world.at(p) {
                Some(k) if k.lava => Ground::Lava,
                Some(k) if k.bulk => Ground::Solid,
                _ => Ground::Open,
            }
        })?;
        let middle = vec3(f64::from(at.x) + 0.5, f64::from(at.y), f64::from(at.z) + 0.5);
        let way = Way::of(player.pos, player.yaw, middle);
        let is_unseen = way != Some(Way::Front) && way.is_some();
        (is_unseen && self.can_see(middle)).then(|| Threat {
            thing: Thing::Lava,
            name: "lava".into(),
            is_urgent: true,
            is_lit: false,
            way,
            far: flat(middle, player.pos),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ground {
    Lava,
    Solid,
    Open,
}

/// The first lava on someone's way, at their feet or in the floor.
fn lava_ahead(feet: Vec3, pace: Vec3, ground: impl Fn(Pos) -> Ground) -> Option<Pos> {
    let speed = pace.x.hypot(pace.z);
    if speed < MOVING {
        return None;
    }
    for step in 1..=LAVA * 2 {
        let t = f64::from(step) * 0.5 / speed;
        let at = feet_of(vec3(feet.x + pace.x * t, feet.y + EYE, feet.z + pace.z * t));
        match (ground(at), ground(pos(at.x, at.y - 1, at.z))) {
            (Ground::Lava, _) => return Some(at),
            (Ground::Open, Ground::Lava) => return Some(pos(at.x, at.y - 1, at.z)),
            (Ground::Solid, _) => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYES: Vec3 = Vec3 { x: 0.5, y: 65.62, z: 0.5 };

    fn mob(id: i64, name: &str, way: Way) -> Threat {
        let is_urgent = matches!(name, "creeper" | "warden" | "tnt");
        Threat { thing: Thing::Mob(id), name: name.into(), is_urgent, is_lit: false, way: Some(way), far: 5.0 }
    }

    #[test]
    fn where_something_is_depends_on_where_they_look() {
        let way = |yaw: f64, x: f64, z: f64| Way::of(EYES, Some(yaw), vec3(x, 64.0, z));
        // 0 is south, towards more z, and 90 is west, towards less x.
        assert_eq!(way(0.0, 0.5, 8.0), Some(Way::Front));
        assert_eq!(way(0.0, 0.5, -8.0), Some(Way::Behind));
        assert_eq!(way(0.0, -8.0, 0.5), Some(Way::Right));
        assert_eq!(way(0.0, 8.0, 0.5), Some(Way::Left));
        assert_eq!(way(90.0, -8.0, 0.5), Some(Way::Front));
        assert_eq!(way(-270.0, 8.0, 0.5), Some(Way::Behind));
        assert_eq!(way(179.0, 0.5, -8.0), Some(Way::Front));
        assert_eq!(way(-179.0, 0.5, -8.0), Some(Way::Front));
        assert_eq!(Way::of(EYES, Some(0.0), vec3(3.0, 75.0, 2.0)), Some(Way::Above));
        assert_eq!(Way::of(EYES, None, vec3(3.0, 64.0, 2.0)), None);
    }

    #[test]
    fn a_warning_says_what_and_where() {
        let said = |threats: &[Threat]| warning("Alex", threats).unwrap();
        assert_eq!(said(&[mob(1, "creeper", Way::Behind)]), "Watch out, Alex: a creeper behind you!");
        assert_eq!(said(&[mob(1, "enderman", Way::Left)]), "Watch out, Alex: an enderman to your left!");
        assert_eq!(
            said(&[Threat { is_lit: true, ..mob(1, "creeper", Way::Behind) }]),
            "Watch out, Alex: the creeper behind you is about to blow up!"
        );
        let mobs = [mob(1, "zombie", Way::Behind), mob(2, "spider", Way::Behind), mob(3, "zombie", Way::Left)];
        assert_eq!(said(&mobs), "Watch out, Alex: 2 mobs behind you!");
        assert_eq!(said(&[mob(1, "tnt", Way::Right)]), "Watch out, Alex: lit TNT to your right!");
        assert_eq!(warning("Alex", &[]), None);
    }

    #[test]
    fn other_bots_know_what_a_warning_was_about() {
        let what = |threats: &[Threat]| heard(&warning("Alex", threats).unwrap(), "Alex").unwrap().to_owned();
        let (creeper, zombie, husk) = (mob(1, "creeper", Way::Behind), mob(2, "zombie", Way::Behind), mob(3, "husk", Way::Behind));
        let one = what(std::slice::from_ref(&creeper));
        assert!(is_about(&one, &creeper) && !is_about(&one, &zombie));
        let lit = what(&[Threat { is_lit: true, ..creeper.clone() }]);
        assert!(is_about(&lit, &creeper));
        let two = what(&[zombie.clone(), husk.clone()]);
        assert!(is_about(&two, &husk) && !is_about(&two, &creeper));
        let single = what(&[zombie]);
        assert!(!is_about(&single, &husk));
        assert_eq!(heard("Watch out, Alexa: a creeper behind you!", "Alex"), None);
        assert_eq!(heard("Coming, Alex!", "Alex"), None);
    }

    #[test]
    fn nobody_is_warned_all_the_time() {
        let (first, second, creeper) = (mob(1, "zombie", Way::Behind), mob(2, "zombie", Way::Behind), mob(3, "creeper", Way::Behind));
        let mut known = Memory::default();
        assert!(known.is_news(&first, 100));
        known.note([&first].into_iter(), false, 100);
        assert!(!known.is_news(&first, 100 + PAUSE), "the same one");
        assert!(!known.is_news(&second, 99 + PAUSE) && known.is_news(&second, 100 + PAUSE));
        assert!(known.is_news(&creeper, 105), "that can't wait");
        known.note([&creeper].into_iter(), true, 105);
        assert!(!known.is_news(&creeper, 105 + URGENT_PAUSE), "the same one, now lit");
        assert!(known.is_news(&mob(4, "creeper", Way::Left), 105 + URGENT_PAUSE));
        assert!(known.is_news(&first, 100 + NOT_AGAIN));
    }

    #[test]
    fn the_first_by_name_speaks_and_the_others_wait() {
        let mut known = Memory::default();
        assert!(known.is_our_turn(0, 500));
        let mut known = Memory::default();
        assert!(!known.is_our_turn(2, 500) && !known.is_our_turn(2, 499 + 2 * TURN) && known.is_our_turn(2, 500 + 2 * TURN));
        known.note(std::iter::empty(), false, 600);
        assert_eq!(known.since, None, "somebody else said it");
    }

    #[test]
    fn lava_on_the_way_is_found_and_a_wall_stops_them() {
        let feet = vec3(0.5, 64.0, 0.5);
        // A pool level with the floor, from x = 3 on.
        let pool = |p: Pos| {
            if p.y > 63 {
                Ground::Open
            } else if p.x >= 3 {
                Ground::Lava
            } else {
                Ground::Solid
            }
        };
        assert_eq!(lava_ahead(feet, vec3(0.1, 0.0, 0.0), pool), Some(pos(3, 63, 0)));
        assert_eq!(lava_ahead(feet, vec3(-0.1, 0.0, 0.0), pool), None, "away from it");
        assert_eq!(lava_ahead(feet, vec3(0.01, 0.0, 0.0), pool), None, "standing still");
        let fenced = |p: Pos| if p.x == 2 { Ground::Solid } else { pool(p) };
        assert_eq!(lava_ahead(feet, vec3(0.1, 0.0, 0.0), fenced), None);
    }
}
