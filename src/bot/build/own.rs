//! Taking back the blocks we put down to stand on or to walk over, as soon as we're done with them. Nobody waits for that:
//! what somebody else is using, or what we can't get at, is left to those who clear up.

use std::cmp::Reverse;
use std::rc::Rc;

use super::todo;
use crate::bot::Bot;
use crate::bot::hands::{REACH, beyond};
use crate::bot::mover::underfoot;
use crate::bot::walk::{flat, middle};
use crate::game::physics::EYE;
use crate::bot::script::wait;
use crate::game::kind::{Kind, is_prop, kind_of};
use crate::path::router::Goal;
use crate::proto::{Pos, Vec3, pos};

/// We remember so many of them, and take back those that are this close. The rest are too far off to go back for.
const MOST: usize = 128;
const CLOSE: i32 = 10;
/// What's no farther than this from where we work next may still be of use, with all that leads there.
const OF_USE: i32 = 5;
const JOINED: i32 = 2;
/// Ticks it may take each time.
const TIME: i64 = 160;

fn is_within(p: Pos, q: Pos, far: i32) -> bool {
    (p.x - q.x).abs().max((p.y - q.y).abs()).max((p.z - q.z).abs()) <= far
}

/// Those of our blocks that we may still need for what's next: the ones close to it, and the bridge or pillar they're part of.
fn still_of_use(steps: &[Pos], next: Pos) -> Vec<Pos> {
    let (mut of_use, mut others): (Vec<Pos>, Vec<Pos>) = steps.iter().partition(|&&p| is_within(p, next, OF_USE));
    let mut i = 0;
    while i < of_use.len() {
        let (joined, rest) = others.into_iter().partition(|&p| is_within(p, of_use[i], JOINED));
        of_use.extend::<Vec<Pos>>(joined);
        others = rest;
        i += 1;
    }
    of_use
}

impl Bot {
    /// Remembers a block that we've put down for ourselves.
    pub(in crate::bot) fn note_step(&self, p: Pos) {
        let mut steps = self.work.steps.borrow_mut();
        steps.retain(|&q| q != p);
        if steps.len() >= MOST {
            steps.remove(0);
        }
        steps.push(p);
    }

    /// Takes back the blocks around us that we've put down for ourselves, once we're done with them. `next`: what we're
    /// about to see to, if we aren't leaving.
    pub(super) async fn take_back(self: &Rc<Self>, next: Option<Pos>) {
        // On a big site all of that goes at the end, or it takes up a good part of the time.
        if self.work.steps.borrow().is_empty() || self.building_world().is_building(&self.life.settings.username) {
            return;
        }
        let here = self.feet();
        let of_use = next.map_or_else(Vec::new, |next| still_of_use(&self.work.steps.borrow(), next));
        let is_close = |p: &Pos| is_within(*p, here, CLOSE) && !of_use.contains(p);
        let mut left: Vec<Pos> = {
            let mut steps = self.work.steps.borrow_mut();
            steps.retain(|&p| self.kind(p).is_none_or(|k| is_prop(k.name)));
            steps.iter().copied().filter(|p| is_close(p) && !self.is_upper_frame(*p) && !self.is_needed(*p)).collect()
        };
        if left.is_empty() {
            return;
        }
        // In the middle of our work only what we can reach from where we are, as walking back for each would take too long.
        if next.is_some() {
            left.sort_by_key(|p| Reverse(p.y));
            let under: Vec<Pos> = underfoot(self.position.get()).collect();
            for p in left {
                if !under.contains(&p) && self.distance_to(p) <= REACH && self.view(p).is_ok() {
                    self.take_step(p).await;
                }
            }
            return;
        }
        let until = self.tick.get() + TIME;
        let mut went = 0;
        // Of a bridge that's the far end first, so that there's always a way off it, and of a pillar the top.
        self.step_off(&left).await;
        for _ in 0..2 {
            let me = self.feet();
            left.sort_by_key(|p| Reverse(((p.x - me.x).abs() + (p.z - me.z).abs(), p.y)));
            let mut rest = Vec::new();
            for p in std::mem::take(&mut left) {
                if self.tick.get() >= until || !self.take_step(p).await {
                    rest.push(p);
                } else {
                    went += 1;
                }
            }
            left = rest;
            if left.is_empty() || self.tick.get() >= until {
                break;
            }
            wait(1).await;
            self.step_off(&left).await;
        }
        if went > 0 {
            self.log(format!("Took back {went} blocks of mine, {} are left", left.len()));
            self.collect(&|n| is_prop(n), 4.0).await;
        }
        // Those who clear up see to these.
        self.work.steps.borrow_mut().retain(|p| !left.contains(p));
    }

    /// Off our own blocks and onto the ground, if there's a way on foot.
    async fn step_off(self: &Rc<Self>, own: &[Pos]) {
        if !underfoot(self.position.get()).any(|p| own.contains(&p)) {
            return;
        }
        let (here, own) = (self.feet(), own.to_vec());
        let is_off = move |f: Pos| !own.contains(&pos(f.x, f.y - 1, f.z)) && !own.contains(&pos(f.x, f.y - 2, f.z));
        self.stroll(Goal::around(here, is_off)).await;
    }

    /// Takes one of them back. Returns whether it's gone.
    async fn take_step(self: &Rc<Self>, p: Pos) -> bool {
        let is_free = || !self.carries_others(p) && !self.lets_others_fall(p);
        if !is_free() || !(self.distance_to(p) <= REACH && self.view(p).is_ok() || self.stroll_into_view(p).await) {
            return false;
        }
        let is_gone = is_free() && self.dig_with_care(p, true).await;
        if is_gone {
            self.life.own.borrow_mut().remove(&p);
            self.work.steps.borrow_mut().retain(|&q| q != p);
        }
        is_gone
    }

    // ---- Scaffolding ----

    /// Scaffolding that stands on more of it, and so comes down with that.
    pub(in crate::bot) fn is_upper_frame(&self, p: Pos) -> bool {
        let is_frame = |p: Pos| self.kind(p).is_some_and(|k| k.frame);
        is_frame(p) && is_frame(pos(p.x, p.y - 1, p.z))
    }

    /// The scaffolding straight above a block, which comes down when that goes.
    pub(in crate::bot) fn tower_on(&self, p: Pos) -> Vec<Pos> {
        (p.y + 1..).map(|y| pos(p.x, y, p.z)).take_while(|&q| self.kind(q).is_some_and(|k| k.frame)).collect()
    }

    /// How far above a block somebody is who's in the tower on it, or on top of that. `eyes`: where theirs are.
    fn height_in_tower(&self, p: Pos, eyes: Vec3) -> Option<f64> {
        const HALF: f64 = 0.8;
        let is_frame = self.kind(p).is_some_and(|k| k.frame);
        let high = self.tower_on(p).len() as i32;
        let up = eyes.y - EYE - f64::from(p.y);
        let is_in = (is_frame || high > 0) && flat(eyes, middle(p)) < HALF && (-0.5..f64::from(high) + 2.5).contains(&up);
        is_in.then_some(up)
    }

    /// Whether we'd fall and get hurt if the tower on a block came down.
    pub(super) fn hurts_without_tower(&self, p: Pos) -> bool {
        const HARMLESS: f64 = 3.2;
        self.height_in_tower(p, self.position.get()).is_some_and(|up| up > HARMLESS)
    }

    /// Whether somebody else is going up or down in the tower on a block, or stands on it.
    pub(in crate::bot) fn is_tower_in_use(&self, p: Pos) -> bool {
        self.players.borrow().iter().any(|o| !o.gone && self.height_in_tower(p, o.pos).is_some())
    }

    /// Whether this is the lowest block of a tower that we put up, and nobody else is in it. In a building they all stay for
    /// the others to climb on, until it's time to clear up.
    pub(in crate::bot) fn is_done_with_tower(&self, p: Pos) -> bool {
        let is_building = self.work.plan.borrow().0.upgrade().is_some();
        !is_building && self.kind(p).is_some_and(|k| k.frame) && self.verified_prop(p) && !self.is_upper_frame(p)
            && self.work.steps.borrow().contains(&p) && !self.is_tower_in_use(p)
    }

    /// The tower on a block isn't ours any more, as it's gone. Returns the ticks it takes until all of it lies on the ground.
    pub(in crate::bot) fn forget_tower(&self, tower: &[Pos]) -> u32 {
        self.life.own.borrow_mut().retain(|p| !tower.contains(p));
        self.work.steps.borrow_mut().retain(|p| !tower.contains(p));
        (tower.len() as f64 * 60.0).sqrt().ceil() as u32
    }

    /// Waits for the tower that stood here to come down, and picks it up: that's a lot to leave lying.
    pub(super) async fn gather_tower(self: &Rc<Self>, tower: &[Pos]) {
        wait(self.forget_tower(tower)).await;
        self.collect(&|n| n == "scaffolding", 5.0).await;
    }

    /// Whether a block has to stay: it's part of the plan or of the stairs, something hangs on it, or it keeps water out.
    pub(super) fn is_needed(&self, p: Pos) -> bool {
        let (plan, origin) = self.work.plan.borrow().clone();
        let wanted = plan.upgrade().and_then(|plan| plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)));
        let is_planned = wanted.zip(self.state_at(p)).is_some_and(|(w, s)| kind_of(w).name != "air" && todo::is_done(w, s));
        // Scaffolding stands on it, unless it's scaffolding itself, which comes down as a whole.
        let is_frame = self.kind(p).is_some_and(|k| k.frame);
        let holds = |side: u8| {
            let rests = |k: &Kind| side == 1 && (k.falling || k.frame && !is_frame);
            self.kind(beyond(p, side)).is_none_or(|k| k.water || k.lava || k.climb && !k.frame || k.name.contains("torch") || rests(k))
        };
        is_planned || self.shared_stairs().iter().any(|s| s.is_part(p)) || (0..6).any(holds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_to_the_work_stays_and_a_pillar_we_are_done_with_goes() {
        let bridge: Vec<Pos> = (0..10).map(|x| pos(x, 10, 0)).collect();
        let pillar: Vec<Pos> = (0..3).map(|y| pos(0, y, 8)).collect();
        let of_use = still_of_use(&[bridge.clone(), pillar.clone()].concat(), pos(12, 11, 0));
        assert!(bridge.iter().all(|p| of_use.contains(p)) && !pillar.iter().any(|p| of_use.contains(p)));
        assert!(still_of_use(&bridge, pos(40, 11, 0)).is_empty());
    }
}
