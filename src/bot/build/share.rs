//! Bots of one program that build the same thing share the ground: each goes where the most work is left for every
//! builder there, and those on one piece of ground take a strip of it each.

use std::sync::Mutex;

use super::parts::Part;
use crate::game::cuboid::Cuboid;
use crate::proto::Pos;

/// What's being built, and how far it is.
struct Site {
    what: String,
    /// In the order they began, with the ground each is on.
    builders: Vec<(String, Option<usize>)>,
    pieces: Vec<Piece>,
    /// Ground where something of somebody's stands.
    taken: Vec<usize>,
}

struct Piece {
    tile: usize,
    /// Blocks still to dig or put down, as far as we know.
    left: usize,
    done: bool,
}

static AT_WORK: Mutex<Vec<Site>> = Mutex::new(Vec::new());

fn at_work() -> std::sync::MutexGuard<'static, Vec<Site>> {
    AT_WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether somebody is building this just now.
pub fn is_begun(what: &str) -> bool {
    at_work().iter().any(|s| s.what == what)
}

/// Counts as at work on something until dropped.
pub struct Share {
    what: String,
    name: String,
}

/// `left`: how much work there is in each piece, for whoever is the first here.
pub fn join(what: String, name: &str, pieces: &[Part], left: &[usize]) -> Share {
    let share = Share { what, name: name.into() };
    let mut all = at_work();
    let builder = (share.name.clone(), None);
    if let Some(site) = all.iter_mut().find(|s| s.what == share.what) {
        site.builders.push(builder);
    } else {
        let piece = |(i, p): (usize, &Part)| Piece { tile: p.tile, left: left.get(i).copied().unwrap_or(1), done: false };
        let pieces = pieces.iter().enumerate().map(piece).collect();
        all.push(Site { what: share.what.clone(), builders: vec![builder], pieces, taken: Vec::new() });
    }
    share
}

impl Site {
    /// The first piece on some ground that isn't done.
    fn next_on(&self, tile: usize) -> Option<usize> {
        self.pieces.iter().position(|p| p.tile == tile && !p.done)
    }

    fn choose(&self, name: &str, aside: &[usize]) -> Option<usize> {
        let mut open = (0..self.pieces.len()).filter(|&i| !self.pieces[i].done && !aside.contains(&self.pieces[i].tile));
        // On its own a bot goes over all of the ground, layers at a time.
        if self.builders.len() == 1 {
            return open.next();
        }
        let mut best: Option<(f64, usize)> = None;
        for i in open {
            let tile = self.pieces[i].tile;
            if self.next_on(tile) != Some(i) {
                continue;
            }
            let left: usize = self.pieces.iter().filter(|p| p.tile == tile && !p.done).map(|p| p.left.max(1)).sum();
            let others = self.builders.iter().filter(|b| b.0 != name && b.1 == Some(tile)).count();
            let each = left as f64 / (others + 1) as f64;
            if best.is_none_or(|b| each > b.0) {
                best = Some((each, i));
            }
        }
        best.map(|b| b.1)
    }
}

impl Share {
    fn with<T>(&self, ask: impl FnOnce(&mut Site) -> T) -> T {
        ask(at_work().iter_mut().find(|s| s.what == self.what).expect("it's there for as long as we are"))
    }

    /// The piece we go to next, which others then count us as being on. `aside`: ground we don't want now.
    pub fn choose(&self, aside: &[usize]) -> Option<usize> {
        self.with(|site| {
            let chosen = site.choose(&self.name, aside);
            let tile = chosen.map(|i| site.pieces[i].tile);
            if let Some(me) = site.builders.iter_mut().find(|b| b.0 == self.name) {
                me.1 = tile;
            }
            chosen
        })
    }

    /// Which strip of some ground is ours, and into how many it's cut just now.
    pub fn team(&self, tile: usize) -> (i32, i32) {
        self.with(|site| {
            let on_it = site.builders.iter().filter(|b| b.1 == Some(tile));
            let mine = on_it.clone().position(|b| b.0 == self.name).unwrap_or(0);
            (mine as i32, on_it.count().max(1) as i32)
        })
    }

    /// What we've found to be left of a piece.
    pub fn note_left(&self, piece: usize, left: usize) {
        self.with(|site| site.pieces[piece].left = left);
    }

    pub fn note_done(&self, piece: usize) {
        self.with(|site| site.pieces[piece].done = true);
    }

    pub fn note_taken(&self, tile: usize) {
        self.with(|site| {
            site.pieces.iter_mut().filter(|p| p.tile == tile).for_each(|p| p.done = true);
            if !site.taken.contains(&tile) {
                site.taken.push(tile);
            }
        });
    }

    pub fn is_done(&self, piece: usize) -> bool {
        self.with(|site| site.pieces[piece].done)
    }

    pub fn is_all_done(&self) -> bool {
        self.with(|site| site.pieces.iter().all(|p| p.done))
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

impl Drop for Share {
    fn drop(&mut self) {
        let mut all = at_work();
        let Some(i) = all.iter().position(|s| s.what == self.what) else { return };
        if let Some(me) = all[i].builders.iter().position(|b| b.0 == self.name) {
            all[i].builders.remove(me);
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

    /// Two layers on each of so many pieces of ground.
    fn pieces(tiles: usize) -> Vec<Part> {
        let cell = Cuboid::new(pos(0, 0, 0), pos(1, 1, 1));
        (0..2 * tiles).map(|i| Part { fill: cell, clear: cell, tile: i % tiles }).collect()
    }

    #[test]
    fn each_builder_gets_a_strip_until_one_leaves() {
        let one = join("hut here".into(), "Ann", &pieces(1), &[]);
        let two = join("hut here".into(), "Bob", &pieces(1), &[]);
        let elsewhere = join("hut there".into(), "Cid", &pieces(1), &[]);
        [&one, &two, &elsewhere].into_iter().for_each(|s| assert_eq!(s.choose(&[]), Some(0)));
        assert_eq!((one.team(0), two.team(0), elsewhere.team(0)), ((0, 2), (1, 2), (0, 1)));
        drop(one);
        assert_eq!(two.team(0), (0, 1));
    }

    #[test]
    fn most_builders_go_where_most_is_left() {
        // Nothing on the first piece of ground, and nearly all of it on the last.
        let left = [0, 100, 900, 0, 0, 0];
        let all: Vec<Share> = (0..10).map(|i| join("base".into(), &format!("Bot{i}"), &pieces(3), &left)).collect();
        all.iter().for_each(|s| _ = s.choose(&[]));
        assert_eq!((all[0].team(0).1, all[0].team(1).1, all[0].team(2).1), (1, 1, 9), "nobody counts as one");
        // They all go on until there's nothing left anywhere.
        all[0].note_done(2);
        assert_eq!(all[0].choose(&[]), Some(1));
        [0, 1, 3, 4].into_iter().for_each(|i| all[1].note_done(i));
        assert_eq!((all[0].choose(&[]), all[0].choose(&[2]), all[0].is_all_done()), (Some(5), None, false));
        all[2].note_done(5);
        assert_eq!((all[0].choose(&[]), all[0].is_all_done()), (None, true));
    }

    #[test]
    fn one_alone_goes_over_the_ground_in_order() {
        let one = join("alone".into(), "Ann", &pieces(3), &[1, 5, 9, 1, 1, 1]);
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
