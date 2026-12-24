//! Where to put a building: on the flattest free ground in front of whoever asked, and never into what somebody built.

use rustc_hash::FxHashMap;

use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::kind::{Kind, kind_of};
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::proto::{Pos, Vec3, pos};

/// How far from the usual spot we look for a better one, each way.
const SEARCH: i32 = 16;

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
    fn of(world: &World, region: Cuboid) -> Survey {
        let (mut built, mut under) = (Vec::new(), Vec::new());
        for (x, z) in (region.min.x..=region.max.x).flat_map(|x| (region.min.z..=region.max.z).map(move |z| (x, z))) {
            let mut count = 0;
            under.push(count);
            for y in region.min.y..=region.max.y {
                if let Some(k) = world.kind(x, y, z) {
                    count += u16::from(k.bulk || k.leaves);
                    if looks_built(k) {
                        built.push((pos(x, y, z), k.name));
                    }
                }
                under.push(count);
            }
        }
        Survey { region, built, under }
    }

    /// How many blocks would have to be dug out of a box in it.
    fn in_the_way(&self, area: Cuboid) -> i32 {
        let r = self.region;
        let (deep, high) = (r.max.z - r.min.z + 1, r.max.y - r.min.y + 2);
        let below = |x: i32, z: i32, y: i32| {
            let column = (x - r.min.x) * deep + (z - r.min.z);
            i32::from(self.under[(column * high + (y - r.min.y).clamp(0, high - 1)) as usize])
        };
        let columns = (area.min.x..=area.max.x).flat_map(|x| (area.min.z..=area.max.z).map(move |z| (x, z)));
        columns.map(|(x, z)| below(x, z, area.max.y + 1) - below(x, z, area.min.y)).sum()
    }
}

/// Finds a place for a building. `anchor`: the eyes of whoever asked, and `yaw` the way they look. `taken`: what other
/// buildings have. Returns its lowest corner.
pub fn choose(world: &World, size: Pos, sunk: i32, anchor: Vec3, yaw: Option<f64>, taken: &[Cuboid]) -> Result<Pos, String> {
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
    let survey = Survey::of(world, region);
    let mut heights: FxHashMap<(i32, i32), Option<(i32, bool)>> = FxHashMap::default();
    let mut best: Option<(i32, Pos)> = None;
    let (mut blocked, mut unknown, mut flooded) = (None, false, false);
    let offsets = || (-SEARCH..=SEARCH).step_by(2);
    for (dx, dz) in offsets().flat_map(|dx| offsets().map(move |dz| (dx, dz))) {
        let (x, z) = (usual.x + dx, usual.z + dz);
        let columns = (x..x + size.x).flat_map(|x| (z..z + size.z).map(move |z| (x, z)));
        let Some(mut under) = columns.map(|c| *heights.entry(c).or_insert_with(|| ground(world, c.0, c.1, stands.y))).collect::<Option<Vec<_>>>()
        else {
            unknown = true;
            continue;
        };
        under.sort_unstable();
        let base = under[under.len() / 2].0;
        let area = Cuboid::new(pos(x, base + 1 - sunk, z), size);
        let around = area.grown(1);
        if taken.iter().any(|t| t.overlaps(&around)) || around.contains(pos(stands.x, around.min.y + 1, stands.z)) {
            continue;
        }
        // In a river or a lake it can't be built properly: only the odd wet column is put up with.
        let wet = under.iter().filter(|u| u.1).count();
        if wet * 8 > under.len() {
            flooded = true;
            continue;
        }
        if let Some(&found) = survey.built.iter().find(|b| around.contains(b.0)) {
            blocked.get_or_insert(found);
            continue;
        }
        // Holes under the floor, water, and how far off it is. Digging out takes about a second a block, far longer than
        // walking a few blocks further.
        let holes: i32 = under.iter().map(|u| (base - u.0).max(0)).sum();
        let cost = holes * 2 + wet as i32 * 40 + dx.abs() + dz.abs() + survey.in_the_way(area);
        if best.is_none_or(|b| cost < b.0) {
            best = Some((cost, area.min));
        }
    }
    best.map(|b| b.1).ok_or_else(|| match blocked {
        Some((p, name)) => {
            format!("there's no free ground here: something is built, such as {} at {}, {}, {}", name.replace('_', " "), p.x, p.y, p.z)
        }
        None if unknown => "I can't see enough of the ground around here".into(),
        None if flooded => "there's no dry ground around here".into(),
        None => "there's no free ground around here".into(),
    })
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
