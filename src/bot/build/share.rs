//! Bots of one program that build the same thing take a strip of it each. What a bot puts up to stand on is written down
//! under its name: that bot has to take it away again, and the others leave it alone as long as it's at work.

use std::sync::Mutex;

use rustc_hash::FxHashMap;

use crate::game::cuboid::Cuboid;
use crate::proto::Pos;

/// What is being built and by whom, in the order they began, and whether they only help the others by now.
static AT_WORK: Mutex<Vec<(String, String, bool)>> = Mutex::new(Vec::new());

/// How far from a building its scaffolding may be.
const AROUND: i32 = 8;

/// A world: the server and which dimension of it.
pub type Place = (String, i32);

/// The scaffolding at the sites where somebody builds, and who put it there.
static SCAFFOLDS: Mutex<Option<FxHashMap<(Place, Pos), String>>> = Mutex::new(None);
/// The sites, by what's built there, and the parts of them that need no more work.
static SITES: Mutex<Vec<Site>> = Mutex::new(Vec::new());

struct Site {
    what: String,
    place: Place,
    area: Cuboid,
    /// By who found that nothing is left to do there.
    finished: Vec<(String, Cuboid)>,
}

/// What a builder lacks that another may have in its bag.
struct Wish {
    what: String,
    name: String,
    item: &'static str,
    count: i32,
    taken: bool,
}

static WISHES: Mutex<Vec<Wish>> = Mutex::new(Vec::new());

fn wishes() -> std::sync::MutexGuard<'static, Vec<Wish>> {
    WISHES.lock().unwrap_or_else(|e| e.into_inner())
}

fn sites() -> std::sync::MutexGuard<'static, Vec<Site>> {
    SITES.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_scaffolds<T>(how: impl FnOnce(&mut FxHashMap<(Place, Pos), String>) -> T) -> T {
    how(SCAFFOLDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// Writes down who put up a block to stand on, if that's at a site where somebody builds.
pub fn note_scaffold(place: &Place, p: Pos, owner: &str) {
    if sites().iter().any(|s| s.place == *place && s.area.grown(AROUND).contains(p)) {
        with_scaffolds(|all| all.insert((place.clone(), p), owner.into()));
    }
}

/// It's gone, or its owner can't get at it: whoever builds there may take it away.
pub fn release_scaffold(place: &Place, p: Pos) {
    with_scaffolds(|all| all.remove(&(place.clone(), p)));
}

/// Which of these blocks are somebody else's to take away.
pub fn others_scaffolds(place: &Place, cells: &[Pos], me: &str) -> Vec<Pos> {
    with_scaffolds(|all| {
        let is_theirs = |p: &&Pos| !all.is_empty() && all.get(&(place.clone(), **p)).is_some_and(|owner| owner != me);
        cells.iter().filter(is_theirs).copied().collect()
    })
}

/// The parts of buildings there that need no more work: nobody puts scaffolding into those if there's another way.
pub fn finished_parts(place: &Place) -> Vec<Cuboid> {
    sites().iter().filter(|s| s.place == *place).flat_map(|s| s.finished.iter().map(|f| f.1)).collect()
}

fn at_work() -> std::sync::MutexGuard<'static, Vec<(String, String, bool)>> {
    AT_WORK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counts as at work on something until dropped.
pub struct Share {
    what: String,
    name: String,
}

pub fn join(what: String, name: &str, place: Place, area: Cuboid) -> Share {
    let share = Share { what, name: name.into() };
    let mut sites = sites();
    if !sites.iter().any(|s| s.what == share.what) {
        sites.push(Site { what: share.what.clone(), place, area, finished: Vec::new() });
    }
    drop(sites);
    at_work().push((share.what.clone(), share.name.clone(), false));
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

    /// Whether anybody else is still at work on it.
    pub fn has_others(&self) -> bool {
        at_work().iter().any(|b| b.0 == self.what && b.1 != self.name)
    }

    /// Our own pieces are done.
    pub fn set_done(&self) {
        for b in at_work().iter_mut().filter(|b| b.0 == self.what && b.1 == self.name) {
            b.2 = true;
        }
    }

    pub fn has_others_at_work(&self) -> bool {
        at_work().iter().any(|b| b.0 == self.what && b.1 != self.name && !b.2)
    }

    /// Nothing is left to do in our part of it. None: there is again.
    pub fn set_finished(&self, part: Option<Cuboid>) {
        if let Some(site) = sites().iter_mut().find(|s| s.what == self.what) {
            site.finished.retain(|f| f.0 != self.name);
            site.finished.extend(part.map(|part| (self.name.clone(), part)));
        }
    }

    /// Asks the others for materials, instead of what we asked for before.
    pub fn ask_for(&self, items: Vec<(&'static str, i32)>) {
        let mut wishes = wishes();
        wishes.retain(|w| w.what != self.what || w.name != self.name);
        wishes.extend(items.into_iter().map(|(item, count)| Wish { what: self.what.clone(), name: self.name.clone(), item, count, taken: false }));
    }

    /// Whether somebody is bringing us something we asked for.
    pub fn is_served(&self) -> bool {
        wishes().iter().any(|w| w.what == self.what && w.name == self.name && w.taken)
    }

    /// Takes on something another bot asked for, if we have it: who asked, what for and how many we can give.
    pub fn take_wish(&self, spare: impl Fn(&'static str) -> i32) -> Option<(String, &'static str, i32)> {
        let mut wishes = wishes();
        let open = wishes.iter_mut().filter(|w| w.what == self.what && w.name != self.name && !w.taken);
        let (wish, count) = open.map(|w| (spare(w.item).min(w.count), w)).filter(|w| w.0 > 0).max_by_key(|w| w.0).map(|(n, w)| (w, n))?;
        wish.taken = true;
        Some((wish.name.clone(), wish.item, count))
    }

    /// We've brought it, or couldn't.
    pub fn wish_is_over(&self, name: &str, item: &str) {
        wishes().retain(|w| w.what != self.what || w.name != name || w.item != item);
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut all = at_work();
        if let Some(i) = all.iter().position(|b| b.0 == self.what && b.1 == self.name) {
            all.remove(i);
        }
        let is_over = !all.iter().any(|b| b.0 == self.what);
        drop(all);
        self.ask_for(Vec::new());
        // Nobody can be asked any more to take theirs away.
        with_scaffolds(|all| all.retain(|_, owner| *owner != self.name));
        if is_over {
            sites().retain(|s| s.what != self.what);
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

/// Which of so many strips across the longer side a cell is in.
pub fn strip(p: Pos, area: Cuboid, parts: i32) -> i32 {
    let (x, z) = (area.max.x - area.min.x + 1, area.max.z - area.min.z + 1);
    let (along, long) = if x >= z { (p.x - area.min.x, x) } else { (p.z - area.min.z, z) };
    (along * parts / long).clamp(0, parts - 1)
}

/// The cells of one of those strips.
pub fn strip_area(area: Cuboid, parts: i32, which: i32) -> Cuboid {
    let mut out = area;
    let (x, z) = (area.max.x - area.min.x + 1, area.max.z - area.min.z + 1);
    let long = x.max(z);
    // The first that `strip` puts into this one, and the first of the next.
    let (from, to) = ((which * long + parts - 1) / parts, ((which + 1) * long + parts - 1) / parts);
    if x >= z {
        (out.min.x, out.max.x) = (area.min.x + from, area.min.x + to - 1);
    } else {
        (out.min.z, out.max.z) = (area.min.z + from, area.min.z + to - 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    #[test]
    fn each_builder_gets_a_strip_until_one_leaves() {
        let area = Cuboid::new(pos(0, 0, 0), pos(9, 9, 9));
        let one = join("hut here".into(), "Ann", ("here.test".into(), 0), area);
        let two = join("hut here".into(), "Bob", ("here.test".into(), 0), area);
        let elsewhere = join("hut there".into(), "Cid", ("there.test".into(), 0), area);
        assert_eq!((one.part(), two.part(), elsewhere.part()), ((0, 2), (1, 2), (0, 1)));
        drop(one);
        assert_eq!(two.part(), (0, 1));
    }

    #[test]
    fn scaffolding_is_its_owners_until_they_leave() {
        let place: Place = ("scaffold.test".into(), 0);
        let area = Cuboid::new(pos(0, 0, 0), pos(10, 5, 10));
        let ann = join("tower".into(), "Ann of the tower", place.clone(), area);
        let bob = join("tower".into(), "Bob of the tower", place.clone(), area);
        let (inside, far) = (pos(3, 3, 3), pos(90, 3, 3));
        note_scaffold(&place, inside, "Ann of the tower");
        note_scaffold(&place, far, "Ann of the tower");
        assert_eq!(others_scaffolds(&place, &[inside, far], "Bob of the tower"), [inside]);
        assert!(others_scaffolds(&place, &[inside], "Ann of the tower").is_empty());
        assert!(others_scaffolds(&("scaffold.test".into(), 1), &[inside], "Bob of the tower").is_empty());
        ann.set_finished(Some(area));
        assert_eq!(finished_parts(&place), [area]);
        drop(ann);
        assert!(others_scaffolds(&place, &[inside], "Bob of the tower").is_empty(), "it's for whoever is left");
        assert!(!bob.has_others());
        drop(bob);
        assert!(finished_parts(&place).is_empty());
    }

    #[test]
    fn strips_as_boxes_hold_the_same_cells() {
        for (area, parts) in [(Cuboid::new(pos(10, 64, 0), pos(20, 3, 8)), 6), (Cuboid::new(pos(0, 0, -5), pos(4, 3, 20)), 7), (Cuboid::new(pos(0, 0, 0), pos(5, 1, 5)), 8)] {
            for cell in area.cells() {
                let holds: Vec<i32> = (0..parts).filter(|&i| strip_area(area, parts, i).contains(cell)).collect();
                assert_eq!(holds, [strip(cell, area, parts)]);
            }
        }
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
}
