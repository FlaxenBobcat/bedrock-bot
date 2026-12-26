//! The map of the blocks around a bot, built from what the server sends. All bots share one copy of every piece of it
//! that's the same for them: one that changes a piece gets a copy of its own first.
//!
//! The server announces each column of the map with level_chunk. We then ask for its sections, 16 blocks high, and
//! they come in subchunk packets.

use std::cell::Cell;
use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use rustc_hash::FxHashMap;
use sha2::{Digest, Sha256};

use super::data::data;
use super::kind::{Kind, kind_of};
use crate::proto::packets::{SECTION_FOUND, SECTION_OF_AIR, SectionReply};
use crate::proto::{Broken, Outbox, Pos, Read, Reader, Vec3, pos, send};

const SIZE: usize = 16 * 16 * 16;
pub const MIN_Y: i32 = -64;
const SECTIONS: usize = 24;
pub const MAX_Y: i32 = MIN_Y + SECTIONS as i32 * 16;

/// Counts in level_chunk that mean: ask for the sections yourself.
const REQUEST_ALL: u32 = u32::MAX;
const REQUEST_UP_TO: u32 = u32::MAX - 1;

/// Asks no more often than this about the same section.
const DOUBT_TICKS: i64 = 200;
/// Checks what we've done to the map after so long. The server has dealt with it after a few ticks.
const CHECK_TICKS: i64 = 30;
const SETTLE_TICKS: i64 = 10;

/// Asks again for sections that a busy server hasn't sent after so many ticks, so many times. After that they're taken to
/// be air.
const LATE_TICKS: i64 = 100;
const MOST_ASKED: u32 = 6;

/// Somewhere our map differed from the server's.
#[derive(Debug, PartialEq)]
pub struct Mistake {
    pub at: Pos,
    pub was: &'static str,
    pub is: &'static str,
}

#[derive(Clone)]
enum Section {
    /// All of it is the same.
    One(u16),
    /// For each block, which of the states listed.
    Few(Box<[u8; SIZE]>, Vec<u16>),
    Many(Box<[u16; SIZE]>),
}

fn cell(x: i32, y: i32, z: i32) -> usize {
    ((x & 15) << 8 | (z & 15) << 4 | y & 15) as usize
}

impl Section {
    fn get(&self, i: usize) -> u16 {
        match self {
            Section::One(state) => *state,
            Section::Few(cells, states) => states[usize::from(cells[i])],
            Section::Many(cells) => cells[i],
        }
    }

    fn set(&mut self, i: usize, state: u16) {
        if let Section::One(old) = *self {
            *self = Section::Few(Box::new([0; SIZE]), vec![old]);
        }
        if let Section::Few(cells, states) = self {
            let known = states.iter().position(|&s| s == state).or_else(|| {
                (states.len() < 256).then(|| {
                    states.push(state);
                    states.len() - 1
                })
            });
            if let Some(known) = known {
                let old = std::mem::replace(&mut cells[i], known as u8);
                // What's gone must not stay listed, or it's still taken to be near.
                if !cells.contains(&old) {
                    states[usize::from(old)] = state;
                }
                return;
            }
            let all: Vec<u16> = cells.iter().map(|&c| states[usize::from(c)]).collect();
            *self = Section::Many(all.into_boxed_slice().try_into().expect("a section has one size"));
        }
        if let Section::Many(cells) = self {
            cells[i] = state;
        }
    }

    /// The states in it. The server may list some that aren't.
    fn states(&self) -> &[u16] {
        match self {
            Section::One(state) => std::slice::from_ref(state),
            Section::Few(_, states) => states,
            Section::Many(cells) => &cells[..],
        }
    }

    /// Reads the first layer of a section, and which one of its column it says it is.
    fn read(r: &mut Reader, hashed: bool) -> Read<(Section, Option<i8>)> {
        let version = r.u8()?;
        let layers = match version {
            1 => 1,
            8 | 9 => r.u8()?,
            _ => return Err(Broken("an unknown version of the map's format")),
        };
        let y = if version == 9 { Some(r.i8()?) } else { None };
        let mut first = None;
        for _ in 0..layers {
            let layer = Section::read_layer(r, hashed)?;
            first.get_or_insert(layer);
        }
        Ok((first.unwrap_or_else(|| Section::One(air())), y))
    }

    fn read_layer(r: &mut Reader, hashed: bool) -> Read<Section> {
        let bits = usize::from(r.u8()? >> 1);
        let state = |r: &mut Reader| Ok(data().state_of(r.zigzag32()? as u32, hashed).unwrap_or_else(air));
        if bits == 0 {
            return Ok(Section::One(state(r)?));
        }
        if bits > 16 {
            return Err(Broken("a section of the map has an unknown form"));
        }
        let each = 32 / bits;
        let words = r.bytes(SIZE.div_ceil(each) * 4)?;
        let count = r.zigzag32()?;
        let states: Vec<u16> = (0..count).map(|_| state(r)).collect::<Read<_>>()?;
        if states.is_empty() {
            return Err(Broken("a section of the map lists no blocks"));
        }
        let mask = (1u32 << bits) - 1;
        let last = states.len() as u32 - 1;
        let mut cells = words.as_chunks().0.iter().flat_map(|&w| {
            let word = u32::from_le_bytes(w);
            (0..each).map(move |i| (word >> (i * bits) & mask).min(last))
        });
        if states.len() <= 256 {
            let mut few = Box::new([0u8; SIZE]);
            few.iter_mut().zip(&mut cells).for_each(|(to, from)| *to = from as u8);
            return Ok(Section::Few(few, states));
        }
        let mut many = Box::new([0u16; SIZE]);
        many.iter_mut().zip(&mut cells).for_each(|(to, from)| *to = states[from as usize]);
        Ok(Section::Many(many))
    }
}

/// The sections that any bot has on its map, by what the server sent for them.
static SHARED: LazyLock<Mutex<FxHashMap<[u8; 32], Weak<Section>>>> = LazyLock::new(Mutex::default);

fn shared(payload: &[u8], hashed: bool) -> Read<Arc<Section>> {
    let key: [u8; 32] = Sha256::new().chain_update([u8::from(hashed)]).chain_update(payload).finalize().into();
    let all = || SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let known = all().get(&key).and_then(Weak::upgrade);
    if let Some(section) = known {
        return Ok(section);
    }
    let section = Arc::new(Section::read(&mut Reader::new(payload), hashed)?.0);
    let mut all = all();
    // Another bot may have read the same one meanwhile.
    if let Some(section) = all.get(&key).and_then(Weak::upgrade) {
        return Ok(section);
    }
    if all.len() == all.capacity() {
        all.retain(|_, s| s.strong_count() > 0);
    }
    all.insert(key, Arc::downgrade(&section));
    Ok(section)
}

fn air() -> u16 {
    static STATE: LazyLock<u16> = LazyLock::new(|| data().block("air").expect("the game has air").state);
    *STATE
}

/// With this many columns the map is big enough, and all but the nearest go. The server shows us a few hundred at a time,
/// and sends them again when we come back.
const MOST: usize = 3000;
const KEPT: usize = 2000;

type Column = [Option<Arc<Section>>; SECTIONS];

#[derive(Default)]
pub struct Stats {
    chunks: u32,
    requested: u32,
    decoded: u32,
    empty: u32,
}

#[derive(Default)]
pub struct World {
    places: FxHashMap<(i32, i32), u32>,
    columns: Vec<Column>,
    /// For each column, a bit for each section that we've asked for and haven't got. Until then nobody knows what's there.
    awaited: Vec<u32>,
    /// The columns with sections to wait for, when we last asked for them, and how many times.
    late: VecDeque<(i32, i32, i64, u32)>,
    /// The columns looked at last. Finding them in `places` every time would be slow.
    near: Near,
    /// The sections we've asked for again, and when.
    doubts: FxHashMap<Pos, i64>,
    /// Where we've dug or put something down and haven't checked it yet, and when.
    unsure: Vec<(Pos, i64)>,
    pub dimension: i32,
    hashed: bool,
    pub stats: Stats,
}

struct Near([Cell<(i32, i32, u32)>; 256]);

const NOWHERE: (i32, i32, u32) = (i32::MIN, i32::MIN, 0);

impl Default for Near {
    fn default() -> Self {
        Near([const { Cell::new(NOWHERE) }; 256])
    }
}

/// The bit of a section, by its height, among those we're waiting for.
fn bit_of(y: i32) -> Option<u32> {
    let i = y - (MIN_Y >> 4);
    (0..SECTIONS as i32).contains(&i).then(|| 1 << i)
}

fn section_of(p: Pos) -> Pos {
    pos(p.x >> 4, p.y >> 4, p.z >> 4)
}

impl World {
    pub fn new(dimension: i32, hashed: bool) -> World {
        World { dimension, hashed, ..Default::default() }
    }

    /// Forgets the map: we're in another dimension now.
    pub fn enter(&mut self, dimension: i32) {
        *self = World { stats: std::mem::take(&mut self.stats), ..World::new(dimension, self.hashed) };
    }

    // ---- What the server sends ----

    pub fn on_chunk(&mut self, x: i32, z: i32, count: u32, highest: Option<i32>, payload: &[u8], tick: i64, out: &mut Outbox) -> Read<()> {
        let column = self.make_column(x, z);
        self.stats.chunks += 1;
        // Newer servers send a count of 0 and the highest section.
        let up_to = count == REQUEST_UP_TO || count == 0 && highest.is_some();
        if up_to || count == REQUEST_ALL {
            let total = if up_to { highest.map_or(SECTIONS as i32, |h| h.clamp(0, SECTIONS as i32)) } else { SECTIONS as i32 };
            // Those of the overworld start at y -64, of the Nether and the End at 0.
            let first = if self.dimension == 0 { MIN_Y >> 4 } else { 0 };
            if total > 0 {
                self.stats.requested += total as u32;
                self.awaited[column] = (first..first + total).filter_map(bit_of).fold(0, |all, bit| all | bit);
                self.late.push_back((x, z, tick, 1));
                out.push(send::subchunk_request(self.dimension, pos(x, 0, z), first..first + total));
            }
            return Ok(());
        }
        let mut r = Reader::new(payload);
        for i in 0..count as i32 {
            let (section, y) = Section::read(&mut r, self.hashed)?;
            let i = y.map_or(i, |y| i32::from(y) - (MIN_Y >> 4));
            if let Some(place) = usize::try_from(i).ok().and_then(|i| self.columns[column].get_mut(i)) {
                *place = Some(Arc::new(section));
            }
        }
        Ok(())
    }

    /// Returns what was wrong on our map, of the sections that we've asked for again.
    pub fn on_sections(&mut self, entries: &[SectionReply]) -> Read<Vec<Mistake>> {
        let mut mistakes = Vec::new();
        for e in entries {
            let asked = self.doubts.get(&e.at).copied();
            let is_doubted = asked.is_some();
            if matches!(e.result, SECTION_FOUND | SECTION_OF_AIR)
                && let (Some(column), Some(bit)) = (self.place(e.at.x, e.at.z), bit_of(e.at.y))
            {
                self.awaited[column] &= !bit;
            }
            let section = match (e.result, e.payload) {
                (SECTION_FOUND, Some(payload)) => shared(payload, self.hashed)?,
                (SECTION_OF_AIR, _) if is_doubted => Arc::new(Section::One(air())),
                _ => {
                    self.stats.empty += 1;
                    continue;
                }
            };
            let Some(column) = self.place(e.at.x, e.at.z) else { continue };
            let is_fresh = |u: &&(Pos, i64)| section_of(u.0) == e.at && asked.is_some_and(|a| u.1 > a - SETTLE_TICKS);
            let fresh: Vec<_> = self.unsure.iter().filter(is_fresh).filter_map(|u| Some((u.0, self.state(u.0.x, u.0.y, u.0.z)?))).collect();
            if let Some(place) = usize::try_from(e.at.y - (MIN_Y >> 4)).ok().and_then(|i| self.columns[column].get_mut(i)) {
                if let Some(old) = place.as_ref().filter(|_| is_doubted) {
                    let corner = pos(e.at.x << 4, e.at.y << 4, e.at.z << 4);
                    let cells = (0..SIZE).filter(|&i| old.get(i) != section.get(i));
                    let differ = cells.map(|i| (i as i32, kind_of(old.get(i)).name, kind_of(section.get(i)).name)).filter(|(_, was, is)| was != is);
                    mistakes.extend(differ.map(|(i, was, is)| {
                        let at = pos(corner.x + (i >> 8), corner.y + (i & 15), corner.z + (i >> 4 & 15));
                        Mistake { at, was, is }
                    }));
                }
                // The answer may be older than what we've done since.
                *place = Some(section);
                self.stats.decoded += 1;
                for (at, ours) in fresh {
                    mistakes.retain(|m| m.at != at);
                    self.set(at, ours);
                }
            }
        }
        Ok(mistakes)
    }

    /// Asks the server again for what's around a place where we don't get on, as our map may be wrong there.
    pub fn doubt(&mut self, at: Pos, tick: i64, out: &mut Outbox) {
        for (dx, dy, dz) in (0..8).map(|i| (i & 1, i >> 1 & 1, i >> 2)) {
            let section = pos((at.x - 1 + dx * 2) >> 4, (at.y - 1 + dy * 3) >> 4, (at.z - 1 + dz * 2) >> 4);
            if self.doubts.get(&section).is_none_or(|&last| tick - last > DOUBT_TICKS) {
                self.ask_again(section, tick, out);
            }
        }
    }

    fn ask_again(&mut self, section: Pos, tick: i64, out: &mut Outbox) {
        self.doubts.insert(section, tick);
        out.push(send::subchunk_request(self.dimension, pos(section.x, 0, section.z), section.y..section.y + 1));
    }

    /// The server says what a block is now.
    pub fn on_block(&mut self, at: Pos, network_id: u32) {
        self.unsure.retain(|u| u.0 != at);
        if let Some(state) = data().state_of(network_id, self.hashed) {
            self.set(at, state);
        }
    }

    /// We've dug a block. We carry on as if it's gone, and the server mostly puts it back if it disagrees.
    pub fn dig(&mut self, at: Pos, tick: i64) {
        self.set_air(at);
        self.unsure.push((at, tick));
    }

    /// Expects a block that we've just put down, before the server says so.
    pub fn placed(&mut self, at: Pos, tick: i64) {
        self.set_named(at, "cobblestone");
        self.unsure.push((at, tick));
    }

    /// One in a few hundred of the blocks we dig is still there on the server, and it doesn't say so. So asks.
    pub fn check(&mut self, tick: i64, out: &mut Outbox) {
        while let Some(&(at, _)) = self.unsure.first().filter(|u| tick - u.1 >= CHECK_TICKS) {
            let section = section_of(at);
            // The rest of what we've done there gets its answer along with it, unless it's too fresh.
            self.unsure.retain(|u| section_of(u.0) != section || tick - u.1 < SETTLE_TICKS);
            self.ask_again(section, tick, out);
        }
        self.ask_for_late(tick, out);
    }

    /// A busy server sends some sections late, or says that it can't yet.
    fn ask_for_late(&mut self, tick: i64, out: &mut Outbox) {
        while let Some(&(x, z, _, times)) = self.late.front().filter(|l| tick - l.2 >= LATE_TICKS) {
            self.late.pop_front();
            let Some(column) = self.place(x, z) else { continue };
            let missing: Vec<i32> = (0..SECTIONS as i32).map(|i| i + (MIN_Y >> 4)).filter(|&y| bit_of(y).is_some_and(|b| self.awaited[column] & b != 0)).collect();
            if missing.is_empty() {
                continue;
            }
            if times >= MOST_ASKED {
                self.awaited[column] = 0;
                continue;
            }
            out.push(send::subchunk_request(self.dimension, pos(x, 0, z), missing.into_iter()));
            self.late.push_back((x, z, tick, times + 1));
        }
    }

    // ---- Changing it ----

    fn make_column(&mut self, x: i32, z: i32) -> usize {
        if self.columns.len() >= MOST {
            self.forget_far(x, z);
        }
        match self.places.entry((x, z)) {
            Entry::Occupied(e) => {
                let i = *e.get() as usize;
                self.columns[i] = Column::default();
                self.awaited[i] = 0;
                i
            }
            Entry::Vacant(e) => {
                e.insert(self.columns.len() as u32);
                self.columns.push(Column::default());
                self.awaited.push(0);
                self.columns.len() - 1
            }
        }
    }

    /// Keeps only the columns nearest to one.
    fn forget_far(&mut self, x: i32, z: i32) {
        let mut known: Vec<_> = self.places.drain().collect();
        known.sort_by_key(|&((cx, cz), _)| i64::from(cx - x).pow(2) + i64::from(cz - z).pow(2));
        known.truncate(KEPT);
        let mut old = std::mem::take(&mut self.columns);
        let awaited = std::mem::take(&mut self.awaited);
        for (place, i) in known {
            self.places.insert(place, self.columns.len() as u32);
            self.columns.push(std::mem::take(&mut old[i as usize]));
            self.awaited.push(awaited[i as usize]);
        }
        self.near = Near::default();
    }

    pub fn set(&mut self, at: Pos, state: u16) {
        let Some(column) = self.place(at.x >> 4, at.z >> 4) else { return };
        // It comes with the rest of its section.
        if self.is_awaited(column, at.y >> 4) {
            return;
        }
        let Some(section) = usize::try_from((at.y - MIN_Y) >> 4).ok().and_then(|i| self.columns[column].get_mut(i)) else { return };
        let section = section.get_or_insert_with(|| Arc::new(Section::One(air())));
        let i = cell(at.x, at.y, at.z);
        if section.get(i) != state {
            Arc::make_mut(section).set(i, state);
        }
    }

    /// Whether a section, by its height, is still to come.
    fn is_awaited(&self, column: usize, y: i32) -> bool {
        self.awaited[column] & bit_of(y).unwrap_or(0) != 0
    }

    pub fn set_air(&mut self, at: Pos) {
        self.set(at, air());
    }

    pub fn set_named(&mut self, at: Pos, name: &str) {
        if let Some(block) = data().block(name) {
            self.set(at, block.state);
        }
    }

    /// A made-up column with nothing in it, for trying things out without a server.
    pub fn add_empty(&mut self, x: i32, z: i32) {
        self.make_column(x, z);
    }

    // ---- Looking at it ----

    fn place(&self, x: i32, z: i32) -> Option<usize> {
        let near = &self.near.0[(x & 15 | (z & 15) << 4) as usize];
        let (nx, nz, i) = near.get();
        if nx == x && nz == z {
            return Some(i as usize);
        }
        let i = *self.places.get(&(x, z))?;
        near.set((x, z, i));
        Some(i as usize)
    }

    /// The state of the block at a place. None: we don't know that part of the map.
    pub fn state(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return None;
        }
        let column = self.place(x >> 4, z >> 4)?;
        match &self.columns[column][((y - MIN_Y) >> 4) as usize] {
            Some(s) => Some(s.get(cell(x, y, z))),
            None => (!self.is_awaited(column, y >> 4)).then(air),
        }
    }

    pub fn kind(&self, x: i32, y: i32, z: i32) -> Option<&'static Kind> {
        self.state(x, y, z).map(kind_of)
    }

    pub fn at(&self, p: Pos) -> Option<&'static Kind> {
        self.kind(p.x, p.y, p.z)
    }

    /// The number the server knows the block at a place by.
    pub fn network_id(&self, at: Pos) -> u32 {
        self.state(at.x, at.y, at.z).map_or(0, |s| data().network_id(s, self.hashed))
    }

    pub fn loaded(&self) -> usize {
        self.columns.len()
    }

    /// How far off the nearest of every kind of block is, going by which sections of the map have it. `away` gives the
    /// distance of a section from its lowest corner, or nothing for one to leave out.
    pub fn nearest_of_each(&self, away: impl Fn(Pos) -> Option<f64>) -> Vec<(&'static Kind, f64)> {
        let mut near = vec![f64::INFINITY; data().states.len()];
        for (&(cx, cz), &column) in &self.places {
            for (i, section) in self.columns[column as usize].iter().enumerate() {
                let Some(section) = section else { continue };
                let Some(away) = away(pos(cx * 16, MIN_Y + i as i32 * 16, cz * 16)) else { continue };
                for &state in section.states() {
                    let nearest = &mut near[usize::from(state)];
                    *nearest = nearest.min(away);
                }
            }
        }
        near.iter().enumerate().filter(|(_, d)| d.is_finite()).map(|(state, &d)| (kind_of(state as u16), d)).collect()
    }

    /// The nearest blocks that are wanted, closest first. Each section lists what's in it, so most of the map is
    /// passed over without looking.
    pub fn find(&self, wanted: impl Fn(&'static Kind) -> bool, from: Vec3, limit: usize) -> Vec<(Pos, f64)> {
        self.find_where(wanted, |_| true, from, limit)
    }

    /// The same, for those in places that will do.
    pub fn find_where(&self, wanted: impl Fn(&'static Kind) -> bool, will_do: impl Fn(Pos) -> bool, from: Vec3, limit: usize) -> Vec<(Pos, f64)> {
        let mut known: FxHashMap<u16, bool> = FxHashMap::default();
        let mut wanted = |state: u16| *known.entry(state).or_insert_with(|| wanted(kind_of(state)));
        let off = |c: i32, p: f64| (f64::from(c * 16) - p).max(p - f64::from(c * 16) - 16.0).max(0.0);
        let mut columns: Vec<_> = self.places.iter().map(|(&(x, z), &i)| (off(x, from.x).hypot(off(z, from.z)), x, z, i)).collect();
        columns.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut found: Vec<(Pos, f64)> = Vec::new();
        let sort = |found: &mut Vec<(Pos, f64)>| {
            found.sort_by(|a, b| a.1.total_cmp(&b.1));
            let mut room = limit;
            found.retain(|f| {
                let stays = room > 0 && will_do(f.0);
                room -= usize::from(stays);
                stays
            });
        };
        for (distance, cx, cz, column) in columns {
            if found.len() >= limit {
                sort(&mut found);
                if found.len() >= limit && found.last().is_none_or(|f| f.1 < distance) {
                    break;
                }
            }
            for (i, section) in self.columns[column as usize].iter().enumerate() {
                let Some(section) = section else { continue };
                if !section.states().iter().any(|&s| wanted(s)) {
                    continue;
                }
                let corner = pos(cx * 16, MIN_Y + i as i32 * 16, cz * 16);
                for c in 0..SIZE {
                    if wanted(section.get(c)) {
                        let c = c as i32;
                        let p = pos(corner.x + (c >> 8), corner.y + (c & 15), corner.z + (c >> 4 & 15));
                        found.push((p, far(p, from)));
                    }
                }
            }
        }
        sort(&mut found);
        found
    }
}

/// How far a block is. Up and down count for a little more.
fn far(p: Pos, from: Vec3) -> f64 {
    let (dx, dy, dz) = (f64::from(p.x) + 0.5 - from.x, (f64::from(p.y) + 0.5 - from.y) * 1.2, f64::from(p.z) + 0.5 - from.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} chunks, {} sections asked for, {} read, {} empty", self.chunks, self.requested, self.decoded, self.empty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    fn send_stone(map: &mut World) -> Vec<Mistake> {
        // One layer of one block: version 9, one layer, y 0, no bits.
        let stone = data().block("stone").unwrap().state;
        let mut payload = crate::proto::Writer::default();
        payload.u8(9).u8(1).u8(0).u8(1).zigzag32(data().network_id(stone, true) as i32);
        map.on_sections(&[SectionReply { at: pos(0, 0, 0), result: SECTION_FOUND, payload: Some(&payload.out) }]).unwrap()
    }

    /// A map of one section, all stone.
    fn rock() -> World {
        let mut map = World::new(0, true);
        map.add_empty(0, 0);
        send_stone(&mut map);
        map
    }

    #[test]
    fn a_doubt_finds_what_is_wrong_on_the_map() {
        let (mut map, mut out) = (rock(), Outbox::default());
        map.set_air(pos(3, 4, 5));
        map.doubt(pos(3, 4, 5), 1000, &mut out);
        let one = out.waiting.len();
        assert!(one > 0);
        map.doubt(pos(4, 4, 5), 1100, &mut out);
        assert_eq!(out.waiting.len(), one, "it has only just asked");
        assert_eq!(send_stone(&mut map), [Mistake { at: pos(3, 4, 5), was: "air", is: "stone" }]);
        assert_eq!(map.kind(3, 4, 5).unwrap().name, "stone");
        map.doubt(pos(0, 0, 0), 2000, &mut out);
        assert_eq!(out.waiting.len(), 9 * one, "in a corner it can be any of eight sections");
    }

    #[test]
    fn a_section_that_is_still_to_come_is_not_air() {
        let (mut map, mut out) = (World::new(0, true), Outbox::default());
        // Five sections, from y -64 up to y 16.
        map.on_chunk(0, 0, 0, Some(5), &[], 1000, &mut out).unwrap();
        let one = out.waiting.len();
        assert!(map.kind(3, 4, 5).is_none(), "nobody knows yet");
        assert_eq!(map.kind(3, 20, 5).unwrap().name, "air", "the server said there's nothing up there");
        map.set_air(pos(3, 4, 5));
        assert!(map.kind(3, 4, 5).is_none(), "and one block doesn't tell about the others");
        // It can't yet.
        map.on_sections(&[SectionReply { at: pos(0, 0, 0), result: 3, payload: None }]).unwrap();
        assert!(map.kind(3, 4, 5).is_none());
        map.check(1000 + LATE_TICKS - 1, &mut out);
        assert_eq!(out.waiting.len(), one);
        map.check(1000 + LATE_TICKS, &mut out);
        assert!(out.waiting.len() > one, "asks again");
        send_stone(&mut map);
        assert_eq!(map.kind(3, 4, 5).unwrap().name, "stone");
        assert!(map.kind(3, -4, 5).is_none(), "the one below is still to come");
        (2..20).for_each(|n| map.check(1000 + n * LATE_TICKS, &mut out));
        assert_eq!(map.kind(3, -4, 5).unwrap().name, "air", "it gives up at some point");
    }

    #[test]
    fn what_is_gone_from_a_section_is_not_counted_as_near() {
        let mut map = rock();
        let holds = |map: &World, name: &str| map.nearest_of_each(|_| Some(1.0)).iter().any(|(k, _)| k.name == name);
        map.set_named(pos(3, 4, 5), "obsidian");
        assert!(holds(&map, "obsidian") && holds(&map, "stone"));
        map.set_air(pos(3, 4, 5));
        assert!(!holds(&map, "obsidian") && holds(&map, "air"));
    }

    #[test]
    fn a_block_that_did_not_break_comes_back() {
        let (mut map, mut out) = (rock(), Outbox::default());
        map.dig(pos(3, 4, 5), 1000);
        map.dig(pos(3, 5, 5), 1015);
        map.check(1029, &mut out);
        assert!(out.waiting.is_empty(), "it may still say so itself");
        map.dig(pos(3, 6, 5), 1028);
        map.check(1030, &mut out);
        let one = out.waiting.len();
        assert!(one > 0);
        let back = send_stone(&mut map).into_iter().map(|m| m.at).collect::<Vec<_>>();
        assert_eq!(back, [pos(3, 4, 5), pos(3, 5, 5)]);
        assert_eq!(map.kind(3, 6, 5).unwrap().name, "air", "the server may not have got to this one");
        map.check(1058, &mut out);
        assert_eq!(out.waiting.len(), 2 * one);
    }

    #[test]
    fn blocks_that_will_not_do_do_not_hide_those_behind_them() {
        let found = rock().find_where(|k| k.name == "stone", |p| p.y < 5, vec3(8.0, 17.0, 8.0), 10);
        assert_eq!(found.len(), 10);
        assert!(found.iter().all(|f| f.0.y == 4));
    }

    #[test]
    fn a_change_on_one_map_stays_off_the_others() {
        let mut maps = [rock(), rock()];
        let section = |w: &World| Arc::as_ptr(w.columns[0][4].as_ref().unwrap());
        assert_eq!(section(&maps[0]), section(&maps[1]));
        maps[0].set_air(pos(3, 4, 5));
        assert_eq!(maps[0].kind(3, 4, 5).unwrap().name, "air");
        assert_eq!(maps[1].kind(3, 4, 5).unwrap().name, "stone");
        assert_eq!(maps[0].kind(3, 5, 5).unwrap().name, "stone");
    }

    #[test]
    fn a_long_way_on_the_far_end_is_forgotten() {
        let mut map = rock();
        for x in 1..MOST as i32 {
            map.add_empty(x, 0);
        }
        assert_eq!(map.kind(3, 4, 5).unwrap().name, "stone");
        map.set(pos(16 * 2990, 70, 3), data().block("dirt").unwrap().state);
        map.add_empty(MOST as i32, 0);
        assert_eq!(map.loaded(), KEPT + 1);
        assert!(map.kind(3, 4, 5).is_none());
        assert_eq!(map.kind(16 * 2990, 70, 3).unwrap().name, "dirt");
    }

    #[test]
    fn a_section_holds_more_kinds_than_fit_a_byte() {
        let mut s = Section::One(7);
        for i in 0..600 {
            s.set(i, i as u16 + 100);
        }
        assert!((0..600).all(|i| s.get(i) == i as u16 + 100));
        assert_eq!(s.get(4000), 7);
    }
}
