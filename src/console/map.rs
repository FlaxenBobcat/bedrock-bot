//! The land the bots have seen, for the console's map. It's kept in files, a square of 256 by 256 blocks in each, and
//! handed to the page as pictures with a pixel for every block.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rustc_hash::FxHashMap;
use serde_json::{Value, json};

use crate::bot::survey::{Chunk, Scout, Sightings};
use crate::game::data::data;
use crate::game::ground::{COLUMNS, Ground, SIDE, UNSEEN};
use crate::game::kind::kind_of;

/// Blocks along the side of a square, and in all of it.
const WIDE: i32 = 256;
const ALL: usize = (WIDE * WIDE) as usize;
/// How many blocks a pixel of the small pictures stands for, each way.
const COARSE: i32 = 4;
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// A square nobody has asked for in this long is only in its file.
const IDLE: Duration = Duration::from_secs(60);
/// The first letters of a file, and the form it has.
const MARK: &[u8; 4] = b"BBM1";
/// The widest piece of land that's asked about at once, each way.
pub const WIDEST: i32 = 1024;
/// The most columns of a piece of land for the 3D view, each way.
pub const WIDEST_RELIEF: i32 = 640;

/// The colour of each block on the map. Made by tools/gen-pictures.js.
static COLOURS: LazyLock<Vec<[u8; 3]>> = LazyLock::new(|| {
    let mut text = Vec::new();
    GzDecoder::new(&include_bytes!("../../assets/data/colours.json.gz")[..]).read_to_end(&mut text).expect("the colours are packed well");
    let list: FxHashMap<String, String> = serde_json::from_slice(&text).expect("the colours are JSON");
    let read = |hex: &String| u32::from_str_radix(hex, 16).ok().map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    data().blocks.iter().map(|b| list.get(&b.name).and_then(read).unwrap_or([127, 127, 127])).collect()
});

/// Where a square is: which server's folder, which dimension, and its place in squares.
type Spot = (String, i32, i32, i32);

struct Square {
    /// For each column the block on top, by its place in the game's list, its height and the depth of the water.
    block: Vec<u16>,
    height: Vec<i16>,
    depth: Vec<u8>,
    is_saved: bool,
    used: Instant,
}

impl Default for Square {
    fn default() -> Self {
        Square { block: vec![0; ALL], height: vec![UNSEEN; ALL], depth: vec![0; ALL], is_saved: true, used: Instant::now() }
    }
}

fn place(x: i32, z: i32) -> usize {
    (z.rem_euclid(WIDE) * WIDE + x.rem_euclid(WIDE)) as usize
}

impl Square {
    /// Takes over a chunk. Returns whether anything in it was new.
    fn take(&mut self, chunk: &Chunk, ground: &Ground) -> bool {
        let mut is_new = false;
        for i in (0..COLUMNS).filter(|&i| ground.height[i] != UNSEEN) {
            let at = place(chunk.x * SIDE + i as i32 % SIDE, chunk.z * SIDE + i as i32 / SIDE);
            let new = (ground.block[i], ground.height[i], ground.depth[i]);
            if (self.block[at], self.height[at], self.depth[at]) != new {
                (self.block[at], self.height[at], self.depth[at]) = new;
                is_new = true;
            }
        }
        self.is_saved &= !is_new;
        is_new
    }

    /// The blocks go by their names, as their places in the list change with the game's version.
    fn pack(&self) -> std::io::Result<Vec<u8>> {
        let mut names: Vec<u16> = Vec::new();
        let mut of = FxHashMap::default();
        let mut blocks = Vec::with_capacity(ALL * 2);
        for &block in &self.block {
            let n = *of.entry(block).or_insert_with(|| {
                names.push(block);
                names.len() as u16 - 1
            });
            blocks.extend(n.to_le_bytes());
        }
        let names: Vec<&str> = names.iter().map(|&b| data().blocks[usize::from(b)].name.as_str()).collect();
        let names = names.join("\n");
        let mut out = GzEncoder::new(MARK.to_vec(), Compression::fast());
        out.write_all(&(names.len() as u32).to_le_bytes())?;
        out.write_all(names.as_bytes())?;
        out.write_all(&blocks)?;
        out.write_all(&self.height.iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>())?;
        out.write_all(&self.depth)?;
        out.finish()
    }

    /// None: it isn't one of our files, or it's broken.
    fn unpack(file: &[u8]) -> Option<Square> {
        let mut all = Vec::new();
        GzDecoder::new(file.strip_prefix(MARK)?).read_to_end(&mut all).ok()?;
        let (length, rest) = all.split_first_chunk::<4>()?;
        let (names, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        if rest.len() != ALL * 5 {
            return None;
        }
        let (blocks, rest) = rest.split_at(ALL * 2);
        let (heights, depths) = rest.split_at(ALL * 2);
        let pairs = |bytes: &[u8]| bytes.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)).collect::<Vec<u16>>();
        let index: FxHashMap<&str, u16> = data().blocks.iter().enumerate().map(|(i, b)| (b.name.as_str(), i as u16)).collect();
        // A block the game no longer has shows as stone.
        let known: Vec<u16> = std::str::from_utf8(names).ok()?.split('\n').map(|n| *index.get(n).or(index.get("stone")).unwrap_or(&0)).collect();
        let block = pairs(blocks).into_iter().map(|n| known.get(usize::from(n)).copied()).collect::<Option<Vec<u16>>>()?;
        Some(Square { block, height: pairs(heights).into_iter().map(|h| h as i16).collect(), depth: depths.to_vec(), ..Default::default() })
    }

    /// The colour of a column. `north`: the height of the one north of it, as a slope that way is in the light.
    fn colour(&self, at: usize, north: i16) -> [u8; 4] {
        let height = self.height[at];
        if height == UNSEEN {
            return [0; 4];
        }
        let depth = self.depth[at];
        let light = if depth > 0 {
            1.0 - 0.45 * (f32::from(depth.min(24)) / 24.0)
        } else if north == UNSEEN || north == height {
            0.88
        } else {
            if height > north { 1.0 } else { 0.74 }
        };
        shaded(self.block[at], light)
    }
}

/// The colour of a block state, darker or lighter.
pub(super) fn colour_of(state: u16, light: f32) -> [u8; 4] {
    shaded(data().states[usize::from(state)].block, light)
}

fn shaded(block: u16, light: f32) -> [u8; 4] {
    let [r, g, b] = COLOURS[usize::from(block)].map(|c| (f32::from(c) * light) as u8);
    [r, g, b, 255]
}

pub(super) fn png_of(pixels: &[[u8; 4]], wide: i32, high: i32) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, wide as u32, high as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(pixels.as_flattened()).ok()?;
    writer.finish().ok()?;
    Some(png)
}

fn millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(1, |t| t.as_millis() as u64)
}

/// A server's address as the name of a folder.
fn folder_name(server: &str) -> String {
    server.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') { c } else { '_' }).collect()
}

#[derive(Default)]
struct Kept {
    squares: FxHashMap<Spot, Square>,
    /// For every square there is, when it last changed. Read from the files' times first.
    changed: BTreeMap<Spot, u64>,
    /// The servers whose files we've looked through.
    looked: Vec<String>,
    saved: Option<Instant>,
}

/// All of the land. Its work goes on threads of its own, as reading files and making pictures takes a while.
pub struct Atlas {
    folder: PathBuf,
    sightings: Arc<Sightings>,
    kept: Mutex<Kept>,
}

impl Atlas {
    /// It's kept in a folder of its own in this one.
    pub fn new(folder: &Path) -> Arc<Atlas> {
        Arc::new(Atlas { folder: folder.join(".map"), sightings: Arc::default(), kept: Mutex::default() })
    }

    /// For a bot, to tell what it sees.
    pub fn scout(&self, server: &str) -> Scout {
        Scout { server: server.into(), sightings: self.sightings.clone() }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn file(&self, (server, dimension, x, z): &Spot) -> PathBuf {
        self.folder.join(server).join(dimension.to_string()).join(format!("{x}.{z}.map"))
    }

    /// Finds out which squares there are of a server.
    fn look_through(&self, kept: &mut Kept, server: &str) {
        if kept.looked.iter().any(|s| s == server) {
            return;
        }
        kept.looked.push(server.into());
        for dimension in 0..3 {
            for entry in fs::read_dir(self.folder.join(server).join(dimension.to_string())).into_iter().flatten().flatten() {
                let name = entry.file_name();
                let at = name.to_str().and_then(|n| n.strip_suffix(".map")?.split_once('.'));
                let Some((x, z)) = at.and_then(|(x, z)| Some((x.parse().ok()?, z.parse().ok()?))) else { continue };
                let changed = entry.metadata().and_then(|m| m.modified()).map_or(1, millis);
                kept.changed.entry((server.into(), dimension, x, z)).or_insert(changed);
            }
        }
    }

    /// A square, from its file if need be. None: there isn't one.
    fn square<'a>(&self, kept: &'a mut Kept, spot: &Spot) -> Option<&'a mut Square> {
        if !kept.squares.contains_key(spot) {
            if !kept.changed.contains_key(spot) {
                return None;
            }
            let square = fs::read(self.file(spot)).ok().and_then(|f| Square::unpack(&f)).unwrap_or_default();
            kept.squares.insert(spot.clone(), square);
        }
        let square = kept.squares.get_mut(spot)?;
        square.used = Instant::now();
        Some(square)
    }

    /// Takes in what the bots have seen since the last time, and saves it now and then. `at_once`: now.
    pub fn keep_up(&self, at_once: bool) -> Result<(), String> {
        let fresh = self.sightings.fetch();
        let mut guard = self.kept();
        let kept = &mut *guard;
        for (chunk, ground) in fresh {
            let server = folder_name(&chunk.server);
            self.look_through(kept, &server);
            let spot = (server, chunk.dimension, (chunk.x * SIDE).div_euclid(WIDE), (chunk.z * SIDE).div_euclid(WIDE));
            if !kept.changed.contains_key(&spot) {
                kept.changed.insert(spot.clone(), 0);
                kept.squares.insert(spot.clone(), Square::default());
            }
            if self.square(kept, &spot).is_some_and(|s| s.take(&chunk, &ground)) {
                kept.changed.insert(spot, millis(SystemTime::now()));
            }
        }
        if !at_once && kept.saved.get_or_insert_with(Instant::now).elapsed() < SAVE_EVERY {
            return Ok(());
        }
        kept.saved = Some(Instant::now());
        let mut result = Ok(());
        for (spot, square) in kept.squares.iter_mut().filter(|s| !s.1.is_saved) {
            let file = self.file(spot);
            let saved = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| crate::replace_file(&file, square.pack()?));
            match saved {
                Ok(()) => square.is_saved = true,
                Err(e) => result = Err(format!("Could not save the map: {e}")),
            }
        }
        kept.squares.retain(|_, s| !s.is_saved || s.used.elapsed() < IDLE);
        result
    }

    /// Forgets all the land of a server. What the bots have in view comes back at once.
    pub fn wipe(&self, server: &str) -> std::io::Result<()> {
        let server = folder_name(server);
        let mut kept = self.kept();
        match fs::remove_dir_all(self.folder.join(&server)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        kept.squares.retain(|spot, _| spot.0 != server);
        kept.changed.retain(|spot, _| spot.0 != server);
        self.sightings.wipe();
        Ok(())
    }

    // ---- For the page ----

    /// Which squares there are in a dimension, and when each last changed.
    pub fn squares(&self, server: &str, dimension: i32) -> Value {
        let server = folder_name(server);
        let mut kept = self.kept();
        self.look_through(&mut kept, &server);
        let ours = kept.changed.iter().filter(|(s, _)| s.0 == server && s.1 == dimension);
        json!(ours.map(|(s, changed)| (s.2, s.3, changed)).collect::<Vec<_>>())
    }

    /// The picture of a square.
    pub fn picture(&self, server: &str, dimension: i32, x: i32, z: i32) -> Option<Vec<u8>> {
        let mut kept = self.kept();
        let pixels = self.paint(&mut kept, &(folder_name(server), dimension, x, z))?;
        drop(kept);
        png_of(&pixels, WIDE, WIDE)
    }

    /// The picture of 4 by 4 squares, with a pixel for 4 by 4 blocks.
    pub fn small_picture(&self, server: &str, dimension: i32, x: i32, z: i32) -> Option<Vec<u8>> {
        let mut pixels = vec![[0u8; 4]; ALL];
        let (server, part) = (folder_name(server), WIDE / COARSE);
        for (dx, dz) in (0..COARSE).flat_map(|dx| (0..COARSE).map(move |dz| (dx, dz))) {
            // One at a time, so that whoever else wants the map gets a turn.
            let mut kept = self.kept();
            let Some(square) = self.paint(&mut kept, &(server.clone(), dimension, x * COARSE + dx, z * COARSE + dz)) else { continue };
            drop(kept);
            for (px, pz) in (0..part).flat_map(|px| (0..part).map(move |pz| (px, pz))) {
                let cells = (0..COARSE * COARSE).map(|i| square[place(px * COARSE + i % COARSE, pz * COARSE + i / COARSE)]);
                let (mut sum, mut seen) = ([0u32; 3], 0);
                for c in cells.filter(|c| c[3] > 0) {
                    (0..3).for_each(|i| sum[i] += u32::from(c[i]));
                    seen += 1;
                }
                if let Some([r, g, b]) = (seen > 0).then(|| sum.map(|s| (s / seen) as u8)) {
                    pixels[place(dx * part + px, dz * part + pz)] = [r, g, b, 255];
                }
            }
        }
        png_of(&pixels, WIDE, WIDE)
    }

    fn paint(&self, kept: &mut Kept, spot: &Spot) -> Option<Vec<[u8; 4]>> {
        let (server, dimension, x, z) = spot;
        let last_row = ALL - WIDE as usize;
        let beyond = self.square(kept, &(server.clone(), *dimension, *x, z - 1)).map(|s| s.height[last_row..].to_vec());
        let square = self.square(kept, spot)?;
        let north = |at: usize| match at.checked_sub(WIDE as usize) {
            Some(north) => square.height[north],
            None => beyond.as_ref().map_or(UNSEEN, |row| row[at]),
        };
        Some((0..ALL).map(|at| square.colour(at, north(at))).collect())
    }

    /// The land as the 3D view needs it, row by row from the north west: for each column its height as two bytes, and its
    /// colour as three. `step`: how far the columns are apart. `UNSEEN` is the height of those nobody has seen.
    pub fn relief(&self, server: &str, dimension: i32, from: (i32, i32), size: (i32, i32), step: i32) -> Vec<u8> {
        let server = folder_name(server);
        let mut out = [UNSEEN.to_le_bytes()[0], UNSEEN.to_le_bytes()[1], 0, 0, 0].repeat((size.0 * size.1) as usize);
        let place_of = |i: i32, from: i32| from + i * step;
        self.look_through(&mut self.kept(), &server);
        let mut done = 0;
        while done < size.1 {
            // As many rows as lie in the same squares. In between, whoever else wants the map gets a turn.
            let row = place_of(done, from.1).div_euclid(WIDE);
            let rows = (done..size.1).take_while(|&j| place_of(j, from.1).div_euclid(WIDE) == row).count() as i32;
            let mut kept = self.kept();
            let mut i = 0;
            while i < size.0 {
                let column = place_of(i, from.0).div_euclid(WIDE);
                let columns = (i..size.0).take_while(|&i| place_of(i, from.0).div_euclid(WIDE) == column).count() as i32;
                if let Some(square) = self.square(&mut kept, &(server.clone(), dimension, column, row)) {
                    for (i, j) in (done..done + rows).flat_map(|j| (i..i + columns).map(move |i| (i, j))) {
                        let at = place(place_of(i, from.0), place_of(j, from.1));
                        // (as if the land were flat, since the view shades its slopes itself)
                        let [r, g, b, _] = square.colour(at, i16::MIN + 1);
                        let [low, high] = square.height[at].to_le_bytes();
                        out[(j * size.0 + i) as usize * 5..][..5].copy_from_slice(&[low, high, r, g, b]);
                    }
                }
                i += columns;
            }
            done += rows;
        }
        out
    }

    /// What's at a place, or how high a piece of land is.
    pub fn ground(&self, server: &str, dimension: i32, from: (i32, i32), to: (i32, i32)) -> Value {
        let server = folder_name(server);
        let mut kept = self.kept();
        self.look_through(&mut kept, &server);
        let mut column = |x: i32, z: i32| {
            let spot = (server.clone(), dimension, x.div_euclid(WIDE), z.div_euclid(WIDE));
            let (square, at) = (self.square(&mut kept, &spot)?, place(x, z));
            (square.height[at] != UNSEEN).then(|| (square.block[at], square.height[at]))
        };
        if from == to {
            let Some((block, height)) = column(from.0, from.1) else { return json!({ "seen": 0 }) };
            let block = &data().blocks[usize::from(block)];
            let k = kind_of(block.state);
            // Where a bot can stand on it. In a tree or on a lake, anywhere in that column will do.
            let is_floor = k.solid && !k.leaves && !k.name.ends_with("_log");
            return json!({ "seen": 1, "name": block.name.replace('_', " "), "low": height, "high": height, "feet": is_floor.then_some(height + 1) });
        }
        let mut heights = Vec::new();
        for (x, z) in (from.0..=to.0).flat_map(|x| (from.1..=to.1).map(move |z| (x, z))) {
            let Some((_, height)) = column(x, z) else { continue };
            heights.push(height);
        }
        heights.sort_unstable();
        // "mid": half of it is lower.
        json!({ "seen": heights.len(), "low": heights.first(), "mid": heights.get(heights.len() / 2), "high": heights.last() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = "127.0.0.1:19132";

    fn named(name: &str) -> u16 {
        data().blocks.iter().position(|b| b.name == name).unwrap() as u16
    }

    fn flat(name: &str, height: i16) -> Box<Ground> {
        Box::new(Ground { block: [named(name); COLUMNS], height: [height; COLUMNS], depth: [0; COLUMNS] })
    }

    fn atlas(name: &str) -> Arc<Atlas> {
        let folder = std::env::temp_dir().join(format!("bedrock-bot-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        Atlas::new(&folder)
    }

    fn show(atlas: &Atlas, x: i32, z: i32, ground: Box<Ground>) {
        atlas.sightings.add(Chunk { server: SERVER.into(), dimension: 0, x, z }, ground);
    }

    #[test]
    fn what_was_seen_is_still_there_the_next_time() {
        let first = atlas("map");
        show(&first, -1, 0, flat("sand", 62));
        show(&first, 40, 0, flat("grass_block", 70));
        first.keep_up(true).unwrap();
        let next = Atlas { folder: first.folder.clone(), sightings: Arc::default(), kept: Mutex::default() };
        let squares = next.squares(SERVER, 0);
        assert_eq!((&squares[0][0], &squares[1][0]), (&json!(-1), &json!(2)));
        assert_eq!(next.squares(SERVER, 1), json!([]));
        let sand = next.ground(SERVER, 0, (-16, 15), (-16, 15));
        assert_eq!(sand, json!({ "seen": 1, "name": "sand", "low": 62, "high": 62, "feet": 63 }));
        assert_eq!(next.ground(SERVER, 0, (-17, 0), (-17, 0)), json!({ "seen": 0 }));
        assert_eq!(next.ground(SERVER, 0, (-20, 0), (-15, 9)), json!({ "seen": 20, "low": 62, "mid": 62, "high": 62 }));
        assert!(next.picture(SERVER, 0, 2, 0).is_some() && next.small_picture(SERVER, 0, 0, 0).is_some());
        assert_eq!(next.picture(SERVER, 0, 9, 9), None);
        next.wipe(SERVER).unwrap();
        assert_eq!((next.squares(SERVER, 0), next.folder.join("127.0.0.1_19132").exists()), (json!([]), false));
        let _ = fs::remove_dir_all(first.folder.parent().unwrap());
    }

    #[test]
    fn tells_how_the_land_lies() {
        let atlas = atlas("map-relief");
        show(&atlas, -1, 0, flat("sand", 62));
        show(&atlas, 0, 0, flat("stone", 70));
        atlas.keep_up(false).unwrap();
        let relief = atlas.relief(SERVER, 0, (-20, 0), (12, 2), 4);
        let height = |i: usize| i16::from_le_bytes([relief[i * 5], relief[i * 5 + 1]]);
        let heights: Vec<i16> = (0..12).map(height).collect();
        assert_eq!(heights, [UNSEEN, 62, 62, 62, 62, 70, 70, 70, 70, UNSEEN, UNSEEN, UNSEEN]);
        assert_eq!((relief.len(), &relief[7..10]), (12 * 2 * 5, &colour_of(data().block("sand").unwrap().state, 1.0)[..3]));
    }

    #[test]
    fn only_a_change_makes_a_new_picture() {
        let atlas = atlas("map-change");
        let mut square = Square::default();
        let chunk = Chunk { server: SERVER.into(), dimension: 0, x: 0, z: 0 };
        assert!(square.take(&chunk, &flat("dirt", 5)));
        assert!(!square.take(&chunk, &flat("dirt", 5)));
        // What isn't seen this time stays as it was.
        let mut part = flat("dirt", UNSEEN);
        assert!(!square.take(&chunk, &part));
        part.height[0] = 6;
        assert!(square.take(&chunk, &part));
        assert_eq!((square.height[0], square.height[1]), (6, 5));
        drop(atlas);
    }

    #[test]
    fn slopes_and_deep_water_are_shaded() {
        let mut square = Square::default();
        square.take(&Chunk { server: SERVER.into(), dimension: 0, x: 0, z: 0 }, &flat("stone", 60));
        let light = |north: i16| square.colour(0, north)[0];
        assert!(light(59) > light(60) && light(60) > light(61));
        assert_eq!(square.colour(place(200, 200), 60), [0; 4], "nothing is known there");
    }

    #[test]
    fn a_broken_file_is_not_taken_for_a_map() {
        let packed = Square::default().pack().unwrap();
        assert!(Square::unpack(&packed).is_some());
        assert!(Square::unpack(&packed[..packed.len() / 2]).is_none() && Square::unpack(b"nonsense").is_none());
    }

    #[test]
    fn most_blocks_have_a_colour() {
        let grey = COLOURS.iter().filter(|&&c| c == [127, 127, 127]).count();
        assert!(grey * 5 < COLOURS.len(), "{grey} of {}", COLOURS.len());
    }

    #[test]
    fn an_address_becomes_a_plain_folder() {
        assert_eq!(folder_name("../a:1"), ".._a_1");
        assert_eq!(folder_name("[::1]:19132"), "___1__19132");
    }
}
