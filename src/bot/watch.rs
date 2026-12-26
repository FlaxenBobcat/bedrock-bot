//! Notices that a job gets nowhere, whatever the job, and says what to try next.
//!
//! What shows that it gets somewhere: ground we haven't been on lately, a bag we haven't had lately, and blocks that we
//! dug or put down and that stayed that way. Waiting on purpose counts too. Ticks that staying alive takes, such as a
//! fight or a meal, aren't counted at all, as the job isn't asked for a step in them.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::Bot;
use super::script::{Script, Step};
use super::travel::apart;
use super::work::GiveUp;
use crate::path::router::{Goal, STEP};
use crate::proto::{Pos, Vec3};

/// Ticks of a job with nothing to show for them before the first remedy, and between the later ones.
const FIRST: u32 = 600;
const THEN: u32 = 400;
/// Ground we've been on in this many ticks isn't new, and neither is a bag we've had.
const MEMORY: i64 = 1800;
/// This far from everywhere we've been lately is new ground.
const NEW_GROUND: f64 = 8.0;
/// A change of ours counts once it has stood for this long: the server puts back what it doesn't accept, without a word,
/// and we hear of it about two seconds later.
const SETTLE: i64 = 60;
const MOST_KEPT: usize = 64;
/// How far we step away to get at it from somewhere else.
const AWAY: f64 = 9.0;
/// How long what we were going for is left alone.
const LEAVE_ALONE: i64 = 6000;

/// What to try when a job gets nowhere, one after the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remedy {
    LookAgain,
    OtherTarget,
    StepAway,
    StartAgain,
    GiveUp,
}

const REMEDIES: [Remedy; 5] = [Remedy::LookAgain, Remedy::OtherTarget, Remedy::StepAway, Remedy::StartAgain, Remedy::GiveUp];

/// A block we've dug or put down, and what was there before.
struct Change {
    at: Pos,
    was: &'static str,
    tick: i64,
}

#[derive(Default)]
struct Seen {
    /// Ticks since there was last something to show.
    stalled: u32,
    /// How many remedies we've tried since.
    tried: usize,
    places: VecDeque<(Vec3, i64)>,
    bags: VecDeque<(u64, i64)>,
    changes: Vec<Change>,
    /// Where a change of ours didn't stay.
    undone: Vec<Pos>,
}

/// What the job is going for right now.
#[derive(Default, Debug)]
pub struct Aim {
    pub blocks: Vec<Pos>,
    pub mob: Option<u64>,
}

#[derive(Default)]
pub struct Watch {
    seen: RefCell<Seen>,
    patience: Cell<u32>,
    aim: RefCell<Aim>,
    /// A few steps we take before the job goes on.
    detour: RefCell<Option<Script<()>>>,
}

/// While this is around, we're waiting for something on purpose.
pub struct Patience<'a>(&'a Cell<u32>);

impl Drop for Patience<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

impl Watch {
    /// Starts over, for a new job or trip.
    pub fn reset(&self) {
        self.seen.replace(Seen::default());
        self.aim.take();
        self.detour.take();
    }

    #[must_use = "the waiting is over when this goes"]
    pub fn patiently(&self) -> Patience<'_> {
        self.patience.set(self.patience.get() + 1);
        Patience(&self.patience)
    }

    pub fn aim_at(&self, blocks: impl IntoIterator<Item = Pos>) {
        self.aim.replace(Aim { blocks: blocks.into_iter().collect(), mob: None });
    }

    pub fn aim_at_mob(&self, id: u64) {
        self.aim.replace(Aim { blocks: Vec::new(), mob: Some(id) });
    }

    /// The blocks, or the mob, that the job is going for.
    pub fn aimed(&self) -> (Vec<Pos>, Option<u64>) {
        let aim = self.aim.borrow();
        (aim.blocks.clone(), aim.mob)
    }

    /// We've dug or put down a block where there was `was`.
    pub fn changed(&self, at: Pos, was: &'static str, tick: i64) {
        let mut seen = self.seen.borrow_mut();
        seen.changes.retain(|c| c.at != at);
        if seen.changes.len() == MOST_KEPT {
            seen.changes.remove(0);
        }
        seen.changes.push(Change { at, was, tick });
    }

    /// Where we are, which isn't to count: we went there to get out of a rut.
    fn pass(&self, at: Vec3, tick: i64) {
        self.seen.borrow_mut().visit(at, tick);
    }

    /// One tick of the job. `bag` is what it holds, if we've looked, and `name_at` what's at a place now. Returns what to
    /// try, if it's time to try something.
    pub fn see(&self, tick: i64, at: Vec3, bag: Option<u64>, name_at: impl Fn(Pos) -> &'static str) -> Option<Remedy> {
        let mut seen = self.seen.borrow_mut();
        let is_first = seen.places.is_empty();
        let mut is_on = seen.visit(at, tick) && !is_first;
        is_on |= bag.is_some_and(|bag| seen.hold(bag, tick));
        is_on |= seen.settle(tick, name_at);
        if is_on || self.patience.get() > 0 {
            seen.stalled = 0;
            seen.tried = 0;
            seen.undone.clear(); // a cobblestone generator puts blocks back too
            return None;
        }
        seen.stalled += 1;
        if seen.stalled < if seen.tried == 0 { FIRST } else { THEN } {
            return None;
        }
        seen.stalled = 0;
        let remedy = REMEDIES.get(seen.tried).copied().unwrap_or(Remedy::GiveUp);
        seen.tried += 1;
        Some(remedy)
    }

    fn undone(&self) -> Vec<Pos> {
        self.seen.borrow().undone.clone()
    }

    /// Why we give up, in words.
    fn reason(&self) -> &'static str {
        if self.seen.borrow().undone.is_empty() {
            "nothing I tried got me any further"
        } else {
            "what I dig or put down doesn't stay, so I may not be allowed to here"
        }
    }
}

impl Seen {
    /// Notes where we are. Returns whether we hadn't been around here lately.
    fn visit(&mut self, at: Vec3, tick: i64) -> bool {
        self.places.retain(|p| tick - p.1 < MEMORY);
        let near = self.places.iter_mut().find(|p| {
            let (dx, dy, dz) = (p.0.x - at.x, p.0.y - at.y, p.0.z - at.z);
            dx * dx + dy * dy + dz * dz < NEW_GROUND * NEW_GROUND
        });
        if let Some(near) = near {
            near.1 = tick; // as long as we're around, it stays old ground
            return false;
        }
        if self.places.len() == MOST_KEPT {
            self.places.pop_front();
        }
        self.places.push_back((at, tick));
        true
    }

    /// Notes what's in the bag. Returns whether that's something we hadn't had lately.
    fn hold(&mut self, bag: u64, tick: i64) -> bool {
        let is_first = self.bags.is_empty();
        self.bags.retain(|b| tick - b.1 < MEMORY);
        if let Some(known) = self.bags.iter_mut().find(|b| b.0 == bag) {
            known.1 = tick;
            return false;
        }
        if self.bags.len() == MOST_KEPT {
            self.bags.pop_front();
        }
        self.bags.push_back((bag, tick));
        !is_first
    }

    /// Looks at the changes we made a while ago. Returns whether any of them stayed.
    fn settle(&mut self, tick: i64, name_at: impl Fn(Pos) -> &'static str) -> bool {
        let mut stayed = false;
        let mut undone = Vec::new();
        self.changes.retain(|c| {
            if tick - c.tick < SETTLE {
                return true;
            }
            if name_at(c.at) == c.was {
                undone.push(c.at);
            } else {
                stayed = true;
            }
            false
        });
        self.undone.extend(undone);
        let spare = self.undone.len().saturating_sub(MOST_KEPT);
        self.undone.drain(..spare);
        stayed
    }
}

/// A number for what's in a bag: the same items in other slots give the same number.
fn print_of(mut bag: Vec<(&'static str, i32)>) -> u64 {
    bag.sort_unstable();
    let mut hasher = rustc_hash::FxHasher::default();
    bag.hash(&mut hasher);
    hasher.finish()
}

impl Bot {
    /// The bag as a number, looked at twice a second.
    fn bag_print(&self) -> Option<u64> {
        (self.tick.get() % 10 == 0).then(|| print_of(self.belongings()))
    }

    fn take_note(&self) -> Option<Remedy> {
        self.work.watch.see(self.tick.get(), self.position.get(), self.bag_print(), |p| self.block_name(p))
    }

    /// Watches the job that's running. Returns what to do instead of asking it for its next step.
    pub(super) fn watch_job(self: &Rc<Self>) -> Option<Step> {
        let remedy = self.take_note()?;
        let label = self.job_label()?;
        match remedy {
            Remedy::LookAgain => {
                self.log(format!("Getting nowhere with {label}: looking at the map again"));
                self.look_again();
                self.mover.stop();
            }
            Remedy::OtherTarget => {
                self.log(format!("Still getting nowhere with {label}: going for something else"));
                self.leave_aim();
                self.mover.stop();
            }
            Remedy::StepAway => {
                self.log(format!("Still getting nowhere with {label}: stepping away"));
                self.begin_detour();
            }
            Remedy::StartAgain => {
                self.log(format!("Still getting nowhere with {label}: starting it again"));
                self.start_over();
            }
            Remedy::GiveUp => {
                let why = self.work.watch.reason();
                self.give_up_job(GiveUp::Because(why.into()));
            }
        }
        Some(Step::default())
    }

    /// The same for a walk we were told to take: there's no other target, and starting again is looking for a way again.
    pub(super) fn watch_walk(self: &Rc<Self>) -> Option<Step> {
        let remedy = self.take_note()?;
        match remedy {
            Remedy::LookAgain | Remedy::OtherTarget | Remedy::StartAgain => {
                self.log("Getting nowhere on the way: looking again");
                self.look_again();
                self.mover.stop();
            }
            Remedy::StepAway => {
                self.log("Still getting nowhere on the way: stepping away");
                self.begin_detour();
            }
            Remedy::GiveUp => self.give_up_walk(Some(self.work.watch.reason())),
        }
        Some(Step::default())
    }

    /// Asks the server again for the map around us and around what we're after: it may be wrong there.
    fn look_again(&self) {
        self.doubt_map(self.feet());
        let aimed: Vec<Pos> = self.work.watch.aim.borrow().blocks.clone();
        aimed.into_iter().chain(self.work.watch.undone()).for_each(|p| self.doubt_map(p));
    }

    fn leave_aim(&self) {
        let Aim { blocks, mob } = self.work.watch.aim.take();
        blocks.into_iter().chain(self.work.watch.undone()).for_each(|p| self.skip(p, LEAVE_ALONE));
        if let Some(id) = mob {
            self.work.gather.skip_mob(id, self.tick.get() + LEAVE_ALONE);
        }
        self.work.gather.forget_census();
    }

    fn begin_detour(self: &Rc<Self>) {
        let bot = self.clone();
        self.detour(async move {
            let from = bot.feet();
            let goal = Goal { reached: Rc::new(move |p| apart(p, from) >= AWAY), guess: Rc::new(move |p| (AWAY - apart(p, from)).max(0.0) * STEP) };
            bot.pop_over(goal, 1).await;
            // Whatever the job was waiting for on the way is over.
            bot.mover.stop();
        });
    }

    /// Does this before the job goes on.
    pub(super) fn detour(&self, run: impl Future<Output = ()> + 'static) {
        self.mover.stop();
        self.close_screen();
        self.work.watch.detour.replace(Some(Script::new(run)));
    }

    /// A step away from the trouble, while there's one to take.
    pub(super) fn detour_step(&self) -> Option<Step> {
        let mut detour = self.work.watch.detour.take()?;
        self.work.watch.pass(self.position.get(), self.tick.get());
        match detour.step() {
            super::script::Next::Step(step) => {
                self.work.watch.detour.replace(Some(detour));
                Some(step)
            }
            super::script::Next::Done(()) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{pos, vec3};

    const AIR: fn(Pos) -> &'static str = |_| "air";

    /// Ticks the watch over a job that stands still, and returns what it asked for and when.
    fn remedies(watch: &Watch, ticks: std::ops::Range<i64>, at: impl Fn(i64) -> Vec3) -> Vec<(i64, Remedy)> {
        ticks.filter_map(|t| watch.see(t, at(t), Some(1), AIR).map(|r| (t, r))).collect()
    }

    #[test]
    fn a_job_that_gets_nowhere_is_given_one_remedy_after_the_other() {
        use Remedy::*;
        let asked = remedies(&Watch::default(), 0..2700, |_| vec3(0.5, 64.0, 0.5));
        assert_eq!(asked.iter().map(|r| r.1).collect::<Vec<_>>(), [LookAgain, OtherTarget, StepAway, StartAgain, GiveUp, GiveUp]);
        assert_eq!(asked[0].0, i64::from(FIRST) - 1, "within 30 seconds");
    }

    #[test]
    fn new_ground_counts_but_going_back_and_forth_does_not() {
        let watch = Watch::default();
        let walking = |t: i64| vec3(t as f64 * 0.2, 64.0, 0.5);
        assert!(remedies(&watch, 0..3000, walking).is_empty());
        let pacing = |t: i64| vec3(600.0 + f64::from((t / 20 % 2) as i32) * 6.0, 64.0, 0.5);
        assert_eq!(remedies(&watch, 3000..3700, pacing).first().map(|r| r.1), Some(Remedy::LookAgain));
    }

    #[test]
    fn a_block_that_comes_back_does_not_count() {
        let watch = Watch::default();
        let still = |_| vec3(0.5, 64.0, 0.5);
        let p = pos(1, 63, 0);
        for t in 0..i64::from(FIRST) + 10 {
            if t % 100 == 0 {
                watch.changed(p, "stone", t);
            }
            if let Some(remedy) = watch.see(t, still(t), None, |_| "stone") {
                assert_eq!(remedy, Remedy::LookAgain);
                assert_eq!(watch.reason(), "what I dig or put down doesn't stay, so I may not be allowed to here");
                return;
            }
        }
        panic!("it should have noticed");
    }

    #[test]
    fn a_block_that_stays_gone_counts() {
        let watch = Watch::default();
        for t in 0..3000 {
            if t % 300 == 0 {
                watch.changed(pos(t as i32, 63, 0), "stone", t);
            }
            assert_eq!(watch.see(t, vec3(0.5, 64.0, 0.5), None, AIR), None);
        }
    }

    #[test]
    fn a_new_bag_counts_but_one_we_have_just_had_does_not() {
        let watch = Watch::default();
        let see = |t: i64, bag: u64| watch.see(t, vec3(0.5, 64.0, 0.5), Some(bag), AIR);
        for t in 0..3000 {
            assert_eq!(see(t, t as u64 / 300), None, "something more every 15 seconds");
        }
        let asked: Vec<Remedy> = (3000..3700).filter_map(|t| see(t, if t % 40 < 20 { 8 } else { 9 })).collect();
        assert_eq!(asked, [Remedy::LookAgain], "taking out and putting back");
    }

    #[test]
    fn waiting_on_purpose_counts() {
        let watch = Watch::default();
        let waiting = watch.patiently();
        assert!(remedies(&watch, 0..5000, |_| vec3(0.5, 64.0, 0.5)).is_empty());
        drop(waiting);
        assert_eq!(remedies(&watch, 5000..6000, |_| vec3(0.5, 64.0, 0.5)).first().map(|r| r.0), Some(5000 + i64::from(FIRST) - 1));
    }

    #[test]
    fn the_same_things_in_other_slots_are_the_same_bag() {
        assert_eq!(print_of(vec![("stone", 3), ("coal", 1)]), print_of(vec![("coal", 1), ("stone", 3)]));
        assert_ne!(print_of(vec![("stone", 3)]), print_of(vec![("stone", 4)]));
    }
}
