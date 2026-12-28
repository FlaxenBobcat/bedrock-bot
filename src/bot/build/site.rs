//! Where to put a building: on the flattest free ground in front of whoever asked, and never into what somebody built.

use rustc_hash::FxHashMap;

use super::parts;
use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::kind::{Kind, kind_of};
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::proto::{Pos, Vec3, pos};

/// How far from the usual spot we look for a better one, each way.
const SEARCH: i32 = 16;

/// How far off ground is looked at. The server shows little beyond it, and a plan can go on for far longer.
const VIEW: i32 = 160;
/// Columns in view that are enough to go by: a piece of ground of a wide plan.
const ENOUGH: usize = (parts::WIDE * parts::WIDE) as usize;

/// Ground that a plan may have in its lowest layers, which then go into the ground rather than onto it.
fn is_ground(name: &str) -> bool {
    matches!(
        name,
        "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "mycelium" | "rooted_dirt" | "stone" | "deepslate" | "sand" | "red_sand" | "gravel"
    ) || matches!(name, "andesite" | "granite" | "diorite" | "bedrock" | "clay" | "mud")
}

/// How many of the lowest layers of a plan are mostly ground.
pub fn sunk_layers(plan: &Blueprint) -> i32 {
    let mut layers = vec![(0u32, 0u32); plan.size.y as usize];
    for (p, state) in plan.cells() {
        let name = kind_of(state).name;
        if name != "air" {
            let layer = &mut layers[p.y as usize];
            *layer = (layer.0 + 1, layer.1 + u32::from(is_ground(name)));
        }
    }
    let sunk = layers.iter().take_while(|l| l.0 > 0 && l.1 * 10 >= l.0 * 7).count() as i32;
    sunk.min(plan.size.y - 1)
}

/// What somebody built, by the look of it.
pub fn looks_built(k: &Kind) -> bool {
    k.built || matches!(k.name, "cobblestone" | "mossy_cobblestone")
}

/// What a big dig comes across without anybody having built there: a dungeon, a vein, where lava met water, and the
/// torches, ladders, scaffolding and crafting tables that bots leave behind. Where somebody lives there's more than just a table.
pub fn is_found_in_rock(name: &str) -> bool {
    matches!(name, "cobblestone" | "mossy_cobblestone" | "torch" | "wall_torch" | "ladder" | "scaffolding" | "crafting_table" | "raw_iron_block" | "raw_copper_block")
}

/// Whether a block is likely to have been there before anybody came.
pub fn is_rock(name: &str) -> bool {
    is_ground(name) || is_found_in_rock(name) || name.ends_with("_ore") || matches!(name, "obsidian" | "sandstone" | "dripstone_block" | "amethyst_block")
}

/// The first block in a box that looks built, unless it's one we may take away.
pub fn built_in(world: &World, area: Cuboid, ours: impl Fn(Pos) -> bool) -> Option<(Pos, &'static str)> {
    area.cells().find_map(|p| world.at(p).filter(|k| looks_built(k) && !ours(p)).map(|k| (p, k.name)))
}

/// The height of the ground in a column, near a height, and whether it's under water or lava. None: not on the map.
fn ground(world: &World, x: i32, z: i32, near: i32) -> Option<(i32, bool)> {
    let mut wet = false;
    for y in (near - 16..=near + 10).rev() {
        let k = world.kind(x, y, z)?;
        wet |= k.water || k.lava;
        if k.bulk && !k.leaves && !k.name.ends_with("_log") {
            return Some((y, wet));
        }
    }
    None
}

/// How far around a building the height of the ground is taken, and at most in how many columns.
const AROUND: i32 = 8;
const COLUMNS: usize = 600;

/// The columns just around a building that are in view.
fn columns_around(world: &World, area: Cuboid) -> Vec<(i32, i32)> {
    let ring = area.grown(AROUND);
    (ring.min.x..=ring.max.x)
        .step_by(2)
        .flat_map(|x| (ring.min.z..=ring.max.z).step_by(2).map(move |z| (x, z)))
        .filter(|&(x, z)| !(area.min.x..=area.max.x).contains(&x) || !(area.min.z..=area.max.z).contains(&z))
        .filter(|&(x, z)| world.kind(x, 64, z).is_some())
        .collect()
}

/// Whether enough of the ground around a building is in view to tell its height.
pub fn shows_ground(world: &World, area: Cuboid) -> bool {
    columns_around(world, area).len() >= COLUMNS
}

/// The first height above the ground just around a building, as far as it's in view. Not under it: that changes as it's
/// built. None: nothing of it is in view.
pub fn ground_around(world: &World, area: Cuboid) -> Option<i32> {
    let columns = columns_around(world, area);
    let every = columns.len().div_ceil(COLUMNS).max(1);
    let top = |(x, z): (i32, i32)| (-64..320).rev().find(|&y| world.kind(x, y, z).is_some_and(|k| k.bulk && !k.leaves && !k.name.ends_with("_log")));
    let mut tops: Vec<i32> = columns.into_iter().step_by(every).filter_map(top).collect();
    tops.sort_unstable();
    tops.get(tops.len() / 2).map(|y| y + 1)
}

/// What stands in a stretch of land, looked at once: the places tried in it overlap a lot, and a tick has no time to
/// go through a big one again for each.
struct Survey {
    region: Cuboid,
    /// What somebody built there.
    built: Vec<(Pos, &'static str)>,
    /// For each column, from below: how many blocks to dig out are under each height.
    under: Vec<u16>,
}

impl Survey {
    fn new(region: Cuboid) -> Survey {
        Survey { region, built: Vec::new(), under: Vec::new() }
    }

    fn columns(&self) -> usize {
        ((self.region.max.x - self.region.min.x + 1) * (self.region.max.z - self.region.min.z + 1)) as usize
    }

    fn height(&self) -> usize {
        (self.region.max.y - self.region.min.y + 2) as usize
    }

    /// Looks at one more column. Returns false once it has seen them all.
    fn look(&mut self, world: &World) -> bool {
        let next = self.under.len() / self.height();
        if next >= self.columns() {
            return false;
        }
        let deep = (self.region.max.z - self.region.min.z + 1) as usize;
        let (x, z) = (self.region.min.x + (next / deep) as i32, self.region.min.z + (next % deep) as i32);
        let mut count = 0;
        self.under.push(count);
        for y in self.region.min.y..=self.region.max.y {
            if let Some(k) = world.kind(x, y, z) {
                count += u16::from(k.bulk || k.leaves);
                if looks_built(k) {
                    self.built.push((pos(x, y, z), k.name));
                }
            }
            self.under.push(count);
        }
        true
    }

    #[cfg(test)]
    fn of(world: &World, region: Cuboid) -> Survey {
        let mut survey = Survey::new(region);
        while survey.look(world) {}
        survey
    }

    /// How many blocks would have to be dug out of a box, as far as it's in it.
    fn in_the_way(&self, area: Cuboid) -> i32 {
        let r = self.region;
        let (deep, high) = (r.max.z - r.min.z + 1, r.max.y - r.min.y + 2);
        let below = |x: i32, z: i32, y: i32| {
            let column = (x - r.min.x) * deep + (z - r.min.z);
            i32::from(self.under[(column * high + (y - r.min.y).clamp(0, high - 1)) as usize])
        };
        let deep = area.min.z.max(r.min.z)..=area.max.z.min(r.max.z);
        let columns = (area.min.x.max(r.min.x)..=area.max.x.min(r.max.x)).flat_map(|x| deep.clone().map(move |z| (x, z)));
        columns.map(|(x, z)| below(x, z, area.max.y + 1) - below(x, z, area.min.y)).sum()
    }
}

/// The places tried in front of whoever asked, this far apart each way.
const APART: i32 = 2;
const PER_SIDE: i32 = 2 * SEARCH / APART + 1;

/// Looking for a place, a little at a time: for a wide plan it takes longer than one tick can spare.
pub struct Search {
    size: Pos,
    sunk: i32,
    taken: Vec<Cuboid>,
    stands: Pos,
    usual: Pos,
    /// Whether ground that we can't see yet may be under it, as it must for a plan wider than what the server shows.
    may_be_unseen: bool,
    survey: Survey,
    heights: FxHashMap<(i32, i32), Option<(i32, bool)>>,
    tried: i32,
    best: Option<(i32, Pos)>,
    blocked: Option<(Pos, &'static str)>,
    unknown: bool,
    flooded: bool,
}

impl Search {
    /// `anchor`: the eyes of whoever asked, and `yaw` the way they look. `taken`: what other buildings have.
    pub fn new(size: Pos, sunk: i32, anchor: Vec3, yaw: Option<f64>, taken: &[Cuboid]) -> Search {
        let (sin, cos) = yaw.unwrap_or(0.0).to_radians().sin_cos();
        // Straight ahead, or to the side they look the most.
        let ahead = if sin.abs() > cos.abs() { (-sin.signum(), 0.0) } else { (0.0, cos.signum()) };
        let away = f64::from(3 + size.x.max(size.z) / 2);
        let stands = pos(anchor.x.floor() as i32, (anchor.y - EYE + 0.05).floor() as i32, anchor.z.floor() as i32);
        let usual = pos(
            (anchor.x + ahead.0 * away - f64::from(size.x) / 2.0).round() as i32,
            stands.y,
            (anchor.z + ahead.1 * away - f64::from(size.z) / 2.0).round() as i32,
        );
        let region = Cuboid {
            min: pos(usual.x - SEARCH - 1, stands.y - 16 - sunk, usual.z - SEARCH - 1),
            max: pos(usual.x + size.x + SEARCH, stands.y + size.y + 12, usual.z + size.z + SEARCH),
        };
        let seen = Cuboid {
            min: pos(region.min.x.max(stands.x - VIEW), region.min.y, region.min.z.max(stands.z - VIEW)),
            max: pos(region.max.x.min(stands.x + VIEW), region.max.y, region.max.z.min(stands.z + VIEW)),
        };
        Search {
            size,
            sunk,
            taken: taken.to_vec(),
            stands,
            usual,
            may_be_unseen: size.x.max(size.z) > parts::WIDE,
            survey: Survey::new(seen),
            heights: FxHashMap::default(),
            tried: 0,
            best: None,
            blocked: None,
            unknown: false,
            flooded: false,
        }
    }

    /// Does a bit more, up to about `budget` blocks looked at. Gives the lowest corner of the place, or why there's none,
    /// once it knows.
    pub fn step(&mut self, world: &World, budget: usize) -> Option<Result<Pos, String>> {
        let mut spent = 0;
        while spent < budget && self.survey.look(world) {
            spent += self.survey.height();
        }
        while spent < budget && self.tried < PER_SIDE * PER_SIDE {
            self.try_place(world, self.tried / PER_SIDE * APART - SEARCH, self.tried % PER_SIDE * APART - SEARCH);
            self.tried += 1;
            spent += ((self.size.x * self.size.z) as usize).min(self.survey.columns());
        }
        (self.tried == PER_SIDE * PER_SIDE).then(|| self.result())
    }

    /// Weighs the place this far off the usual one.
    fn try_place(&mut self, world: &World, dx: i32, dz: i32) {
        let (size, stands) = (self.size, self.stands);
        let (x, z) = (self.usual.x + dx, self.usual.z + dz);
        let heights = &mut self.heights;
        let seen = self.survey.region;
        let deep = z.max(seen.min.z)..(z + size.z).min(seen.max.z + 1);
        let columns = (x.max(seen.min.x)..(x + size.x).min(seen.max.x + 1)).flat_map(|x| deep.clone().map(move |z| (x, z)));
        let mut under: Vec<(i32, bool)> = columns.filter_map(|c| *heights.entry(c).or_insert_with(|| ground(world, c.0, c.1, stands.y))).collect();
        let all = (size.x * size.z) as usize;
        let unseen = all - under.len();
        if under.is_empty() || unseen > 0 && (!self.may_be_unseen || under.len() < ENOUGH.min(all / 8)) {
            self.unknown = true;
            return;
        }
        under.sort_unstable();
        let base = under[under.len() / 2].0;
        let area = Cuboid::new(pos(x, base + 1 - self.sunk, z), size);
        let around = area.grown(1);
        if self.taken.iter().any(|t| t.overlaps(&around)) || around.contains(pos(stands.x, around.min.y + 1, stands.z)) {
            return;
        }
        // In a river or a lake it can't be built properly: only the odd wet column is put up with.
        let wet = under.iter().filter(|u| u.1).count();
        if wet * 8 > under.len() {
            self.flooded = true;
            return;
        }
        if let Some(&found) = self.survey.built.iter().find(|b| around.contains(b.0)) {
            self.blocked.get_or_insert(found);
            return;
        }
        // Holes under the floor, water, and how far off it is. Digging out takes about a second a block, far longer than
        // walking a few blocks further. What we can't see counts as a little to dig.
        let holes: i32 = under.iter().map(|u| (base - u.0).max(0)).sum();
        let cost = holes * 2 + wet as i32 * 40 + unseen as i32 + dx.abs() + dz.abs() + self.survey.in_the_way(area);
        if self.best.is_none_or(|b| cost < b.0) {
            self.best = Some((cost, area.min));
        }
    }

    fn result(&self) -> Result<Pos, String> {
        self.best.map(|b| b.1).ok_or_else(|| match self.blocked {
            Some((p, name)) => {
                format!("there's no free ground here: something is built, such as {} at {}, {}, {}", name.replace('_', " "), p.x, p.y, p.z)
            }
            None if self.unknown => "I can't see enough of the ground around here".into(),
            None if self.flooded => "there's no dry ground around here".into(),
            None => "there's no free ground around here".into(),
        })
    }
}

/// Finds a place for a building at once, which only suits a small one. Returns its lowest corner.
pub fn choose(world: &World, size: Pos, sunk: i32, anchor: Vec3, yaw: Option<f64>, taken: &[Cuboid]) -> Result<Pos, String> {
    let mut search = Search::new(size, sunk, anchor, yaw, taken);
    loop {
        if let Some(found) = search.step(world, usize::MAX) {
            return found;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;
    use crate::proto::vec3;

    /// Flat grass with its top at 64.
    fn meadow() -> World {
        let mut w = World::new(0, true);
        for (x, z) in (-4..4).flat_map(|x| (-4..4).map(move |z| (x, z))) {
            w.add_empty(x, z);
        }
        for (x, z) in (-60..60).flat_map(|x| (-60..60).map(move |z| (x, z))) {
            w.set_named(pos(x, 63, z), "grass_block");
        }
        w
    }

    const EYES: Vec3 = vec3(0.5, 64.0 + EYE, 0.5);

    #[test]
    fn builds_on_the_ground_in_front() {
        let at = choose(&meadow(), pos(5, 4, 5), 0, EYES, Some(0.0), &[]).unwrap();
        assert_eq!(at, pos(-2, 64, 3), "south of us");
        let east = choose(&meadow(), pos(5, 4, 5), 1, EYES, Some(-90.0), &[]).unwrap();
        assert_eq!(east, pos(3, 63, -2), "east of us, and its floor in the ground");
    }

    #[test]
    fn keeps_off_what_is_built() {
        let mut w = meadow();
        w.set_named(pos(0, 64, 5), "oak_planks");
        let at = choose(&w, pos(5, 4, 5), 0, EYES, Some(0.0), &[]).unwrap();
        let area = Cuboid::new(at, pos(5, 4, 5)).grown(1);
        assert!(!area.contains(pos(0, 64, 5)), "{at:?}");
        let other = Cuboid::new(at, pos(5, 4, 5));
        let second = choose(&w, pos(5, 4, 5), 0, EYES, Some(0.0), &[other]).unwrap();
        assert!(!Cuboid::new(second, pos(5, 4, 5)).grown(1).overlaps(&other));
        assert_eq!(built_in(&w, Cuboid::new(pos(-2, 63, 3), pos(5, 4, 5)), |_| false), Some((pos(0, 64, 5), "oak_planks")));
        assert_eq!(built_in(&w, Cuboid::new(pos(-2, 63, 3), pos(5, 4, 5)), |p| p == pos(0, 64, 5)), None);
    }

    #[test]
    fn a_dungeon_is_no_house() {
        let mut w = meadow();
        let area = Cuboid::new(pos(-2, 60, 3), pos(5, 8, 5));
        let look = |w: &World| built_in(w, area, |p| w.at(p).is_some_and(|k| is_found_in_rock(k.name)));
        w.set_named(pos(0, 61, 5), "mossy_cobblestone");
        w.set_named(pos(1, 61, 5), "raw_iron_block");
        w.set_named(pos(1, 64, 5), "crafting_table");
        assert_eq!(look(&w), None);
        w.set_named(pos(0, 64, 5), "chest");
        assert_eq!(look(&w), Some((pos(0, 64, 5), "chest")), "a table beside a chest is somebody's");
        w.set_named(pos(0, 64, 5), "oak_planks");
        assert_eq!(look(&w), Some((pos(0, 64, 5), "oak_planks")));
    }

    #[test]
    fn knows_how_high_the_ground_is_around_a_building() {
        let mut w = meadow();
        let area = Cuboid::new(pos(-10, 30, -10), pos(20, 60, 20));
        // Trees don't count, nor does what stands on the site itself.
        for (x, z) in (-10..10).flat_map(|x| (-10..10).map(move |z| (x, z))) {
            w.set_named(pos(x, 80, z), "stone");
            w.set_named(pos(x + 20, 70, z), "oak_leaves");
        }
        assert_eq!(ground_around(&w, area), Some(64));
        assert_eq!(ground_around(&w, Cuboid::new(pos(5000, 30, 0), pos(20, 60, 20))), None);
    }

    #[test]
    fn keeps_out_of_the_water() {
        let mut w = meadow();
        for (x, z) in (-60..60).flat_map(|x| (-60..60).map(move |z| (x, z))) {
            w.set_named(pos(x, 64, z), "water");
        }
        let flooded = choose(&w, pos(5, 4, 5), 0, EYES, Some(0.0), &[]);
        assert_eq!(flooded, Err("there's no dry ground around here".into()));
    }

    #[test]
    fn goes_round_a_tree() {
        let mut w = meadow();
        for (x, z) in (-3..4).flat_map(|x| (4..9).map(move |z| (x, z))) {
            (65..67).for_each(|y| w.set_named(pos(x, y, z), "oak_leaves"));
        }
        let at = choose(&w, pos(5, 4, 5), 0, EYES, Some(0.0), &[]).unwrap();
        let there = Cuboid::new(at, pos(5, 4, 5));
        assert_eq!(Survey::of(&w, there).in_the_way(there), 0, "{at:?}");
        let tree = Cuboid::new(pos(-3, 64, 4), pos(7, 3, 5));
        assert_eq!(Survey::of(&w, tree.grown(3)).in_the_way(tree), 70);
    }

    #[test]
    fn finds_a_place_for_a_plan_far_wider_than_what_is_in_view() {
        let w = meadow();
        let mut search = Search::new(pos(1500, 40, 1500), 0, EYES, Some(0.0), &[]);
        let found = loop {
            if let Some(found) = search.step(&w, 40_000_000) {
                break found.unwrap();
            }
        };
        assert_eq!(found.y, 64);
        assert!(found.z > 0 && found.x < 0, "{found:?}");
        assert!(search.survey.under.len() < 20_000_000);
    }

    #[test]
    fn sinks_layers_of_earth() {
        let named = |name| data().block(name).unwrap().state;
        let mut plan = Blueprint::new(pos(3, 3, 3));
        for (x, z) in (0..3).flat_map(|x| (0..3).map(move |z| (x, z))) {
            plan.set(pos(x, 0, z), named("dirt"));
            plan.set(pos(x, 1, z), named("oak_planks"));
        }
        assert_eq!(sunk_layers(&plan), 1);
        plan.set(pos(0, 1, 0), named("dirt"));
        assert_eq!(sunk_layers(&plan), 1);
    }
}
