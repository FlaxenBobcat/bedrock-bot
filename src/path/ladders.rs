//! Ladders up a wall, and which of them do for which climb, so that everybody shares one.

use std::collections::BTreeMap;

use crate::proto::Pos;

/// A ladder this close does for a climb: so many blocks to the side, and so much above or below it.
const BESIDE: i32 = 12;
const ABOVE: i32 = 8;

/// One ladder without a gap in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ladder {
    pub x: i32,
    pub z: i32,
    pub low: i32,
    pub high: i32,
}

impl Ladder {
    /// Whether somebody here should go up this one rather than put up another.
    pub fn serves(&self, p: Pos) -> bool {
        self.is_beside(p.x, p.z) && (self.low - ABOVE..=self.high + ABOVE).contains(&p.y)
    }

    fn is_beside(&self, x: i32, z: i32) -> bool {
        (x - self.x).abs().max((z - self.z).abs()) <= BESIDE
    }

    fn is_by(&self, other: &Ladder) -> bool {
        self.is_beside(other.x, other.z) && other.low <= self.high + ABOVE && self.low <= other.high + ABOVE
    }

    pub fn cells(self) -> impl Iterator<Item = Pos> {
        (self.low..=self.high).map(move |y| Pos { x: self.x, y, z: self.z })
    }
}

/// The ladders that these blocks make up.
pub fn ladders(cells: impl IntoIterator<Item = Pos>) -> Vec<Ladder> {
    let mut columns: BTreeMap<(i32, i32), Vec<i32>> = BTreeMap::new();
    cells.into_iter().for_each(|p| columns.entry((p.x, p.z)).or_default().push(p.y));
    let mut all: Vec<Ladder> = Vec::new();
    for ((x, z), mut heights) in columns {
        heights.sort_unstable();
        for y in heights {
            match all.last_mut().filter(|l| (l.x, l.z) == (x, z) && y <= l.high + 1) {
                Some(ladder) => ladder.high = y,
                None => all.push(Ladder { x, z, low: y, high: y }),
            }
        }
    }
    all
}

/// Those that are one too many, as there's a longer one close by. `stays`: whether one stays whatever else there is.
pub fn spare(mut all: Vec<Ladder>, stays: impl Fn(&Ladder) -> bool) -> Vec<Ladder> {
    all.sort_by_key(|l| (!stays(l), l.low - l.high, l.x, l.z, l.low));
    let (mut kept, mut spare): (Vec<Ladder>, Vec<Ladder>) = Default::default();
    for ladder in all {
        if stays(&ladder) || !kept.iter().any(|k| k.is_by(&ladder)) { kept.push(ladder) } else { spare.push(ladder) }
    }
    spare
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn of_many_short_ladders_in_a_corner_the_longest_stays() {
        let up = |x: i32, z: i32, heights: std::ops::Range<i32>| heights.map(move |y| pos(x, y, z));
        let cells = up(0, 0, 10..20).chain(up(3, 0, 18..24)).chain(up(0, 4, 2..5)).chain(up(40, 0, 10..13)).chain(up(0, 0, 60..63));
        let all = ladders(cells);
        assert_eq!(all.len(), 5);
        let left = spare(all.clone(), |_| false);
        assert_eq!(left.iter().map(|l| (l.x, l.z, l.low)).collect::<Vec<_>>(), [(3, 0, 18), (0, 4, 2)], "the others are far off or much higher");
        assert_eq!(spare(all, |l| l.z == 4).iter().map(|l| (l.x, l.low)).collect::<Vec<_>>(), [(0, 10)], "the plan's own come first");
    }

    #[test]
    fn a_ladder_does_for_those_near_it() {
        let ladder = Ladder { x: 0, z: 0, low: 10, high: 20 };
        assert!(ladder.serves(pos(10, 10, 5)) && ladder.serves(pos(0, 26, 0)), "from the top it can be made longer");
        assert!(!ladder.serves(pos(13, 10, 0)) && !ladder.serves(pos(0, 40, 0)));
    }
}
