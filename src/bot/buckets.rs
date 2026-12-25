//! Buckets: filling them with water, lava or milk, and making obsidian by pouring water over lava.

use std::rc::Rc;

use super::Bot;
use super::escape::BUCKET_SLOT;
use super::gather::block_of;
use super::hands::{beyond, side_facing};
use super::planner::{Act, Liquid, PlanStep};
use super::script::{Step, turn, until, wait};
use super::travel::apart;
use super::walk::{distance, middle};
use super::work::{GiveUp, Outcome};
use crate::game::kind::Kind;
use crate::path::router::Goal;
use crate::proto::send::{Touch, UseOn, use_on_entity};
use crate::proto::{Pos, pos, vec3};

/// Who gives milk.
const MILKERS: [&str; 3] = ["cow", "mooshroom", "goat"];
/// After so many tries that came to nothing, we give it up.
const MISSES: u32 = 4;

fn up(p: Pos) -> Pos {
    pos(p.x, p.y + 1, p.z)
}

/// Where water poured next to the lava at `lava` runs over it: a block at its level, with air above both.
fn pour_spot(lava: Pos, kind: impl Fn(Pos) -> Option<&'static Kind>) -> Option<Pos> {
    let is_air = |p| kind(p).is_some_and(|k| k.name == "air");
    if !is_air(up(lava)) {
        return None;
    }
    let beside = [4, 5, 2, 3].map(|side| beyond(lava, side));
    beside.into_iter().find(|&g| kind(g).is_some_and(|k| k.full && !k.lava && !k.falling) && is_air(up(g)))
}

/// Whether mining a block leaves no lava for what it drops to fall into, or to run into the hole.
fn is_safe_to_take(p: Pos, kind: impl Fn(Pos) -> Option<&'static Kind>) -> bool {
    [0, 2, 3, 4, 5].into_iter().all(|side| kind(beyond(p, side)).is_some_and(|k| !k.lava))
}

impl Bot {
    /// Fills so many buckets, from whatever is nearest.
    pub(super) async fn fill(self: &Rc<Self>, liquid: Liquid, count: i32) -> Outcome {
        let filled = liquid.bucket();
        let target = self.count(filled) + count;
        let mut misses = 0;
        // With no empty bucket left the plan is made again, and another one with it.
        while self.count(filled) < target && self.count("bucket") > 0 {
            self.make_room(&[filled]).await?;
            let got = match liquid {
                Liquid::Milk => self.milk().await?,
                Liquid::Water | Liquid::Lava => self.scoop(liquid).await?,
            };
            if got {
                self.work.gather.note_progress();
                continue;
            }
            misses += 1;
            if misses >= MISSES {
                return GiveUp::because(format!("I couldn't fill a bucket with {}", liquid.name()));
            }
        }
        Ok(())
    }

    /// The nearest source that will do: open to the air, and one we haven't given up on.
    pub(super) fn source_of(&self, liquid: Liquid, will_do: impl Fn(Pos) -> bool) -> Option<Pos> {
        let is_lava = liquid == Liquid::Lava;
        let near = {
            let world = self.world.borrow();
            let is_open = |p: Pos| world.at(up(p)).is_some_and(|k| k.name == "air");
            world.find_where(|k| k.source && k.lava == is_lava, |p| self.may_go(p) && is_open(p), self.position.get(), 64)
        };
        // Lava is a thing to look for like ore, when only what's been in view counts.
        let must_be_seen = is_lava && self.life.settings.only_ore_in_sight;
        near.into_iter().map(|found| found.0).find(|&p| will_do(p) && (!must_be_seen || self.is_known(p)))
    }

    /// Walks up to a source and takes it into a bucket. Returns whether it's in.
    async fn scoop(self: &Rc<Self>, liquid: Liquid) -> Result<bool, GiveUp> {
        let Some(at) = self.source_of(liquid, |_| true) else {
            self.find_liquid(liquid).await?;
            return Ok(false);
        };
        self.now(format!("Filling a bucket with {}", liquid.name()));
        self.work.watch.aim_at([at]);
        let got = self.get_in_view(at).await && self.take_up(at, liquid.bucket()).await;
        if !got {
            self.skip(at, 2400);
        }
        Ok(got)
    }

    /// Walks on until there's some of it in sight.
    async fn find_liquid(self: &Rc<Self>, liquid: Liquid) -> Result<(), GiveUp> {
        // Where we've only just come, the map may still be on its way.
        if until(40, || self.source_of(liquid, |_| true).is_some()).await || self.roam(liquid.name(), &[], || self.source_of(liquid, |_| true).is_some()).await? {
            return Ok(());
        }
        GiveUp::because(format!("I explored and found no {}", liquid.name()))
    }

    /// Takes what's at `at` into an empty bucket. Returns whether it's in.
    pub(super) async fn take_up(&self, at: Pos, filled: &str) -> bool {
        let had = self.count(filled);
        let Some(slot) = self.bag.has("bucket") else { return false };
        if !self.hold(slot, BUCKET_SLOT).await {
            return false;
        }
        turn(Step::look(self.face(middle(at)))).await;
        self.click(at, side_facing(at, self.position.get()));
        self.use_held(UseOn::Air);
        until(12, || self.count(filled) > had).await
    }

    /// Pours our water on top of a block. Returns whether it left the bucket.
    pub(super) async fn pour_on(&self, ground: Pos) -> bool {
        let had = self.count("water_bucket");
        let Some(slot) = self.bag.has("water_bucket") else { return false };
        if !self.hold(slot, BUCKET_SLOT).await {
            return false;
        }
        turn(Step::look(self.face(middle(ground)))).await;
        self.click(ground, 1);
        until(10, || self.count("water_bucket") < had).await
    }

    // ---- Milk ----

    /// The nearest grown animal that gives milk.
    fn milker(&self) -> Option<(u64, crate::proto::Vec3)> {
        let (tick, me) = (self.tick.get(), self.position.get());
        let entities = self.entities.borrow();
        let fit = entities.iter().filter(|(id, e)| {
            MILKERS.contains(&e.kind)
                && !self.work.young.borrow().contains(&e.unique)
                && !self.is_forbidden(e.pos.x, e.pos.z)
                && !self.work.gather.is_skipped_mob(**id, tick)
        });
        fit.map(|(&id, e)| (id, e.pos)).min_by(|a, b| distance(a.1, me).total_cmp(&distance(b.1, me)))
    }

    /// Milks a cow. Returns whether the bucket is full.
    async fn milk(self: &Rc<Self>) -> Result<bool, GiveUp> {
        let Some((id, _)) = self.milker() else {
            let cows = PlanStep { token: Liquid::Milk.bucket(), count: 1, act: Act::Hunt { mobs: MILKERS.to_vec() } };
            if !self.roam("a cow", std::slice::from_ref(&cows), || self.milker().is_some()).await? {
                return GiveUp::because("I explored and found no cow");
            }
            return Ok(false);
        };
        self.now("Milking");
        self.work.watch.aim_at_mob(id);
        let had = self.count("milk_bucket");
        let where_is = || self.entities.borrow().get(&id).map(|e| e.pos);
        for _ in 0..6 {
            let Some(at) = where_is() else { break };
            if self.reach_to(at) > 2.5 || !self.can_see(at) {
                self.travel(Goal::near(block_of(at), 2.0, 1), 1).await;
                continue;
            }
            let Some(slot) = self.bag.has("bucket") else { return Ok(false) };
            if !self.hold(slot, BUCKET_SLOT).await {
                break;
            }
            turn(Step::look(self.face(vec3(at.x, at.y + 0.8, at.z)))).await;
            self.send(use_on_entity(id, Touch::Interact, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
            if until(15, || self.count("milk_bucket") > had).await {
                return Ok(true);
            }
        }
        self.work.gather.skip_mob(id, self.tick.get() + 1200);
        Ok(false)
    }

    // ---- Obsidian ----

    /// Makes so many blocks of obsidian and takes them: water over a pool of lava, then the pickaxe.
    pub(super) async fn make_obsidian(self: &Rc<Self>, count: i32) -> Outcome {
        if self.is_in_nether() {
            return GiveUp::because("water dries up in the Nether, so I can't make obsidian here");
        }
        let target = self.count("obsidian") + count;
        let mut made: Vec<Pos> = Vec::new();
        let mut misses = 0;
        while self.count("obsidian") < target {
            if self.pick_level() < 4 {
                return Ok(()); // a new pickaxe first
            }
            self.make_room(&["obsidian"]).await?;
            made.retain(|&p| self.block_name(p) == "obsidian");
            if let Some(p) = self.nearest_takeable(&made) {
                if !self.take_obsidian(p).await {
                    made.retain(|&other| other != p);
                }
                continue;
            }
            if self.count("water_bucket") == 0 {
                return Ok(()); // the plan fills one again
            }
            let kind = |p| self.kind(p);
            let Some(lava) = self.source_of(Liquid::Lava, |p| pour_spot(p, kind).is_some()) else {
                self.find_liquid(Liquid::Lava).await?;
                misses += 1;
                if misses >= MISSES {
                    return GiveUp::because("I see no lava I could pour water on safely");
                }
                continue;
            };
            let fresh = self.pour_over(lava).await;
            if fresh.is_empty() {
                self.skip(lava, 6000);
                misses += 1;
                if misses >= MISSES {
                    return GiveUp::because("pouring water on the lava here got me no obsidian");
                }
            }
            made.extend(fresh);
        }
        Ok(())
    }

    /// The nearest block of ours that can be taken without losing it to the lava.
    fn nearest_takeable(&self, made: &[Pos]) -> Option<Pos> {
        let kind = |p| self.kind(p);
        let takeable = made.iter().copied().filter(|&p| self.may_go(p) && is_safe_to_take(p, kind));
        takeable.min_by(|&a, &b| self.distance_to(a).total_cmp(&self.distance_to(b)))
    }

    /// Pours water next to a pool, takes it back, and says what turned to obsidian.
    async fn pour_over(self: &Rc<Self>, lava: Pos) -> Vec<Pos> {
        let Some(ground) = pour_spot(lava, |p| self.kind(p)) else { return Vec::new() };
        self.now("Pouring water over lava");
        self.work.watch.aim_at([lava]);
        let is_near = |p: Pos| apart(p, ground) <= 8.0 && (p.y - lava.y).abs() <= 1;
        let pool = self.world.borrow().find_where(|k| k.lava && k.source, is_near, middle(ground), 200);
        if !self.get_in_view(ground).await || !self.pour_on(ground).await {
            return Vec::new();
        }
        wait(60).await; // it spreads a block every quarter second, seven at most
        if self.get_in_view(up(ground)).await {
            self.take_up(up(ground), "water_bucket").await;
        }
        wait(40).await; // and runs off
        pool.into_iter().map(|found| found.0).filter(|&p| self.block_name(p) == "obsidian").collect()
    }

    async fn take_obsidian(self: &Rc<Self>, p: Pos) -> bool {
        self.now("Mining obsidian");
        self.work.watch.aim_at([p]);
        if !self.get_in_view(p).await || !self.dig(p).await {
            self.skip(p, 1200);
            return false;
        }
        self.work.gather.note_progress();
        wait(6).await;
        self.collect(&|n| n == "obsidian", 6.0).await;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;
    use crate::game::kind::kind_of;

    fn block(name: &str) -> &'static Kind {
        kind_of(data().block(name).unwrap().state)
    }

    /// A pool of lava at x >= 1, level with a stone floor elsewhere.
    fn pool(p: Pos) -> Option<&'static Kind> {
        Some(block(if p.y > 63 {
            "air"
        } else if p.y == 63 && p.x >= 1 {
            "lava"
        } else {
            "stone"
        }))
    }

    #[test]
    fn water_goes_on_the_shore_beside_the_lava() {
        assert_eq!(pour_spot(pos(1, 63, 0), pool), Some(pos(0, 63, 0)));
        assert_eq!(pour_spot(pos(5, 63, 0), pool), None, "lava all around");
        assert_eq!(pour_spot(pos(1, 62, 0), pool), None, "under a block");
    }

    #[test]
    fn obsidian_over_lava_stays_where_it_is() {
        assert!(is_safe_to_take(pos(-3, 63, 0), pool));
        assert!(!is_safe_to_take(pos(0, 63, 0), pool), "lava beside it");
        assert!(!is_safe_to_take(pos(2, 64, 0), pool), "lava under it");
    }
}
