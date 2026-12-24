//! What the land looks like from above: for each column of blocks the one on top, how high it is, and how deep the water
//! over it. The console draws its map from this.

use std::sync::LazyLock;

use super::data::data;
use super::kind::{Kind, kind_of};
use super::world::{MAX_Y, MIN_Y, World};

/// Columns along the side of a chunk, and in all of it.
pub const SIDE: i32 = 16;
pub const COLUMNS: usize = 256;
/// The height of a column we know nothing of.
pub const UNSEEN: i16 = i16::MIN;
const NETHER: i32 = 1;
/// The bedrock over the Nether ends here.
const NETHER_TOP: i32 = 127;

/// A chunk from above. A column's place in the lists is `z * 16 + x`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// Which block, by its place in the game's list. For water that's the water, whatever grows in it.
    pub block: [u16; COLUMNS],
    pub height: [i16; COLUMNS],
    /// How many blocks of water are on top of each other.
    pub depth: [u8; COLUMNS],
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// Air, and small things that stand on the ground rather than being it.
    Through,
    Ground,
    Water,
}

static LOOKS: LazyLock<Vec<Look>> = LazyLock::new(|| {
    let look = |k: &Kind| match k.name {
        _ if k.water => Look::Water,
        "snow_layer" | "waterlily" => Look::Ground,
        "barrier" | "glass" | "glass_pane" | "structure_void" | "invisible_bedrock" => Look::Through,
        name if name.starts_with("light_block") => Look::Through,
        name if k.lava || name.ends_with("carpet") => Look::Ground,
        _ if k.bulk => Look::Ground,
        _ => Look::Through,
    };
    (0..data().states.len() as u16).map(|state| look(kind_of(state))).collect()
});

static WATER: LazyLock<u16> = LazyLock::new(|| data().block("water").map_or(0, |b| data().states[usize::from(b.state)].block));

impl Ground {
    /// Looks at a chunk of the map. None: there's no ground to be seen in it.
    pub fn of(world: &World, cx: i32, cz: i32) -> Option<Ground> {
        let mut ground = Ground { block: [0; COLUMNS], height: [UNSEEN; COLUMNS], depth: [0; COLUMNS] };
        for i in 0..COLUMNS {
            let (x, z) = (cx * SIDE + i as i32 % SIDE, cz * SIDE + i as i32 / SIDE);
            if let Some((block, height, depth)) = top_of(world, x, z) {
                (ground.block[i], ground.height[i], ground.depth[i]) = (block, height, depth);
            }
        }
        ground.height.iter().any(|&h| h != UNSEEN).then_some(ground)
    }
}

/// The block on top of a column, its height, and how deep the water is there.
fn top_of(world: &World, x: i32, z: i32) -> Option<(u16, i16, u8)> {
    let look = |y: i32| world.state(x, y, z).map(|state| (LOOKS[usize::from(state)], state));
    let mut from = MAX_Y - 1;
    if world.dimension == NETHER {
        // The land is what's below the roof: the first floor with room to stand on it.
        let is_open = |y: i32| look(y).is_none_or(|l| l.0 == Look::Through);
        from = (MIN_Y + 1..NETHER_TOP).rev().find(|&y| is_open(y) && is_open(y - 1) && !is_open(NETHER_TOP.min(y + 1)))?;
    }
    let mut water: Option<i32> = None;
    for y in (MIN_Y..=from).rev() {
        let (look, state) = look(y)?;
        match (look, water) {
            (Look::Water, None) => water = Some(y),
            (Look::Ground, None) => return Some((data().states[usize::from(state)].block, y as i16, 0)),
            (Look::Ground, Some(surface)) => return Some((*WATER, surface as i16, (surface - y).min(255) as u8)),
            _ => {}
        }
    }
    water.map(|surface| (*WATER, surface as i16, 255))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    fn name(ground: &Ground, i: usize) -> &'static str {
        &data().blocks[usize::from(ground.block[i])].name
    }

    #[test]
    fn sees_the_ground_and_not_what_grows_on_it() {
        let mut world = World::new(0, true);
        world.add_empty(-1, 2);
        assert_eq!(Ground::of(&world, -1, 2), None);
        assert_eq!(Ground::of(&world, 0, 0), None, "not on the map");
        let at = |x: i32, y: i32, z: i32| pos(-16 + x, y, 32 + z);
        world.set_named(at(1, 63, 0), "grass_block");
        world.set_named(at(1, 64, 0), "short_grass");
        world.set_named(at(2, 63, 0), "grass_block");
        world.set_named(at(2, 70, 0), "oak_leaves");
        world.set_named(at(3, 58, 1), "sand");
        (59..63).for_each(|y| world.set_named(at(3, y, 1), if y == 59 { "seagrass" } else { "water" }));
        let ground = Ground::of(&world, -1, 2).unwrap();
        assert_eq!((name(&ground, 1), ground.height[1], ground.depth[1]), ("grass_block", 63, 0));
        assert_eq!((name(&ground, 2), ground.height[2]), ("oak_leaves", 70));
        assert_eq!((name(&ground, 19), ground.height[19], ground.depth[19]), ("water", 62, 4));
        assert_eq!(ground.height[0], UNSEEN);
    }

    #[test]
    fn looks_under_the_roof_of_the_nether() {
        let mut world = World::new(NETHER, true);
        world.add_empty(0, 0);
        (120..128).for_each(|y| world.set_named(pos(0, y, 0), "bedrock"));
        world.set_named(pos(0, 118, 0), "netherrack");
        world.set_named(pos(0, 40, 0), "netherrack");
        let ground = Ground::of(&world, 0, 0).unwrap();
        assert_eq!((name(&ground, 0), ground.height[0]), ("netherrack", 40), "a gap of one block isn't room");
    }
}
