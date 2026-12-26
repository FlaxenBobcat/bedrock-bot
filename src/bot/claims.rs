//! Which ore or tree each bot is after, so that the bots of one program don't all go for the same one. What a bot is
//! after counts as further off for the others, so they share one only if the next is a long walk away.

use std::sync::{Mutex, MutexGuard};

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::mine::is_buried;
use crate::proto::Pos;

/// What another bot is after counts as so much more work, in ticks: about 40 blocks of walking.
pub(super) const TAKEN: f64 = 500.0;
/// From a clump of trees we lay claim to what's this close to the first log, on the level.
const TRUNK: i32 = 4;

/// The server, the dimension and the block.
type Spot = (String, i32);

/// Who's after which blocks.
static CLAIMS: Mutex<Option<FxHashMap<Spot, FxHashMap<Pos, String>>>> = Mutex::new(None);

fn claims() -> MutexGuard<'static, Option<FxHashMap<Spot, FxHashMap<Pos, String>>>> {
    CLAIMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// These blocks are ours until this is dropped.
pub(super) struct Claim {
    spot: Spot,
    blocks: Vec<Pos>,
    by: String,
}

impl Claim {
    /// What somebody else is after stays theirs.
    fn take(spot: Spot, blocks: impl IntoIterator<Item = Pos>, by: &str) -> Claim {
        let mut all = claims();
        let here = all.get_or_insert_default().entry(spot.clone()).or_default();
        let is_ours = |p: &Pos| here.entry(*p).or_insert_with(|| by.to_owned()) == by;
        let blocks = blocks.into_iter().filter(is_ours).collect();
        Claim { spot, blocks, by: by.to_owned() }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(here) = claims().as_mut().and_then(|all| all.get_mut(&self.spot)) {
            for p in &self.blocks {
                if here.get(p) == Some(&self.by) {
                    here.remove(p);
                }
            }
        }
    }
}

/// Whether bots keep out of each other's way for it. There's plenty of stone, dirt and sand for everyone.
pub(super) fn is_shared_out(block: &str) -> bool {
    is_buried(block) || ["_log", "_stem", "_wood", "_hyphae"].iter().any(|end| block.ends_with(end))
}

/// The part of a clump that one bot is after: all of a vein of ore, but only the nearest tree of a wood.
fn share_of(clump: &[Pos], block: &str) -> Vec<Pos> {
    let first = clump[0];
    let is_near = |p: &&Pos| is_buried(block) || (p.x - first.x).abs().max((p.z - first.z).abs()) <= TRUNK;
    clump.iter().filter(is_near).copied().collect()
}

impl Bot {
    fn claim_spot(&self) -> Spot {
        (self.life.settings.server(), self.world.borrow().dimension)
    }

    /// The blocks that other bots are after.
    pub(super) fn taken(&self) -> FxHashSet<Pos> {
        let (all, me) = (claims(), self.life.player());
        let here = all.as_ref().and_then(|all| all.get(&self.claim_spot()));
        here.map_or_else(Default::default, |here| here.iter().filter(|(_, by)| **by != *me).map(|(p, _)| *p).collect())
    }

    /// The blocks that we're after ourselves.
    pub(super) fn claimed(&self) -> Vec<Pos> {
        let (all, me) = (claims(), self.life.player());
        let here = all.as_ref().and_then(|all| all.get(&self.claim_spot()));
        here.map_or_else(Vec::new, |here| here.iter().filter(|(_, by)| **by == *me).map(|(p, _)| *p).collect())
    }

    /// The same for somebody else.
    pub(super) fn claim_for(&self, who: &str, blocks: Vec<Pos>) -> Claim {
        Claim::take(self.claim_spot(), blocks, who)
    }

    /// Whether there's nothing in it but what somebody else is after.
    pub(super) fn is_all_taken(&self, choice: &super::gather::Choice) -> bool {
        let taken = self.taken();
        matches!(choice, super::gather::Choice::Dig { vein, .. } if vein.iter().all(|f| taken.contains(&f.at)))
    }

    /// Lays claim to what we're about to dig, if it's the kind of thing that's shared out. `clump`: nearest first.
    pub(super) fn claim(&self, clump: &[Pos], block: &str) -> Option<Claim> {
        let is_worth_it = !clump.is_empty() && is_shared_out(block);
        is_worth_it.then(|| Claim::take(self.claim_spot(), share_of(clump, block), &self.life.player()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::pos;

    fn owner(spot: &Spot, p: Pos) -> Option<String> {
        claims().as_ref()?.get(spot)?.get(&p).cloned()
    }

    #[test]
    fn a_block_is_for_one_bot_until_it_lets_go() {
        let spot = ("claims.test:1".to_owned(), 0);
        let (a, b) = (pos(0, 60, 0), pos(1, 60, 0));
        let first = Claim::take(spot.clone(), [a], "Rex");
        let second = Claim::take(spot.clone(), [a, b], "Max");
        assert_eq!((owner(&spot, a).as_deref(), owner(&spot, b).as_deref()), (Some("Rex"), Some("Max")));
        drop(second);
        assert_eq!((owner(&spot, a).as_deref(), owner(&spot, b)), (Some("Rex"), None), "only its own");
        assert_eq!(owner(&("claims.test:1".to_owned(), 1), a), None, "another dimension");
        drop(first);
        assert_eq!(owner(&spot, a), None);
    }

    #[test]
    fn takes_a_whole_vein_but_not_a_whole_wood() {
        let row: Vec<Pos> = (0..12).map(|x| pos(x, 60, 0)).collect();
        assert_eq!(share_of(&row, "iron_ore").len(), 12);
        assert_eq!(share_of(&row, "oak_log").len(), 5);
        assert!(is_shared_out("deepslate_diamond_ore") && is_shared_out("crimson_stem") && !is_shared_out("stone") && !is_shared_out("dirt"));
    }
}
