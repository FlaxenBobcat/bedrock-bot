//! A box of blocks, such as what a building takes up.

use crate::proto::{Pos, pos};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cuboid {
    /// The first and the last cell in it.
    pub min: Pos,
    pub max: Pos,
}

impl Cuboid {
    /// From the lowest corner and how far it goes each way.
    pub fn new(min: Pos, size: Pos) -> Cuboid {
        Cuboid { min, max: pos(min.x + size.x - 1, min.y + size.y - 1, min.z + size.z - 1) }
    }

    pub fn contains(&self, p: Pos) -> bool {
        (self.min.x..=self.max.x).contains(&p.x) && (self.min.y..=self.max.y).contains(&p.y) && (self.min.z..=self.max.z).contains(&p.z)
    }

    pub fn grown(&self, by: i32) -> Cuboid {
        Cuboid { min: pos(self.min.x - by, self.min.y - by, self.min.z - by), max: pos(self.max.x + by, self.max.y + by, self.max.z + by) }
    }

    pub fn overlaps(&self, other: &Cuboid) -> bool {
        let apart = |a: (i32, i32), b: (i32, i32)| a.1 < b.0 || b.1 < a.0;
        !(apart((self.min.x, self.max.x), (other.min.x, other.max.x))
            || apart((self.min.y, self.max.y), (other.min.y, other.max.y))
            || apart((self.min.z, self.max.z), (other.min.z, other.max.z)))
    }

    pub fn middle(&self) -> Pos {
        pos(i32::midpoint(self.min.x, self.max.x), i32::midpoint(self.min.y, self.max.y), i32::midpoint(self.min.z, self.max.z))
    }

    /// Every cell of it.
    pub fn cells(&self) -> impl Iterator<Item = Pos> {
        let (min, max) = (self.min, self.max);
        (min.y..=max.y).flat_map(move |y| (min.z..=max.z).flat_map(move |z| (min.x..=max.x).map(move |x| pos(x, y, z))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_its_cells_and_no_others() {
        let a = Cuboid::new(pos(2, 60, -3), pos(3, 2, 1));
        assert_eq!((a.max, a.cells().count()), (pos(4, 61, -3), 6));
        assert!(a.cells().all(|p| a.contains(p)) && !a.contains(pos(5, 60, -3)) && !a.contains(pos(2, 62, -3)));
        assert!(a.grown(1).contains(pos(5, 62, -2)));
        assert!(a.overlaps(&Cuboid::new(pos(4, 61, -3), pos(5, 5, 5))));
        assert!(!a.overlaps(&Cuboid::new(pos(5, 60, -3), pos(1, 1, 1))));
    }
}
