//! Bots of one program that build the same thing share the ground: each goes where the most work is left for every
//! builder there, and those on one piece of ground take a strip of it each.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};

use super::parts::Part;
use super::supply::{self, Job};
use crate::game::cuboid::Cuboid;
use crate::proto::Pos;

/// What's being built, and how far it is.
struct Site {
    what: String,
    /// In the order they began, with the piece each is on.
    builders: Vec<(String, Option<usize>)>,
    pieces: Vec<Piece>,
    /// How deep the digging is on each piece of ground that somebody has looked at and that has any left.
    digs: Vec<Dig>,
    /// Ground where the digging is done, and only building is left.
    dug: Vec<usize>,
    /// What one of us went to look for and couldn't get, and until when nobody else goes for it.
    missing: Vec<(&'static str, Instant)>,
    /// Who is out for which material, and until when that counts.
    errands: Vec<(String, &'static str, Instant)>,
    /// Pieces we didn't get on with, and until when what's above them comes first.
    waits: Vec<(usize, Instant)>,
    /// Whether each band has to wait for the one below.
    in_turn: bool,
    /// Whether what nobody managed has had its last try.
    was_retried: bool,
    /// The layers we've come to with building, counted in bands from the bottom, and when we last got further with them.
    band: usize,
    further: Instant,
    told: Option<(usize, Instant)>,
    /// The ground each of us was on last.
    last: Vec<(String, usize)>,
    /// Where each of us was in the plan when it last looked for one.
    stood: Vec<(String, Pos)>,
    /// How much was left of them then.
    was_left: usize,
    /// When somebody first looked at how much is left of a piece.
    first_seen: Option<Instant>,
    /// Ground where something of somebody's stands.
    taken: Vec<usize>,
    /// Who does something else for the others just now, and until when nobody needs to look into a job.
    helpers: Vec<(String, Job)>,
    /// How many chests and good pickaxes each of us carries.
    bags: Vec<(String, [i32; 2])>,
    rests: Vec<(Job, Instant)>,
}

struct Piece {
    tile: usize,
    /// How many pieces there are under it.
    band: usize,
    /// The ground it's on.
    ground: Cuboid,
    /// Blocks still to dig or put down, as far as we know.
    left: usize,
    /// Whether anybody has looked, or it's only what the plan says.
    is_seen: bool,
    /// Somebody is about to.
    is_looked_at: bool,
    /// What the others climbed on, once it's to go.
    loose: usize,
    /// Whether all of it was up at some time.
    was_built: bool,
    /// The least there ever was left, and when it last became less.
    fewest: Option<usize>,
    further: Option<Instant>,
    done: bool,
}

/// The digging on one piece of ground.
struct Dig {
    tile: usize,
    /// The highest layer with more than a few blocks that can be got at, and how many are left there.
    top: Option<(i32, usize)>,
    /// The deepest layer with anything to dig.
    lowest: i32,
    /// When it last got further, and how often somebody has looked since.
    since: Instant,
    looks: u32,
}

/// A layer that got no further in this time, though it was looked at so often, doesn't hold up the others any more: what's
/// left of it may lie behind water or lava.
const HELD_UP: Duration = Duration::from_secs(45);
const LOOKS: u32 = 8;
/// Ground this many layers deeper than what's beside it no longer waits: somebody dug a pit there before, and it would
/// take hours to come level with it.
const FAR_BELOW: i32 = 5;
/// Ground may be so many layers deeper than what's beside it. With none at all, most of a crowd stood on the one piece that
/// was last with its layer.
const STAIR: i32 = 1;
/// The same once the higher ground has all the hands it can use, or little of its layer is left. Over a cave that's hard to
/// get at.
const STAIRS: i32 = 3;
/// That's less than one part in so many of a layer.
const LITTLE: usize = 4;
/// With fewer blocks of a layer than this for each, they're enough.
const FOR_EACH: usize = 100;
/// Counts for the ground that nobody has looked at yet. Its layers aren't known, only how much there is in all of them.
const UNSEEN: usize = 6000;
/// Digging with this many blocks for each of us comes before all building.
const ENOUGH: f64 = 20.0;
/// So long nobody looks again for what one of us couldn't find.
const NOT_FOUND: Duration = Duration::from_secs(1200);
/// Somebody still gets on with a piece if it's no longer ago than this that there was less left of it than ever.
const MOVING: Duration = Duration::from_secs(120);
/// So long we leave a piece that we don't get on with, while there's something to build above it.
const NEXT_TRY: Duration = Duration::from_secs(900);
/// The same where somebody else may well get on with it.
const TRY_SOON: Duration = Duration::from_secs(120);
/// More blocks than this are much for a piece. When no more than that are left of a whole band, so long is enough for them.
const MUCH_LEFT: usize = 40;
const LAST_FEW: Duration = Duration::from_secs(45);
/// When nothing of a band gets done in so long, what's left of it is left for later in the same way.
const NO_FURTHER: Duration = Duration::from_secs(300);
/// So often one of us writes down how far we are.
const TOLD_EVERY: Duration = Duration::from_secs(60);
/// Ground that nobody has seen so long after the first of it counts as finished until somebody does.
const UNSEEN_FOR: Duration = Duration::from_secs(120);
/// There's room for one more builder on a piece for every so many blocks left.
const ROOM_FOR_ONE: usize = 4;
/// With fewer blocks than this left in a band for each builder, there's too little to keep all of them busy.
const BUSY: usize = 8;
/// One in so many of us at most sees to what's left below the band we're at.
const FEW: usize = 4;
/// Ground with so many times less to do than the best will do, if it's closer.
const NEARLY: f64 = 2.0;
/// Where all bands are open: so many blocks are worth a walk of any length, and so many seconds go into one block, into
/// finding our feet on other ground, and into each block of the way there.
const A_LOAD: f64 = 40.0;
const A_BLOCK: f64 = 2.0;
const SET_OUT: f64 = 10.0;
const A_STEP: f64 = 0.35;
/// What a piece is worth there, against the same one a band lower.
const LOWER_FIRST: f64 = 0.97;
/// So many of us go for one material at a time, and for so long that counts.
const MOST_AFTER_ONE: usize = 3;
const ON_ERRAND: Duration = Duration::from_secs(900);

impl Dig {
    fn is_held_up(&self, now: Instant) -> bool {
        self.looks >= LOOKS && now.saturating_duration_since(self.since) >= HELD_UP
    }
}

const MOST_PROPS: usize = 12_000;
/// For so long whoever put it there may still be standing on it, or on the way over it.
const IN_USE: Duration = Duration::from_secs(60);
/// Another ladder this close would lead up the same wall.
const SAME_CLIMB: i32 = 12;
const PUT_UP_IN: Duration = Duration::from_secs(10);
const UNUSED: Duration = Duration::from_secs(600);
/// Whoever hasn't asked for so long is no longer there.
const GONE: Duration = Duration::from_secs(3);
const MOST_DUG: usize = 2000;
const TRIED: Duration = Duration::from_secs(300);
/// After so many different ones, or so many tries of the same, nobody tries before all the rest is done.
const TRIED_BY: usize = 2;
const TRIES: usize = 3;
/// A failure this old doesn't count any more: much has been built around it since.
const LONG_AGO: Duration = Duration::from_secs(1800);

fn is_put_off(tried: &[String]) -> bool {
    tried.len() >= TRIES || tried.iter().collect::<std::collections::BTreeSet<_>>().len() >= TRIED_BY
}

/// Bots keep their worlds alive while connected or reconnecting. A server no longer in use can be forgotten.
#[derive(Default)]
pub(in crate::bot) struct BuildingWorlds(std::cell::RefCell<FxHashMap<i32, Arc<BuildingWorld>>>);

impl BuildingWorlds {
    fn get(&self, server: impl FnOnce() -> String, dimension: i32) -> Arc<BuildingWorld> {
        self.0.borrow_mut().entry(dimension).or_insert_with(|| {
            type Worlds = FxHashMap<(String, i32), Weak<BuildingWorld>>;
            static WORLDS: Mutex<Worlds> = Mutex::new(FxHashMap::with_hasher(rustc_hash::FxBuildHasher));
            let mut worlds = WORLDS.lock().unwrap_or_else(|e| e.into_inner());
            worlds.retain(|_, w| w.strong_count() > 0);
            let entry = worlds.entry((server(), dimension)).or_default();
            entry.upgrade().unwrap_or_else(|| {
                let world = Arc::new(BuildingWorld::default());
                *entry = Arc::downgrade(&world);
                world
            })
        }).clone()
    }
}

impl crate::bot::Bot {
    pub(in crate::bot) fn building_world(&self) -> Arc<BuildingWorld> {
        self.life.building_worlds.get(|| self.life.settings.server(), self.world.borrow().dimension)
    }
}

type Column = (i32, i32);

/// The same coordinates on another server or in another dimension belong to a different building crew.
#[derive(Default)]
pub(in crate::bot) struct BuildingWorld {
    /// The blocks that any of us put down, and when. To the others they're in the way of the plan like the rock is, but they
    /// aren't a reason to climb back up.
    props: Mutex<FxHashMap<Pos, (&'static str, Instant)>>,
    /// How many there have been in all, those that are gone again too.
    put_up: AtomicUsize,
    /// Where ladders are going up, who's at it, and since when.
    ladders: Mutex<Vec<(Pos, String, Instant)>>,
    /// When any of us last went up or down a ladder, by the column it's in.
    climbed: Mutex<Vec<(Column, Instant)>>,
    /// Who's going up where on blocks they put under their feet, or waits to, by column. The first of a column goes first.
    shafts: Mutex<Vec<(Column, String, Instant)>>,
    /// The last blocks that any of us dug, who it was, and when. For telling why somebody fell.
    dug: Mutex<VecDeque<(Pos, String, Instant)>>,
    /// Blocks in the way that one of us couldn't get at, and when.
    missed: Mutex<Vec<(Pos, Instant)>>,
    /// Blocks that some of us couldn't put down or dig: who tried, and when the last of them did.
    failed: Mutex<Vec<(Pos, Vec<String>, Instant)>>,
    /// Blocks of a building that one of us broke to get out of it, and that have to be put back.
    broken: Mutex<Vec<Pos>>,
    at_work: Mutex<Vec<Site>>,
}

impl BuildingWorld {
    pub fn note_prop(&self, p: Pos, name: &'static str) {
        self.put_up.fetch_add(1, Ordering::Relaxed);
        let mut props = self.props.lock().unwrap_or_else(|e| e.into_inner());
        if props.len() >= MOST_PROPS && !props.contains_key(&p)
            && let Some(&oldest) = props.iter().min_by_key(|(_, (_, since))| *since).map(|(q, _)| q)
        {
            props.remove(&oldest);
        }
        props.insert(p, (name, Instant::now()));
    }

    pub fn note_climb(&self, p: Pos) {
        let mut climbed = self.climbed.lock().unwrap_or_else(|e| e.into_inner());
        climbed.retain(|c| c.0 != (p.x, p.z));
        climbed.push(((p.x, p.z), Instant::now()));
    }

    /// Whether nobody has used a ladder for long. One that we know nothing of counts as used just now.
    pub fn is_unused(&self, x: i32, z: i32) -> bool {
        let mut climbed = self.climbed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = climbed.iter().find(|c| c.0 == (x, z)) {
            return c.1.elapsed() >= UNUSED;
        }
        climbed.push(((x, z), Instant::now()));
        false
    }

    /// Begins a ladder, unless somebody else is putting one up close by.
    pub fn begin_ladder(&self, at: Pos, name: &str) -> bool {
        let mut ladders = self.ladders.lock().unwrap_or_else(|e| e.into_inner());
        ladders.retain(|l| l.2.elapsed() < PUT_UP_IN && l.1 != name);
        let is_free = !ladders.iter().any(|l| (l.0.x - at.x).abs() + (l.0.z - at.z).abs() <= SAME_CLIMB && (l.0.y - at.y).abs() <= SAME_CLIMB);
        if is_free {
            ladders.push((at, name.into(), Instant::now()));
        }
        is_free
    }

    /// Whether we're the one who's at it.
    pub fn has_ladder_begun(&self, name: &str) -> bool {
        self.ladders.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|l| l.1 == name)
    }

    /// We're off it.
    pub fn end_ladder(&self, name: &str) {
        self.ladders.lock().unwrap_or_else(|e| e.into_inner()).retain(|l| l.1 != name);
    }

    /// Whether it's our turn to go up in a column. If not, we're in the queue from now on, for as long as we keep asking.
    pub fn is_our_turn(&self, x: i32, z: i32, name: &str) -> bool {
        let mut shafts = self.shafts.lock().unwrap_or_else(|e| e.into_inner());
        shafts.retain(|s| s.2.elapsed() < GONE && (s.1 != name || s.0 == (x, z)));
        match shafts.iter_mut().find(|s| s.1 == name) {
            Some(s) => s.2 = Instant::now(),
            None => shafts.push(((x, z), name.into(), Instant::now())),
        }
        shafts.iter().find(|s| s.0 == (x, z)).is_some_and(|s| s.1 == name)
    }

    /// We're up, or going elsewhere.
    pub fn end_turn(&self, name: &str) {
        self.shafts.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.1 != name);
    }

    pub fn note_dug(&self, p: Pos, name: &str) {
        // Else the list fills up with what's long gone, and forgets what still stands.
        self.props.lock().unwrap_or_else(|e| e.into_inner()).remove(&p);
        let mut dug = self.dug.lock().unwrap_or_else(|e| e.into_inner());
        if dug.len() >= MOST_DUG {
            dug.pop_front();
        }
        dug.push_back((p, name.into(), Instant::now()));
    }

    pub fn note_missed(&self, p: Pos) {
        self.missed.lock().unwrap_or_else(|e| e.into_inner()).push((p, Instant::now()));
    }

    /// Those that aren't worth another try yet.
    pub fn missed(&self) -> FxHashSet<Pos> {
        let mut missed = self.missed.lock().unwrap_or_else(|e| e.into_inner());
        missed.retain(|m| m.1.elapsed() < TRIED);
        missed.iter().map(|m| m.0).collect()
    }

    /// One of us couldn't put down or dig a block. Returns whether that was the last try for now.
    pub fn note_failed(&self, p: Pos, name: &str) -> bool {
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let i = failed.iter().position(|f| f.0 == p).unwrap_or_else(|| {
            failed.push((p, Vec::new(), Instant::now()));
            failed.len() - 1
        });
        let was_put_off = is_put_off(&failed[i].1);
        failed[i].1.push(name.into());
        failed[i].2 = Instant::now();
        !was_put_off && is_put_off(&failed[i].1)
    }

    /// The blocks that wait until all the rest is done.
    pub fn put_off(&self) -> FxHashSet<Pos> {
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        failed.retain(|f| f.2.elapsed() < LONG_AGO);
        failed.iter().filter(|f| is_put_off(&f.1)).map(|f| f.0).collect()
    }

    pub fn note_broken(&self, p: Pos) {
        self.broken.lock().unwrap_or_else(|e| e.into_inner()).push(p);
    }

    /// Those in some space. From now on it's up to the caller to have them put back.
    pub fn take_broken(&self, area: Cuboid) -> Vec<Pos> {
        self.broken.lock().unwrap_or_else(|e| e.into_inner()).extract_if(.., |p| area.contains(*p)).collect()
    }

    /// Who dug a block last, and how long ago.
    pub fn who_dug(&self, p: Pos) -> Option<(String, Duration)> {
        let dug = self.dug.lock().unwrap_or_else(|e| e.into_inner());
        dug.iter().rev().find(|d| d.0 == p).map(|d| (d.1.clone(), d.2.elapsed()))
    }

    /// Our blocks, and whether each may go again.
    pub fn props(&self) -> FxHashMap<Pos, bool> {
        let now = Instant::now();
        let props = self.props.lock().unwrap_or_else(|e| e.into_inner());
        props.iter().map(|(&p, &(_, since))| (p, now.saturating_duration_since(since) >= IN_USE)).collect()
    }

    pub fn is_prop_at(&self, p: Pos) -> bool {
        self.prop_name(p).is_some()
    }

    pub fn prop_name(&self, p: Pos) -> Option<&'static str> {
        self.props.lock().unwrap_or_else(|e| e.into_inner()).get(&p).map(|q| q.0)
    }

    fn at_work(&self) -> std::sync::MutexGuard<'_, Vec<Site>> {
        self.at_work.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether somebody is building this just now.
    pub fn is_begun(&self, what: &str) -> bool {
        self.at_work().iter().any(|s| s.what == what)
    }

    /// Whether one of us is at a big site where there's still something to put down or to dig.
    pub fn is_building(&self, name: &str) -> bool {
        self.at_work().iter().any(|s| s.builders.iter().any(|b| b.0 == name) && s.is_building(None))
    }

    /// Whether one of us had better go on to higher layers, wherever it's building.
    pub fn is_spare(&self, name: &str) -> bool {
        self.at_work().iter().any(|s| s.is_spare(name))
    }
}

/// Counts as at work on something until dropped.
pub struct Share {
    world: Arc<BuildingWorld>,
    what: String,
    name: String,
}

impl BuildingWorld {
    /// `left`: how much work there is in each piece, for whoever is the first here.
    /// `in_turn`: whether each band has to wait for the one below.
    pub fn join(self: &Arc<Self>, what: String, name: &str, pieces: &[Part], left: &[usize], in_turn: bool) -> Share {
        let share = Share { world: self.clone(), what, name: name.into() };
        let mut all = self.at_work();
        let builder = (share.name.clone(), None);
        if let Some(site) = all.iter_mut().find(|s| s.what == share.what) {
            site.builders.push(builder);
        } else {
            let band = |i: usize| pieces[..i].iter().filter(|q| q.tile == pieces[i].tile).count();
            let piece = |(i, p): (usize, &Part)| Piece { tile: p.tile, band: band(i), ground: p.clear, left: left.get(i).copied().unwrap_or(1), is_seen: false, is_looked_at: false, loose: 0, was_built: false, fewest: None, further: None, done: false };
            let pieces = pieces.iter().enumerate().map(piece).collect();
            all.push(Site { what: share.what.clone(), builders: vec![builder], pieces, digs: Vec::new(), dug: Vec::new(), missing: Vec::new(), errands: Vec::new(), waits: Vec::new(), in_turn, was_retried: false, band: 0, further: Instant::now(), told: None, last: Vec::new(), stood: Vec::new(), first_seen: None, was_left: usize::MAX, taken: Vec::new(), helpers: Vec::new(), bags: Vec::new(), rests: Vec::new() });
        }
        share
    }
}

impl Site {
    /// How much work there is in all.
    fn left(&self) -> usize {
        self.pieces.iter().filter(|p| !p.done).map(|p| p.left).sum()
    }

    fn carried(&self, which: usize) -> i32 {
        self.bags.iter().map(|b| b.1[which]).sum()
    }

    fn is_open(&self, job: Job, now: Instant) -> bool {
        let at_it = self.helpers.iter().filter(|h| h.1 == job).count();
        at_it < supply::hands_for(job, self.builders.len(), self.left()) && !self.rests.iter().any(|r| r.0 == job && now < r.1)
    }

    fn waits(&self, piece: usize, now: Instant) -> bool {
        self.waits.iter().any(|w| w.0 == piece && now < w.1)
    }

    /// Goes on to the next band once there's nothing left in this one that we can do now. Nobody builds above it before that,
    /// but once there's too little left to keep everyone busy, those there's no room for begin on the next one.
    fn go_up(&mut self, now: Instant) {
        let last = self.last_band();
        if !self.in_turn {
            self.band = last;
            return;
        }
        let busy = self.builders.len() * BUSY;
        // More may turn up below than we thought there was, once somebody has looked. Then that comes first after all.
        let is_new = |i: usize| self.pieces[i].is_seen && self.waits.iter().all(|w| w.0 != i);
        let left_in = |band: usize| -> usize { self.open_in(band, now).filter(|&i| is_new(i)).map(|i| self.pieces[i].left).sum() };
        if let Some(below) = (0..self.band).find(|&band| left_in(band) >= 2 * busy) {
            (self.band, self.further, self.was_left) = (below, now, usize::MAX);
        }
        while self.band < last {
            // Nobody may ever get to see some ground. That doesn't hold up everybody else for long.
            let is_waited_for = self.first_seen.is_none_or(|t| now.saturating_duration_since(t) < UNSEEN_FOR);
            let here = || self.open_in(self.band, now).map(|i| &self.pieces[i]).filter(|p| p.is_seen || is_waited_for);
            let left: usize = here().map(|p| p.left).sum();
            let to_dig: usize = self.digs.iter().filter_map(|d| d.top).map(|t| t.1).sum();
            // Much to dig may not be in view from where we are.
            let left = if to_dig >= busy { left.max(to_dig) } else { left };
            if left > 0 {
                let is_moving = here().filter_map(|p| p.further).any(|t| t > self.further);
                if left < self.was_left || is_moving {
                    (self.further, self.was_left) = (now, left);
                }
                // With all of us after the last few, whoever could put them there has had the time.
                let (patience, a_while) = if left <= MUCH_LEFT { (LAST_FEW, TRY_SOON) } else { (NO_FURTHER, NEXT_TRY) };
                if now.saturating_duration_since(self.further) < patience {
                    return;
                }
                let open: Vec<usize> = self.open_in(self.band, now).collect();
                self.waits.extend(open.into_iter().map(|i| (i, now + a_while)));
            }
            self.open_next(now);
        }
    }

    fn last_band(&self) -> usize {
        self.pieces.iter().map(|p| p.band).max().unwrap_or(0)
    }

    /// The pieces of a band that there's something to do in now.
    fn open_in(&self, band: usize, now: Instant) -> impl Iterator<Item = usize> {
        (0..self.pieces.len()).filter(move |&i| self.pieces[i].band == band && !self.pieces[i].done && !self.waits(i, now))
    }

    fn open_next(&mut self, now: Instant) {
        self.band += 1;
        // How deep we dig is counted anew there. What's still to dig below is too little to make pits.
        self.digs.clear();
        (self.further, self.was_left) = (now, usize::MAX);
    }

    /// Whether two pieces of ground lie side by side, or are the same one.
    fn is_beside(&self, tile: usize, other: usize) -> bool {
        let ground = |tile: usize| self.pieces.iter().find(|p| p.tile == tile).map(|p| p.ground);
        let meets = |(a, b): (Cuboid, Cuboid)| {
            a.min.x <= b.max.x + 1 && b.min.x <= a.max.x + 1 && a.min.z <= b.max.z + 1 && b.min.z <= a.max.z + 1
        };
        ground(tile).zip(ground(other)).is_some_and(meets)
    }

    /// Whether the others will do for what's left of the piece one of us is on, now that higher layers are open.
    fn is_building(&self, apart_from: Option<usize>) -> bool {
        let now = Instant::now();
        let is_open = |i: usize| Some(i) != apart_from && !self.pieces[i].done && !self.waits(i, now);
        // A few that nobody gets at don't keep us from the rest.
        self.pieces.len() > 1 && (0..self.pieces.len()).filter(|&i| is_open(i)).map(|i| self.pieces[i].left).sum::<usize>() > MUCH_LEFT
    }

    /// Whether a piece is one of those that most of us are done with.
    fn is_below(&self, piece: usize) -> bool {
        self.in_turn && self.pieces[piece].band < self.band
    }

    fn is_spare(&self, name: &str) -> bool {
        let on = |b: &(String, Option<usize>)| b.1.filter(|&i| self.is_below(i));
        let Some(ours) = self.builders.iter().find(|b| b.0 == name).and_then(on) else { return false };
        let before = || self.builders.iter().take_while(|b| b.0 != name).filter_map(on);
        before().filter(|&i| i == ours).count() > self.pieces[ours].left / BUSY || before().count() * FEW >= self.builders.len()
    }

    /// How far apart two pieces of ground are, on the level.
    fn between(&self, tile: usize, other: usize) -> i32 {
        let middle = |tile: usize| self.pieces.iter().find(|p| p.tile == tile).map_or((0, 0), |p| (p.ground.min.x + p.ground.max.x, p.ground.min.z + p.ground.max.z));
        let ((x, z), (to_x, to_z)) = (middle(tile), middle(other));
        ((x - to_x).pow(2) + (z - to_z).pow(2)).isqrt()
    }

    /// How many blocks there are in a whole layer of some ground.
    fn whole_layer(&self, tile: usize) -> usize {
        self.pieces.iter().find(|p| p.tile == tile).map_or(0, |p| {
            let (min, max) = (p.ground.min, p.ground.max);
            ((max.x - min.x + 1) * (max.z - min.z + 1) * super::LAYER) as usize
        })
    }

    /// The layer to dig at on some ground: the highest that's open there, but not much below what's right beside it. So a pit
    /// goes down all together, or it'd be full of shafts that nobody gets out of. None: everything may go.
    fn floor(&self, tile: usize, now: Instant) -> Option<i32> {
        // On its own a bot would only be walking to and fro.
        if self.builders.len() < 2 {
            return None;
        }
        let ours = self.digs.iter().find(|d| d.tile == tile).and_then(|d| d.top).map(|t| t.0);
        let is_near = |top: &i32| ours.is_none_or(|ours| top - ours < FAR_BELOW);
        let going = |d: &&Dig| !d.is_held_up(now);
        let here = self.digs.iter().filter(going).find(|d| d.tile == tile).and_then(|d| d.top).map(|t| t.0);
        let beside = self.digs.iter().filter(going).filter(|d| d.tile != tile && self.is_beside(tile, d.tile));
        let holds = |(tile, (top, left)): (usize, (i32, usize))| {
            let hands = self.builders.iter().filter(|b| b.1.is_some_and(|i| self.pieces[i].tile == tile)).count();
            top - if left < hands * FOR_EACH || left * LITTLE < self.whole_layer(tile) { STAIRS } else { STAIR }
        };
        here.max(beside.filter_map(|d| Some((d.tile, d.top?))).filter(|d| is_near(&d.1.0)).map(holds).max())
    }

    /// Whether there's nothing to do on some ground until the others are as deep.
    fn is_ahead(&self, tile: usize, now: Instant) -> bool {
        let floor = self.floor(tile, now);
        let dig = self.digs.iter().find(|d| d.tile == tile);
        dig.zip(floor).is_some_and(|(d, floor)| d.top.map(|t| t.0) != Some(floor) && d.lowest < floor)
    }

    fn choose(&mut self, name: &str, aside: &[usize], now: Instant) -> Option<usize> {
        self.go_up(now);
        let chosen = self.pick(name, aside, now);
        if let Some(i) = chosen {
            self.last.retain(|l| l.0 != name);
            self.last.push((name.into(), self.pieces[i].tile));
        }
        chosen
    }

    /// The best piece for one of us in the bands that are open.
    fn pick(&self, name: &str, aside: &[usize], now: Instant) -> Option<usize> {
        if !self.in_turn && self.builders.len() > 1 {
            return self.pick_near(name, aside, now);
        }
        let mut open = (0..=self.band).flat_map(|band| self.open_in(band, now)).filter(|i| !aside.contains(i));
        // On its own a bot goes over all of the ground, layers at a time.
        if self.builders.len() == 1 {
            return open.next();
        }
        // What's left of the lower bands comes first, as long as there's room for one more at it.
        let mut found: Vec<((bool, f64), usize)> = Vec::new();
        // Most of us are where most of the work is.
        let is_at_rest = |b: &&(String, Option<usize>)| b.0 != name && b.1.is_some_and(|i| self.is_below(i));
        let has_enough_below = self.builders.iter().filter(is_at_rest).count() * FEW >= self.builders.len();
        for i in open {
            if found.first().is_some_and(|b| self.pieces[b.1].band < self.pieces[i].band) {
                break;
            }
            let tile = self.pieces[i].tile;
            if self.is_ahead(tile, now) {
                continue;
            }
            // With more of us than there's room for we'd only stand in each other's way. That goes for what was left for later too.
            let others = self.builders.iter().filter(|b| b.0 != name && b.1 == Some(i)).count();
            let here = (self.pieces[i].left + self.pieces[i].loose).max(1);
            let is_below = self.is_below(i);
            if is_below && (has_enough_below || others > here / BUSY) || others > 1 + here / ROOM_FOR_ONE {
                continue;
            }
            // While there's digging, what counts is what's left of the layer.
            let in_layer = self.digs.iter().find(|d| d.tile == tile).and_then(|d| d.top).map(|t| t.1);
            let all: usize = self.pieces.iter().filter(|p| p.tile == tile && !p.done).map(|p| p.left.max(1)).sum();
            let is_rest = self.digs.is_empty() || is_below;
            let left = if is_rest { here } else { in_layer.unwrap_or(all.min(UNSEEN)) };
            let each = left as f64 / (others + 1) as f64;
            // Building can wait. The hole has to be there first, and what comes out of it is what we build with.
            let has_digging = in_layer.is_some() || !self.dug.contains(&tile) && self.digs.iter().all(|d| d.tile != tile);
            found.push(((has_digging && each >= ENOUGH, each), i));
        }
        let &(most, best) = found.iter().rev().max_by(|a, b| a.0.partial_cmp(&b.0).expect("they're all numbers"))?;
        // Every change of ground is a long walk, so we rather stay close, if there's nearly as much to do.
        let Some(here) = self.last.iter().find(|l| l.0 == name).map(|l| l.1) else { return Some(best) };
        let nearly = found.iter().filter(|f| f.0.0 == most.0 && f.0.1 * NEARLY >= most.1);
        nearly.min_by_key(|f| self.between(here, self.pieces[f.1].tile)).map(|f| f.1)
    }

    /// Where all bands are open, there's a little to do everywhere: the piece where we get the most done for the time it
    /// takes to walk there. The lower one if it's about the same.
    fn pick_near(&self, name: &str, aside: &[usize], now: Instant) -> Option<usize> {
        let ours = self.stood.iter().find(|l| l.0 == name).map(|l| l.1);
        let worth = |i: usize| {
            let others = self.builders.iter().filter(|b| b.0 != name && b.1 == Some(i)).count();
            let here = (self.pieces[i].left + self.pieces[i].loose).max(1);
            // One can always go after the last few. With more of us than there's room for, we'd stand in each other's way.
            if others * BUSY >= here {
                return None;
            }
            let each = (here as f64 / (others + 1) as f64).min(A_LOAD);
            let way = ours.map_or(0.0, |at| {
                // How far outside a stretch something is.
                let off = |v: i32, min: i32, max: i32| (min - v).max(v - max).max(0);
                let (ground, floor) = (self.pieces[i].ground, self.pieces[i].band as i32 * super::parts::BAND);
                let level = off(at.x, ground.min.x, ground.max.x) + off(at.z, ground.min.z, ground.max.z);
                f64::from(level + 2 * off(at.y, floor, floor + super::parts::BAND))
            });
            Some(each / (each * A_BLOCK + SET_OUT + way * A_STEP) * LOWER_FIRST.powi(self.pieces[i].band as i32))
        };
        let open = (0..=self.band).flat_map(|band| self.open_in(band, now)).filter(|i| !aside.contains(i) && !self.is_ahead(self.pieces[*i].tile, now));
        open.filter_map(|i| Some((worth(i)?, i))).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))).map(|f| f.1)
    }
}

impl Site {
    fn note_dig(&mut self, tile: usize, top: Option<(i32, usize)>, lowest: Option<i32>, now: Instant) -> (Option<i32>, bool) {
        let known = self.digs.iter().position(|d| d.tile == tile);
        self.dug.retain(|&t| t != tile);
        if lowest.is_none() {
            self.dug.push(tile);
        }
        match (known, lowest) {
            (Some(i), Some(lowest)) => {
                let d = &mut self.digs[i];
                if top < d.top {
                    (d.since, d.looks) = (now, 0);
                }
                (d.top, d.lowest, d.looks) = (top, lowest, d.looks + 1);
            }
            (Some(i), None) => _ = self.digs.swap_remove(i),
            (None, Some(lowest)) => self.digs.push(Dig { tile, top, lowest, since: now, looks: 0 }),
            (None, None) => {}
        }
        (self.floor(tile, now), self.is_ahead(tile, now))
    }
}

impl Share {
    fn with<T>(&self, ask: impl FnOnce(&mut Site) -> T) -> T {
        ask(self.world.at_work().iter_mut().find(|s| s.what == self.what).expect("it's there for as long as we are"))
    }

    /// Where we are in the plan, for the next choice.
    pub fn note_stand(&self, at: Pos) {
        self.with(|site| {
            site.stood.retain(|s| s.0 != self.name);
            site.stood.push((self.name.clone(), at));
        });
    }

    /// The piece we go to next, which others then count us as being on. `aside`: pieces we don't want now.
    pub fn choose(&self, aside: &[usize]) -> Option<usize> {
        self.with(|site| {
            let chosen = site.choose(&self.name, aside, Instant::now());
            if let Some(me) = site.builders.iter_mut().find(|b| b.0 == self.name) {
                me.1 = chosen;
            }
            chosen
        })
    }

    /// Which strip of a piece is ours, and into how many it's cut just now.
    pub fn team(&self, piece: usize) -> (i32, i32) {
        self.with(|site| {
            let on_it = site.builders.iter().filter(|b| b.1 == Some(piece));
            let mine = on_it.clone().position(|b| b.0 == self.name).unwrap_or(0);
            (mine as i32, on_it.count().max(1) as i32)
        })
    }

    /// Which layers of its ground a piece is, counted from 1, and how many there are.
    pub fn storey(&self, piece: usize) -> (usize, usize) {
        self.with(|site| {
            let on_it = |p: &&Piece| p.tile == site.pieces[piece].tile;
            (site.pieces[..=piece].iter().filter(on_it).count(), site.pieces.iter().filter(on_it).count())
        })
    }

    /// Whether somebody got further with a piece not long ago.
    pub fn is_moving(&self, piece: usize) -> bool {
        self.with(|site| site.pieces[piece].further.is_some_and(|t| t.elapsed() < MOVING))
    }

    /// There's no getting on with a piece just now, so what's above it is begun meanwhile. Returns whether there is anything.
    pub fn leave_for_later(&self, piece: usize) -> bool {
        self.with(|site| {
            let now = Instant::now();
            let tile = site.pieces[piece].tile;
            let is_open = site.pieces.iter().skip(piece + 1).any(|p| p.tile == tile && !p.done);
            site.waits.retain(|w| w.0 != piece && now < w.1);
            if is_open {
                // With much left, whoever comes next may well get on with it.
                let a_while = if site.pieces[piece].left > MUCH_LEFT { TRY_SOON } else { NEXT_TRY };
                site.waits.push((piece, now + a_while));
            }
            is_open
        })
    }

    /// Whether all of a piece was up at some time, now or before.
    pub fn note_built(&self, piece: usize, is_built: bool) -> bool {
        self.with(|site| {
            site.pieces[piece].was_built |= is_built;
            site.pieces[piece].was_built
        })
    }

    /// How much there is to clear away on some ground now that it's built.
    pub fn note_loose(&self, piece: usize, loose: usize) {
        self.with(|site| site.pieces[piece].loose = loose);
    }

    /// What we've found to be left of a piece, without scaffolding.
    pub fn note_left(&self, piece: usize, left: usize) {
        self.with(|site| {
            site.first_seen.get_or_insert_with(Instant::now);
            let p = &mut site.pieces[piece];
            if p.fewest.is_some_and(|fewest| left < fewest) {
                p.further = Some(Instant::now());
            }
            p.further = p.further.or(Some(Instant::now())); // that's a beginning too
            p.fewest = Some(p.fewest.map_or(left, |fewest| fewest.min(left)));
            p.is_seen = true;
            p.left = left;
        });
    }

    /// Now and then, and when a band opens, for one of us to write down: how far we are.
    pub fn progress(&self) -> Option<String> {
        self.with(|site| {
            let now = Instant::now();
            if site.told.is_some_and(|(band, since)| band == site.band && now.saturating_duration_since(since) < TOLD_EVERY) {
                return None;
            }
            site.told = Some((site.band, now));
            let bands = (0..=site.last_band()).map(|band| {
                let open: Vec<&Piece> = site.open_in(band, now).map(|i| &site.pieces[i]).collect();
                let hands = site.builders.iter().filter(|b| b.1.is_some_and(|i| site.pieces[i].band == band)).count();
                let (left, unseen) = (open.iter().map(|p| p.left).sum::<usize>(), open.iter().filter(|p| !p.is_seen).count());
                let later: Vec<usize> = site.pieces.iter().enumerate().filter(|(i, p)| p.band == band && !p.done && site.waits(*i, now)).map(|(_, p)| p.left).collect();
                format!("{}: {left} left in {} pieces, {unseen} not seen, {} left for later in {}, {hands} of us", band + 1, open.len(), later.iter().sum::<usize>(), later.len())
            });
            let put_up = self.world.put_up.load(Ordering::Relaxed);
            Some(format!("Layers open up to set {}. {}. Put off until the end: {}. Put up to climb on so far: {put_up}", site.band + 1, bands.collect::<Vec<_>>().join("; "), self.world.put_off().len()))
        })
    }

    /// A piece in view that nobody has looked at yet. From now on it's ours to look at.
    pub fn look_at(&self, is_in_view: impl Fn(usize) -> bool) -> Option<usize> {
        self.with(|site| {
            let mut unseen = site.pieces.iter_mut().enumerate().filter(|(_, p)| !p.is_seen && !p.is_looked_at && !p.done);
            let (i, piece) = unseen.find(|(i, _)| is_in_view(*i))?;
            piece.is_looked_at = true;
            Some(i)
        })
    }

    /// We couldn't see all of it.
    pub fn look_again(&self, piece: usize) {
        self.with(|site| site.pieces[piece].is_looked_at = false);
    }

    /// The pieces of the band that comes next.
    pub fn next_band(&self) -> Vec<usize> {
        self.with(|site| (0..site.pieces.len()).filter(|&i| site.pieces[i].band == site.band + 1 && !site.pieces[i].done).collect())
    }

    pub fn is_spare(&self) -> bool {
        self.with(|site| site.is_spare(&self.name))
    }

    /// Whether some of us are looking at how much is left just now.
    pub fn is_counting(&self) -> bool {
        self.with(|site| site.pieces.iter().any(|p| p.is_looked_at && !p.is_seen && !p.done))
    }

    /// Whether a piece belongs to a band that most of us are done with.
    pub fn is_rest(&self, piece: usize) -> bool {
        self.with(|site| site.is_below(piece))
    }

    /// How deep the digging is on some ground: the highest layer that's open and how much there is in it, and the deepest
    /// with anything to dig. Returns the layer to dig at there now, and whether this ground has to wait for it.
    pub fn note_dig(&self, tile: usize, top: Option<(i32, usize)>, lowest: Option<i32>) -> (Option<i32>, bool) {
        self.with(|site| site.note_dig(tile, top, lowest, Instant::now()))
    }

    /// We can't get to some ground: that counts as a look that came to nothing.
    pub fn note_no_way(&self, tile: usize) {
        self.with(|site| site.digs.iter_mut().filter(|d| d.tile == tile).for_each(|d| d.looks += 1));
    }

    /// Whether some ground only waits for the others to be as deep.
    pub fn is_any_ahead(&self) -> bool {
        let now = Instant::now();
        self.with(|site| site.pieces.iter().any(|p| !p.done && site.is_ahead(p.tile, now)))
    }

    /// Whether there's still something to put down or to dig on a big site, on other pieces than this one. What we put down
    /// to get about stays until then.
    pub fn is_building_apart_from(&self, piece: usize) -> bool {
        self.with(|site| site.is_building(Some(piece)))
    }

    /// Whether there's digging that somebody can get on with. Nobody leaves for materials then.
    pub fn is_digging(&self) -> bool {
        let now = Instant::now();
        self.with(|site| site.builders.len() > 1 && site.digs.iter().any(|d| d.top.is_some() && !d.is_held_up(now)))
    }

    /// One of us looked for a material and couldn't get any.
    pub fn note_missing(&self, item: &'static str) {
        self.with(|site| {
            site.missing.retain(|m| m.0 != item);
            site.missing.push((item, Instant::now() + NOT_FOUND));
        });
    }

    /// Goes for these materials, except those that enough of us are after already. Until the result is dropped, the others
    /// count on us for them. There's plenty of wood, rock and earth for everybody.
    pub fn go_for(&self, items: impl IntoIterator<Item = (&'static str, Vec<&'static str>)>) -> Errand {
        let now = Instant::now();
        self.with(|site| {
            site.errands.retain(|e| now < e.2 && e.0 != self.name);
            let is_free = |item: &str| is_plentiful(item) || site.errands.iter().filter(|e| e.1 == item).count() < MOST_AFTER_ONE;
            let ours: Vec<_> = items.into_iter().filter(|(item, from)| is_free(item) && from.iter().all(|&f| is_free(f))).collect();
            let mut after: Vec<&'static str> = ours.iter().flat_map(|(item, from)| from.iter().copied().chain([*item])).collect();
            after.sort_unstable();
            after.dedup();
            site.errands.extend(after.into_iter().map(|item| (self.name.clone(), item, now + ON_ERRAND)));
            Errand { world: self.world.clone(), what: self.what.clone(), name: self.name.clone(), items: ours.into_iter().map(|o| o.0).collect() }
        })
    }

    /// What the others couldn't get a while ago.
    pub fn missing(&self) -> Vec<&'static str> {
        let now = Instant::now();
        self.with(|site| site.missing.iter().filter(|m| now < m.1).map(|m| m.0).collect())
    }

    pub fn note_done(&self, piece: usize) {
        self.with(|site| {
            site.pieces[piece].done = true;
            // Nobody has to wait for ground with nothing left to dig.
            let tile = site.pieces[piece].tile;
            site.digs.retain(|d| d.tile != tile);
        });
    }

    /// Once all the rest is done, the blocks that nobody managed get one more try. Returns whether there are any.
    pub fn try_again(&self, piece_of: impl Fn(Pos) -> Option<usize>) -> bool {
        self.with(|site| {
            if std::mem::replace(&mut site.was_retried, true) {
                return !site.pieces.iter().all(|p| p.done);
            }
            let again: Vec<(Pos, usize)> = self.world.put_off().into_iter().filter_map(|p| Some((p, piece_of(p)?))).collect();
            self.world.failed.lock().unwrap_or_else(|e| e.into_inner()).retain(|f| again.iter().all(|a| a.0 != f.0));
            for &(_, i) in &again {
                let p = &mut site.pieces[i];
                (p.done, p.left) = (false, p.left.max(1));
            }
            !again.is_empty()
        })
    }

    /// There's something to do again in a piece that was done.
    pub fn reopen(&self, piece: usize) {
        self.with(|site| {
            let p = &mut site.pieces[piece];
            (p.done, p.left) = (false, p.left.max(1));
        });
    }

    pub fn note_taken(&self, tile: usize) {
        self.with(|site| {
            site.pieces.iter_mut().filter(|p| p.tile == tile).for_each(|p| p.done = true);
            site.digs.retain(|d| d.tile != tile);
            if !site.taken.contains(&tile) {
                site.taken.push(tile);
            }
        });
    }

    pub fn is_done(&self, piece: usize) -> bool {
        self.with(|site| site.pieces[piece].done)
    }

    pub fn builders(&self) -> usize {
        self.with(|site| site.builders.len())
    }

    /// How many chests and good pickaxes we carry, for the others to know.
    pub fn note_bag(&self, has: [i32; 2]) {
        self.with(|site| {
            site.bags.retain(|b| b.0 != self.name);
            site.bags.push((self.name.clone(), has));
        });
    }

    /// Whether we have good pickaxes to spare, so that nobody has to make stone ones.
    pub fn has_picks_to_hand(&self) -> bool {
        self.with(|site| site.carried(1) >= 2 * site.builders.len() as i32)
    }

    /// Whether there are chests in the bags for a while yet, so that nobody has to fetch wood for more.
    pub fn has_chests_to_hand(&self) -> bool {
        self.with(|site| site.carried(0) >= site.builders.len() as i32)
    }

    /// Whether one of these jobs beside the building is open.
    pub fn is_job_open(&self, jobs: &[Job]) -> bool {
        self.with(|site| jobs.iter().any(|&job| site.is_open(job, Instant::now())))
    }

    /// Takes a job if it's open. Until the result is dropped, nobody counts on us to build.
    pub fn take_on(&self, job: Job) -> Option<Shift> {
        self.with(|site| {
            if !site.is_open(job, Instant::now()) || site.helpers.iter().any(|h| h.0 == self.name) {
                return None;
            }
            site.helpers.push((self.name.clone(), job));
            let tile = site.builders.iter_mut().find(|b| b.0 == self.name).and_then(|b| b.1.take());
            Some(Shift { world: self.world.clone(), what: self.what.clone(), name: self.name.clone(), job, tile })
        })
    }

    pub fn is_all_done(&self) -> bool {
        self.with(|site| site.pieces.iter().all(|p| p.done))
    }

    /// Whether there's work on other ground that may be done now.
    pub fn is_open_beside(&self, tile: usize) -> bool {
        let now = Instant::now();
        self.with(|site| (0..site.pieces.len()).any(|i| {
            let p = &site.pieces[i];
            p.band <= site.band && !p.done && p.tile != tile && !site.waits(i, now)
        }))
    }

    /// Whether there's work left on other ground.
    pub fn is_work_beside(&self, tile: usize) -> bool {
        self.with(|site| site.pieces.iter().any(|p| !p.done && p.tile != tile))
    }

    /// The ground that was left out for what stands on it.
    pub fn taken(&self) -> Vec<usize> {
        self.with(|site| site.taken.clone())
    }
}

fn is_plentiful(item: &str) -> bool {
    item == "log" || item.ends_with("_log") || matches!(item, "dirt" | "cobblestone" | "cobbled_deepslate" | "stone" | "sand" | "gravel")
}

/// One of us out for materials.
pub struct Errand {
    world: Arc<BuildingWorld>,
    what: String,
    name: String,
    /// What it's for.
    pub items: Vec<&'static str>,
}

impl Drop for Errand {
    fn drop(&mut self) {
        if let Some(site) = self.world.at_work().iter_mut().find(|s| s.what == self.what) {
            site.errands.retain(|e| e.0 != self.name);
        }
    }
}

/// One of us at a job for the others.
pub struct Shift {
    world: Arc<BuildingWorld>,
    what: String,
    name: String,
    job: Job,
    /// The ground we were on.
    tile: Option<usize>,
}

impl Shift {
    /// Ends it, with nobody needed for the job in the next so many seconds.
    pub fn rest(self, seconds: u64) {
        if let Some(site) = self.world.at_work().iter_mut().find(|s| s.what == self.what) {
            site.rests.retain(|r| r.0 != self.job);
            site.rests.push((self.job, Instant::now() + Duration::from_secs(seconds)));
        }
    }
}

impl Drop for Shift {
    fn drop(&mut self) {
        if let Some(site) = self.world.at_work().iter_mut().find(|s| s.what == self.what) {
            site.helpers.retain(|h| h.0 != self.name);
            if let Some(me) = site.builders.iter_mut().find(|b| b.0 == self.name) {
                me.1 = self.tile;
            }
        }
    }
}

impl BuildingWorld {
    /// Whether others see to the chests at the site where this bot builds, so that it needn't make any.
    pub fn has_chests_made(&self, name: &str) -> bool {
        let all = self.at_work();
        let is_ours = |s: &&Site| s.builders.iter().any(|b| b.0 == name);
        all.iter().find(is_ours).is_some_and(|s| s.helpers.iter().any(|h| h.1 == Job::Chests) && !s.helpers.iter().any(|h| h.0 == name))
    }

    /// Whether a chest will soon be put down at the site where this bot builds: somebody is at it, or the others have enough along.
    pub fn has_chests_coming(&self, name: &str) -> bool {
        let has_some = |s: &Site| s.builders.iter().any(|b| b.0 == name) && s.carried(0) >= s.builders.len() as i32 && s.left() >= supply::BIG;
        self.has_chests_made(name) || self.at_work().iter().any(has_some)
    }

    /// Whether others see to the food at the big site where this bot builds.
    pub fn has_food_brought(&self, name: &str) -> bool {
        let all = self.at_work();
        let site = all.iter().find(|s| s.builders.iter().any(|b| b.0 == name));
        site.is_some_and(|s| supply::hands_for(Job::Food, s.builders.len(), s.left()) > 0 && !s.helpers.iter().any(|h| h.0 == name && h.1 == Job::Food))
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut all = self.world.at_work();
        let Some(i) = all.iter().position(|s| s.what == self.what) else { return };
        if let Some(me) = all[i].builders.iter().position(|b| b.0 == self.name) {
            all[i].builders.remove(me);
            all[i].bags.retain(|b| b.0 != self.name);
            all[i].errands.retain(|e| e.0 != self.name);
        }
        if all[i].builders.is_empty() {
            all.remove(i);
        }
    }
}

/// Strips narrower than this put two bots in each other's way. With so many builders they're cut across as well.
const NARROW: i32 = 3;

/// Which of so many strips across the longer side a cell is in. For a crowd there are rows of them.
pub fn strip(p: Pos, area: Cuboid, parts: i32) -> i32 {
    let (x, z) = (area.max.x - area.min.x + 1, area.max.z - area.min.z + 1);
    let ((along, long), (across, short)) =
        if x >= z { ((p.x - area.min.x, x), (p.z - area.min.z, z)) } else { ((p.z - area.min.z, z), (p.x - area.min.x, x)) };
    let is_enough = |rows: i32| (parts + rows - 1) / rows * NARROW <= long;
    let rows = (1..=(short / NARROW).clamp(1, parts)).find(|&rows| is_enough(rows)).unwrap_or((short / NARROW).clamp(1, parts));
    let row = (across * rows / short).clamp(0, rows - 1);
    // The first rows have one more, if it doesn't come out even.
    let (each, over) = (parts / rows, parts % rows);
    let in_row = each + i32::from(row < over);
    row * each + row.min(over) + (along * in_row / long).clamp(0, in_row - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn only_builders_in_the_same_world_share_work_and_temporary_blocks() {
        let first = BuildingWorlds::default();
        let second = BuildingWorlds::default();
        let other = BuildingWorlds::default();
        let here = first.get(|| "first.test".into(), 0);
        let same = second.get(|| "first.test".into(), 0);
        let p = pos(1, 64, 2);
        here.note_prop(p, "scaffolding");
        here.note_broken(p);
        here.note_missed(p);
        assert!(here.begin_ladder(p, "a"));
        assert!(here.is_our_turn(p.x, p.z, "a"));
        let _builder = here.join("hut".into(), "a", &pieces(1), &[], false);
        assert_eq!(same.prop_name(p), Some("scaffolding"));
        assert!(same.is_begun("hut") && same.missed().contains(&p));
        assert!(!same.begin_ladder(p, "b") && !same.is_our_turn(p.x, p.z, "b"));
        let area = Cuboid::new(p, pos(1, 1, 1));
        for away in [first.get(|| "first.test".into(), 1), other.get(|| "other.test".into(), 0)] {
            assert!(!away.is_prop_at(p) && !away.is_begun("hut"));
            assert!(away.take_broken(area).is_empty() && away.missed().is_empty());
            assert!(away.begin_ladder(p, "b") && away.is_our_turn(p.x, p.z, "b"));
            away.note_dug(p, "b");
        }
        assert_eq!(same.take_broken(area), [p]);
        assert!(same.who_dug(p).is_none() && same.is_prop_at(p));
    }

    /// Two layers on each of so many pieces of ground.
    fn pieces(tiles: usize) -> Vec<Part> {
        let cell = Cuboid::new(pos(0, 0, 0), pos(1, 1, 1));
        (0..2 * tiles).map(|i| Part { fill: cell, clear: cell, tile: i % tiles }).collect()
    }

    #[test]
    fn each_builder_gets_a_strip_until_one_leaves() {
        let world = Arc::new(BuildingWorld::default());
        let one = world.join("hut here".into(), "Ann", &pieces(1), &[90; 2], true);
        let two = world.join("hut here".into(), "Bob", &pieces(1), &[90; 2], true);
        let elsewhere = world.join("hut there".into(), "Cid", &pieces(1), &[], true);
        [&one, &two, &elsewhere].into_iter().for_each(|s| assert_eq!(s.choose(&[]), Some(0)));
        assert_eq!((one.team(0), two.team(0), elsewhere.team(0)), ((0, 2), (1, 2), (0, 1)));
        drop(one);
        assert_eq!(two.team(0), (0, 1));
    }

    #[test]
    fn what_we_put_down_stays_for_a_while() {
        let world = Arc::new(BuildingWorld::default());
        let p = pos(-7, 300, 12345);
        world.note_prop(p, "dirt");
        world.note_prop(p, "dirt");
        assert_eq!(world.props().get(&p), Some(&false));
        assert_eq!(world.props().get(&pos(-7, 301, 12345)), None);
        world.note_dug(p, "Ann");
        assert_eq!(world.props().get(&p), None, "it's gone");
    }

    #[test]
    fn what_nobody_manages_waits_until_all_the_rest_is_done() {
        let world = Arc::new(BuildingWorld::default());
        let share = world.join("the last few".into(), "Ann", &pieces(1), &[90; 2], false);
        let (p, other) = (pos(-9, 300, 777), pos(-9, 301, 777));
        assert!(!world.note_failed(p, "Ann") && world.note_failed(p, "Bob") && !world.note_failed(p, "Cid"), "two of us have tried");
        assert!(!world.note_failed(other, "Ann") && !world.note_failed(other, "Ann") && world.note_failed(other, "Ann"), "or one of us three times");
        assert!(world.put_off().contains(&p) && world.put_off().contains(&other));
        [0, 1].into_iter().for_each(|i| share.note_done(i));
        assert!(share.is_all_done() && share.try_again(|q| (q == p).then_some(1)) && !share.is_all_done());
        assert!(!world.put_off().contains(&p) && world.put_off().contains(&other), "what's elsewhere is somebody else's");
        share.note_done(1);
        assert!(!share.try_again(|_| Some(1)), "once is enough");
    }

    #[test]
    fn where_most_of_it_stands_all_bands_are_open() {
        let world = Arc::new(BuildingWorld::default());
        // Six pieces of ground in a row, 40 apart, with 20 bands each.
        let cell = |x: i32, band: i32| Cuboid::new(pos(x * 40, band * 5, 0), pos(40, 5, 40));
        let row: Vec<Part> = (0..20).flat_map(|band| (0..6).map(move |x| Part { fill: cell(x, band), clear: cell(x, band), tile: x as usize })).collect();
        let bots: Vec<Share> = ["Ann", "Bob", "Cid"].map(|n| world.join("nearly there".into(), n, &row, &[30; 120], false)).into();
        bots.iter().zip([(20, 2), (220, 2), (100, 52)]).for_each(|(b, (x, y))| b.note_stand(pos(x, y, 20)));
        let went: Vec<usize> = bots.iter().map(|b| b.choose(&[]).expect("there's plenty")).collect();
        assert_eq!((went[0], went[1], went[2] % 6), (0, 5, 2), "each begins where it stands");
        assert!((8..=10).contains(&(went[2] / 6)), "also in height");
        // One is enough for the last few blocks of a piece, and nobody waits for them.
        bots[0].note_left(0, 6);
        bots[1].note_stand(pos(20, 2, 20));
        assert!(bots[1].choose(&[]).is_some_and(|i| i != 0));
    }

    #[test]
    fn nobody_puts_a_second_ladder_up_the_same_wall() {
        let world = Arc::new(BuildingWorld::default());
        let at = pos(7000, 20, 7000);
        assert!(world.begin_ladder(at, "Ann") && !world.begin_ladder(pos(7005, 21, 7000), "Bob"));
        assert!(world.begin_ladder(pos(7060, 20, 7000), "Cid"), "that's far enough");
        world.end_ladder("Ann");
        assert!(world.begin_ladder(pos(7005, 21, 7000), "Bob") && world.has_ladder_begun("Bob"), "if the first gives up, the next one goes on");
    }

    #[test]
    fn digging_comes_before_building() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob"].map(|n| world.join("first the hole".into(), n, &pieces(3), &[5000; 6], true)).into();
        all[0].note_dig(0, None, None);
        all[0].note_dig(1, Some((9, 300)), Some(0));
        assert_eq!(all[0].choose(&[]), Some(2), "nobody has looked there yet");
        all[1].note_dig(2, None, None);
        assert_eq!(all[1].choose(&[]), Some(1));
        assert_eq!((all[0].choose(&[1]), all[0].is_digging()), (Some(0), true), "with no room left to dig");
        all[0].note_dig(1, None, None);
        assert!(!all[0].is_digging());
        all[0].note_missing("mud");
        assert_eq!(all[1].missing(), ["mud"]);
    }

    #[test]
    fn what_waits_for_materials_does_not_hold_up_what_is_above() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob"].map(|n| world.join("two storeys".into(), n, &pieces(1), &[], true)).into();
        assert_eq!((all[0].choose(&[]), all[0].storey(0), all[0].storey(1)), (Some(0), (1, 2), (2, 2)));
        assert!(all[0].leave_for_later(0));
        assert_eq!((all[0].choose(&[]), all[1].choose(&[])), (Some(1), Some(1)), "for everybody");
        assert!(!all[0].leave_for_later(1), "there's nothing above it");
        all[0].note_done(1);
        assert!(!all[0].leave_for_later(0) && !all[0].is_all_done());
        assert_eq!(all[0].choose(&[]), Some(0));
    }

    #[test]
    fn they_go_up_a_shaft_one_after_the_other() {
        let world = Arc::new(BuildingWorld::default());
        assert!(world.is_our_turn(900, 9, "Cy") && !world.is_our_turn(900, 9, "Ann") && !world.is_our_turn(900, 9, "Bob") && world.is_our_turn(901, 9, "Dee"));
        world.end_turn("Cy");
        assert!(!world.is_our_turn(900, 9, "Bob") && world.is_our_turn(900, 9, "Ann"));
        world.end_turn("Ann");
        assert!(!world.is_our_turn(900, 9, "Cy") && world.is_our_turn(900, 9, "Bob"));
    }

    #[test]
    fn nobody_builds_higher_before_a_band_is_done() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob"].map(|n| world.join("bands".into(), n, &pieces(2), &[90; 4], true)).into();
        all[0].note_done(0);
        assert_eq!((all[0].choose(&[]), all[1].choose(&[])), (Some(1), Some(1)), "they help each other instead");
        assert_eq!((all[0].choose(&[1]), all[0].next_band()), (None, vec![2, 3]), "nor who can't do a thing here");
        assert_eq!(all[1].choose(&[]), Some(1));
        assert!(!all[0].is_open_beside(1) && all[0].is_work_beside(1));
        // What can't be done now is noted for later, or given up on for now when nobody gets any further.
        all[0].with(|site| {
            let start = site.further;
            assert_eq!(site.choose("Ann", &[1], start + NO_FURTHER), Some(2));
            assert_eq!(site.choose("Ann", &[], start + NO_FURTHER).map(|i| site.pieces[i].band), Some(1));
            site.builders[1].1 = None;
            let later = site.choose("Ann", &[0], start + NO_FURTHER + NEXT_TRY).map(|i| site.pieces[i].band);
            assert_eq!(later, Some(0), "it's looked at again");
        });
    }

    #[test]
    fn going_to_and_fro_is_not_getting_further() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob"].map(|n| world.join("to and fro".into(), n, &pieces(1), &[90; 2], true)).into();
        all[0].note_left(0, 60);
        assert_eq!(all[0].choose(&[]), Some(0));
        let long_ago = Instant::now() - NO_FURTHER;
        all[0].with(|site| (site.further, site.pieces[0].further) = (long_ago, Some(long_ago)));
        [65, 60, 65, 60].into_iter().for_each(|left| all[0].note_left(0, left));
        assert_eq!(all[0].choose(&[]), Some(1), "so what's above it is begun");
        assert!(all[0].with(|site| site.further) > long_ago);
    }

    #[test]
    fn ground_that_nobody_gets_to_see_holds_nobody_up() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = (0..60).map(|i| world.join("no way there".into(), &format!("Bot{i}"), &pieces(36), &[3000; 72], true)).collect();
        assert!(all[0].choose(&[]).unwrap() < 36, "we may only have come");
        (0..30).for_each(|i| all[i].note_left(all[i].look_at(|_| true).unwrap(), 0));
        assert_eq!(all[0].look_at(|i| i < 30), None, "somebody has");
        all[0].with(|site| {
            let start = site.first_seen.unwrap();
            assert!(site.choose("Bot0", &[], start).unwrap() < 36);
            site.builders.iter_mut().skip(1).for_each(|b| b.1 = Some(3));
            assert!(site.choose("Bot0", &[], start + UNSEEN_FOR).is_some());
            assert_eq!(site.band, 1);
        });
    }

    #[test]
    fn a_band_with_much_left_stays_open() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = (0..20).map(|i| world.join("much left".into(), &format!("Bot{i}"), &pieces(4), &[900; 8], true)).collect();
        (0..8).for_each(|i| all[0].note_left(i, 900));
        all.iter().for_each(|s| assert!(s.choose(&[]).unwrap() < 4));
        // They walk there and fetch materials first, and then it goes slowly.
        all[0].with(|site| {
            let start = site.further;
            assert!(site.choose("Bot0", &[], start + NO_FURTHER / 2).unwrap() < 4);
            site.pieces[1].left = 899;
            assert!(site.choose("Bot0", &[], start + NO_FURTHER / 2 * 3).unwrap() < 4);
            assert_eq!((site.band, site.waits.len()), (0, 0));
        });
        all[0].note_left(1, 880);
        assert!(all[0].is_moving(1));
        // Neither does anybody go on for the last few blocks, unless nobody can put them there.
        (0..4).for_each(|i| all[0].note_left(i, 0));
        all[0].note_left(2, 3);
        all[0].with(|site| {
            site.go_up(site.further + LAST_FEW / 2);
            assert_eq!(site.band, 0);
        });
        let at: Vec<Option<usize>> = all.iter().map(|s| s.choose(&[])).collect();
        assert!(at.iter().flatten().all(|&i| i < 4) && at.contains(&Some(2)));
        assert!(all[0].leave_for_later(2));
        (0..4).filter(|&i| i != 2).for_each(|i| all[0].note_done(i));
        all.iter().for_each(|s| assert!(s.choose(&[]).unwrap() >= 4));
    }

    #[test]
    fn what_they_climbed_on_stays_while_there_is_something_to_build() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Eve", "Fay"].map(|n| world.join("tidied last".into(), n, &pieces(1), &[90, 90], true)).into();
        all[0].note_done(0);
        assert!(world.is_building("Eve") && !world.is_building("Gus") && !all[0].is_building_apart_from(1));
        all[1].note_left(1, 3);
        assert!(!world.is_building("Fay"), "now it goes");
        all[0].note_loose(1, 200);
        assert!(!world.is_building("Eve") && all[0].choose(&[]) == Some(1) && all[1].choose(&[]) == Some(1), "and everybody helps");
    }

    #[test]
    fn they_stay_close_if_there_is_nearly_as_much_to_do() {
        let world = Arc::new(BuildingWorld::default());
        let ground = |i: i32| Cuboid::new(pos(40 * i, 0, 0), pos(40, 5, 40));
        let row: Vec<Part> = (0..4).map(|i| Part { fill: ground(i), clear: ground(i), tile: i as usize }).collect();
        let all: Vec<Share> = ["Ann", "Bob"].map(|n| world.join("a row".into(), n, &row, &[700, 500, 100, 900], true)).into();
        assert_eq!(all[0].choose(&[]), Some(3), "at first it's where the most is");
        all[0].note_done(3);
        assert_eq!(all[0].choose(&[]), Some(1), "there's too little right beside");
        assert_eq!(all[1].choose(&[]), Some(0));
    }

    #[test]
    fn little_that_is_left_does_not_keep_everyone() {
        let world = Arc::new(BuildingWorld::default());
        // Three bands. In the lower ones there's a little that nobody could do at first, and that's tried again now.
        let layers = |y: i32| pieces(2).into_iter().take(2).map(move |p| Part { fill: Cuboid { min: pos(p.fill.min.x, y, 0), max: pos(p.fill.max.x, y, 9) }, ..p });
        let bands: Vec<Part> = (0..3).flat_map(layers).collect();
        let all: Vec<Share> = (0..26).map(|i| world.join("hardly anything left".into(), &format!("Bot{i}"), &bands, &[9, 0, 30, 20, 900, 900], true)).collect();
        all[0].with(|site| site.band = 2);
        let mut at = [0; 6];
        all.iter().for_each(|s| at[s.choose(&[]).unwrap()] += 1);
        assert!(at[..4].iter().all(|&n| n > 0) && at[..4].iter().sum::<i32>() == 7, "a few finish what's below");
        assert_eq!(at[4] + at[5], 19, "and the others go on");
        assert!(all[0].is_rest(0) && !all[0].is_rest(4));
        // Somebody finds that there's far more to do below than we thought.
        all[0].note_left(1, 5000);
        assert_eq!((all[19].choose(&[]), all[19].is_rest(1)), (Some(1), false));
    }

    #[test]
    fn only_a_few_go_for_the_same_material() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob", "Cid", "Dee"].map(|n| world.join("much mud".into(), n, &pieces(1), &[], true)).into();
        let mut out: Vec<Errand> = all[..3].iter().zip(["mud", "packed_mud", "mud_bricks"]).map(|(s, item)| s.go_for([(item, vec!["mud"])])).collect();
        assert!(out.iter().all(|e| e.items.len() == 1));
        let wanted = || [("mud", vec![]), ("muddy_mangrove_roots", vec!["mud"]), ("leather", vec![]), ("oak_planks", vec!["oak_log"])];
        assert_eq!(all[3].go_for(wanted()).items, ["leather", "oak_planks"], "three are after mud, whatever they make of it");
        out.pop();
        assert_eq!(all[3].go_for(wanted()).items.len(), 4, "one of them is back");
    }

    #[test]
    fn at_a_big_site_others_bring_the_food() {
        let world = Arc::new(BuildingWorld::default());
        let names = ["a", "b", "c", "d"].map(|n| format!("eats {n}"));
        let mut team: Vec<Share> = names[..3].iter().map(|n| world.join("eating".into(), n, &pieces(1), &[supply::BIG; 2], true)).collect();
        assert!(!world.has_food_brought(&names[0]), "three see to themselves");
        team.push(world.join("eating".into(), &names[3], &pieces(1), &[], true));
        assert!(world.has_food_brought(&names[0]) && !world.has_food_brought("eats e"));
        let shift = team[0].take_on(Job::Food).unwrap();
        assert!(!world.has_food_brought(&names[0]) && world.has_food_brought(&names[1]));
        drop(shift);
    }

    #[test]
    fn most_builders_go_where_most_is_left() {
        let world = Arc::new(BuildingWorld::default());
        // Nothing on the first piece of ground, and nearly all of it on the last.
        let left = [0, 100, 900, 0, 0, 0];
        let all: Vec<Share> = (0..10).map(|i| world.join("base".into(), &format!("Bot{i}"), &pieces(3), &left, true)).collect();
        all.iter().for_each(|s| _ = s.choose(&[]));
        assert_eq!((all[0].team(0).1, all[0].team(1).1, all[0].team(2).1), (1, 1, 9), "nobody counts as one");
        // They all go on until there's nothing left anywhere.
        all[0].note_done(2);
        assert_eq!(all[0].choose(&[]), Some(1));
        [0, 1, 3, 4].into_iter().for_each(|i| all[1].note_done(i));
        assert_eq!(all.iter().filter(|s| s.choose(&[]).is_some()).count(), 2, "there's hardly anything left, and no room for so many");
        all[0].note_left(5, 100);
        assert_eq!((all[0].choose(&[]), all[0].choose(&[5]), all[0].is_all_done()), (Some(5), None, false));
        all[2].note_done(5);
        assert_eq!((all[0].choose(&[]), all[0].is_all_done()), (None, true));
    }

    #[test]
    fn a_pit_goes_down_all_together() {
        let world = Arc::new(BuildingWorld::default());
        let all: Vec<Share> = ["Ann", "Bob"].iter().map(|n| world.join("pit".into(), n, &pieces(3), &[], true)).collect();
        let ann = &all[0];
        assert_eq!(ann.note_dig(0, Some((20, 500)), Some(3)), (Some(20), false));
        assert_eq!(ann.note_dig(1, Some((19, 900)), Some(3)), (Some(19), false), "like a stair");
        assert_eq!(ann.note_dig(1, Some((18, 900)), Some(3)), (Some(19), true), "it's too far ahead");
        assert!(ann.is_any_ahead());
        assert_eq!(ann.choose(&[2]), Some(0), "and nobody else goes there");
        assert_eq!(ann.note_dig(0, Some((19, 400)), Some(3)), (Some(19), false));
        assert_eq!(ann.choose(&[2]), Some(1), "now most is left there");
        // Only a few blocks are left higher up, and there's more below.
        assert_eq!(ann.note_dig(0, None, Some(3)), (Some(17), true));
        assert_eq!(ann.note_dig(0, None, None), (Some(17), false), "with nothing to dig there's building to do");
        // Finished ground is off the list, however it was when we last looked.
        ann.note_dig(2, Some((20, 90)), Some(3));
        assert_eq!(ann.note_dig(1, Some((18, 900)), Some(3)), (Some(19), true));
        ann.note_done(2);
        assert_eq!(ann.note_dig(1, Some((18, 900)), Some(3)), (Some(18), false));
    }

    #[test]
    fn only_the_ground_beside_it_has_to_keep_up() {
        let world = Arc::new(BuildingWorld::default());
        let part = |tile: usize| {
            let ground = Cuboid::new(pos(10 * tile as i32, 0, 0), pos(10, 30, 10));
            Part { fill: ground, clear: ground, tile }
        };
        let row: Vec<Part> = (0..3).map(part).collect();
        let (one, _two) = (world.join("row".into(), "Ann", &row, &[], true), world.join("row".into(), "Bob", &row, &[], true));
        one.note_dig(0, Some((9, 100)), Some(0));
        assert_eq!(one.note_dig(1, Some((7, 100)), Some(0)), (Some(8), true));
        assert_eq!(one.note_dig(2, Some((7, 100)), Some(0)), (Some(7), false), "that's two pieces away");
        assert_eq!(one.note_dig(2, Some((5, 100)), Some(0)), (Some(6), true));
        // The last of a layer, as over a cave.
        one.note_dig(0, Some((9, 70)), Some(0));
        assert_eq!(one.note_dig(1, Some((6, 100)), Some(0)), (Some(6), false));
        assert_eq!(one.note_dig(1, Some((5, 100)), Some(0)), (Some(6), true));
        // Or two are at it, and that's enough for what there is.
        one.note_dig(0, Some((9, 150)), Some(0));
        assert_eq!(one.note_dig(1, Some((6, 100)), Some(0)), (Some(8), true));
        one.with(|site| site.builders.iter_mut().for_each(|b| b.1 = Some(0)));
        assert_eq!(one.note_dig(1, Some((6, 100)), Some(0)), (Some(6), false));
    }

    #[test]
    fn an_old_pit_goes_on_beside_ground_thats_far_higher() {
        let world = Arc::new(BuildingWorld::default());
        let one = world.join("an old pit".into(), "One", &pieces(3), &[], true);
        let _two = world.join("an old pit".into(), "Two", &pieces(3), &[], true);
        one.note_dig(0, Some((20, 100)), Some(0));
        assert_eq!(one.note_dig(1, Some((16, 100)), Some(0)), (Some(19), true), "that will soon be level");
        assert_eq!(one.note_dig(1, Some((15, 100)), Some(0)), (Some(15), false));
        assert_eq!(one.note_dig(2, Some((13, 100)), Some(0)), (Some(14), true), "it still keeps level with the rest of the pit");
        assert_eq!(one.note_dig(0, Some((19, 100)), Some(0)), (Some(19), false), "and the high ground goes down as before");
    }

    #[test]
    fn a_layer_that_gets_no_further_holds_nobody_up() {
        let world = Arc::new(BuildingWorld::default());
        let (one, _two) = (world.join("lava".into(), "Ann", &pieces(2), &[], true), world.join("lava".into(), "Bob", &pieces(2), &[], true));
        let start = Instant::now();
        let note = |tile, top, after| one.with(|s| s.note_dig(tile, Some(top), Some(0), start + Duration::from_secs(after)));
        note(0, (9, 100), 0);
        (1..=LOOKS).for_each(|i| _ = note(0, (9, 100), 5 * u64::from(i)));
        assert_eq!(note(1, (7, 700), 44), (Some(8), true));
        assert_eq!(note(1, (7, 700), 46), (Some(7), false));
        assert_eq!(note(0, (9, 90), 47), (Some(9), false), "until it does");
        // Where nobody has been for a while it's just waiting for somebody to come.
        assert_eq!(note(1, (7, 700), 500), (Some(8), true));
    }

    #[test]
    fn one_alone_goes_over_the_ground_in_order() {
        let world = Arc::new(BuildingWorld::default());
        let one = world.join("alone".into(), "Ann", &pieces(3), &[1, 5, 9, 1, 1, 1], true);
        assert_eq!(one.choose(&[]), Some(0));
        one.note_done(0);
        assert_eq!((one.choose(&[]), one.choose(&[1])), (Some(1), Some(2)));
        one.note_taken(1);
        assert_eq!((one.choose(&[]), one.taken()), (Some(2), vec![1]));
    }

    #[test]
    fn strips_go_across_the_longer_side() {
        let area = Cuboid::new(pos(10, 64, 0), pos(4, 3, 8));
        let parts: Vec<i32> = (0..8).map(|z| strip(pos(11, 64, z), area, 2)).collect();
        assert_eq!(parts, [0, 0, 0, 0, 1, 1, 1, 1]);
        assert_eq!(strip(pos(99, 64, 99), area, 3), 2, "outside counts as the nearest strip");
    }

    #[test]
    fn everyone_in_a_crowd_gets_some_ground() {
        for (size, parts) in [(pos(20, 13, 20), 48), (pos(20, 5, 20), 7), (pos(14, 5, 9), 10), (pos(48, 5, 30), 48)] {
            let area = Cuboid::new(pos(-7, 0, 3), size);
            let mut cells = vec![0; parts as usize];
            area.cells().for_each(|p| cells[strip(p, area, parts) as usize] += 1);
            let (least, most) = (cells.iter().min().unwrap(), cells.iter().max().unwrap());
            assert!(*least > 0 && *most <= 4 * *least, "{parts} on {size:?}: {cells:?}");
        }
    }
}
