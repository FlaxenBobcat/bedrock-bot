//! Breaking off a fight that goes badly: puts up walls all around, or gets away and digs a hole, and comes out again once it
//! has recovered.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::entities::LONG_AGO;
use super::fight::{Foe, REACH, SWING_TICKS, is_too_strong, shoots};
use super::hands::beyond;
use super::script::{Step, turn};
use super::senses::effect;
use super::survive::{MEAL_ROOM, Passage};
use super::walk::{WALK_SPEED, flat, middle};
use crate::proto::{Pos, pos, vec3};

/// Mobs count from this close, or if they shoot, from further.
const NEAR: f64 = 8.0;
const FAR: f64 = 17.0;
/// Runs for so long at most, and then stands and fights for so long.
const RUN: i64 = 200;
const STAND: i64 = 100;
/// Goes into hiding when it has only just stopped running, still in a bad way.
const BREATHER: i64 = 40;
const SPENT: f64 = 9.0;
/// On the way through a portal, we only stop to recover with less than this.
const PASSING: f64 = 7.0;
/// What a witch throws gets us from so far off, and through walls.
const WITCH_RANGE: f64 = 14.0;
/// Digs a way out of its walls if that takes no longer than this.
const BREAK_OUT_TICKS: f64 = 40.0;
/// With mobs this far behind there's time to dig a hole.
const HEAD_START: f64 = 9.0;
/// Two ticks for every block of ten, and some more in case a mob is in the way.
const BUILD_TURNS: usize = 80;
/// A hole that takes longer than this to dig is no use with something after us.
const QUICK_DIG: f64 = 100.0;
/// Comes out again with so much health, or when nothing has been about for so long and it wouldn't get any better.
const RECOVERED: f64 = 14.0;
/// The same with something waiting for us this close by.
const FIT: f64 = 17.0;
const WAITING: f64 = 8.0;
const QUIET: i64 = 100;
const PATIENCE: i64 = 3600;
/// The same with nothing to eat, when waiting does no good.
const HOPELESS: i64 = 600;
/// Runs to another bot in good armour for so long before it hides after all.
const TO_HELP: i64 = 100;
/// With no more health than this, one more hit of anything may be the end.
const HARDLY_ANY: f64 = 6.0;

pub(super) struct Retreat {
    /// Till when we don't try again.
    stand: Cell<i64>,
    /// Till when we don't try to hide, and only run.
    no_hiding: Cell<i64>,
    /// When we began to run.
    ran: Cell<i64>,
    /// When we last ran.
    last: Cell<i64>,
    pub(super) is_hiding: Cell<bool>,
}

impl Default for Retreat {
    fn default() -> Self {
        let long_ago = || Cell::new(LONG_AGO);
        Retreat { stand: long_ago(), no_hiding: long_ago(), ran: long_ago(), last: long_ago(), is_hiding: Cell::default() }
    }
}

/// How much health is too little to go on with this lot. One thing that has to come close is no trouble with a weapon.
fn too_little(kinds: &[&str], is_unarmed: bool, is_bare: bool) -> f64 {
    if kinds.iter().any(|k| is_too_strong(k)) {
        return f64::INFINITY;
    }
    // A witch is weak up close, and getting away from her costs more than going at her.
    let weight: u32 = kinds.iter().map(|&k| if (shoots(k) || k == "trident") && k != "witch" { 2 } else { 1 }).sum();
    match weight {
        0 => 0.0,
        // It takes 7 with a blow and can stand 40. Without armour it's only to be kept out, and walls do that.
        _ if is_bare && kinds.contains(&"enderman") => 14.0,
        // One bottle of hers can take 6.
        1 if !is_unarmed => {
            if kinds.contains(&"witch") {
                6.5
            } else {
                4.0
            }
        }
        // A thrown trident takes 9 and it throws from afar, and in the water, where they are, we're slow.
        _ if is_bare && kinds.contains(&"trident") => 20.0,
        // Bare hands lose even to a single zombie.
        _ if is_bare && is_unarmed => 14.0,
        _ if is_bare => 9.0,
        _ => 7.0,
    }
}

/// Whether to wait behind walls although nothing is after us: left this weak, as after a witch's poison, a bot with no
/// armour that goes on working in the dark is as good as dead. Only with something to eat does the waiting help.
fn had_better_lie_low(health: f64, is_night: bool, is_bare: bool, can_heal: bool) -> bool {
    health <= HARDLY_ANY && is_night && is_bare && can_heal
}

/// Whether to stay behind the walls a while longer. Without food health won't come back, so then it's only till it's
/// quiet, and by day, when we can see where to run, not for long in any case.
fn is_waiting_worth_it(can_heal: bool, quiet: i64, waited: i64, is_night: bool) -> bool {
    let patience = if can_heal { PATIENCE } else { HOPELESS };
    (can_heal || quiet <= QUIET) && (is_night || waited <= patience)
}

/// The cells around the one at `at`, those of `sides` in turn, and then the lid with what holds it up. Where the ground
/// falls away there's nothing to put a wall on, so a block goes under it first.
fn shell_of(at: Pos, sides: [Pos; 4], is_solid: impl Fn(Pos) -> bool) -> Vec<Pos> {
    let up = |p: Pos, n: i32| pos(p.x, p.y + n, p.z);
    let mut all = Vec::new();
    for p in sides {
        if !is_solid(p) && !(0..6).any(|side| is_solid(beyond(p, side))) {
            all.push(up(p, -1));
        }
        all.extend([p, up(p, 1)]);
    }
    let lid = up(at, 2);
    if !is_solid(lid) {
        if !(1..6).any(|side| is_solid(beyond(lid, side))) {
            all.push(up(sides[3], 2));
        }
        all.push(lid);
    }
    all
}

impl Bot {
    /// Away from a fight that we're losing.
    pub(super) fn retreat(self: &Rc<Self>) -> Option<Step> {
        let (retreat, tick) = (&self.survival.retreat, self.tick.get());
        if self.course.ward().is_some() || self.survival.hunt.is_on() {
            return None;
        }
        // (Some of the drowned have a trident to throw.)
        let as_foe = |f: &Foe| if f.held == "trident" { "trident" } else { f.kind };
        let mut foes = self.crowd(FAR);
        foes.retain(|f| f.far < NEAR || is_too_strong(f.kind) || (shoots(f.kind) || as_foe(f) == "trident") && self.can_see(f.at));
        // Standing is for when we're cornered. With nothing close, going at what shoots from afar is the worst we could do.
        let is_cornered = foes.iter().any(|f| f.far < NEAR);
        if tick < retreat.stand.get() && is_cornered {
            return None;
        }
        let health = self.health.get() + self.absorption.get();
        let kinds: Vec<&str> = foes.iter().map(as_foe).collect();
        let has_run = tick - retreat.last.get() < BREATHER;
        // What shoots and can't be got at is only to be got away from.
        let is_pinned = foes.iter().any(|f| {
            let is_shooter = shoots(f.kind) || as_foe(f) == "trident";
            is_shooter && f.far > REACH + 0.5 && self.entities.borrow().get(&f.id).is_some_and(|e| tick < e.dull)
        });
        let limit = too_little(&kinds, self.is_unarmed(), self.is_poorly_equipped()).max(if has_run { SPENT } else { 0.0 });
        // On the way through a portal, the other side is the better shelter while there's some health left.
        let is_passing = self.survival.passage.get() != Passage::No;
        let (limit, is_pinned) = if is_passing && limit.is_finite() { (limit.min(PASSING), false) } else { (limit, is_pinned) };
        let is_badly_off = health <= limit;
        if !is_pinned && !is_badly_off {
            return None;
        }
        // In a hole, whoever shoots needs only get to the edge of it, also if we can't see them just now.
        let has_time = self.crowd(FAR).iter().all(|f| f.far > HEAD_START && !shoots(f.kind));
        let walls = self.walls_to_build(self.feet());
        let hide = self.on_ground() && self.is_solid(beyond(self.feet(), 0)) && !self.in_water();
        // A warden's cry goes through walls.
        let hide = hide && tick >= retreat.no_hiding.get() && foes.iter().all(|f| f.kind != "warden") && !self.is_witch_near();
        // Fit, there's nothing to wait for in a hole: an archer that's out of reach then only needs getting away from.
        let hide = hide && is_badly_off && health < RECOVERED;
        // Somebody close by can deal with them, so we make for them instead. Hardly alive, that's too much of a risk.
        let is_new = tick - retreat.last.get() > STAND;
        let hide = hide && !(health > HARDLY_ANY && self.help_near().is_some() && (is_new || tick - retreat.ran.get() <= TO_HELP));
        let can_build = hide && walls <= self.wall_count() as usize;
        if can_build || hide && has_time && self.can_dig_in() && self.dig_in_ticks() <= QUICK_DIG {
            self.log(format!("Too hurt to go on (health {}): {}", health.ceil(), if can_build { "walling up" } else { "digging in" }));
            return self.hide(can_build);
        }
        // Runs. After a while without getting anywhere it may as well fight.
        if tick - retreat.last.get() > STAND {
            retreat.ran.set(tick);
        }
        if tick - retreat.ran.get() > RUN && is_cornered {
            retreat.stand.set(tick + STAND);
            return None;
        }
        let step = self.back_away();
        let push = step.push?;
        retreat.last.set(tick);
        let me = self.position.get();
        let look = self.face(vec3(me.x + push.0 * 50.0, me.y, me.z + push.1 * 50.0));
        // Health only comes back with food in us, and chewing leaves the legs free. There's no sprinting with a mouth full.
        let has_room = foes.iter().all(|f| f.far > MEAL_ROOM);
        let chew = (has_room && self.should_eat() || self.survival.is_eating()).then(|| self.eat(None, false)).flatten();
        let using = chew.is_some_and(|c| c.using);
        Some(Step { sprint: !using, using, look: Some(look), ..step })
    }

    /// Walls itself in while nothing is after us yet, when anything at all would finish us off.
    pub(super) fn lie_low(self: &Rc<Self>) -> Option<Step> {
        let health = self.health.get() + self.absorption.get();
        let can_heal = self.hunger.get() >= 18.0 || self.bag.last_resort().is_some();
        // What a witch throws comes through walls.
        let is_busy = self.is_working() && !self.survival.hunt.is_on() && self.course.ward().is_none() && !self.is_witch_near();
        if !is_busy || !had_better_lie_low(health, self.is_night(), self.is_poorly_equipped(), can_heal) {
            return None;
        }
        let can_stand = self.on_ground() && self.is_solid(beyond(self.feet(), 0)) && !self.in_water();
        let can_build = self.tick.get() >= self.survival.retreat.no_hiding.get() && self.walls_to_build(self.feet()) <= self.wall_count() as usize;
        if !can_stand || !can_build {
            return None;
        }
        self.log(format!("Too hurt to go on (health {}): walling up", health.ceil()));
        self.hide(true)
    }

    /// Puts up walls, or digs in, and waits there until we're better.
    fn hide(self: &Rc<Self>, can_build: bool) -> Option<Step> {
        let bot = self.clone();
        self.begin_escape(async move {
            let is_in = if can_build { bot.wall_in().await } else { bot.dig_in().await };
            if is_in {
                bot.heal_up().await;
                // The walls took blocks, and the next time there have to be enough again.
                bot.work.gather.next.blocks.set(0);
            }
            // Never straight back in, whatever ended it: walls that turn out not to be there (the server takes no block
            // where something stands), a witch's poison, or nothing to eat, which won't come to us here.
            let is_hopeless = bot.hunger.get() < 18.0 && bot.bag.last_resort().is_none();
            bot.survival.retreat.no_hiding.set(bot.tick.get() + if is_hopeless { HOPELESS } else { STAND });
            is_in
        });
        self.go_on_escaping()
    }

    fn is_witch_near(&self) -> bool {
        self.crowd(WITCH_RANGE).iter().any(|f| f.kind == "witch")
    }

    /// What it takes to wall in the cell we're in, what's towards the nearest mob first.
    fn shell(&self, at: Pos) -> Vec<Pos> {
        let mobs = self.crowd(FAR);
        let near = |p: Pos| mobs.iter().map(|m| flat(m.at, middle(p))).fold(f64::INFINITY, f64::min);
        let mut sides = [2, 3, 4, 5].map(|side| beyond(at, side));
        sides.sort_by(|&a, &b| near(a).total_cmp(&near(b)));
        shell_of(at, sides, |p| self.is_solid(p))
    }

    fn walls_to_build(&self, at: Pos) -> usize {
        self.shell(at).into_iter().filter(|&p| !self.is_solid(p)).count()
    }

    /// Blocks on all sides and above. Returns whether that worked.
    pub(super) async fn wall_in(&self) -> bool {
        let mut at = self.feet();
        for i in 0..BUILD_TURNS {
            // An arrow may have knocked us off our spot. Then it's here instead.
            if self.feet().y != at.y || flat(self.position.get(), middle(at)) > 1.0 {
                if !self.on_ground() {
                    turn(Step::default()).await;
                    continue;
                }
                at = self.feet();
            }
            let c = middle(at);
            let left: Vec<Pos> = self.shell(at).into_iter().filter(|&p| !self.is_solid(p)).collect();
            if left.is_empty() {
                return true;
            }
            let (me, v) = (self.position.get(), self.velocity());
            let (dx, dz) = (c.x - me.x - v.x * 1.2, c.z - me.z - v.z * 1.2);
            let len = dx.hypot(dz);
            let push = (len > 0.05).then(|| (dx / len * WALK_SPEED.min(len), dz / len * WALK_SPEED.min(len)));
            let mut step = Step { push, ..Default::default() };
            let crowd = self.crowd(4.0);
            let is_taken = |p: Pos| {
                let c = middle(p);
                crowd.iter().any(|m| (m.at.x - c.x).abs() < 0.85 && (m.at.z - c.z).abs() < 0.85 && m.at.y < c.y + 0.5 && m.at.y + 2.0 > c.y - 0.5)
                    || (me.x - c.x).abs() < 0.8 && (me.z - c.z).abs() < 0.8 && p.y < at.y + 2
            };
            let next = left.iter().find_map(|&p| {
                let side = [1, 4, 5, 2, 3, 0].into_iter().find(|&side| self.is_solid(beyond(p, side ^ 1)) && !self.opens_at(beyond(p, side ^ 1)))?;
                (!is_taken(p)).then_some((p, side))
            });
            if let Some((p, side)) = next.filter(|_| i % 2 == 0) {
                if !self.hold_wall().await {
                    return false;
                }
                let on = beyond(p, side ^ 1);
                step.look = Some(self.face(middle(p)));
                self.click_beside(on, side);
                self.world.borrow_mut().placed(p, self.tick.get());
                self.life.own.borrow_mut().insert(p);
                self.life.walls.add(self.world.borrow().dimension, p, self.bag.held_name(), at);
            } else if let Some(m) = crowd.iter().find(|m| m.far < 3.0 && m.can_be_hurt(self.tick.get()))
                && self.tick.get() - self.survival.fight.last_attack.get() >= SWING_TICKS
            {
                // A blow gets it out of the way.
                step.look = Some(self.face(m.chest()));
                self.attack(m, None);
            }
            turn(step).await;
        }
        false
    }

    /// Opens the wall that's furthest from everyone, unless that takes too long.
    async fn break_out(&self) {
        let at = self.feet();
        let mobs = self.crowd(FAR);
        let near = |p: Pos| mobs.iter().map(|m| flat(m.at, middle(p))).fold(f64::INFINITY, f64::min);
        let ticks = |p: Pos| self.kind(p).filter(|k| k.bulk).map_or(0.0, |k| self.best_tool(k.block).map_or(f64::INFINITY, |t| t.1));
        let sides = [2, 3, 4, 5].map(|side| beyond(at, side)).map(|p| (p, pos(p.x, p.y + 1, p.z)));
        let quick = sides.into_iter().filter(|&(low, high)| ticks(low) + ticks(high) <= BREAK_OUT_TICKS);
        if let Some((low, high)) = quick.max_by(|a, b| near(a.0).total_cmp(&near(b.0))) {
            self.dig(high).await;
            self.dig(low).await;
        }
    }

    /// Eats and waits in our hiding place until we're fit again.
    async fn heal_up(&self) {
        let (retreat, began) = (&self.survival.retreat, self.tick.get());
        retreat.is_hiding.set(true);
        let mut busy = began;
        while self.is_dug_in() && self.health.get() < if self.crowd(WAITING).is_empty() { RECOVERED } else { FIT } {
            let tick = self.tick.get();
            if !self.crowd(FAR).is_empty() {
                busy = tick;
            }
            // It would keep us like this all night.
            if self.has_effect(effect::POISON) && self.is_witch_near() {
                self.break_out().await;
                break;
            }
            let (health, hunger) = (self.health.get(), self.hunger.get());
            // Anything will do now: raw, or rotten. Without it we may sit here all night and be no better for it.
            let food = self.bag.food(hunger, health, |_| false).or_else(|| self.bag.last_resort());
            // With goals of our own to get to, a night behind walls costs more than dying does.
            let may_sit_it_out = self.is_night() && !self.life.on_its_own.get();
            if !is_waiting_worth_it(hunger >= 18.0 || food.is_some(), tick - busy, tick - began, may_sit_it_out) {
                break;
            }
            let meal = if self.survival.is_eating() || hunger < 18.0 && food.is_some() && self.may_eat() { self.eat(food, false) } else { None };
            let mut step = meal.unwrap_or_default();
            // What got in with us, or reaches us through a gap, gets hit.
            let at_us = self.crowd(REACH).into_iter().find(|m| m.can_be_hurt(tick) && self.can_see(m.at));
            if let Some(m) = at_us
                && !self.survival.is_eating()
                && tick - self.survival.fight.last_attack.get() >= SWING_TICKS
            {
                step.look = Some(self.face(m.chest()));
                self.attack(&m, None);
            }
            turn(step).await;
        }
        retreat.is_hiding.set(false);
        self.log(format!("Coming out again (health {})", self.health.get().ceil()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_more_of_them_the_sooner_we_leave() {
        let limit = |kinds: &[&str]| too_little(kinds, false, false);
        assert_eq!(limit(&[]), 0.0);
        assert!(limit(&["zombie"]) < limit(&["zombie", "zombie"]));
        assert_eq!(limit(&["skeleton"]), limit(&["zombie", "zombie"]), "one that shoots is as bad as two that don't");
        assert!(limit(&["iron_golem"]) > 20.0);
        assert!(too_little(&["trident"], false, true) > too_little(&["drowned"], false, true), "one that throws from afar");
        assert!(too_little(&["trident"], true, true) >= 20.0, "and bare hands don't change that");
        assert!(too_little(&["zombie"], true, true) > too_little(&["zombie"], false, true), "bare hands are no use");
        assert!(too_little(&["enderman"], false, true) >= 14.0, "hits too hard to stay with");
    }

    #[test]
    fn hardly_alive_in_the_dark_it_waits_even_with_nothing_about() {
        assert!(had_better_lie_low(2.0, true, true, true));
        assert!(!had_better_lie_low(9.0, true, true, true), "can take a hit");
        assert!(!had_better_lie_low(2.0, false, true, true), "by day there's little to run into");
        assert!(!had_better_lie_low(2.0, true, false, true), "armour does its share");
        assert!(!had_better_lie_low(2.0, true, true, false), "without food it wouldn't get any better");
    }

    #[test]
    fn with_nothing_to_eat_it_does_not_sit_behind_walls_for_long() {
        assert!(is_waiting_worth_it(true, 0, 3000, false), "healing");
        assert!(!is_waiting_worth_it(true, 0, 4000, false), "long enough");
        assert!(is_waiting_worth_it(true, 4000, 4000, true), "the night is waited out");
        assert!(!is_waiting_worth_it(false, 0, 700, false), "nothing gets better");
        assert!(is_waiting_worth_it(false, 0, 700, true), "but out there in the dark it could get worse");
        assert!(!is_waiting_worth_it(false, 200, 200, true), "unless all has gone quiet");
    }

    #[test]
    fn walls_stand_on_something_where_the_ground_falls_away() {
        let at = pos(0, 64, 0);
        let sides = [2, 3, 4, 5].map(|side| beyond(at, side));
        let flat = shell_of(at, sides, |p| p.y < 64);
        assert_eq!(flat.len(), 10, "two on each side, the lid and what holds it up");
        assert!(flat.iter().all(|p| p.y >= 64));
        // Nothing at all beyond +x: the block below goes first, against the floor we stand on.
        let ledge = shell_of(at, sides, |p| p.y < 64 && p.x <= 0);
        let below = ledge.iter().position(|&p| p == pos(1, 63, 0)).expect("something to build on");
        assert!(below < ledge.iter().position(|&p| p == pos(1, 64, 0)).expect("the wall itself"));
        assert_eq!(ledge.len(), 11);
    }
}
