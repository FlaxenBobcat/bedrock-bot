//! Bots of one program that build the same thing take a strip of it each.

use std::sync::Mutex;

use crate::game::cuboid::Cuboid;
use crate::proto::Pos;

/// Who is building what, in the order they began.
static AT_WORK: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn at_work() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
    AT_WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counts as at work on something until dropped.
pub struct Share {
    what: String,
    name: String,
}

pub fn join(what: String, name: &str) -> Share {
    let share = Share { what, name: name.into() };
    at_work().push((share.what.clone(), share.name.clone()));
    share
}

impl Share {
    /// Which of the strips is ours, and into how many it's cut just now.
    pub fn part(&self) -> (i32, i32) {
        let all = at_work();
        let builders = all.iter().filter(|b| b.0 == self.what);
        let mine = builders.clone().position(|b| b.1 == self.name).unwrap_or(0);
        (mine as i32, builders.count().max(1) as i32)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut all = at_work();
        if let Some(i) = all.iter().position(|b| b.0 == self.what && b.1 == self.name) {
            all.remove(i);
        }
    }
}

/// Whether a piece of ground is ours, as one of so many builders on so many pieces. With more builders than pieces, some
/// share one.
pub fn is_ours(tile: usize, tiles: usize, (me, all): (i32, i32)) -> bool {
    let (me, all) = (me as usize, all as usize);
    if all <= tiles { tile % all == me } else { me % tiles == tile }
}

/// Which strip of a piece of ground of ours is for us, and into how many it's cut.
pub fn team(tile: usize, tiles: usize, (me, all): (i32, i32)) -> (i32, i32) {
    let tiles = tiles as i32;
    if all <= tiles { (0, 1) } else { (me / tiles, all / tiles + i32::from((tile as i32) < all % tiles)) }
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
    fn each_builder_gets_a_strip_until_one_leaves() {
        let one = join("hut here".into(), "Ann");
        let two = join("hut here".into(), "Bob");
        let elsewhere = join("hut there".into(), "Cid");
        assert_eq!((one.part(), two.part(), elsewhere.part()), ((0, 2), (1, 2), (0, 1)));
        drop(one);
        assert_eq!(two.part(), (0, 1));
    }

    #[test]
    fn nobody_is_left_without_ground() {
        for (tiles, all) in [(1, 1), (1, 5), (36, 48), (36, 7), (4, 4), (3, 8)] {
            let mut strips = vec![Vec::new(); tiles];
            for me in 0..all {
                let mine: Vec<usize> = (0..tiles).filter(|&t| is_ours(t, tiles, (me, all))).collect();
                assert!(!mine.is_empty(), "{me} of {all} on {tiles}");
                mine.into_iter().for_each(|t| strips[t].push(team(t, tiles, (me, all))));
            }
            for shares in strips {
                let whole: Vec<(i32, i32)> = (0..shares.len() as i32).map(|i| (i, shares.len() as i32)).collect();
                assert_eq!(shares, whole, "{all} on {tiles}");
            }
        }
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
