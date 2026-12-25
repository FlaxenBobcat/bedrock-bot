//! Going to the Nether and back: walking into a portal, remembering where each one comes out, and building and lighting
//! a new one. The portals are kept beside the places with names, so that every bot of a program knows them.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::Bot;
use super::build::site;
use super::buildings;
use super::hands::{PLACE_SLOT, REACH};
use super::orders::{NO_NUMBERS, coordinate};
use super::places::Spot;
use super::script::{Step, turn, until, wait};
use super::survive::Passage;
use super::travel::apart;
use super::walk::{distance, feet_of};
use super::work::{GiveUp, Outcome};
use crate::game::blueprint::Blueprint;
use crate::game::data::data;
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::path::router::Goal;
use crate::proto::{Pos, Vec3, pos, vec3};

pub const OVERWORLD: i32 = 0;
pub const NETHER: i32 = 1;

/// How far off a portal is noticed.
const IN_SIGHT: f64 = 64.0;
/// Two records this close are of the same portal.
const SAME: f64 = 3.0;
const MOST_PORTALS: usize = 100;
/// Ticks to stand in a portal before it takes us. It takes 80, and the server may be slow to make the other side.
const PATIENCE: u32 = 400;
/// How often we step in again when nothing happens, and how often we set out again after dying on the way.
const ENTRIES: u32 = 3;
const MOST_TRIES: u32 = 3;
/// Ticks to stay out of a portal before stepping in again. The server lags behind us right after a trip, and one that
/// hasn't seen us out of it for a moment doesn't take us again, however long we stand there.
const AWAY: u32 = 60;
/// Ticks for the map of the other side to come in.
const LOADING: u32 = 400;

/// The obsidian in a frame of 4 by 5 without its corners.
const OBSIDIAN: i32 = 10;
/// What the frame is written down as among the buildings, and what it's called.
const RECORD: &str = "nether portal";
const LIGHTERS: [&str; 2] = ["flint_and_steel", "fire_charge"];

/// A portal, by its lowest corner.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Portal {
    at: Spot,
    /// Where we came out when we last went through.
    to: Option<Spot>,
}

/// Keeps us from going off to fight for as long as it's there, however the trip ends.
struct OnTheWay(Rc<Bot>);

impl OnTheWay {
    fn start(bot: &Rc<Bot>) -> Self {
        bot.survival.passage.set(Passage::Going);
        OnTheWay(bot.clone())
    }
}

impl Drop for OnTheWay {
    fn drop(&mut self) {
        self.0.survival.passage.set(Passage::No);
    }
}

/// The portals of each server.
type Atlas = BTreeMap<String, Vec<Portal>>;

/// One change at a time: the bots of one program share the file.
static FILE: Mutex<()> = Mutex::new(());

fn place(s: Spot) -> Pos {
    pos(s.x, s.y, s.z)
}

fn is_same(a: Spot, b: Spot) -> bool {
    a.dimension == b.dimension && apart(place(a), place(b)) <= SAME && (a.y - b.y).abs() <= 3
}

fn read_all(file: &Path) -> Result<Atlas, String> {
    let unreadable = |why: String| format!("I can't read my list of portals: {why}");
    match fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| unreadable(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Atlas::new()),
        Err(e) => Err(unreadable(e.to_string())),
    }
}

/// A list that can't be read is left as it is, rather than written over.
fn change(file: &Path, server: &str, change: impl FnOnce(&mut Vec<Portal>)) -> Result<(), String> {
    let _one_at_a_time = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read_all(file)?;
    change(all.entry(server.into()).or_default());
    let text = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    let written = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(file, text));
    written.map_err(|e| format!("I can't write down my portals: {e}"))
}

/// Puts a portal on the list, or brings what's known of it up to date. Not knowing where it leads doesn't undo knowing.
fn note(list: &mut Vec<Portal>, new: Portal) {
    let to = new.to.or_else(|| list.iter().find(|p| is_same(p.at, new.at)).and_then(|p| p.to));
    list.retain(|p| !is_same(p.at, new.at));
    if list.len() >= MOST_PORTALS {
        list.remove(0);
    }
    list.push(Portal { to, ..new });
}

/// We went in at `from` and came out at `to`. The way back mostly leads to where we came from, so that's what we go by until
/// we've been that way.
fn note_trip(list: &mut Vec<Portal>, from: Spot, to: Spot) {
    note(list, Portal { at: from, to: Some(to) });
    let back = list.iter().find(|p| is_same(p.at, to)).and_then(|p| p.to).unwrap_or(from);
    note(list, Portal { at: to, to: Some(back) });
}

/// The lowest corner of the portal that a block is part of.
fn corner(mut p: Pos, is_portal: impl Fn(Pos) -> bool) -> Pos {
    for (dx, dy, dz) in [(0, -1, 0), (-1, 0, 0), (0, 0, -1)] {
        while is_portal(pos(p.x + dx, p.y + dy, p.z + dz)) {
            p = pos(p.x + dx, p.y + dy, p.z + dz);
        }
    }
    p
}

/// The frame: 4 wide and 5 high, its lowest row in the ground, so that one walks straight in. Nothing in the corners.
fn frame(along_x: bool) -> Blueprint {
    let state = |name: &str| data().block(name).expect("the game has it").state;
    let (obsidian, air) = (state("obsidian"), state("air"));
    let mut plan = Blueprint::new(if along_x { pos(4, 5, 1) } else { pos(1, 5, 4) });
    for (i, y) in (0..4).flat_map(|i| (0..5).map(move |y| (i, y))) {
        let (is_side, is_end) = (i == 0 || i == 3, y == 0 || y == 4);
        if !(is_side && is_end) {
            plan.set(if along_x { pos(i, y, 0) } else { pos(0, y, i) }, if is_side || is_end { obsidian } else { air });
        }
    }
    plan
}

/// The block at the bottom of a frame to light it on.
fn hearth(origin: Pos, along_x: bool) -> Pos {
    if along_x { pos(origin.x + 1, origin.y, origin.z) } else { pos(origin.x, origin.y, origin.z + 1) }
}

/// Whether lava or fire is right beside a feet block, or a step away from it.
fn is_by_fire(world: &World, p: Pos) -> bool {
    (-1..=1).any(|x| (-1..=1).any(|z| (-1..=1).any(|y| world.kind(p.x + x, p.y + y, p.z + z).is_none_or(|k| k.danger))))
}

/// What a `portal` order asks for.
#[derive(Debug, PartialEq)]
enum Ask<'a> {
    List,
    /// Through the nearest one, wherever it goes.
    Go,
    /// Build one, here or near a place.
    Build(Option<[&'a str; 3]>),
}

fn read<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    match args {
        [] => Some(Ask::Build(None)),
        ["list"] => Some(Ask::List),
        ["go"] => Some(Ask::Go),
        ["at", x, y, z] => Some(Ask::Build(Some([x, y, z]))),
        _ => None,
    }
}

pub(super) fn is_order(args: &[&str]) -> bool {
    read(args).is_some()
}

fn name_of(dimension: i32) -> &'static str {
    match dimension {
        OVERWORLD => "the Overworld",
        NETHER => "the Nether",
        _ => "the End",
    }
}

/// Where a new portal goes, and which way it stands, once that's chosen: a job begun again stays there.
type Chosen = Rc<Cell<Option<(Pos, bool)>>>;

impl Bot {
    pub fn is_in_nether(&self) -> bool {
        self.world.borrow().dimension == NETHER
    }

    /// Whether home is on the other side of a portal. Nobody says in which dimension a home chest is, but we know it for the
    /// chests that we've looked into.
    pub(super) fn is_home_elsewhere(&self) -> bool {
        let Some(home) = self.home() else { return false };
        let there = self.chests_at_home().iter().find(|c| c.covers(home)).map_or(OVERWORLD, |c| c.dimension);
        there != self.world.borrow().dimension
    }

    // ---- Orders ----

    pub(super) fn order_portal(self: &Rc<Self>, args: &[&str], sender: &str) {
        match read(args) {
            Some(Ask::List) => self.say(self.portals_text()),
            Some(Ask::Go) => self.order_cross(if self.is_in_nether() { OVERWORLD } else { NETHER }),
            Some(Ask::Build(at)) => self.order_portal_built(at, sender),
            None => self.usage("portal [at x y z], portal go or portal list"),
        }
    }

    /// Goes to the Nether, or back.
    pub(super) fn order_cross(self: &Rc<Self>, to: i32) {
        let here = self.world.borrow().dimension;
        if here == to {
            return self.say(format!("I'm in {} already.", name_of(to)));
        }
        if here != OVERWORLD && here != NETHER {
            return self.refuse("I don't know the way out of the End.");
        }
        if self.portals_here().is_empty() {
            return self.refuse("I don't know a portal here. Take me to one, or say \"build a portal\".");
        }
        self.stand_down("starting a job");
        self.say(format!("Going to {}.", name_of(to)));
        let tries = Rc::new(Cell::new(0));
        self.start_job(format!("going to {}", name_of(to)), true, move |bot| {
            let tries = tries.clone();
            async move { bot.cross(to, &tries).await }
        });
    }

    fn order_portal_built(self: &Rc<Self>, at: Option<[&str; 3]>, sender: &str) {
        let me = self.position.get();
        let asker = self.find_player(sender).filter(|p| !p.gone && !self.life.quiet.get());
        let (anchor, yaw) = match at {
            Some([x, y, z]) => {
                let (Some(x), Some(y), Some(z)) = (coordinate(x, me.x), coordinate(y, self.feet().y.into()), coordinate(z, me.z)) else {
                    return self.refuse(NO_NUMBERS);
                };
                (vec3(x, y + EYE, z), None)
            }
            None => asker.map_or((me, Some(self.look.get().yaw)), |p| (p.pos, p.yaw)),
        };
        if self.world.borrow().dimension > NETHER {
            return self.refuse("A portal doesn't work in the End.");
        }
        // Better to say so now than after a long search.
        let needs = [("obsidian", OBSIDIAN)].into_iter().chain((!self.has_lighter()).then_some((LIGHTERS[0], 1)));
        for (token, count) in needs {
            let missing = count - self.count(token) - if self.is_home_elsewhere() { 0 } else { self.in_stock(token) };
            if missing <= 0 {
                continue;
            }
            if self.is_in_nether() {
                return self.refuse("A portal takes 10 obsidian, and flint and steel to light it. I can't make those in the Nether, so give them to me first.");
            }
            if let Err(why) = self.explain(token, missing) {
                return self.refuse(why);
            }
        }
        self.stand_down("starting a job");
        self.say(format!("Building a portal. I have {} of the {OBSIDIAN} obsidian it takes.", self.count("obsidian").min(OBSIDIAN)));
        let chosen = Chosen::default();
        self.start_job("building a portal", true, move |bot| {
            let chosen = chosen.clone();
            async move { bot.build_portal(anchor, yaw, &chosen).await }
        });
    }

    fn portals_text(&self) -> String {
        const MOST: usize = 6;
        let known = match self.known_portals() {
            Ok(known) => known,
            Err(why) => return why,
        };
        let said = |s: Spot| format!("{}, {}, {} in {}", s.x, s.y, s.z, name_of(s.dimension));
        // Both ends of a trip come to one line.
        let mut lines: Vec<String> = Vec::new();
        for (i, p) in known.iter().enumerate() {
            let is_told = known[..i].iter().any(|q| q.to.is_some_and(|t| is_same(t, p.at)) && p.to.is_some_and(|t| is_same(t, q.at)));
            if !is_told {
                lines.push(p.to.map_or_else(|| said(p.at), |to| format!("{}, which comes out at {}", said(p.at), said(to))));
            }
        }
        if lines.is_empty() {
            return "I don't know any portals yet.".into();
        }
        let more = if lines.len() > MOST { format!("; and {} more", lines.len() - MOST) } else { String::new() };
        format!("Portals I know: {}{more}.", lines[..lines.len().min(MOST)].join("; "))
    }

    // ---- What we know ----

    fn known_portals(&self) -> Result<Vec<Portal>, String> {
        let settings = &self.life.settings;
        Ok(read_all(&settings.portals_file())?.remove(&settings.server()).unwrap_or_default())
    }

    fn change_portals(&self, how: impl FnOnce(&mut Vec<Portal>)) {
        let settings = &self.life.settings;
        if let Err(why) = change(&settings.portals_file(), &settings.server(), how) {
            self.log(why);
        }
    }

    fn spot(&self, p: Pos) -> Spot {
        Spot { x: p.x, y: p.y, z: p.z, dimension: self.world.borrow().dimension }
    }

    fn is_portal(&self, p: Pos) -> bool {
        self.block_name(p) == "portal"
    }

    pub(super) fn is_in_portal(&self) -> bool {
        self.is_portal(feet_of(self.position.get()))
    }

    /// The lowest corner of the nearest portal in sight of a place.
    fn portal_near(&self, from: Vec3, range: f64) -> Option<Pos> {
        let found = self.world.borrow().find(|k| k.name == "portal", from, 1);
        found.first().filter(|f| f.1 <= range).map(|f| corner(f.0, |p| self.is_portal(p)))
    }

    /// The portals to go to from here, the nearest first: those we remember, and the one we see.
    fn portals_here(&self) -> Vec<Pos> {
        let (here, me) = (self.world.borrow().dimension, self.feet());
        let known = self.known_portals().unwrap_or_else(|why| {
            self.log(why);
            Vec::new()
        });
        let mut all: Vec<Pos> = known.iter().filter(|p| p.at.dimension == here).map(|p| place(p.at)).collect();
        if let Some(seen) = self.portal_near(self.position.get(), IN_SIGHT)
            && !all.iter().any(|&p| is_same(self.spot(p), self.spot(seen)))
        {
            all.push(seen);
        }
        all.sort_by(|&a, &b| apart(a, me).total_cmp(&apart(b, me)));
        all
    }

    // ---- Going through ----

    async fn cross(self: &Rc<Self>, to: i32, tries: &Cell<u32>) -> Outcome {
        tries.set(tries.get() + 1);
        // Whoever dies in the Nether wakes up at home.
        if self.world.borrow().dimension == to {
            self.say(format!("I died on the way, so I'm back in {}.", name_of(to)));
            return Ok(());
        }
        if tries.get() > MOST_TRIES {
            return GiveUp::because("I keep dying on the way");
        }
        let _passage = OnTheWay::start(self);
        for at in self.portals_here() {
            self.now(format!("Going to the portal at {}, {}, {}", at.x, at.y, at.z));
            let Some(at) = self.walk_to_portal(at).await else { continue };
            for entry in 0..ENTRIES {
                if !self.enter(at, entry > 0).await {
                    break;
                }
                self.now("Waiting in the portal");
                let _patient = self.work.watch.patiently();
                self.survival.passage.set(Passage::Waiting);
                // A rival or a blow may take us out of it.
                until(PATIENCE, || self.world.borrow().dimension == to || !self.is_in_portal()).await;
                self.survival.passage.set(Passage::Going);
                if self.world.borrow().dimension == to {
                    return self.come_out(at, to).await;
                }
            }
            self.log(format!("The portal at {}, {}, {} doesn't take me anywhere", at.x, at.y, at.z));
        }
        GiveUp::because("I couldn't get through any portal I know here. Take me to one, or say \"build a portal\"")
    }

    /// Gets near a portal. Returns where it really is, and forgets one that's gone.
    async fn walk_to_portal(self: &Rc<Self>, at: Pos) -> Option<Pos> {
        const NEAR: f64 = 12.0;
        if apart(self.feet(), at) > NEAR || (self.feet().y - at.y).abs() > 8 {
            self.travel(Goal::near(at, NEAR - 4.0, 4), 12).await;
        }
        if apart(self.feet(), at) > IN_SIGHT || !until(100, || self.kind(at).is_some()).await {
            self.log(format!("I can't get to the portal at {}, {}, {}", at.x, at.y, at.z));
            return None;
        }
        let middle = vec3(at.x.into(), at.y.into(), at.z.into());
        let found = self.portal_near(middle, SAME + 1.0);
        if found.is_none() {
            self.log(format!("The portal at {}, {}, {} is gone", at.x, at.y, at.z));
            let spot = self.spot(at);
            self.change_portals(|all| all.retain(|p| !is_same(p.at, spot)));
        }
        found
    }

    /// Steps into a portal. One that we've just come out of only takes us again once we've left it.
    async fn enter(self: &Rc<Self>, at: Pos, again: bool) -> bool {
        let is_in_it = self.is_in_portal();
        if is_in_it && !self.leave_portal().await {
            return false;
        }
        if is_in_it || again {
            self.log("Staying out of the portal for a moment, so that it takes me again");
            wait(AWAY).await;
        }
        let bot = self.clone();
        let is_in = move |f: Pos| {
            let under = pos(f.x, f.y - 1, f.z);
            bot.is_portal(f) && bot.is_solid(under) && apart(f, at) <= 24.0
        };
        self.travel(Goal::around(at, is_in), 3).await && self.is_in_portal()
    }

    /// Out of the portal and off to the side, onto firm ground away from fire. Digs or puts down blocks if there's no room.
    async fn leave_portal(self: &Rc<Self>) -> bool {
        let from = self.feet();
        let goal = |careful: bool| {
            let bot = self.clone();
            let is_out = move |f: Pos| {
                let world = bot.world.borrow();
                let is_clear = |p: Pos| world.at(p).is_some_and(|k| k.name != "portal");
                is_clear(f) && is_clear(pos(f.x, f.y + 1, f.z)) && apart(f, from) >= 1.0 && !(careful && is_by_fire(&world, f))
            };
            Goal::around(from, is_out)
        };
        self.travel(goal(true), 1).await || self.travel(goal(false), 1).await
    }

    /// On the other side: waits for the map, writes down both ends and gets out of the portal.
    async fn come_out(self: &Rc<Self>, from: Pos, to: i32) -> Outcome {
        self.mover.stop();
        self.now(format!("Looking around in {}", name_of(to)));
        self.survival.passage.set(Passage::Waiting);
        until(LOADING, || self.portal_near(self.position.get(), 16.0).is_some()).await;
        wait(20).await;
        self.survival.passage.set(Passage::Going);
        let from = Spot { x: from.x, y: from.y, z: from.z, dimension: if to == NETHER { OVERWORLD } else { NETHER } };
        let me = self.feet();
        let Some(out) = self.portal_near(self.position.get(), 16.0) else {
            self.say(format!("I'm in {} at {}, {}, {}, but I don't see the portal I came out of.", name_of(to), me.x, me.y, me.z));
            return Ok(());
        };
        let end = self.spot(out);
        self.change_portals(|all| note_trip(all, from, end));
        let is_out = !self.is_in_portal() || self.leave_portal().await;
        wait(AWAY).await;
        let more = if is_out { "" } else { " There's nowhere safe to step out, so I'm staying in it." };
        self.say(format!("I'm in {}. The portal here is at {}, {}, {}.{more}", name_of(to), out.x, out.y, out.z));
        Ok(())
    }

    // ---- Building one ----

    fn has_lighter(&self) -> bool {
        LIGHTERS.iter().any(|l| self.count(l) > 0)
    }

    async fn build_portal(self: &Rc<Self>, anchor: Vec3, yaw: Option<f64>, chosen: &Chosen) -> Outcome {
        let (origin, along_x) = match chosen.get() {
            Some(place) => place,
            None => self.choose_portal_site(anchor, yaw).await?,
        };
        chosen.set(Some((origin, along_x)));
        let bottom = hearth(origin, along_x);
        let inside = pos(bottom.x, bottom.y + 1, bottom.z);
        if !self.is_portal(inside) {
            let plan = frame(along_x);
            let is_obsidian = |c: Pos| self.block_name(pos(origin.x + c.x, origin.y + c.y, origin.z + c.z)) == "obsidian";
            let cells: Vec<Pos> = plan.cells().filter(|c| data().block_at(c.1).name == "obsidian").map(|c| c.0).collect();
            let missing = cells.iter().filter(|&&c| !is_obsidian(c)).count() as i32;
            self.supply(missing).await?;
            self.build(Arc::new(plan), RECORD.into(), origin, u8::from(!along_x), None).await?;
            if !cells.iter().all(|&c| is_obsidian(c)) {
                return GiveUp::because("the frame isn't whole, so it can't be lit");
            }
            self.light_portal(bottom, along_x).await?;
        }
        let at = corner(inside, |p| self.is_portal(p));
        let spot = self.spot(at);
        self.change_portals(|all| note(all, Portal { at: spot, to: None }));
        let there = name_of(if self.is_in_nether() { OVERWORLD } else { NETHER });
        self.say(format!("The portal is lit, at {}, {}, {}. Tell me to go to {there} and I'll use it.", at.x, at.y, at.z));
        Ok(())
    }

    /// Goes on with a frame that was begun near here, or finds room for a new one.
    async fn choose_portal_site(self: &Rc<Self>, anchor: Vec3, yaw: Option<f64>) -> Outcome<(Pos, bool)> {
        const NEAR: f64 = 32.0;
        let near = feet_of(anchor);
        if apart(self.feet(), near) > NEAR {
            self.now(format!("Going to {}, {}, {}", near.x, near.y, near.z));
            if !self.travel(Goal::near(near, 8.0, 8), 12).await && apart(self.feet(), near) > NEAR {
                return GiveUp::because(format!("I can't get to {}, {}, {}", near.x, near.y, near.z));
            }
            until(100, || self.kind(near).is_some()).await;
        }
        let begun = {
            let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
            let all = self.life.buildings.all();
            let found = buildings::find(&all, |name| name == RECORD, &server, dimension, near, None);
            found.filter(|b| !b.done && apart(b.origin(), near) <= NEAR).map(|b| (b.origin(), b.turn == 0))
        };
        if let Some(begun) = begun {
            return Ok(begun);
        }
        // Across the way of whoever asked, who then walks straight in.
        let along_x = yaw.is_none_or(|yaw| yaw.to_radians().cos().abs() >= yaw.to_radians().sin().abs());
        let found = site::choose(&self.world.borrow(), frame(along_x).size, 1, anchor, yaw, &self.kept());
        match found {
            Ok(origin) => Ok((origin, along_x)),
            Err(why) => GiveUp::because(format!("I can't build a portal here: {why}")),
        }
    }

    /// Obsidian and something to light it with: out of the chests at home as far as they have it.
    async fn supply(self: &Rc<Self>, obsidian: i32) -> Outcome {
        let wants_light = !self.has_lighter();
        let in_chests = (self.count("obsidian") < obsidian && self.in_stock("obsidian") > 0) || (wants_light && self.in_stock(LIGHTERS[0]) > 0);
        if in_chests && !self.is_home_elsewhere() {
            self.now("Getting things for the portal from the chests");
            match self.go_to_chests().await {
                Ok(()) => {
                    self.take_from_stock("obsidian", obsidian - self.count("obsidian")).await;
                    if wants_light {
                        self.take_from_stock(LIGHTERS[0], 1).await;
                    }
                }
                Err(why) => self.log(format!("Not from the chests: {why}")),
            }
        }
        let mut targets = vec![("obsidian", obsidian)];
        if !self.has_lighter() {
            targets.push((LIGHTERS[0], 1));
        }
        targets.retain(|t| self.count(t.0) < t.1);
        if targets.is_empty() {
            return Ok(());
        }
        if self.is_in_nether() {
            return GiveUp::because("I don't have enough obsidian, or nothing to light it with, and I can't make those in the Nether");
        }
        self.obtain_all(targets).await
    }

    /// Lights a frame from in front of it: whoever stands in it gets burnt.
    async fn light_portal(self: &Rc<Self>, bottom: Pos, along_x: bool) -> Outcome {
        self.now("Lighting the portal");
        let inside = pos(bottom.x, bottom.y + 1, bottom.z);
        let top = vec3(f64::from(bottom.x) + 0.5, f64::from(bottom.y) + 1.0, f64::from(bottom.z) + 0.5);
        for _ in 0..4 {
            let bot = self.clone();
            let is_before = move |f: Pos| {
                let (off, side) = if along_x { (f.z - bottom.z, f.x - bottom.x) } else { (f.x - bottom.x, f.z - bottom.z) };
                let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
                let is_close = (1..=2).contains(&off.abs()) && (0..=1).contains(&side) && distance(eyes, top) <= REACH - 0.4;
                is_close && bot.world.borrow().sees(eyes, bottom, top)
            };
            if !self.travel(Goal::around(inside, is_before), 2).await {
                continue;
            }
            let Some(slot) = LIGHTERS.iter().find_map(|l| self.bag.has(l)) else { return GiveUp::because("I have nothing to light the portal with") };
            if !self.hold(slot, PLACE_SLOT).await {
                continue;
            }
            turn(Step::look(self.face(top))).await;
            self.click(bottom, 1);
            if until(30, || self.is_portal(inside)).await {
                self.refresh_bag();
                return Ok(());
            }
        }
        GiveUp::because("the frame is there, but it won't light. Light it by hand, or ask me again")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn spot(x: i32, z: i32, dimension: i32) -> Spot {
        Spot { x, y: 64, z, dimension }
    }

    #[test]
    fn a_trip_is_remembered_both_ways() {
        let (home, there, other) = (spot(80, 0, 0), spot(10, 0, 1), spot(200, 0, 0));
        let mut list = Vec::new();
        note_trip(&mut list, home, there);
        assert_eq!(list, [Portal { at: home, to: Some(there) }, Portal { at: there, to: Some(home) }]);
        // Coming back it led somewhere else, and going again from home doesn't undo that.
        note_trip(&mut list, there, other);
        note_trip(&mut list, home, there);
        assert_eq!(list.len(), 3);
        assert_eq!(list.iter().find(|p| p.at == there).unwrap().to, Some(other));
        // One that's only seen again, a block off, keeps what we know.
        note(&mut list, Portal { at: spot(81, 0, 0), to: None });
        assert_eq!((list.len(), list.last().unwrap().to), (3, Some(there)));
    }

    #[test]
    fn a_portal_goes_by_its_lowest_corner() {
        let is_portal = |p: Pos| p.x == 5 && (3..5).contains(&p.z) && (60..63).contains(&p.y);
        assert_eq!(corner(pos(5, 62, 4), is_portal), pos(5, 60, 3));
        assert_eq!(corner(pos(5, 60, 3), is_portal), pos(5, 60, 3));
    }

    #[test]
    fn the_frame_takes_ten_obsidian_and_has_room_inside() {
        for along_x in [true, false] {
            let plan = frame(along_x);
            let count = |name: &str| plan.cells().filter(|c| data().block_at(c.1).name == name).count();
            assert_eq!((count("obsidian") as i32, count("air")), (OBSIDIAN, 6));
            let at = hearth(Pos::default(), along_x);
            assert_eq!(plan.at(at).map(|s| data().block_at(s).name.as_str()), Some("obsidian"));
        }
    }

    #[test]
    fn reads_what_a_portal_order_asks_for() {
        assert_eq!(read(&[]), Some(Ask::Build(None)));
        assert_eq!(read(&["at", "1", "64", "~"]), Some(Ask::Build(Some(["1", "64", "~"]))));
        assert_eq!((read(&["go"]), read(&["list"]), read(&["away"])), (Some(Ask::Go), Some(Ask::List), None));
    }

    #[test]
    fn portals_are_kept_for_each_server() {
        let folder = std::env::temp_dir().join(format!("portals-{}", std::process::id()));
        let file = folder.join("portals.json");
        change(&file, "a.test:1", |all| note_trip(all, spot(0, 0, 0), spot(0, 0, 1))).unwrap();
        change(&file, "b.test:1", |all| note(all, Portal { at: spot(9, 9, 0), to: None })).unwrap();
        let all = read_all(&file).unwrap();
        assert_eq!((all["a.test:1"].len(), all["b.test:1"].len()), (2, 1));
        fs::write(&file, "nonsense").unwrap();
        assert!(change(&file, "a.test:1", Vec::clear).is_err(), "it's left as it is");
        assert_eq!(fs::read_to_string(&file).unwrap(), "nonsense");
        fs::remove_dir_all(folder).unwrap();
    }
}
