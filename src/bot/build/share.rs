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

/// Which of so many strips across the longer side a cell is in.
pub fn strip(p: Pos, area: Cuboid, parts: i32) -> i32 {
    let (x, z) = (area.max.x - area.min.x + 1, area.max.z - area.min.z + 1);
    let (along, long) = if x >= z { (p.x - area.min.x, x) } else { (p.z - area.min.z, z) };
    (along * parts / long).clamp(0, parts - 1)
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
    fn strips_go_across_the_longer_side() {
        let area = Cuboid::new(pos(10, 64, 0), pos(4, 3, 8));
        let parts: Vec<i32> = (0..8).map(|z| strip(pos(11, 64, z), area, 2)).collect();
        assert_eq!(parts, [0, 0, 0, 0, 1, 1, 1, 1]);
        assert_eq!(strip(pos(99, 64, 99), area, 3), 2, "outside counts as the nearest strip");
    }
}
