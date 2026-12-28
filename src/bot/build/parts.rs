//! A plan that's wider than what the server shows, or too big to go through in one tick, is built a piece at a time.

use crate::game::cuboid::Cuboid;
use crate::proto::{Pos, pos};

/// The longest side of a piece of ground that's worked on in one go. The server shows at least five chunks around us, so
/// a piece of this size is in view from its middle.
pub const WIDE: i32 = 48;
/// A plan with no more cells than this is done in one piece.
const SMALL: i64 = 150_000;
/// Layers of a tall plan that go up on every piece of ground before the next ones are begun.
pub const BAND: i32 = 5;

/// A piece of a plan, in the plan's own counting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Where blocks are put down.
    pub fill: Cuboid,
    /// Where blocks in the way are taken out: with the first layers of a piece of ground, everything above them too. With
    /// the last ones all of it once more, for the scaffolding that's still there.
    pub clear: Cuboid,
    /// Which piece of ground it's on.
    pub tile: usize,
}

/// The pieces in the order they're built: layers at a time, going back and forth over the ground.
pub fn split(size: Pos) -> Vec<Part> {
    let whole = Cuboid::new(pos(0, 0, 0), size);
    let cells = i64::from(size.x) * i64::from(size.y) * i64::from(size.z);
    if size.x <= WIDE && size.z <= WIDE && cells <= SMALL {
        return vec![Part { fill: whole, clear: whole, tile: 0 }];
    }
    let (across, along) = (pieces(size.x, WIDE), pieces(size.z, WIDE));
    let mut tiles = Vec::new();
    for (row, &(z, deep)) in along.iter().enumerate() {
        let mut line: Vec<(i32, i32, i32, i32)> = across.iter().map(|&(x, wide)| (x, wide, z, deep)).collect();
        if row % 2 == 1 {
            line.reverse();
        }
        tiles.extend(line);
    }
    let bands = pieces(size.y, BAND);
    let mut parts = Vec::new();
    for (level, &(y, high)) in bands.iter().enumerate() {
        for (tile, &(x, wide, z, deep)) in tiles.iter().enumerate() {
            let fill = Cuboid::new(pos(x, y, z), pos(wide, high, deep));
            let clear = if level == 0 || level + 1 == bands.len() { Cuboid::new(pos(x, 0, z), pos(wide, size.y, deep)) } else { fill };
            parts.push(Part { fill, clear, tile });
        }
    }
    parts
}

/// A length cut into as few pieces of at most `most` as will do, about as long as each other: where each begins, and how
/// long it is.
fn pieces(length: i32, most: i32) -> Vec<(i32, i32)> {
    let count = (length + most - 1) / most;
    (0..count).map(|i| (i * length / count, (i + 1) * length / count - i * length / count)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_plan_is_one_piece() {
        let parts = split(pos(48, 20, 30));
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].fill.min, parts[0].fill.max), (pos(0, 0, 0), pos(47, 19, 29)));
    }

    #[test]
    fn a_wide_and_tall_one_is_cut_both_ways_and_covers_every_cell_once() {
        let size = pos(100, 60, 100);
        let parts = split(size);
        assert_eq!(parts.len(), 9 * 12);
        let cells: i64 = parts.iter().map(|p| p.fill.cells().count() as i64).sum();
        assert_eq!(cells, 100 * 60 * 100);
        assert!(parts.iter().all(|p| p.fill.max.x - p.fill.min.x < WIDE && p.fill.max.z - p.fill.min.z < WIDE));
        // All the ground first, a band high, then the next band.
        assert!(parts[..9].iter().all(|p| p.fill.min.y == 0 && p.clear.max.y == 59));
        assert!(parts[9..99].iter().all(|p| p.fill.min.y > 0 && p.clear == p.fill));
        assert!(parts[99..].iter().all(|p| p.fill.max.y == 59 && p.clear.min.y == 0), "the scaffolding goes at the end");
        // Back and forth: the second row starts where the first ended.
        assert_eq!(parts[3].fill.min.x, parts[2].fill.min.x);
    }

    #[test]
    fn a_tall_narrow_one_is_cut_into_layers() {
        let parts = split(pos(40, 100, 40));
        assert_eq!(parts.len(), 20);
        assert!(parts.iter().all(|p| p.tile == 0));
    }
}
