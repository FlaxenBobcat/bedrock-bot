//! What's left to do for a plan: what's in the way, what to put down and what that takes, and in which order.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{LazyLock, OnceLock};

use rustc_hash::FxHashSet;

use crate::bot::hands::beyond;
use crate::game::blueprint::{Blueprint, is_as_planned, item_for};
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::kind_of;
use crate::proto::{Pos, pos};

/// A liquid that stays where it's poured, as a bucket makes it.
fn source(state: u16) -> Option<&'static str> {
    let name = kind_of(state).name;
    let name = name.strip_prefix("flowing_").unwrap_or(name);
    let is_source = || data().property(state, "liquid_depth").and_then(serde_json::Value::as_u64) == Some(0);
    (matches!(name, "water" | "lava") && is_source()).then_some(name)
}

/// The item that fills a cell, and how many it takes. None: it comes with another block, or nobody can place it.
/// Worked out once for each state: a big plan asks for it millions of times.
pub fn needs(state: u16) -> Option<(&'static str, u32)> {
    type Answer = Option<(&'static str, u32)>;
    static KNOWN: LazyLock<Vec<OnceLock<Answer>>> = LazyLock::new(|| data().states.iter().map(|_| OnceLock::new()).collect());
    *KNOWN[usize::from(state)].get_or_init(|| work_out_needs(state))
}

fn work_out_needs(state: u16) -> Option<(&'static str, u32)> {
    match source(state) {
        Some("water") => Some(("water_bucket", 1)),
        Some(_) => Some(("lava_bucket", 1)),
        None => item_for(state),
    }
}

/// Whether a cell has what the plan wants.
pub fn is_done(wanted: u16, found: u16) -> bool {
    if wanted == found {
        return true;
    }
    // The usual case where nothing is built yet, and quick to tell.
    if kind_of(found).name == "air" {
        return false;
    }
    if let Some(liquid) = source(wanted) {
        return source(found) == Some(liquid);
    }
    let (a, b) = (kind_of(wanted).name, kind_of(found).name);
    match (needs(wanted), needs(found)) {
        // The other half of a door or a bed turns as its first half does.
        (None, _) => a == b,
        (Some(want), Some(have)) if want.1 > 1 || have.1 > 1 => a == b && want.1 == have.1,
        _ => is_as_planned(wanted, found),
    }
}

/// Whether what's there only needs more of the same: one slab of two, or a candle of several.
pub fn takes_more(wanted: u16, found: u16) -> bool {
    matches!((needs(wanted), needs(found)), (Some(want), Some(have)) if want.0 == have.0 && want.1 > have.1)
}

/// Things that hang on others, or stand on them: they go up after the solid blocks.
pub fn hangs(state: u16) -> bool {
    let name = kind_of(state).name;
    name_is!(
        name,
        r"torch|ladder|_door$|carpet|sign|redstone_wire|_rail$|^rail$|button|lever|^lantern$|soul_lantern|copper_lantern|^bed$|_bed$|pressure_plate|banner|vine|flower|sapling|^wheat$|carrots|potatoes|beetroot|snow_layer|candle|sea_pickle|^frame$|tripwire|repeater|comparator"
    )
}

#[derive(Default)]
pub struct Todo {
    /// Blocks in the way, to be dug out.
    pub dig: Vec<Pos>,
    /// What to put where.
    pub place: Vec<(Pos, u16)>,
    /// Cells that aren't on the map.
    pub unknown: usize,
}

/// With so many blocks to put down in one section of the map, it may be the map that's wrong.
pub const BARE: usize = 40;

/// The middles of the sections of the map, 16 blocks wide and high, that lack so many blocks.
pub fn bare_sections(place: &[(Pos, u16)]) -> Vec<Pos> {
    let mut lacks: BTreeMap<(i32, i32, i32), usize> = BTreeMap::new();
    for (p, _) in place {
        *lacks.entry((p.x >> 4, p.y >> 4, p.z >> 4)).or_default() += 1;
    }
    let middle = |s: (i32, i32, i32)| pos((s.0 << 4) + 8, (s.1 << 4) + 8, (s.2 << 4) + 8);
    lacks.into_iter().filter(|l| l.1 >= BARE).map(|l| middle(l.0)).collect()
}

/// Holds a plan against what's there.
pub fn compare(plan: &Blueprint, origin: Pos, at: impl Fn(Pos) -> Option<u16>) -> Todo {
    let whole = Cuboid::new(pos(0, 0, 0), plan.size);
    compare_within(plan, origin, whole, whole, at)
}

/// The same for a part of it, in the plan's own counting: what's wrong in `clear`, and what to put down in `fill`, which
/// lies within it.
pub fn compare_within(plan: &Blueprint, origin: Pos, clear: Cuboid, fill: Cuboid, at: impl Fn(Pos) -> Option<u16>) -> Todo {
    let mut todo = Todo::default();
    for (cell, wanted) in plan.cells_in(clear) {
        let p = pos(origin.x + cell.x, origin.y + cell.y, origin.z + cell.z);
        let Some(found) = at(p) else {
            todo.unknown += 1;
            continue;
        };
        if is_done(wanted, found) {
            continue;
        }
        let there = kind_of(found);
        let is_liquid = there.water || there.lava;
        if kind_of(wanted).name == "air" {
            // What's poured out can't be dug.
            if there.name != "air" && !is_liquid {
                todo.dig.push(p);
            }
            continue;
        }
        if !there.replaceable && !is_liquid && !takes_more(wanted, found) {
            todo.dig.push(p);
        }
        if needs(wanted).is_some() && fill.contains(cell) {
            todo.place.push((p, wanted));
        }
    }
    todo
}

/// How many of each item some cells take.
pub fn bill(cells: impl IntoIterator<Item = u16>) -> BTreeMap<&'static str, u32> {
    let mut all = BTreeMap::new();
    for (item, count) in cells.into_iter().filter_map(needs) {
        *all.entry(item).or_insert(0) += count;
    }
    all
}

/// All that a plan takes.
pub fn bill_of(plan: &Blueprint) -> BTreeMap<&'static str, u32> {
    let mut all = BTreeMap::new();
    for (&state, &cells) in plan.tally() {
        if let Some((item, count)) = needs(state) {
            *all.entry(item).or_insert(0) += count * cells;
        }
    }
    all
}

/// Leaves these materials for later, as long as there's anything else to place. Only for what stands or hangs on other
/// blocks: nothing gets built on it, so the rest can't miss it. True if there's nothing else left.
pub fn put_off(place: &mut Vec<(Pos, u16)>, later: &[&str]) -> bool {
    if later.is_empty() {
        return false;
    }
    let is_later = |c: &(Pos, u16)| needs(c.1).is_some_and(|n| later.contains(&n.0)) && hangs(c.1);
    if place.iter().all(is_later) {
        return !place.is_empty();
    }
    place.retain(|c| !is_later(c));
    false
}

/// The order in which cells are worth filling.
pub fn rank(p: Pos, wanted: u16) -> (i32, bool) {
    (p.y, hangs(wanted))
}

/// The materials to fetch next: for the lowest cells first, as many as go into so many stacks.
pub fn batch(place: &[(Pos, u16)], stack: impl Fn(&str) -> u32, most_stacks: u32) -> Vec<(&'static str, i32)> {
    let mut cells: Vec<&(Pos, u16)> = place.iter().collect();
    cells.sort_by_key(|c| (rank(c.0, c.1), c.0.z, c.0.x));
    let mut all: Vec<(&'static str, u32)> = Vec::new();
    let mut stacks = 0;
    for (item, count) in cells.into_iter().filter_map(|c| needs(c.1)) {
        let each = stack(item).max(1);
        let at = all.iter().position(|a| a.0 == item);
        let had = at.map_or(0, |i| all[i].1);
        let more = (had + count).div_ceil(each) - had.div_ceil(each);
        if stacks + more > most_stacks && !all.is_empty() {
            break;
        }
        stacks += more;
        match at {
            Some(i) => all[i].1 += count,
            None => all.push((item, count)),
        }
    }
    all.into_iter().map(|(item, count)| (item, count as i32)).collect()
}

/// The longest row of blocks we put up to hold another.
const LONGEST_PROP: usize = 8;

/// The cells to fill so that there's something to click for a block that would hang in the air: a row of them from
/// something solid up to it, the one next to the solid block first. `free`: whether one may go there.
pub fn prop(p: Pos, solid: impl Fn(Pos) -> bool, free: impl Fn(Pos) -> bool) -> Option<Vec<Pos>> {
    let mut seen = FxHashSet::default();
    let mut queue = VecDeque::from([vec![p]]);
    seen.insert(p);
    while let Some(path) = queue.pop_front() {
        let at = *path.last().expect("a path has its start");
        if (0..6).any(|side| solid(beyond(at, side))) {
            return Some(path.into_iter().skip(1).rev().collect());
        }
        if path.len() > LONGEST_PROP {
            continue;
        }
        // Downwards first: a pillar is the easiest to take away again.
        for side in [0, 2, 3, 4, 5, 1] {
            let next = beyond(at, side);
            if free(next) && seen.insert(next) {
                queue.push_back(path.iter().copied().chain([next]).collect());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, properties: &[(&str, &str)]) -> u16 {
        let wanted: Vec<(String, String)> = properties.iter().map(|p| (p.0.into(), p.1.into())).collect();
        data().state_with(name, &wanted).expect("a block")
    }

    fn named(name: &str) -> u16 {
        data().block(name).expect("a block").state
    }

    #[test]
    fn a_section_that_lacks_a_lot_is_asked_for_again() {
        let stone = named("cobblestone");
        // A whole floor on both sides of x 0, and a few blocks far below.
        let floor = (-16..16).flat_map(|x| (0..16).map(move |z| (pos(x, 5, z), stone)));
        let few = (0..BARE as i32 - 1).map(|n| (pos(n & 15, -20, n >> 4), stone));
        assert_eq!(bare_sections(&floor.chain(few).collect::<Vec<_>>()), [pos(-8, 8, 8), pos(8, 8, 8)]);
        assert!(bare_sections(&[]).is_empty());
    }

    #[test]
    fn what_is_put_off_comes_once_the_rest_is_placed() {
        let (wall, bed) = ((pos(0, 1, 0), named("cobblestone")), (pos(1, 1, 0), named("bed")));
        let mut both = vec![wall, bed];
        assert!(!put_off(&mut both, &["bed"]));
        assert_eq!(both, [wall]);
        let mut only = vec![bed];
        assert!(put_off(&mut only, &["bed"]));
        assert_eq!(only, [bed]);
        // Wool that walls are made of isn't put off.
        let mut walls = vec![(pos(0, 1, 0), named("white_wool")), bed];
        assert!(!put_off(&mut walls, &["white_wool", "bed"]));
        assert_eq!(walls.len(), 1);
        assert!(!put_off(&mut Vec::new(), &["bed"]));
    }

    #[test]
    fn half_a_double_slab_is_not_done_yet() {
        let (double, single) = (named("oak_double_slab"), named("oak_slab"));
        assert!(!is_done(double, single) && takes_more(double, single) && !takes_more(single, double));
        assert!(is_done(double, double));
        assert!(!takes_more(named("cobblestone"), named("dirt")));
        let upper = state("wooden_door", &[("upper_block_bit", "1")]);
        assert!(needs(upper).is_none() && is_done(upper, state("wooden_door", &[("upper_block_bit", "1"), ("door_hinge_bit", "1")])));
    }

    #[test]
    fn compares_a_plan_with_what_is_there() {
        let mut plan = Blueprint::new(pos(4, 1, 1));
        let (stone, air) = (named("cobblestone"), named("air"));
        for (x, state) in [(0, stone), (1, stone), (2, stone), (3, air)] {
            plan.set(pos(x, 0, 0), state);
        }
        // At 10: done. 11: dirt in the way. 12: nothing there. 13: grass where there should be nothing.
        let world = [stone, named("dirt"), air, named("short_grass")];
        let todo = compare(&plan, pos(10, 60, 0), |p| world.get((p.x - 10) as usize).copied());
        assert_eq!(todo.dig, [pos(11, 60, 0), pos(13, 60, 0)]);
        assert_eq!(todo.place, [(pos(11, 60, 0), stone), (pos(12, 60, 0), stone)]);
        assert_eq!(compare(&plan, pos(10, 60, 0), |_| None).unknown, 4);
        let right = Cuboid::new(pos(2, 0, 0), pos(2, 1, 1));
        let part = compare_within(&plan, pos(10, 60, 0), right, Cuboid::new(pos(3, 0, 0), pos(1, 1, 1)), |p| world.get((p.x - 10) as usize).copied());
        assert_eq!((part.dig.clone(), part.place.len()), (vec![pos(13, 60, 0)], 0), "only what's in the part");
        assert_eq!(bill(todo.place.iter().map(|c| c.1)), BTreeMap::from([("cobblestone", 2)]));
    }

    #[test]
    fn fetches_a_bagful_for_the_lowest_cells_first() {
        let (stone, planks, torch) = (named("cobblestone"), named("oak_planks"), named("torch"));
        let mut cells: Vec<(Pos, u16)> = (0..100).map(|x| (pos(x, 1, 0), stone)).collect();
        cells.extend((0..100).map(|x| (pos(x, 0, 0), planks)));
        cells.push((pos(0, 0, 1), torch));
        let stacks = |_: &str| 64;
        assert_eq!(batch(&cells, stacks, 10), [("oak_planks", 100), ("torch", 1), ("cobblestone", 100)]);
        assert_eq!(batch(&cells, stacks, 4), [("oak_planks", 100), ("torch", 1), ("cobblestone", 64)]);
        assert_eq!(batch(&cells, stacks, 1), [("oak_planks", 64)], "something, even with little room");
    }

    #[test]
    fn a_floating_block_gets_something_to_hold_it() {
        // Three up from the floor at 60.
        let p = pos(0, 63, 0);
        let way = prop(p, |c| c.y <= 60, |c| c.y > 60).unwrap();
        assert_eq!(way, [pos(0, 61, 0), pos(0, 62, 0)]);
        assert_eq!(prop(pos(0, 61, 0), |c| c.y <= 60, |_| true), Some(Vec::new()), "it stands on the floor");
        assert_eq!(prop(pos(0, 90, 0), |c| c.y <= 60, |_| true), None, "too far up");
    }
}
