//! For the console's 3D view: the outsides of a building plan as flat rectangles, each as big as its colour allows, so that a
//! plan of hundreds of thousands of blocks stays light enough for a browser.

use super::map::colour_of;
use crate::game::blueprint::Blueprint;
use crate::game::data::data;
use crate::game::kind::kind_of;
use crate::proto::pos;

/// More rectangles than this would be too much for a browser.
const MOST: usize = 1_000_000;
/// Bytes for each: the lowest corner and the two lengths as pairs of bytes, the side, the colour and two to spare.
pub const EACH: usize = 16;

/// The sides, numbered as the game does: down, up, north, south, west, east. For each the way it faces (0 for x, 1 for y, 2
/// for z), whether that's towards higher numbers, and the two ways it stretches.
const SIDES: [(usize, bool, usize, usize); 6] =
    [(1, false, 0, 2), (1, true, 0, 2), (2, false, 0, 1), (2, true, 0, 1), (0, false, 2, 1), (0, true, 2, 1)];

/// For every block state a number for its block, or 0 if it isn't drawn: air, and small things such as torches and flowers.
fn drawn() -> Vec<u16> {
    let number = |s: u16| {
        let k = kind_of(s);
        if k.bulk || k.water || k.lava { data().states[usize::from(s)].block + 1 } else { 0 }
    };
    (0..data().states.len() as u16).map(number).collect()
}

/// All sides of blocks that don't touch another block. None: there are too many.
pub fn faces(plan: &Blueprint) -> Option<Vec<u8>> {
    let drawn = drawn();
    let size = [plan.size.x, plan.size.y, plan.size.z];
    let at = |c: [i32; 3]| plan.at(pos(c[0], c[1], c[2])).map_or(0, |s| drawn[usize::from(s)]);
    let mut out = Vec::new();
    for (side, &(way, is_up, across, along)) in SIDES.iter().enumerate() {
        let (wide, high) = (size[across] as usize, size[along] as usize);
        let mut open = vec![0u16; wide * high];
        for slice in 0..size[way] {
            for (i, cell) in open.iter_mut().enumerate() {
                let mut c = [0; 3];
                (c[way], c[across], c[along]) = (slice, (i % wide) as i32, (i / wide) as i32);
                *cell = at(c);
                c[way] += if is_up { 1 } else { -1 };
                if *cell != 0 && at(c) != 0 {
                    *cell = 0;
                }
            }
            for start in 0..open.len() {
                let block = open[start];
                if block == 0 {
                    continue;
                }
                let (u, v) = (start % wide, start / wide);
                let w = open[start..start + wide - u].iter().take_while(|&&b| b == block).count();
                let h = (v..high).take_while(|row| open[row * wide + u..][..w].iter().all(|&b| b == block)).count();
                (v..v + h).for_each(|row| open[row * wide + u..][..w].fill(0));
                if out.len() >= MOST * EACH {
                    return None;
                }
                let mut c = [0; 3];
                (c[way], c[across], c[along]) = (slice, u as i32, v as i32);
                for n in [c[0], c[1], c[2], w as i32, h as i32] {
                    out.extend((n as u16).to_le_bytes());
                }
                let [r, g, b, _] = colour_of(data().blocks[usize::from(block - 1)].state, 1.0);
                out.extend([side as u8, r, g, b, 0, 0]);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> u16 {
        data().block(name).unwrap().state
    }

    #[test]
    fn joins_what_lies_flat_and_leaves_out_what_is_hidden() {
        let mut plan = Blueprint::new(pos(3, 2, 2));
        for (x, z) in (0..3).flat_map(|x| (0..2).map(move |z| (x, z))) {
            plan.set(pos(x, 0, z), named("stone"));
        }
        assert_eq!(faces(&plan).unwrap().len(), 6 * EACH, "a slab has six sides");
        plan.set(pos(1, 1, 1), named("gold_block"));
        plan.set(pos(0, 1, 0), named("torch"));
        let found = faces(&plan).unwrap();
        let tops: Vec<&[u8]> = found.chunks(EACH).filter(|f| f[10] == 1).collect();
        // The stone's top has a hole in it now, and the gold has five sides of its own.
        let covered: usize = tops.iter().filter(|f| f[2] == 0).map(|f| usize::from(f[6]) * usize::from(f[8])).sum();
        assert_eq!((covered, found.chunks(EACH).filter(|f| f[2] == 1).count()), (5, 5));
        let gold = colour_of(named("gold_block"), 1.0);
        assert!(found.chunks(EACH).filter(|f| f[2] == 1).all(|f| f[11..14] == gold[..3]));
    }
}
