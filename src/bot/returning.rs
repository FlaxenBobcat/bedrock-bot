//! A player who dies close by gets their things back: we pick them up, and hand them over once the player is about
//! again.

use std::cell::RefCell;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::handover::Wanted;
use super::script::{until, wait};
use super::walk::{distance, feet_of};
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::proto::{Vec3, vec3};

/// As close as a death has to be for us to see to it.
const CLOSE: f64 = 32.0;
/// How far from us a player may be for us to walk over and give them their things.
const WALK_TO: f64 = 128.0;
/// How long we wait for them to come back.
const AWAY: u32 = 1200;

/// What we're holding for whom, and who has come back from the dead lately.
#[derive(Default)]
pub struct Owed {
    things: RefCell<Vec<(String, &'static str, i32)>>,
    reborn: RefCell<FxHashMap<u64, i64>>,
}

impl Owed {
    fn add(&self, player: &str, got: &[(&'static str, i32)]) {
        let mut things = self.things.borrow_mut();
        for &(name, count) in got {
            match things.iter_mut().find(|t| t.0.eq_ignore_ascii_case(player) && t.1 == name) {
                Some(t) => t.2 += count,
                None => things.push((player.into(), name, count)),
            }
        }
    }

    pub fn of(&self, player: &str) -> Vec<(&'static str, i32)> {
        self.things.borrow().iter().filter(|t| t.0.eq_ignore_ascii_case(player)).map(|t| (t.1, t.2)).collect()
    }

    /// Takes off the list what they've got back.
    fn settle(&self, player: &str, handed: &[(&'static str, i32)]) {
        let mut things = self.things.borrow_mut();
        for &(name, count) in handed {
            if let Some(t) = things.iter_mut().find(|t| t.0.eq_ignore_ascii_case(player) && t.1 == name) {
                t.2 -= count;
            }
        }
        things.retain(|t| t.2 > 0);
    }

    pub fn is_empty(&self) -> bool {
        self.things.borrow().is_empty()
    }

    /// Whether this is someone else's: we don't wear it.
    pub fn holds(&self, name: &str) -> bool {
        self.things.borrow().iter().any(|t| t.1 == name)
    }

    pub fn came_back(&self, id: u64, tick: i64) {
        self.reborn.borrow_mut().insert(id, tick);
    }

    fn is_back(&self, id: u64, since: i64) -> bool {
        self.reborn.borrow().get(&id).is_some_and(|&at| at >= since)
    }
}

/// Whether a death is ours to see to. Other bots fetch their own things, unless we're with them.
fn is_ours(name: &str, following: Option<&str>, ward: Option<&str>, is_listened: bool, is_bot: bool) -> bool {
    following == Some(name) || ward == Some(name) || is_listened && !is_bot
}

/// How many of each more we have than before.
fn gains(before: &[(&'static str, i32)], after: &[(&'static str, i32)]) -> Vec<(&'static str, i32)> {
    let had = |name| before.iter().find(|b| b.0 == name).map_or(0, |b| b.1);
    after.iter().filter_map(|&(name, n)| Some((name, n - had(name))).filter(|g| g.1 > 0)).collect()
}

impl Bot {
    /// Someone has died. Their things are fetched first if it's someone we're with, and then whatever we were doing goes
    /// on.
    pub fn on_death_of(self: &Rc<Self>, id: u64) {
        let Some(player) = self.players.borrow().iter().find(|p| p.id == Some(id) && !p.gone).cloned() else { return };
        let (name, spot) = (player.name, vec3(player.pos.x, player.pos.y - EYE, player.pos.z));
        let is_bot = self.life.friends.include(&name);
        let (following, ward) = (self.course.following(), self.course.ward());
        let is_ours = is_ours(&name, following.as_deref(), ward.as_deref(), self.life.listeners.include(&name), is_bot);
        if !is_ours || distance(spot, self.position.get()) > CLOSE || !self.can_see(spot) {
            return;
        }
        let died = self.tick.get();
        // Counted now: some of it may be in our bag before we go looking.
        let before = self.totals();
        let label = format!("getting {name}'s things");
        self.first(label, move |bot| {
            let (name, before) = (name.clone(), before.clone());
            async move { bot.fetch_things_of(name, id, spot, died, before).await }
        });
    }

    async fn fetch_things_of(self: Rc<Self>, name: String, id: u64, spot: Vec3, died: i64, before: Vec<(&'static str, i32)>) -> Outcome {
        // They fly a moment before they lie still.
        wait(30).await;
        let dropped: Vec<u64> = {
            let entities = self.entities.borrow();
            let theirs = entities.iter().filter(|(_, e)| e.item.is_some() && e.born >= died - 2 && distance(e.pos, spot) < 8.0);
            theirs.map(|(&id, _)| id).collect()
        };
        // Nothing to fetch: they keep their things, or those burned.
        if dropped.is_empty() && gains(&before, &self.totals()).is_empty() {
            return Ok(());
        }
        self.say(format!("I'll get your things, {name}."));
        // It takes a dozen piles at a time.
        for _ in 0..3 {
            self.collect_where(&|id, _| dropped.contains(&id), 16.0).await;
        }
        // The bag hears of the last one a moment after it's gone from the ground.
        wait(20).await;
        let got = gains(&before, &self.totals());
        if got.is_empty() {
            let at = feet_of(vec3(spot.x, spot.y + EYE, spot.z));
            self.say(format!("I couldn't get to your things, {name}. They're at {}, {}, {}.", at.x, at.y, at.z));
            return Err(GiveUp::Told);
        }
        self.log(format!("Picked up for {name}: {got:?}"));
        self.owed.add(&name, &got);
        let patient = self.work.watch.patiently();
        until(AWAY, || self.owed.is_back(id, died)).await;
        drop(patient);
        // A moment to get their bearings.
        wait(60).await;
        let is_near = self.find_player(&name).is_some_and(|p| !p.gone && distance(p.pos, self.position.get()) <= WALK_TO);
        if !is_near {
            self.say(format!("I have your things, {name}. Say give me my stuff when you're back."));
            return Ok(());
        }
        self.give_back(&name).await
    }

    /// How many of each thing is in the bag.
    pub(super) fn totals(&self) -> Vec<(&'static str, i32)> {
        let mut all: Vec<(&'static str, i32)> = Vec::new();
        for (name, item) in self.bag.slot_names().into_iter().zip(self.bag.items().iter()) {
            match all.iter_mut().find(|a| a.0 == name) {
                _ if item.is_empty() => {}
                Some(a) => a.1 += i32::from(item.count),
                None => all.push((name, item.count.into())),
            }
        }
        all
    }

    /// Hands a player what we've picked up for them.
    pub async fn give_back(self: &Rc<Self>, name: &str) -> Outcome {
        let things = self.owed.of(name);
        if things.is_empty() {
            self.say("I'm not holding anything of yours.");
            return Err(GiveUp::Told);
        }
        let handed = self.give(Wanted::Listed(things), name).await?;
        self.owed.settle(name, &handed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deaths_of_those_we_are_with_are_seen_to() {
        assert!(is_ours("Alex", Some("Alex"), None, false, false));
        assert!(is_ours("Alex", None, Some("Alex"), false, false));
        assert!(is_ours("Alex", None, None, true, false));
        assert!(!is_ours("Alex", Some("Sam"), None, false, false), "a stranger");
        assert!(!is_ours("HelperBot", None, None, true, true), "a bot fetches its own");
        assert!(is_ours("HelperBot", None, Some("HelperBot"), true, true), "unless we guard it");
    }

    #[test]
    fn what_we_picked_up_is_what_we_have_more_of() {
        assert_eq!(gains(&[("bread", 3), ("dirt", 9)], &[("bread", 8), ("dirt", 9), ("diamond", 2)]), [("bread", 5), ("diamond", 2)]);
    }

    #[test]
    fn what_is_owed_is_counted_down_as_it_is_handed_over() {
        let owed = Owed::default();
        owed.add("Alex", &[("bread", 5), ("iron_sword", 1)]);
        owed.add("alex", &[("bread", 2)]);
        assert_eq!(owed.of("ALEX"), [("bread", 7), ("iron_sword", 1)]);
        assert!(owed.holds("iron_sword") && !owed.holds("dirt"));
        owed.settle("Alex", &[("bread", 7)]);
        assert_eq!(owed.of("Alex"), [("iron_sword", 1)]);
        assert_eq!(owed.of("Sam"), []);
    }
}
