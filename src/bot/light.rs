//! Torches in the mines and caves we work in. Monsters only come up where no block gives off any light, and the game
//! sends none of its light along, so we work it out from the blocks around us.

use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::Bot;
use super::hands::{PLACE_SLOT, beyond};
use super::planner::{Token, is_coal, is_planks};
use super::script::{Step, turn, until};
use super::walk::middle;
use crate::game::data::data;
use crate::game::kind::Kind;
use crate::proto::{Pos, pos, vec3};

/// The least block light we leave where we stand. From there it takes another few steps to where there's none, so this
/// also lights the side cuts.
const DARK_BELOW: u8 = 5;
/// How many crafts of four torches at a time, at the most.
const BATCH: i32 = 4;
/// How high we look for the ground above us.
const UP: i32 = 40;
/// Sticks we hold back for the next tools.
const SPARE_STICKS: i32 = 2;

/// The light a block gives off.
pub fn emission(name: &str) -> u8 {
    match name {
        "lava" | "flowing_lava" | "fire" | "glowstone" | "sea_lantern" | "shroomlight" | "lantern" | "campfire" | "lit_pumpkin" | "beacon"
        | "conduit" | "lit_redstone_lamp" | "end_portal" => 15,
        "ochre_froglight" | "verdant_froglight" | "pearlescent_froglight" => 15,
        "torch" | "copper_torch" | "cave_vines_body_with_berries" | "cave_vines_head_with_berries" | "end_rod" => 14,
        "lit_furnace" | "lit_blast_furnace" | "lit_smoker" => 13,
        "soul_torch" | "soul_lantern" | "soul_fire" | "soul_campfire" | "crying_obsidian" => 10,
        "redstone_torch" | "enchanting_table" | "ender_chest" | "glow_lichen" => 7,
        "sea_pickle" => 6,
        "amethyst_cluster" => 5,
        "magma" => 3,
        "brown_mushroom" => 1,
        name if name.ends_with("copper_lantern") => 15,
        _ => 0,
    }
}

/// The light this very block gives off: a campfire can be out.
pub(super) fn gives_off(k: &Kind) -> u8 {
    let is_out = || data().property(k.state, "extinguished").is_some_and(|v| v.as_i64() == Some(1) || v.as_bool() == Some(true));
    if k.name.ends_with("campfire") && is_out() { 0 } else { emission(k.name) }
}

/// How much weaker light is once it's in this block. None: it doesn't get in. Slabs, stairs and the like let it through.
pub(super) fn light_lost(k: &Kind) -> Option<u8> {
    let is_low = || matches!(k.name, "farmland" | "grass_path" | "soul_sand" | "mud");
    let is_whole = || k.full && k.under == 0.0 && k.door.is_none() && data().shape(k.state).len() <= 1;
    if !k.bulk || !is_whole() && !is_low() {
        return Some(1);
    }
    match k.name {
        "tinted_glass" => None,
        "ice" | "frosted_ice" => Some(3),
        "slime" | "mob_spawner" | "beacon" => Some(1),
        name if k.leaves || name.contains("glass") || name.ends_with("copper_grate") => Some(1),
        _ => None,
    }
}

/// Whether the block light at a place is at least `enough`, looking no further than a light could reach that far from.
pub fn is_lit(from: Pos, enough: u8, kind: impl Fn(Pos) -> Option<&'static Kind>) -> bool {
    let mut seen = FxHashSet::from_iter([from]);
    let mut edge = vec![from];
    for far in 0..=15u8.saturating_sub(enough) {
        let mut next = Vec::new();
        for p in edge {
            let Some(k) = kind(p) else { continue };
            if gives_off(k) >= enough + far {
                return true;
            }
            if far > 0 && light_lost(k).is_none() {
                continue;
            }
            next.extend((0..6).map(|side| beyond(p, side)).filter(|&n| seen.insert(n)));
        }
        edge = next;
    }
    false
}

/// Whether there's natural ground over a place: a cave or a mine, rather than the open air, a tree or a house.
pub fn is_underground(p: Pos, kind: impl Fn(Pos) -> Option<&'static Kind>) -> bool {
    let is_ground = |k: &Kind| k.natural && k.full && !k.leaves && !k.name.ends_with("_log");
    (p.y + 2..p.y + UP).filter(|&y| kind(pos(p.x, y, p.z)).is_some_and(is_ground)).nth(1).is_some()
}

/// Whether to come up before exploring. What we explore for stands on the land, and from below we'd dig through rock for
/// a long way without ever seeing it. The other dimensions have no land to come up to.
pub fn explores_from_above(p: Pos, dimension: i32, kind: impl Fn(Pos) -> Option<&'static Kind>) -> bool {
    dimension == 0 && is_underground(p, kind)
}

/// How many times to craft four torches with what we have, given how often we could do each thing that goes into them.
fn batches(coal: i32, sticks: i32) -> i32 {
    // Half of the coal stays for the furnace.
    BATCH.min((coal + 1) / 2).min(sticks)
}

impl Bot {
    /// Whether to put a torch down where we stand: on a job or a trip, underground, in the dark and with nothing about.
    pub(super) fn wants_light(&self) -> bool {
        if self.work.lighting.get() || self.course.following().is_some() || !self.on_ground() || self.in_water() {
            return false;
        }
        let feet = self.footing();
        let can_light = self.count("torch") > 0 || (self.bag.count(is_coal) > 0 && self.stick_supply() > 0);
        if !can_light || self.work.light_seen.get() == Some(feet) {
            return false;
        }
        let is_dark = self.torch_hold(feet, &[]).is_some() && is_underground(feet, |p| self.kind(p)) && !is_lit(feet, DARK_BELOW, |p| self.kind(p));
        if !is_dark {
            self.work.light_seen.set(Some(feet));
        }
        is_dark && self.crowd(6.0).is_empty()
    }

    /// The block to put a torch on for this spot, and which side of it to click. Walls first: a torch on the floor comes off
    /// when we dig down through it. Nor on what's about to be dug or to fall, which `ahead` and its name say.
    fn torch_hold(&self, p: Pos, ahead: &[Pos]) -> Option<(Pos, u8)> {
        if !self.kind(p).is_some_and(|k| k.name == "air") {
            return None;
        }
        let will_stay = |on| self.kind(on).is_some_and(|k| k.full && k.bulk && !k.falling && !k.name.ends_with("_ore"));
        [4, 5, 2, 3, 1]
            .into_iter()
            .map(|side| (beyond(p, side ^ 1), side))
            .find(|&(on, _)| will_stay(on) && !ahead.contains(&on) && !self.opens_at(on))
    }

    fn stick_supply(&self) -> i32 {
        self.count("stick") + i32::from(self.bag.count(is_planks) >= 2) * 4
    }

    /// Puts a torch at our feet, if it's dark there, making some first when we're out. `ahead`: what we're about to dig.
    pub(super) async fn light_up(self: &Rc<Self>, ahead: &[Pos]) {
        if !self.wants_light() {
            return;
        }
        // One go for each spot, whether it works or not.
        self.work.light_seen.set(Some(self.footing()));
        if self.count("torch") == 0 && !self.make_torches().await {
            return;
        }
        let Some(slot) = self.bag.has("torch") else { return };
        if !self.hold(slot, PLACE_SLOT).await {
            return;
        }
        let feet = self.footing(); // getting the torch out may have taken a while
        let Some((on, side)) = self.torch_hold(feet, ahead) else { return };
        let (a, b) = (middle(on), middle(feet));
        turn(Step::look(self.face(vec3(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y), f64::midpoint(a.z, b.z))))).await;
        self.click_beside(on, side);
        if until(10, || self.block_name(feet).ends_with("torch")).await {
            self.log(format!("Lit the dark at {}, {}, {}", feet.x, feet.y, feet.z));
            self.refresh_bag();
        }
    }

    async fn make_torches(self: &Rc<Self>) -> bool {
        if self.count("stick") < SPARE_STICKS + 1 && self.bag.count(is_planks) >= 2 && !self.craft_one("stick", 1).await {
            return false;
        }
        let sticks = self.count("stick");
        let spare = (sticks - SPARE_STICKS).max(sticks.min(1));
        let times = batches(self.bag.count(is_coal) as i32, spare);
        times > 0 && self.craft_one("torch", times).await
    }

    /// Crafts in the bag what goes without a table, by whichever recipe we have it all for.
    async fn craft_one(self: &Rc<Self>, token: Token, times: i32) -> bool {
        let Some(planner) = self.planner() else { return false };
        let way = planner.recipes_for(token).find(|w| w.size <= 2 && w.needs.iter().all(|&(need, n)| self.count(need) >= n * times)).cloned();
        match way {
            Some(way) => self.craft(&way, times).await.is_ok(),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::kind::kind_of;

    fn named(name: &str) -> &'static Kind {
        let state = (0..data().states.len() as u16).find(|&s| data().block_at(s).name == name).unwrap();
        kind_of(state)
    }

    /// A tunnel along x, one wide and two high, in stone. What stands in it is given.
    fn tunnel<'a>(with: &'a [(Pos, &'static str)]) -> impl Fn(Pos) -> Option<&'static Kind> + 'a {
        move |p| {
            let name = with.iter().find(|w| w.0 == p).map_or(if p.z == 0 && (0..2).contains(&p.y) { "air" } else { "stone" }, |w| w.1);
            Some(named(name))
        }
    }

    #[test]
    fn we_come_up_from_a_mine_before_we_explore() {
        assert!(explores_from_above(pos(0, 0, 0), 0, tunnel(&[])));
        assert!(!explores_from_above(pos(0, 0, 0), 1, tunnel(&[])), "the Nether has a roof");
        let land = |p: Pos| Some(named(if p.y < 0 { "stone" } else { "air" }));
        assert!(!explores_from_above(pos(0, 0, 0), 0, land));
    }

    #[test]
    fn a_torch_lights_as_far_as_its_light_goes() {
        let with = [(pos(0, 0, 0), "torch")];
        assert!(is_lit(pos(9, 0, 0), 5, tunnel(&with)), "14 - 9");
        assert!(!is_lit(pos(10, 0, 0), 5, tunnel(&with)));
        assert!(is_lit(pos(13, 0, 0), 1, tunnel(&with)));
        assert!(!is_lit(pos(14, 0, 0), 1, tunnel(&with)));
    }

    #[test]
    fn light_does_not_go_through_stone() {
        let with = [(pos(0, 0, 0), "torch"), (pos(3, 0, 0), "stone"), (pos(3, 1, 0), "stone")];
        assert!(is_lit(pos(2, 0, 0), 5, tunnel(&with)));
        assert!(!is_lit(pos(4, 0, 0), 1, tunnel(&with)));
    }

    #[test]
    fn some_blocks_let_light_through() {
        let with = |name| [(pos(0, 0, 0), "torch"), (pos(3, 0, 0), name), (pos(3, 1, 0), name)];
        for (name, is_through) in
            [("glass", true), ("oak_stairs", true), ("oak_slab", true), ("oak_leaves", true), ("tinted_glass", false), ("mud", false)]
        {
            assert_eq!(is_lit(pos(5, 0, 0), 5, tunnel(&with(name))), is_through, "{name}");
        }
    }

    #[test]
    fn what_shines_from_inside_a_wall_counts() {
        let with = [(pos(3, 0, 1), "glowstone")];
        assert!(is_lit(pos(0, 0, 0), 5, tunnel(&with)));
    }

    #[test]
    fn underground_is_under_natural_ground() {
        let with = [];
        assert!(is_underground(pos(0, 0, 0), tunnel(&with)));
        let roofs = |name: &'static str| move |p: Pos| Some(named(if p.y == 3 { name } else { "air" }));
        assert!(!is_underground(pos(0, 0, 0), roofs("stone")), "a single block isn't ground");
        let thick = |name: &'static str| move |p: Pos| Some(named(if (3..6).contains(&p.y) { name } else { "air" }));
        assert!(is_underground(pos(0, 0, 0), thick("stone")));
        assert!(!is_underground(pos(0, 0, 0), thick("oak_leaves")));
        assert!(!is_underground(pos(0, 0, 0), thick("oak_planks")));
    }

    #[test]
    fn half_the_coal_stays_for_the_furnace() {
        assert_eq!(batches(1, 4), 1);
        assert_eq!(batches(4, 8), 2);
        assert_eq!(batches(20, 2), 2);
        assert_eq!(batches(20, 20), BATCH);
        assert_eq!(batches(0, 9), 0);
    }
}
