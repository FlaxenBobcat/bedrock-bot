//! Pens: animals that people keep and let us look after. We feed them in pairs so that there are more of them, take only
//! what's over the last two grown ones of each kind, and leave no gate open.
//!
//! A pen is ours to use once someone has said so. Until then its animals are somebody's, and left alone.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::bag::{Slot, WEAPON_SLOT, spaced};
use super::entities::LONG_AGO;
use super::food::{is_game, spare_pairs};
use super::gather::{Quarry, block_of};
use super::hands::PLACE_SLOT;
use super::places::{self, Spot};
use super::planner::Token;
use super::script::{Step, turn, until, wait};
use super::stores::now;
use super::travel::apart;
use super::walk::{distance, feet_of, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::kind::Kind;
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::send::{self, Touch};
use crate::proto::{Pos, Vec3, pos, vec3};

/// What each kind of animal wants before it has young, what we'd rather use first.
const FEED: [(&str, &[Token]); 6] = [
    ("cow", &["wheat"]),
    ("mooshroom", &["wheat"]),
    ("sheep", &["wheat"]),
    ("pig", &["carrot", "beetroot", "potato"]),
    ("chicken", &["wheat_seeds", "beetroot_seeds", "melon_seeds", "pumpkin_seeds"]),
    ("rabbit", &["dandelion", "carrot"]),
];

/// A pen of more cells than this isn't one: it's a field with a fence somewhere.
const LARGEST: usize = 900;
/// An animal survives this drop, and is then somewhere else.
const DEEPEST: i32 = 4;

/// Ticks before an animal can have young again, and how long we leave it alive after it was fed.
const REST: i64 = 6000;
const COURTING: i64 = 1200;
/// By ourselves we breed a kind until there are so many of it, or so many to a cell.
const PLENTY: usize = 10;
const CELLS_EACH: usize = 3;
/// How many pairs at a time, by ourselves and when told to without a number.
const PAIRS: usize = 2;
/// So much wheat isn't made into bread while there are animals that want it.
const KEPT_FEED: i32 = 4;

/// How far we go to look after a pen by ourselves, and to look for one that nobody has told us about.
const ROUNDS: f64 = 100.0;
const HERE: f64 = 16.0;
/// Ticks between two walks to a pen to see if there's a meal in it.
const VISITS: i64 = 2400;
/// From how far we see what's in a pen.
const IN_SIGHT: f64 = 40.0;

/// An animal this close to a gate may slip out of it. So long we wait for it to go, in ticks.
const AT_THE_GATE: f64 = 2.2;
const PATIENCE: i64 = 160;
/// With less health than this we don't wait at gates.
const IN_DANGER: f64 = 10.0;

/// So long the map of a pen holds, in ticks.
const FRESH: i64 = 100;

pub const NO_PEN: &str = "I don't see a pen here. Stand in one with a fence and a gate all the way round, and say \"this is our pen\".";

/// What a kind of animal is fed. Nothing for one we don't breed.
fn feed_of(kind: &str) -> &'static [Token] {
    FEED.iter().find(|f| f.0 == kind).map_or(&[], |f| f.1)
}

fn is_feed(name: &str) -> bool {
    FEED.iter().any(|f| f.1.contains(&name))
}

/// "cows": cow. None for what we don't breed.
pub fn animal_named(word: &str) -> Option<&'static str> {
    let word = word.to_lowercase();
    let one = match word.as_str() {
        "hen" | "hens" | "chick" | "chicks" => "chicken",
        "bunny" | "bunnies" => "rabbit",
        "lamb" | "lambs" => "sheep",
        other => other.strip_suffix('s').unwrap_or(other),
    };
    FEED.iter().map(|f| f.0).find(|&kind| kind == one)
}

/// "1 cow", "3 sheep".
fn counted(n: usize, kind: &str) -> String {
    format!("{n} {kind}{}", if n == 1 || kind == "sheep" { "" } else { "s" })
}

fn in_a_row(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A closed place that animals can't get out of.
#[derive(Debug, Default)]
pub struct Pen {
    /// Where someone said that it's a pen.
    pub spot: Pos,
    cells: FxHashSet<Pos>,
    pub gates: Vec<Pos>,
}

impl Pen {
    /// Something in it may be in the middle of a jump.
    pub fn holds(&self, feet: Pos) -> bool {
        (-1..=1).any(|up| self.cells.contains(&pos(feet.x, feet.y + up, feet.z)))
    }

    /// The same for a body. A small one against the fence has its middle in the block of the fence.
    pub fn holds_body(&self, feet: Vec3) -> bool {
        const OFF: [f64; 3] = [0.0, -0.3, 0.3];
        OFF.iter().any(|x| OFF.iter().any(|z| self.holds(block_of(vec3(feet.x + x, feet.y, feet.z + z)))))
    }

    /// Everywhere an animal can walk to from a place. None if that's no pen: it can get away, there's no fence, or part
    /// of it isn't on the map.
    fn around(spot: Pos, kind: impl Fn(Pos) -> Option<&'static Kind>) -> Option<Pen> {
        let up = |p: Pos, by: i32| pos(p.x, p.y + by, p.z);
        let is_free = |k: &Kind| k.door.is_none() && (k.open || k.climb || k.water || k.low > 0.0);
        let holds_up = |p: Pos| kind(p).is_some_and(|k| k.water || k.low > 0.0) || kind(up(p, -1)).is_some_and(|k| !is_free(k));
        if !is_free(kind(spot)?) {
            return None;
        }
        let mut pen = Pen { spot, ..Default::default() };
        let mut is_fenced = false;
        let mut next = VecDeque::from([spot]);
        pen.cells.insert(spot);
        while let Some(p) = next.pop_front() {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let q = pos(p.x + dx, p.y, p.z + dz);
                let k = kind(q)?;
                let to = if is_free(k) {
                    (0..=DEEPEST).map(|down| up(q, -down)).find(|&c| holds_up(c))?
                } else if k.solid && is_free(kind(up(q, 1))?) && is_free(kind(up(p, 1))?) {
                    up(q, 1)
                } else {
                    if k.door.is_some() && !k.upper && !pen.gates.contains(&q) {
                        pen.gates.push(q);
                    }
                    is_fenced |= k.door.is_some() || k.name.contains("fence") || k.name.ends_with("_wall");
                    continue;
                };
                if pen.cells.insert(to) {
                    next.push_back(to);
                }
            }
            if pen.cells.len() > LARGEST {
                return None;
            }
        }
        is_fenced.then_some(pen)
    }
}

type Pens = Rc<[Rc<Pen>]>;

/// What pens remember.
#[derive(Default)]
pub struct Memory {
    /// The pens as they are on the map, and when we looked.
    known: RefCell<Option<(i64, Pens)>>,
    /// When animals were last fed, by their unique ids.
    fed: RefCell<FxHashMap<i64, i64>>,
    /// Around animals of a pen we dig nothing and build nothing.
    gently: Cell<bool>,
    /// No more waiting for animals to leave a gate.
    in_a_hurry: Cell<bool>,
}

impl Memory {
    pub(super) fn is_gentle(&self) -> bool {
        self.gently.get()
    }

    pub(super) fn note_fed(&self, animal: i64, tick: i64) {
        self.fed.borrow_mut().insert(animal, tick);
    }

    fn fed_at(&self, animal: i64) -> i64 {
        self.fed.borrow().get(&animal).copied().unwrap_or(LONG_AGO)
    }

    /// Nothing is dug and nothing built until the result is dropped.
    pub(super) fn gently(&self) -> Gently<'_> {
        Gently(&self.gently, self.gently.replace(true))
    }
}

pub(super) struct Gently<'a>(&'a Cell<bool>, bool);

impl Drop for Gently<'_> {
    fn drop(&mut self) {
        self.0.set(self.1);
    }
}

/// Who is at work in which pen: the server, the pen and the bot. Two at once could each take what the other counts on.
static AT_WORK: Mutex<Vec<(String, Pos, String)>> = Mutex::new(Vec::new());

fn at_work() -> MutexGuard<'static, Vec<(String, Pos, String)>> {
    AT_WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A pen is ours alone until this is dropped.
pub(super) struct Turn(Option<(String, Pos, String)>);

impl Turn {
    /// None: another bot is in there. Whoever is in there already may take it again.
    fn take(server: String, pen: Pos, name: &str) -> Option<Turn> {
        let mut all = at_work();
        match all.iter().find(|w| w.0 == server && w.1 == pen) {
            Some(who) if who.2 != name => None,
            Some(_) => Some(Turn(None)),
            None => {
                let turn = (server, pen, name.to_owned());
                all.push(turn.clone());
                Some(Turn(Some(turn)))
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(turn) = self.0.take() {
            at_work().retain(|w| *w != turn);
        }
    }
}

/// How many pairs to feed, with so many ready out of so many, young ones too. `room`: how many there may be.
fn pairs_for(ready: usize, all: usize, most: usize, room: Option<usize>) -> usize {
    (ready / 2).min(most).min(room.map_or(usize::MAX, |room| room.saturating_sub(all)))
}

/// An animal in a pen.
struct Kept {
    animal: Quarry,
    unique: i64,
    is_young: bool,
}

impl Bot {
    // ---- Which pens there are ----

    /// Where people have told us there's a pen, the nearest first.
    fn pen_spots(&self) -> Vec<Pos> {
        let server = self.life.settings.server();
        let dimension = self.world.borrow().dimension;
        let list = self.life.pens.look(|text| places::parse(text, &server));
        let mut spots: Vec<Pos> = list.values().filter(|s| s.dimension == dimension).map(|s| pos(s.x, s.y, s.z)).collect();
        spots.sort_by(|a, b| self.distance_to(*a).total_cmp(&self.distance_to(*b)));
        spots
    }

    /// The nearest of them, if we'd go there for a meal and haven't just been.
    pub(super) fn pen_to_visit(&self) -> Option<Pos> {
        if self.tick.get() < self.work.gather.next.visit.get() {
            return None;
        }
        self.pen_spots().first().copied().filter(|&s| self.distance_to(s) < ROUNDS)
    }

    /// Goes to where the animals of the nearest pen are in sight.
    pub(super) async fn visit_pen(self: &Rc<Self>) -> bool {
        let Some(spot) = self.pen_to_visit() else { return false };
        self.work.gather.next.visit.set(self.tick.get() + VISITS);
        self.now("Going to see if there's an animal to spare in the pen");
        let is_there = self.distance_to(spot) < IN_SIGHT / 2.0 || self.travel(Goal::near(spot, 12.0, 6), 6).await;
        wait(40).await; // for them to show
        is_there
    }

    fn pen_around(&self, spot: Pos) -> Option<Pen> {
        let world = self.world.borrow();
        Pen::around(spot, |p| world.at(p))
    }

    /// The pens we look after, as far as they're on the map.
    pub(super) fn pens(&self) -> Pens {
        let t = self.tick.get();
        if let Some((at, pens)) = &*self.work.pens.known.borrow()
            && t - at < FRESH
        {
            return pens.clone();
        }
        let pens: Pens = self.pen_spots().into_iter().filter_map(|s| self.pen_around(s)).map(Rc::new).collect();
        self.work.pens.known.replace(Some((t, pens.clone())));
        pens
    }

    fn pen_with(&self, feet: Vec3) -> Option<Rc<Pen>> {
        self.pens().iter().find(|p| p.holds_body(feet)).cloned()
    }

    pub(super) fn is_in_pen(&self, feet: Vec3) -> bool {
        self.pen_with(feet).is_some()
    }

    /// The pen that someone at a place means: the one they're in, or else that of the animals beside them.
    fn pen_meant(&self, at: Pos) -> Option<Pen> {
        let mut animals: Vec<Pos> = {
            let entities = self.entities.borrow();
            entities.values().filter(|e| is_game(e.kind)).map(|e| block_of(e.pos)).filter(|&p| apart(p, at) <= HERE).collect()
        };
        animals.sort_by(|a, b| apart(*a, at).total_cmp(&apart(*b, at)));
        std::iter::once(at).chain(animals).find_map(|p| self.pen_around(p))
    }

    /// `pen`: the pen we're in, or whoever asks, is ours to look after from now on. `pen forget`: it no longer is.
    pub(super) fn order_pen(&self, args: &[&str], sender: &str) {
        let at = if self.life.quiet.get() { Some(self.feet()) } else { self.player_in_view(sender).map(|p| feet_of(p.pos)) };
        let Some(at) = at else {
            return self.say(format!("I can't see you, {sender}, so I don't know which pen you mean. Say it again when I'm with you."));
        };
        let settings = &self.life.settings;
        let (file, server) = (settings.pens_file(), settings.server());
        let known = || self.pens().iter().find(|p| p.holds(at)).map(|p| p.spot);
        let said = match args {
            [] => match self.pen_meant(at) {
                None => Err(NO_PEN.into()),
                Some(pen) if self.pens().iter().any(|p| pen.holds(p.spot)) => Ok(format!("I look after this pen already: {}.", self.told(&pen))),
                Some(pen) => {
                    let s = pen.spot;
                    let spot = Spot { x: s.x, y: s.y, z: s.z, dimension: self.world.borrow().dimension };
                    self.work.gather.next.pens.set(0);
                    places::remember(&file, &server, &pen_name(s), spot).map(|()| {
                        format!(
                            "I'll look after this pen: {}. I'll breed them when I have their food, and always leave two grown ones of each.",
                            self.told(&pen)
                        )
                    })
                }
            },
            // The fence may be gone, so the nearest one will do as well.
            ["forget"] => match known().or_else(|| self.pen_spots().into_iter().filter(|&s| apart(s, at) <= IN_SIGHT).min_by_key(|&s| far(s, at))) {
                None => Err("I don't look after a pen here.".into()),
                Some(spot) => places::forget(&file, &server, &pen_name(spot)).map(|_| "I'll leave the animals in this pen alone.".into()),
            },
            _ => Err(format!("Usage: {}pen [forget]", settings.command_prefix)),
        };
        self.life.pens.forget();
        self.work.pens.known.take();
        self.say(said.unwrap_or_else(|why: String| why));
    }

    // ---- Who's in them ----

    /// The animals in a pen, the nearest first.
    fn herd(&self, pen: &Pen) -> Vec<Kept> {
        let me = self.position.get();
        let young = self.work.young.borrow();
        let entities = self.entities.borrow();
        let inside = entities.iter().filter(|(_, e)| is_game(e.kind) && pen.holds_body(e.pos));
        let as_kept = |(&id, e): (&u64, &super::entities::Entity)| Kept {
            animal: Quarry { id, kind: e.kind, pos: e.pos, shear: false, away: distance(vec3(e.pos.x, e.pos.y + 1.0, e.pos.z), me), penned: true },
            unique: e.unique,
            is_young: young.contains(&e.unique),
        };
        let mut herd: Vec<Kept> = inside.map(as_kept).collect();
        herd.sort_by(|a, b| a.animal.away.total_cmp(&b.animal.away));
        herd
    }

    /// "3 cows, 1 of them young, and 2 sheep".
    fn told(&self, pen: &Pen) -> String {
        let herd = self.herd(pen);
        let of_kind = |kind: &str| {
            let (all, young) =
                (herd.iter().filter(|k| k.animal.kind == kind).count(), herd.iter().filter(|k| k.animal.kind == kind && k.is_young).count());
            (all > 0).then(|| if young > 0 { format!("{} ({young} young)", counted(all, kind)) } else { counted(all, kind) })
        };
        let kinds: Vec<String> = FEED.iter().filter_map(|f| of_kind(f.0)).collect();
        if kinds.is_empty() { "no animals I can breed in it yet".into() } else { in_a_row(&kinds) }
    }

    /// Whether another grown one of this animal's kind may be taken from its pen: two always stay.
    pub(super) fn may_take(&self, id: u64) -> bool {
        let Some((kind, at)) = self.entities.borrow().get(&id).map(|e| (e.kind, e.pos)) else { return false };
        let Some(pen) = self.pen_with(at) else { return false };
        self.herd(&pen).iter().filter(|k| k.animal.kind == kind && !k.is_young).count() > super::food::PAIR
    }

    /// Animals in our pens that may be eaten, nearest first. However hungry we are, two grown ones of each kind stay.
    pub(super) fn livestock(&self, kinds: &[&str]) -> Vec<Quarry> {
        let (t, server, name) = (self.tick.get(), self.life.settings.server(), self.life.player());
        let mut all = Vec::new();
        for pen in self.pens().iter() {
            if at_work().iter().any(|w| w.0 == server && w.1 == pen.spot && *w.2 != *name) {
                continue;
            }
            let herd = self.herd(pen);
            let mut grown: Vec<Quarry> = herd.iter().filter(|k| !k.is_young).map(|k| k.animal.clone()).collect();
            spare_pairs(&mut grown);
            let is_courting = |id: u64| herd.iter().any(|k| k.animal.id == id && t - self.work.pens.fed_at(k.unique) < COURTING);
            let owned = self.work.owned.borrow();
            grown.retain(|q| kinds.contains(&q.kind) && !owned.contains(&q.id) && !self.work.gather.is_skipped_mob(q.id, t) && !is_courting(q.id));
            all.extend(grown);
        }
        all.sort_by(|a, b| a.away.total_cmp(&b.away));
        all
    }

    /// The pen that an animal is in, for us alone. None: another bot is at work there, or it isn't in one.
    pub(super) fn take_turn_with(&self, id: u64) -> Option<Turn> {
        let at = self.entities.borrow().get(&id).map(|e| e.pos)?;
        self.take_turn(&*self.pen_with(at)?)
    }

    /// To where an animal's pen is close by, by whatever way there is. Among the animals we go gently.
    pub(super) async fn come_near_pen(self: &Rc<Self>, animal: Vec3) {
        if let Some(pen) = self.pen_with(animal)
            && self.distance_to(pen.spot) > IN_SIGHT / 2.0
        {
            self.travel(Goal::near(pen.spot, 12.0, 6), 2).await;
        }
    }

    fn take_turn(&self, pen: &Pen) -> Option<Turn> {
        Turn::take(self.life.settings.server(), pen.spot, &self.life.player())
    }

    /// How much of something in the bag is for the animals.
    pub(super) fn kept_feed(&self, name: &str) -> i32 {
        let wants = |kind: &str| feed_of(kind).first() == Some(&name);
        if FEED.iter().any(|f| wants(f.0)) && self.pens().iter().any(|pen| self.herd(pen).iter().any(|k| wants(k.animal.kind))) {
            KEPT_FEED
        } else {
            0
        }
    }

    // ---- Gates ----

    /// Whether an animal would slip out if we opened this gate now.
    pub(super) fn is_gate_crowded(&self, gate: Pos) -> bool {
        if self.work.pens.in_a_hurry.get() || self.health.get() <= IN_DANGER {
            return false;
        }
        let Some(pen) = self.pens().iter().find(|p| p.gates.contains(&gate)).cloned() else { return false };
        self.herd(&pen).iter().any(|k| flat(k.animal.pos, middle(gate)) < AT_THE_GATE)
    }

    /// Animals follow whoever holds their food.
    pub(super) fn put_away_feed(&self) {
        if !is_feed(self.bag.held_name()) {
            return;
        }
        let will_do = |&slot: &usize| !is_feed(self.bag.name_in(Slot::Bag(slot)));
        if let Some(slot) = std::iter::once(WEAPON_SLOT).chain(1..9).find(will_do) {
            self.hold_slot(slot);
        }
    }

    /// Before a gate of a pen is opened: puts their food away, and waits until no animal is near. Returns whether it's
    /// clear. `still` is what to do meanwhile.
    pub(super) async fn wait_at_gate(&self, gate: Pos, still: impl Fn() -> Step) -> bool {
        let began = self.tick.get();
        while self.is_gate_crowded(gate) {
            self.put_away_feed();
            if self.tick.get() - began > PATIENCE {
                return false;
            }
            turn(still()).await;
        }
        true
    }

    /// Out of the pen we're in, if we're in one, with all of the animals still in it.
    pub(super) async fn leave_pen(self: &Rc<Self>) {
        struct Hurry<'a>(&'a Cell<bool>);
        impl Drop for Hurry<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let me = self.position.get();
        let Some(pen) = self.pen_with(vec3(me.x, me.y - EYE, me.z)) else { return };
        let _gently = self.work.pens.gently();
        self.put_away_feed();
        let hurry = Hurry(&self.work.pens.in_a_hurry);
        for tries in 0..4 {
            let inside = pen.clone();
            let is_out = move |p: Pos| !inside.holds(p) && inside.gates.iter().all(|&g| apart(p, g) >= 2.0);
            if self.travel(Goal { reached: Rc::new(is_out), guess: Rc::new(|_| 0.0) }, 1).await {
                return;
            }
            match tries {
                0 | 1 => self.lure_away(&pen).await,
                // One that gets out is better than a bot that never does.
                2 => hurry.0.set(true),
                _ => self.log("I can't get out of this pen"),
            }
        }
    }

    /// Draws the animals away from the gate with their food, or without any gives them time to go.
    async fn lure_away(self: &Rc<Self>, pen: &Pen) {
        let from_gates = |p: Pos| pen.gates.iter().map(|&g| far(p, g)).min().unwrap_or(0);
        let feed = self.herd(pen).iter().find_map(|k| self.carried_feed(k.animal.kind, 1));
        let corner = pen.cells.iter().copied().max_by_key(|&p| (from_gates(p), p.x, p.z));
        if let (Some(slot), Some(corner)) = (feed.and_then(|f| self.slot_of(f)), corner)
            && self.travel(Goal::near(corner, 1.5, 1), 1).await
            && self.hold(slot, PLACE_SLOT).await
        {
            wait(80).await;
            self.put_away_feed();
            return;
        }
        wait(100).await;
    }

    // ---- Breeding ----

    /// The feed for a kind that we have at least so much of.
    fn carried_feed(&self, kind: &str, least: i32) -> Option<Token> {
        feed_of(kind).iter().copied().find(|f| self.count(f) >= least)
    }

    /// The feed for a kind that the chests at home have, or may have as we don't know what's in any of them.
    fn feed_at_home(&self, kind: &str) -> Option<Token> {
        self.home().filter(|&h| self.distance_to(h) < ROUNDS)?;
        let chests = self.chests_at_home();
        feed_of(kind).iter().copied().find(|f| chests.is_empty() || chests.iter().map(|c| c.count(f)).sum::<i32>() >= 2)
    }

    /// The grown animals of a kind that can have young now, nearest first.
    fn ready_to_breed(&self, herd: &[Kept], kind: &str) -> Vec<Quarry> {
        let t = self.tick.get();
        let is_ready = |k: &&Kept| {
            k.animal.kind == kind && !k.is_young && t - self.work.pens.fed_at(k.unique) >= REST && !self.work.gather.is_skipped_mob(k.animal.id, t)
        };
        herd.iter().filter(is_ready).map(|k| k.animal.clone()).collect()
    }

    /// Which kinds in a pen to breed, and how many pairs of each. `is_told`: then it doesn't matter how many there are.
    fn matches_in(&self, pen: &Pen, only: Option<&str>, most: usize, is_told: bool) -> Vec<(&'static str, usize)> {
        let herd = self.herd(pen);
        let room = (!is_told).then(|| PLENTY.min(pen.cells.len() / CELLS_EACH));
        let pairs = |kind: &'static str| {
            let all = herd.iter().filter(|k| k.animal.kind == kind).count();
            (kind, pairs_for(self.ready_to_breed(&herd, kind).len(), all, most, room))
        };
        FEED.iter().map(|f| f.0).filter(|k| only.is_none_or(|o| o == *k)).map(pairs).filter(|p| p.1 > 0).collect()
    }

    /// `breed [animal] [pairs]`.
    pub(super) fn order_breed(self: &Rc<Self>, args: &[&str]) {
        let (animal, pairs) = match args {
            [] => (None, None),
            [one] if one.parse::<usize>().is_ok() => (None, Some(*one)),
            [animal] => (Some(*animal), None),
            [animal, pairs] => (Some(*animal), Some(*pairs)),
            _ => return self.usage("breed [animal] [how many pairs]"),
        };
        let kind = animal.map(animal_named);
        let pairs = pairs.map_or(Some(PAIRS), |p| p.parse().ok().filter(|n| (1..=20).contains(n)));
        let (Some(pairs), false) = (pairs, kind == Some(None)) else { return self.usage("breed [cow|sheep|pig|chicken|rabbit] [how many pairs]") };
        let kind = kind.flatten();
        // One that nobody has told us about will do too: feeding takes nothing from anybody.
        let Some(spot) = self.pen_spots().first().copied().or_else(|| self.pen_meant(self.feet()).map(|p| p.spot)) else {
            return self.refuse(NO_PEN);
        };
        self.stand_down("starting a job");
        self.say("I'll see to the animals.");
        self.start_job("breeding animals", true, move |bot| async move {
            let done = bot.breed_in(spot, kind, pairs, true).await;
            bot.leave_pen().await;
            let done = done?;
            let told: Vec<String> = done
                .iter()
                .map(|&(kind, n)| if n == 1 { format!("a pair of {}", many(kind)) } else { format!("{n} pairs of {}", many(kind)) })
                .collect();
            bot.say(format!("I fed {}. Their young need about 20 minutes to grow.", in_a_row(&told)));
            Ok(())
        });
    }

    /// With nothing to do, breeds what's in our pens as long as there's room and food for them. Returns whether it has
    /// started on that.
    pub(super) fn look_after_pens(self: &Rc<Self>) -> bool {
        let next = &self.work.gather.next.pens;
        let t = self.tick.get();
        if t < next.get() || !self.is_free() || self.is_night() {
            return false;
        }
        next.set(t + 1200);
        let has_feed = |kind: &str| self.carried_feed(kind, 2).is_some() || self.feed_at_home(kind).is_some();
        let is_worth_it = |&spot: &Pos| {
            // What's too far off to see may want us.
            self.distance_to(spot) < ROUNDS
                && match self.pen_around(spot).filter(|_| self.distance_to(spot) < IN_SIGHT) {
                    Some(pen) => self.matches_in(&pen, None, PAIRS, false).iter().any(|m| has_feed(m.0)),
                    None => self.distance_to(spot) >= IN_SIGHT && FEED.iter().any(|f| has_feed(f.0)),
                }
        };
        let Some(spot) = self.pen_spots().into_iter().find(is_worth_it) else { return false };
        next.set(t + REST);
        let from = self.feet();
        self.start_job("looking after the animals", true, move |bot| async move {
            if let Err(why) = bot.breed_in(spot, None, PAIRS, false).await {
                bot.log(format!("The animals will have to wait: {why}"));
            }
            bot.leave_pen().await;
            if apart(bot.feet(), from) > 16.0 {
                bot.travel(Goal::near(from, 4.0, 4), 4).await;
            }
            Ok(())
        });
        true
    }

    /// Feeds pairs of animals in a pen. Returns how many of each kind.
    async fn breed_in(self: &Rc<Self>, spot: Pos, only: Option<&'static str>, most: usize, is_told: bool) -> Outcome<Vec<(&'static str, usize)>> {
        let closer = async || self.distance_to(spot) < IN_SIGHT / 2.0 || self.travel(Goal::near(spot, 12.0, 6), 6).await;
        if !closer().await {
            return GiveUp::because("I can't get to the pen. Clear the way");
        }
        wait(20).await; // for the animals to show
        let Some(pen) = self.pen_around(spot) else {
            return GiveUp::because("there's a gap in the fence of the pen. Close it, or the animals will get out");
        };
        let wanted = self.matches_in(&pen, only, most, is_told);
        if wanted.is_empty() {
            let who = only.map_or("animals of a kind".into(), many);
            return GiveUp::because(format!("there are no two grown {who} in the pen that can have young now. They need 5 minutes between two"));
        }
        let mut wanting = Vec::new();
        let mut done = Vec::new();
        for (kind, pairs) in wanted {
            if self.fetch_feed(kind, pairs, is_told).await? {
                if !closer().await {
                    return GiveUp::because("I can't get back to the pen. Clear the way");
                }
                let fed = self.feed_pairs(&pen, kind, pairs).await?;
                done.extend((fed > 0).then_some((kind, fed)));
            } else {
                wanting.push(format!("{} for the {}", spaced(feed_of(kind)[0]), many(kind)));
            }
        }
        match (done.is_empty(), wanting.is_empty()) {
            (false, _) => Ok(done),
            (true, false) => GiveUp::because(format!("I have no {}. Give me some, or put it in a chest at home", in_a_row(&wanting))),
            (true, true) => GiveUp::because("the animals wouldn't take their food, or I couldn't get to them"),
        }
    }

    /// Makes sure we have what it takes to feed a pair at least: out of the chest, or by getting it if we were told to breed.
    async fn fetch_feed(self: &Rc<Self>, kind: &str, pairs: usize, is_told: bool) -> Outcome<bool> {
        if self.carried_feed(kind, 2).is_some() {
            return Ok(true);
        }
        let count = pairs as i32 * 2;
        if self.home().is_some() && (is_told || self.feed_at_home(kind).is_some()) {
            self.leave_pen().await;
            if let Err(why) = self.feed_from_chests(kind, count).await {
                self.log(format!("Nothing from the chests: {why}"));
            }
        }
        if is_told && self.carried_feed(kind, 2).is_none() {
            self.leave_pen().await;
            self.obtain(feed_of(kind)[0], count).await?;
        }
        Ok(self.carried_feed(kind, 2).is_some())
    }

    async fn feed_from_chests(self: &Rc<Self>, kind: &str, count: i32) -> Outcome {
        // Somebody may have put some in since we last looked.
        if self.chests_at_home().is_empty() || self.feed_at_home(kind).is_none() {
            self.go_to_chests().await?;
            self.look_in_chests(now().saturating_sub(60)).await;
        }
        if let Some(feed) = self.feed_at_home(kind) {
            self.go_to_chests().await?;
            self.take_from_stock(feed, count).await;
        }
        Ok(())
    }

    async fn feed_pairs(self: &Rc<Self>, pen: &Pen, kind: &'static str, pairs: usize) -> Outcome<usize> {
        let Some(_turn) = self.take_turn(pen) else { return GiveUp::because("another bot is at work in the pen") };
        let _gently = self.work.pens.gently();
        self.now(format!("Feeding the {}", many(kind)));
        let mut fed = 0;
        for _ in 0..pairs {
            let mut one: Option<Vec3> = None;
            let mut failures = 0;
            // The second is the nearest to the first.
            for of_pair in 0..2 {
                loop {
                    let mut ready = self.ready_to_breed(&self.herd(pen), kind);
                    if let Some(at) = one {
                        ready.sort_by(|a, b| distance(a.pos, at).total_cmp(&distance(b.pos, at)));
                    }
                    // One alone would only eat it.
                    if failures > 3 || ready.len() + of_pair < 2 {
                        self.put_away_feed();
                        return Ok(fed);
                    }
                    if self.feed_animal(&ready[0]).await {
                        one = Some(ready[0].pos);
                        break;
                    }
                    failures += 1;
                }
            }
            fed += 1;
            self.work.gather.note_progress();
        }
        self.put_away_feed();
        Ok(fed)
    }

    /// Gives an animal its food. Returns whether it took it.
    async fn feed_animal(self: &Rc<Self>, animal: &Quarry) -> bool {
        let id = animal.id;
        self.work.watch.aim_at_mob(id);
        let whereabouts = || self.entities.borrow().get(&id).map(|e| (e.pos, e.unique));
        let mut offers = 0;
        for _ in 0..12 {
            let Some((at, unique)) = whereabouts() else { return false };
            if self.reach_to(at) > 2.5 || !self.can_see(at) {
                self.travel(Goal::near(block_of(at), 2.0, 1), 1).await;
                turn(Step::default()).await;
                continue;
            }
            let Some(feed) = self.carried_feed(animal.kind, 1) else { return false };
            let Some(slot) = self.slot_of(feed) else { return false };
            if !self.hold(slot, PLACE_SLOT).await {
                return false;
            }
            turn(Step::look(self.face(vec3(at.x, at.y + 0.6, at.z)))).await;
            let (began, had) = (self.tick.get(), self.count(feed));
            self.send(send::use_on_entity(id, Touch::Interact, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
            if until(15, || self.work.pens.fed_at(unique) >= began || self.count(feed) < had).await {
                self.work.pens.note_fed(unique, self.tick.get());
                return true;
            }
            offers += 1;
            if offers > 2 {
                break;
            }
        }
        // It had young lately, before we saw it, or there's no way to it.
        self.work.gather.skip_mob(id, self.tick.get() + 1200);
        false
    }
}

/// How far apart, to choose by.
fn far(a: Pos, b: Pos) -> i32 {
    (a.x - b.x).pow(2) + (a.z - b.z).pow(2)
}

fn many(kind: &str) -> String {
    if kind == "sheep" { kind.into() } else { format!("{kind}s") }
}

fn pen_name(spot: Pos) -> String {
    format!("{} {} {}", spot.x, spot.y, spot.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;
    use crate::game::kind::kind_of;

    /// Grass with something on it: rows along x from 0, and "." for nothing.
    fn field<'a>(rows: &'a [&'a str]) -> impl Fn(Pos) -> Option<&'static Kind> + 'a {
        let named = |name: &str| kind_of((0..data().states.len() as u16).find(|&s| data().block_at(s).name == name).unwrap());
        let (air, grass, fence, gate, water) = (named("air"), named("grass_block"), named("oak_fence"), named("fence_gate"), named("water"));
        move |p| {
            let at = rows.get(p.z as usize).and_then(|r| r.as_bytes().get(p.x as usize)).copied().unwrap_or(b'.');
            Some(match (p.y, at) {
                (0, b'#') => fence,
                (0, b'g') => gate,
                (0 | 1, b'o') => grass,
                (0, b'~') => water,
                (y, _) if y < 0 => grass,
                (_, b'?') => return None,
                _ => air,
            })
        }
    }

    #[test]
    fn a_pen_is_what_an_animal_cannot_leave() {
        let pen = Pen::around(pos(1, 0, 1), field(&["#####", "#..~#", "#...g", "#####"])).unwrap();
        assert_eq!((pen.cells.len(), &pen.gates[..]), (6, &[pos(4, 0, 2)][..]));
        assert!(pen.holds(pos(2, 0, 2)) && pen.holds(pos(2, 1, 2)), "also in the middle of a jump");
        assert!(pen.holds_body(vec3(4.15, 0.0, 2.5)) && !pen.holds_body(vec3(4.8, 0.0, 2.5)), "a chicken against the gate, inside and outside");
        assert!(!pen.holds(pos(4, 0, 2)) && !pen.holds(pos(5, 0, 2)), "neither the gate nor beyond");
        assert!(Pen::around(pos(1, 0, 1), field(&["#####", "#...#", "#....", "#####"])).is_none(), "there's a gap");
        assert!(Pen::around(pos(1, 0, 1), field(&["#####", "#...?", "#...#", "#####"])).is_none(), "that part isn't on the map");
        assert!(Pen::around(pos(0, 0, 0), field(&["#####"])).is_none(), "on the fence itself");
    }

    #[test]
    fn walls_that_can_be_climbed_are_no_fence() {
        let step = |p: Pos| if p == pos(4, 1, 1) { field(&[])(p) } else { field(&["#####", "#...o", "#...#", "#####"])(p) };
        assert!(Pen::around(pos(1, 0, 1), step).is_none(), "one block high is a step");
        assert!(Pen::around(pos(1, 0, 1), field(&["#####", "#...o", "#...#", "#####"])).is_some(), "two are a wall");
        assert!(Pen::around(pos(1, 0, 1), field(&["ooo", "o.o", "ooo"])).is_none(), "a hole in the ground is nobody's pen");
    }

    #[test]
    fn breeds_no_more_than_there_is_room_for() {
        assert_eq!(pairs_for(5, 5, 2, None), 2);
        assert_eq!(pairs_for(3, 5, 4, None), 1, "one is left over");
        assert_eq!(pairs_for(1, 9, 4, None), 0);
        assert_eq!(pairs_for(8, 9, 4, Some(10)), 1);
        assert_eq!(pairs_for(8, 12, 4, Some(10)), 0);
    }

    #[test]
    fn one_bot_at_a_time_works_in_a_pen() {
        let take = |name| Turn::take("a.test:1".into(), pos(1, 2, 3), name);
        let first = take("Rex").unwrap();
        assert!(take("Max").is_none());
        drop(take("Rex").unwrap());
        assert!(take("Max").is_none(), "it's still the first one's turn");
        assert!(Turn::take("b.test:1".into(), pos(1, 2, 3), "Max").is_some(), "another server");
        drop(first);
        assert!(take("Max").is_some());
    }

    #[test]
    fn animals_go_by_many_names() {
        assert_eq!(
            ["cows", "Sheep", "hens", "wolf", "bunnies"].map(animal_named),
            [Some("cow"), Some("sheep"), Some("chicken"), None, Some("rabbit")]
        );
    }
}
