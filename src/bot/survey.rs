//! Tells the console what the land looks like that the server shows us, for its map. A chunk is looked at a little after
//! the server sent it or changed something in it, and only one in a tick. When several bots see the same chunk, one of
//! them tells of it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use crate::game::ground::Ground;

/// The sections of a chunk come a little after it, and changes seldom alone.
const SETTLE: Duration = Duration::from_secs(2);
/// How many chunks we remember having told of, to tell again if the map is wiped.
const MOST_TOLD: usize = 4000;

/// A chunk: on which server and in which dimension, and its place.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chunk {
    pub server: Arc<str>,
    pub dimension: i32,
    pub x: i32,
    pub z: i32,
}

#[derive(Default)]
struct Seen {
    fresh: FxHashMap<Chunk, Box<Ground>>,
    /// When each chunk was looked at last.
    looked: FxHashMap<Chunk, Instant>,
}

/// What the bots have seen and the console hasn't fetched yet.
#[derive(Default)]
pub struct Sightings {
    seen: Mutex<Seen>,
    /// Goes up when the map is wiped.
    wiped: AtomicU32,
}

impl Sightings {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(&self, chunk: Chunk, ground: Box<Ground>) {
        let mut seen = self.seen();
        seen.looked.insert(chunk.clone(), Instant::now());
        seen.fresh.insert(chunk, ground);
    }

    /// All that's new since the last time.
    pub fn fetch(&self) -> FxHashMap<Chunk, Box<Ground>> {
        let mut seen = self.seen();
        seen.looked.retain(|_, at| at.elapsed() < SETTLE * 10);
        std::mem::take(&mut seen.fresh)
    }

    /// Everything the bots have in view is new again.
    pub fn wipe(&self) {
        *self.seen() = Seen::default();
        self.wiped.fetch_add(1, Ordering::Relaxed);
    }
}

/// Where a bot tells what it sees.
#[derive(Clone)]
pub struct Scout {
    pub server: Arc<str>,
    pub sightings: Arc<Sightings>,
}

impl std::fmt::Debug for Scout {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Scout on {}", self.server)
    }
}

/// The chunks that a bot has yet to look at.
#[derive(Default)]
pub struct Survey {
    waiting: RefCell<VecDeque<((i32, i32), Instant)>>,
    is_waiting: RefCell<FxHashSet<(i32, i32)>>,
    told: RefCell<FxHashSet<(i32, i32)>>,
    wiped: Cell<u32>,
}

impl Survey {
    /// Something about a chunk is new.
    fn note(&self, x: i32, z: i32) {
        if self.is_waiting.borrow_mut().insert((x, z)) {
            self.waiting.borrow_mut().push_back(((x, z), Instant::now()));
        }
    }

    /// We're in another dimension now.
    pub(super) fn forget(&self) {
        self.waiting.take();
        self.is_waiting.take();
        self.told.take();
    }

    /// The next chunk to look at, and since when it has been waiting.
    fn next(&self) -> Option<((i32, i32), Instant)> {
        let mut waiting = self.waiting.borrow_mut();
        waiting.front().filter(|w| w.1.elapsed() >= SETTLE)?;
        let next = waiting.pop_front()?;
        self.is_waiting.borrow_mut().remove(&next.0);
        Some(next)
    }
}

impl Bot {
    /// Something about a chunk has changed on our map.
    pub(super) fn note_chunk(&self, x: i32, z: i32) {
        if self.life.settings.scout.is_some() {
            self.survey.note(x, z);
        }
    }

    /// Looks at one of the chunks that are waiting. Called every tick.
    pub(super) fn survey_land(&self) {
        let Some(scout) = &self.life.settings.scout else { return };
        let survey = &self.survey;
        let wiped = scout.sightings.wiped.load(Ordering::Relaxed);
        if survey.wiped.replace(wiped) != wiped {
            survey.told.take().into_iter().for_each(|(x, z)| survey.note(x, z));
        }
        let Some(((x, z), since)) = survey.next() else { return };
        let world = self.world.borrow();
        let chunk = Chunk { server: scout.server.clone(), dimension: world.dimension, x, z };
        let is_told = |looked: &Instant| *looked >= since + SETTLE / 2;
        if !scout.sightings.seen().looked.get(&chunk).is_some_and(is_told) {
            let Some(ground) = Ground::of(&world, x, z) else { return };
            scout.sightings.add(chunk, Box::new(ground));
        }
        let mut told = survey.told.borrow_mut();
        if told.len() >= MOST_TOLD {
            told.clear();
        }
        told.insert((x, z));
    }
}
