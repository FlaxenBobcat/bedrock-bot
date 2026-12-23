//! What can be seen from where. A player can only hit and click a block that's in view, so neither do we.

use super::data::Box6;
use super::kind::{Kind, boxes_at};
use super::world::World;
use crate::proto::{Pos, Vec3, pos, vec3};

/// A point on a block that's in view, and the side it's on: 0 bottom, 1 top, 2 -z, 3 +z, 4 -x, 5 +x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub side: u8,
    pub at: Vec3,
}

const WHOLE: Box6 = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
/// Where to look on a side: its middle first, and then close to its corners.
const SPOTS: [(f64, f64); 5] = [(0.5, 0.5), (0.1, 0.9), (0.9, 0.9), (0.1, 0.1), (0.9, 0.1)];

/// Whether the line from `a` to `b` goes through a box, before it has got to `b`.
fn crosses(a: [f64; 3], b: [f64; 3], corner: [f64; 3], shape: &Box6) -> bool {
    let (mut enter, mut leave) = (0.0f64, 1.0f64 - 1e-6);
    for i in 0..3 {
        // A fence reaches higher for a body than for a look.
        let (low, high) = (corner[i] + shape[i], corner[i] + shape[i + 3].min(1.0));
        let along = b[i] - a[i];
        if along.abs() < 1e-9 {
            if a[i] <= low || a[i] >= high {
                return false;
            }
            continue;
        }
        let (t, u) = ((low - a[i]) / along, (high - a[i]) / along);
        enter = enter.max(t.min(u));
        leave = leave.min(t.max(u));
    }
    leave - enter > 1e-6
}

impl World {
    fn boxes(&self, k: &'static Kind, at: Pos, each: impl FnMut(&Box6)) {
        boxes_at(|p| self.at(p), k, at, each);
    }

    /// The first block that the line from one point to another runs into, other than the one it's meant for.
    fn in_the_way(&self, from: Vec3, to: Vec3, target: Pos) -> Option<Pos> {
        let (a, b) = ([from.x, from.y, from.z], [to.x, to.y, to.z]);
        let mut cell = a.map(|v| v.floor() as i32);
        let last = b.map(|v| v.floor() as i32);
        // How far along the line the next cell begins, each way.
        let next = |cell: &[i32; 3], i: usize| {
            let along = b[i] - a[i];
            if along.abs() < 1e-9 { f64::INFINITY } else { (f64::from(cell[i] + i32::from(along > 0.0)) - a[i]) / along }
        };
        for _ in 0..64 {
            let p = pos(cell[0], cell[1], cell[2]);
            if p != target
                && let Some(k) = self.at(p).filter(|k| k.bulk)
            {
                let mut is_hit = false;
                self.boxes(k, p, |shape| is_hit |= crosses(a, b, cell.map(f64::from), shape));
                if is_hit {
                    return Some(p);
                }
            }
            let i = (0..3).min_by(|&i, &j| next(&cell, i).total_cmp(&next(&cell, j)))?;
            if p == target || cell == last || next(&cell, i) > 1.0 {
                return None;
            }
            cell[i] += if b[i] > a[i] { 1 } else { -1 };
        }
        None
    }

    /// Whether a point on a block is in view: nothing else is between the eyes and it.
    pub fn sees(&self, eyes: Vec3, block: Pos, point: Vec3) -> bool {
        self.in_the_way(eyes, point, block).is_none()
    }

    /// The box around all of a block's shape, within its cell. The whole cell for one without a shape.
    pub fn outline(&self, p: Pos) -> Box6 {
        let mut around: Option<Box6> = None;
        if let Some(k) = self.at(p) {
            self.boxes(k, p, |b| {
                let all = around.get_or_insert(*b);
                for i in 0..3 {
                    all[i] = all[i].min(b[i]);
                    all[i + 3] = all[i + 3].max(b[i + 3]).min(1.0);
                }
            });
        }
        around.unwrap_or(WHOLE)
    }

    /// Looks at a block. Gives a point of it that's in view, or else the blocks in front of it, the most direct one first.
    pub fn view(&self, eyes: Vec3, p: Pos) -> Result<View, Vec<Pos>> {
        let shape = self.outline(p);
        let corner = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        let eye = [eyes.x, eyes.y, eyes.z];
        // The sides that face us, the one we look at the most squarely first.
        let mut sides: Vec<(f64, u8, usize, f64)> = Vec::new();
        for (side, axis, is_high) in [(0, 1, false), (1, 1, true), (2, 2, false), (3, 2, true), (4, 0, false), (5, 0, true)] {
            let plane = corner[axis] + shape[if is_high { axis + 3 } else { axis }];
            let off = if is_high { eye[axis] - plane } else { plane - eye[axis] };
            if off > 0.0 {
                sides.push((off, side, axis, plane));
            }
        }
        sides.sort_by(|a, b| b.0.total_cmp(&a.0));
        if sides.is_empty() {
            return Ok(View { side: 1, at: vec3(corner[0] + 0.5, corner[1] + 0.5, corner[2] + 0.5) }); // we're inside it
        }
        let mut before = Vec::new();
        for (u, v) in SPOTS {
            for &(_, side, axis, plane) in &sides {
                let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
                let along = |i: usize, t: f64| corner[i] + shape[i] + (shape[i + 3] - shape[i]) * t;
                let mut at = [0.0; 3];
                (at[axis], at[i], at[j]) = (plane, along(i, u), along(j, v));
                let at = vec3(at[0], at[1], at[2]);
                match self.in_the_way(eyes, at, p) {
                    None => return Ok(View { side, at }),
                    Some(b) if !before.contains(&b) => before.push(b),
                    Some(_) => {}
                }
            }
        }
        Err(before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYES: Vec3 = vec3(0.5, 65.62, 0.5);

    /// Standing on a floor at 0, 64, 0, with these blocks about.
    fn world(blocks: &[(Pos, &str)]) -> World {
        let mut w = World::new(0, true);
        for (x, z) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            w.add_empty(x, z);
        }
        for (x, z) in (-6..=6).flat_map(|x| (-6..=6).map(move |z| (x, z))) {
            w.set_named(pos(x, 63, z), "stone");
        }
        blocks.iter().for_each(|&(p, name)| w.set_named(p, name));
        w
    }

    #[test]
    fn a_block_behind_a_wall_is_out_of_view() {
        let ore = pos(3, 65, 0);
        assert_eq!(world(&[(ore, "iron_ore")]).view(EYES, ore).map(|v| v.side), Ok(4));
        let wall: Vec<(Pos, &str)> = (-3..=3).flat_map(|z| (64..=69).map(move |y| (pos(2, y, z), "stone"))).chain([(ore, "iron_ore")]).collect();
        assert_eq!(world(&wall).view(EYES, ore).unwrap_err().first(), Some(&pos(2, 65, 0)));
        // With the block in front gone it's in view.
        let hole: Vec<_> = wall.iter().copied().filter(|b| b.0 != pos(2, 65, 0)).collect();
        assert!(world(&hole).view(EYES, ore).is_ok());
    }

    #[test]
    fn one_that_sticks_out_is_in_view() {
        // Only the upper part of it shows above the wall.
        let log = pos(3, 66, 0);
        let wall: Vec<(Pos, &str)> = (-3..=3).map(|z| (pos(2, 65, z), "stone")).chain([(log, "oak_log")]).collect();
        let view = world(&wall).view(EYES, log).expect("over the wall");
        assert_eq!(view.side, 4);
        assert!(view.at.y > 66.0);
    }

    #[test]
    fn what_a_digger_needs_is_in_view() {
        let w = world(&[(pos(1, 64, 0), "stone"), (pos(0, 66, 0), "stone")]);
        assert_eq!(w.view(EYES, pos(0, 63, 0)).map(|v| v.side), Ok(1), "under our feet");
        assert_eq!(w.view(EYES, pos(0, 66, 0)).map(|v| v.side), Ok(0), "over our head");
        assert!(w.view(EYES, pos(1, 64, 0)).is_ok(), "in front of our feet");
        assert_eq!(w.view(EYES, pos(1, 63, 0)), Err(vec![pos(1, 64, 0), pos(0, 63, 0)]), "under that one");
    }

    #[test]
    fn looks_past_what_only_fills_part_of_its_cell() {
        let chest = pos(3, 65, 0);
        let fence = world(&[(pos(2, 65, 0), "oak_fence"), (chest, "chest")]);
        assert!(fence.view(EYES, chest).is_ok(), "beside the post");
        let slab = world(&[(pos(2, 65, 0), "oak_slab"), (chest, "chest")]);
        assert!(slab.view(EYES, chest).is_ok(), "over the slab");
    }
}
