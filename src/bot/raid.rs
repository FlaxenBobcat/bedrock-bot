//! Raids on a village: goes after the raiders wave by wave until the village is safe, or starts a raid with an ominous
//! bottle first.
//!
//! The fighting itself is that of any other fight. What's here is finding the next one to go for, and knowing when it's over:
//! the server blows a horn for every wave, and calls whoever helped a hero at the end.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::bag::weapon_score;
use super::entities::LONG_AGO;
use super::hands::PLACE_SLOT;
use super::nether::OVERWORLD;
use super::script::{Step, turn, unless, until};
use super::senses::effect;
use super::travel::apart;
use super::walk::{distance, feet_of, flat};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::packets::Event;
use crate::proto::send::UseOn;
use crate::proto::{Pos, Vec3, pos};

const BOTTLE: &str = "ominous_bottle";
/// Looks for the village this far around.
const VILLAGE: f64 = 64.0;
/// Goes after raiders this far from the middle of the village.
const RANGE: f64 = 96.0;
/// A raider this close is dealt with as in any other fight.
const AT_IT: f64 = 4.0;
/// Plans again when the one we're after has gone so far.
const MOVED: f64 = 6.0;
/// Someone else is on it when they're this much nearer.
const NEARER: f64 = 4.0;
/// Ticks we leave alone one that we can't get to.
const SKIPPED: i64 = 300;
/// The first wave takes 45 seconds from when we're noticed, and a next one comes at most so long after the last raider.
const BEGINS: i64 = 1400;
const QUIET: i64 = 1200;
/// With nobody in sight for so long, goes round the village to look.
const LOOK: i64 = 400;
const ROUND: i32 = 24;
/// Dying this often is enough.
const MOST_TRIES: u32 = 5;

pub(super) fn is_raider(kind: &str) -> bool {
    matches!(kind, "pillager" | "vindicator" | "evocation_illager" | "vex" | "ravager" | "witch")
}

/// The last horn we heard: where, and when.
pub(super) struct Horn(Cell<(Option<Vec3>, i64)>);

impl Default for Horn {
    fn default() -> Self {
        Horn(Cell::new((None, LONG_AGO)))
    }
}

/// What's kept when the job begins again, as after dying.
#[derive(Default)]
struct Progress {
    tries: Cell<u32>,
    middle: Cell<Option<Pos>>,
    /// Whether there's been a raider or a horn, and how many we had killed before.
    seen: Cell<bool>,
    kills: Cell<Option<u32>>,
    /// The bottle has been drunk.
    drunk: Cell<bool>,
}

/// The one to go for: the nearest that's not somebody else's, or else the nearest. Whoever makes others appear goes first.
/// Each comes with what it is, how far it is from us, and how far from the nearest of the others.
fn pick(raiders: &[(u64, &str, f64, f64)]) -> Option<u64> {
    let rank = |r: &&(u64, &str, f64, f64)| r.2 - if r.1 == "evocation_illager" { 12.0 } else { 0.0 };
    let ours = raiders.iter().filter(|r| r.3 + NEARER > r.2).min_by(|a, b| rank(a).total_cmp(&rank(b)));
    ours.or_else(|| raiders.iter().min_by(|a, b| rank(a).total_cmp(&rank(b)))).map(|r| r.0)
}

impl Bot {
    pub(super) fn watch_raid(&self, event: &Event) {
        if let Event::Sound { sound, position, .. } = event
            && sound == "raid.horn"
        {
            self.work.horn.0.set((Some(*position), self.tick.get()));
        }
    }

    /// `raid`, and `raid start` to bring one about.
    pub(super) fn order_raid(self: &Rc<Self>, args: &[&str], sender: &str) {
        let start = match args {
            [] => false,
            ["start"] => true,
            _ => return self.usage("raid [start]"),
        };
        if self.world.borrow().dimension != OVERWORLD {
            return self.refuse("There are no villages here. Take me to one in the Overworld.");
        }
        let from = self.find_player(sender).filter(|p| !p.gone).map_or(self.position.get(), |p| p.pos);
        let has_raiders = self.entities.borrow().values().any(|e| is_raider(e.kind) && distance(e.pos, from) < RANGE);
        let Some(middle) = self.village_near(from).or_else(|| (has_raiders && !start).then(|| feet_of(from))) else {
            return self.refuse("I see no village here. Take me to one, close to its bell.");
        };
        if self.bag.best(weapon_score).is_none() {
            return self.refuse("I need a sword or an axe for that. Give me one, or say \"gear iron\".");
        }
        if start && self.bag.has(BOTTLE).is_none() && !self.has_omen() {
            return self.refuse("To start a raid I need an ominous bottle. Give me one first.");
        }
        self.stand_down("starting a job");
        let bare = if self.is_poorly_equipped() { " I'd do better with iron armour." } else { "" };
        self.say(format!(
            "{} the village at {}, {}, {}.{bare}",
            if start { "Starting a raid on" } else { "Defending" },
            middle.x,
            middle.y,
            middle.z
        ));
        let progress = Rc::new(Progress { middle: Cell::new(Some(middle)), ..Default::default() });
        self.start_task("fighting a raid", move |bot| {
            let progress = progress.clone();
            async move { bot.fight_raid(start, &progress).await }
        });
    }

    fn has_omen(&self) -> bool {
        self.has_effect(effect::BAD_OMEN) || self.has_effect(effect::RAID_OMEN)
    }

    /// The bell of the village around a place, or else the middle of its villagers.
    fn village_near(&self, from: Vec3) -> Option<Pos> {
        let bell = self.world.borrow().find(|k| k.name == "bell", from, 1).first().filter(|b| b.1 <= VILLAGE).map(|b| b.0);
        bell.or_else(|| {
            let entities = self.entities.borrow();
            let all: Vec<Vec3> =
                entities.values().filter(|e| e.kind.starts_with("villager") && flat(e.pos, from) <= VILLAGE).map(|e| e.pos).collect();
            let nearest = all.iter().min_by(|a, b| distance(**a, from).total_cmp(&distance(**b, from)))?;
            (all.len() > 1).then(|| pos(nearest.x.floor() as i32, nearest.y.floor() as i32, nearest.z.floor() as i32))
        })
    }

    /// The raider to go for next.
    fn next_raider(&self, middle: Pos) -> Option<(u64, Vec3)> {
        let (tick, me) = (self.tick.get(), self.position.get());
        let own = self.life.player();
        let mates: Vec<Vec3> =
            self.players.borrow().iter().filter(|p| !p.gone && *p.name != *own && self.life.friends.include(&p.name)).map(|p| p.pos).collect();
        let entities = self.entities.borrow();
        let near = entities.iter().filter(|(id, e)| {
            is_raider(e.kind) && apart(feet_of(e.pos), middle) <= RANGE && !self.work.gather.is_skipped_mob(**id, tick) && tick >= e.dull
        });
        let raiders: Vec<(u64, &str, f64, f64)> =
            near.map(|(&id, e)| (id, e.kind, distance(e.pos, me), mates.iter().map(|&m| distance(e.pos, m)).fold(f64::INFINITY, f64::min))).collect();
        pick(&raiders).and_then(|id| entities.get(&id).map(|e| (id, e.pos)))
    }

    async fn fight_raid(self: &Rc<Self>, start: bool, progress: &Progress) -> Outcome {
        progress.tries.set(progress.tries.get() + 1);
        if progress.tries.get() > MOST_TRIES {
            return GiveUp::because("I keep dying in this raid");
        }
        let kills = || self.senses.tally.borrow().kills;
        if progress.kills.get().is_none() {
            progress.kills.set(Some(kills()));
        }
        let middle = progress.middle.get().expect("the order has seen to that");
        let was_hero = self.has_effect(effect::VILLAGE_HERO);
        if apart(self.feet(), middle) > 12.0 {
            self.now("Going to the village");
            self.head_back(middle).await;
        }
        if start && !progress.drunk.get() {
            self.bring_omen().await?;
            progress.drunk.set(true);
        }
        let began = self.tick.get();
        let (mut last, mut rounds) = (began, 0);
        loop {
            let tick = self.tick.get();
            let killed = kills().saturating_sub(progress.kills.get().unwrap_or_default());
            if !was_hero && self.has_effect(effect::VILLAGE_HERO) {
                self.say(format!("The raid is over and the village is safe. I killed {killed} of them."));
                return Ok(());
            }
            let (horn, blown) = self.work.horn.0.get();
            if blown > last {
                (last, rounds) = (blown, 0);
                progress.seen.set(true);
                self.log("I hear the horn of a new wave");
            }
            if let Some((id, at)) = self.next_raider(middle) {
                (last, rounds) = (tick, 0);
                progress.seen.set(true);
                self.go_for_raider(id, at).await;
                continue;
            }
            // What the omen brings takes a while.
            let patience = if progress.seen.get() { QUIET } else { BEGINS };
            if tick - last > patience && !self.has_omen() {
                if !progress.seen.get() {
                    return GiveUp::because("there's no raid here. Say \"start a raid\" if you want one");
                }
                self.say(format!("I see no more raiders around the village. I killed {killed} of them."));
                return Ok(());
            }
            let _patient = self.work.watch.patiently();
            // They come from where the horn was.
            if tick - blown < 100
                && let Some(horn) = horn.filter(|&h| flat(h, self.position.get()) > 24.0 && apart(feet_of(h), middle) <= RANGE)
            {
                self.now("Going to meet the next wave");
                let bot = self.clone();
                unless(move || bot.next_raider(middle).is_some(), self.stride(feet_of(horn), 16.0)).await;
                turn(Step::default()).await;
                continue;
            }
            self.now("Waiting for the next wave");
            // Some get stuck out of sight.
            let spot = if progress.seen.get() && tick - last > LOOK {
                rounds += 1;
                let (dx, dz) = [(1, 0), (0, 1), (-1, 0), (0, -1)][rounds as usize % 4];
                pos(middle.x + dx * ROUND, middle.y, middle.z + dz * ROUND)
            } else {
                middle
            };
            if apart(self.feet(), spot) > 8.0 {
                let bot = self.clone();
                unless(move || bot.next_raider(middle).is_some(), self.stride(spot, 6.0)).await;
            }
            until(40, || self.next_raider(middle).is_some()).await;
            turn(Step::default()).await;
        }
    }

    /// On foot, and only if there's no way, by digging: this is somebody's village.
    async fn stride(self: &Rc<Self>, to: Pos, near: f64) -> bool {
        self.tread(Goal::near(to, near, 12)).await || self.stroll(Goal::near(to, near, 12)).await
    }

    async fn head_back(self: &Rc<Self>, to: Pos) {
        if !self.stride(to, 8.0).await {
            self.travel(Goal::near(to, 10.0, 12), 6).await;
        }
    }

    /// Gets near a raider. The fight starts by itself from there.
    async fn go_for_raider(self: &Rc<Self>, id: u64, at: Vec3) {
        let whereabouts = |bot: &Bot| bot.entities.borrow().get(&id).map(|e| (e.kind, e.pos));
        let Some((kind, _)) = whereabouts(self) else { return };
        self.now(format!("Going after a {}", super::bag::spaced(kind)));
        self.work.watch.aim_at_mob(id);
        let bot = self.clone();
        let is_off = move || bot.entities.borrow().get(&id).is_none_or(|e| distance(e.pos, at) > MOVED);
        let there = unless(is_off, self.stride(feet_of(at), AT_IT - 1.0)).await;
        turn(Step::default()).await;
        // We're there, and still nothing has come of it: it's behind a wall or up on a roof.
        let is_close = |bot: &Bot| whereabouts(bot).is_some_and(|w| distance(w.1, bot.position.get()) <= AT_IT + 2.0);
        if there == Some(true) && until(20, || !is_close(self)).await {
            return;
        }
        if there.is_some() && whereabouts(self).is_some() {
            self.work.gather.skip_mob(id, self.tick.get() + SKIPPED);
        }
    }

    /// Drinks the ominous bottle. In a village that brings on the raid.
    async fn bring_omen(self: &Rc<Self>) -> Outcome {
        if self.has_omen() {
            return Ok(());
        }
        self.now("Drinking an ominous bottle");
        for _ in 0..3 {
            let Some(slot) = self.bag.has(BOTTLE) else { break };
            if !self.hold(slot, PLACE_SLOT).await {
                continue;
            }
            self.use_held(UseOn::Air);
            turn(Step { using: true, ..Default::default() }).await;
            if until(60, || self.has_omen()).await {
                return Ok(());
            }
        }
        GiveUp::because("I couldn't drink an ominous bottle, so there's no raid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_goes_for_what_the_others_are_not_on() {
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&[(1, "pillager", 10.0, f64::INFINITY), (2, "vindicator", 8.0, f64::INFINITY)]), Some(2));
        assert_eq!(pick(&[(1, "pillager", 10.0, 30.0), (2, "vindicator", 8.0, 1.0)]), Some(1), "somebody is on the nearest");
        assert_eq!(pick(&[(2, "vindicator", 8.0, 1.0)]), Some(2), "nothing else to do, so it helps");
        assert_eq!(pick(&[(1, "evocation_illager", 15.0, 20.0), (2, "vex", 5.0, 9.0)]), Some(1), "no more of them after that");
    }

    #[test]
    fn a_ravager_is_a_raider_and_a_zombie_is_not() {
        assert!(is_raider("ravager") && !is_raider("zombie") && !is_raider("villager_v2"));
    }
}
