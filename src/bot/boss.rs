//! The wither and the ender dragon: the order to fight one, what both fights have in common, and the wither itself. The
//! dragon's own part is in `dragon`.
//!
//! Nobody goes near either of them unasked: like a warden, they're only to be got away from. While a job is after one,
//! `quarry` says so, and then the job decides where to stand and when to eat, while other mobs are dealt with as ever.

use std::cell::Cell;
use std::rc::Rc;

use super::Bot;
use super::bag::{BOW_SLOT, spaced};
use super::fight::{ARROW_DROP, ARROW_SPEED, DRAW_TICKS, Foe, USE_SLOW};
use super::hands::PLACE_SLOT;
use super::nether::OVERWORLD;
use super::orders::{NO_NUMBERS, coordinate};
use super::planner::Token;
use super::script::{Look, Step, turn, until, wait};
use super::survive::Errand;
use super::travel::apart;
use super::walk::{distance, feet_of, flat, heading, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::Push;
use crate::path::router::Goal;
use crate::proto::packets::{Event, entity_event};
use crate::proto::send::{self, UseOn};
use crate::proto::{Pos, Vec3, pos, vec3};

pub(super) const WITHER: &str = "wither";
pub(super) const DRAGON: &str = "ender_dragon";

/// What it takes, unless we're told to go anyway.
const ARMOUR: f64 = 12.0;
const ARROWS: u32 = 64;
/// How far from anything built a wither may be put together, and how far from home.
const FROM_BUILDINGS: i32 = 24;
const FROM_HOME: f64 = 100.0;

/// Until it can be hurt the wither only grows, and then goes off with a blast.
const BLAST: f64 = 18.0;
/// Where we stand to shoot at it.
const SHOOTING: f64 = 13.0;
/// It's low enough to be hit with a sword.
const LOW: f64 = 3.5;
/// Below half its health arrows bounce off.
const ARMOURED: f64 = 0.5;
/// So many arrows in a row that did nothing say the same.
const WASTED: u32 = 3;
/// Ticks without seeing it before we look around, and before we take it for gone.
const UNSEEN: i64 = 100;
const GONE: i64 = 1200;
pub(super) const MOST_TRIES: u32 = 4;
/// Eats a golden apple with less health than this, and anything with less than that.
const APPLE_AT: f64 = 12.0;
const MEAL_AT: f64 = 17.0;
/// The same against the dragon, whose breath goes through armour.
const APPLE_IN_END: f64 = 14.0;

/// How the hunt goes.
#[derive(Default)]
pub(super) struct Hunt {
    /// What we're after.
    quarry: Cell<Option<&'static str>>,
    /// It has died.
    slain: Cell<bool>,
    /// The most health we've seen it have.
    peak: Cell<f64>,
    /// How much was left of it when the job last said so, in tenths.
    told: Cell<Option<i64>>,
}

impl Hunt {
    pub(super) fn is_after(&self, kind: &str) -> bool {
        self.quarry.get() == Some(kind)
    }

    pub(super) fn is_on(&self) -> bool {
        self.quarry.get().is_some()
    }

    pub(super) fn is_won(&self) -> bool {
        self.slain.get()
    }

    /// We didn't see it die, but it has.
    pub(super) fn note_slain(&self) {
        self.slain.set(true);
    }

    /// Health as a part of the most it had. 1: we don't know.
    pub(super) fn part(&self, health: Option<f64>) -> f64 {
        let peak = self.peak.get();
        health.filter(|_| peak > 0.0).map_or(1.0, |h| h / peak)
    }
}

/// For as long as this is around we're after a boss, however the job ends.
pub(super) struct After(Rc<Bot>);

impl After {
    pub(super) fn begin(bot: &Rc<Bot>, kind: &'static str) -> After {
        let hunt = &bot.survival.hunt;
        hunt.quarry.set(Some(kind));
        hunt.slain.set(false);
        hunt.told.set(None);
        hunt.peak.set(0.0);
        After(bot.clone())
    }
}

impl Drop for After {
    fn drop(&mut self) {
        self.0.survival.hunt.quarry.set(None);
        self.0.hold_weapon();
    }
}

/// What a `boss` order asks for.
#[derive(Debug, PartialEq)]
struct Ask<'a> {
    kind: &'static str,
    /// Put the wither together ourselves, here or near a place.
    summon: bool,
    at: Option<[&'a str; 3]>,
    /// Whatever we're wearing.
    anyway: bool,
}

fn read<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let (kind, mut rest) = args.split_first()?;
    let kind = match *kind {
        "wither" => WITHER,
        "dragon" | "ender_dragon" => DRAGON,
        _ => return None,
    };
    let mut ask = Ask { kind, summon: false, at: None, anyway: false };
    loop {
        rest = match rest {
            [] => return Some(ask),
            ["summon", more @ ..] if kind == WITHER && !ask.summon => {
                ask.summon = true;
                more
            }
            ["at", x, y, z, more @ ..] if ask.summon && ask.at.is_none() => {
                ask.at = Some([x, y, z]);
                more
            }
            ["anyway", more @ ..] => {
                ask.anyway = true;
                more
            }
            _ => return None,
        };
    }
}

pub(super) fn is_order(args: &[&str]) -> bool {
    read(args).is_some()
}

/// Something to shoot at: the middle of a box, half its width and height, and how it moves in a tick.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    pub at: Vec3,
    pub wide: f64,
    pub tall: f64,
    pub drift: Vec3,
}

/// Where an arrow is after each tick, along its way and up, until it's `far` off or has dropped below `least`.
fn arc(angle: f64, far: f64, least: f64) -> impl Iterator<Item = (f64, f64)> {
    let (mut x, mut y) = (0.0, 0.0);
    let (mut vx, mut vy) = (angle.cos() * ARROW_SPEED, angle.sin() * ARROW_SPEED);
    let mut is_over = false;
    std::iter::from_fn(move || {
        if is_over {
            return None;
        }
        x += vx;
        y += vy;
        vx *= 0.99;
        vy = vy * 0.99 - ARROW_DROP;
        is_over = x > far + 4.0 || (vy < 0.0 && y < least);
        Some((x, y))
    })
}

/// How far an arrow at this angle passes from the middle of a box, as a part of its size, and after how many ticks. None: it
/// misses.
fn hits(angle: f64, far: f64, up: f64, wide: f64, tall: f64) -> Option<(f64, f64)> {
    const PARTS: i32 = 6;
    let (mut x, mut y) = (0.0, 0.0);
    let mut best: Option<(f64, f64)> = None;
    for (tick, (nx, ny)) in arc(angle, far, up - tall - 2.0).enumerate() {
        for i in 1..=PARTS {
            let part = f64::from(i) / f64::from(PARTS);
            let off = ((x + (nx - x) * part - far).abs() / wide).max((y + (ny - y) * part - up).abs() / tall);
            if off < 1.0 && best.is_none_or(|b| off < b.0) {
                best = Some((off, tick as f64 + part));
            }
        }
        (x, y) = (nx, ny);
    }
    best
}

impl Bot {
    // ---- What we're told about them ----

    pub(super) fn watch_boss(&self, event: &Event) {
        let hunt = &self.survival.hunt;
        let Some(quarry) = hunt.quarry.get() else { return };
        let is_it = |id: u64| self.entities.borrow().get(&id).is_some_and(|e| e.kind == quarry);
        match event {
            Event::EntityEvent { id, event: entity_event::DEATH, .. } if is_it(*id) => hunt.slain.set(true),
            Event::Attributes { id, attributes } if is_it(*id) => {
                for a in attributes.iter().filter(|a| a.name == "minecraft:health") {
                    hunt.peak.set(hunt.peak.get().max(a.value.into()));
                    hunt.slain.set(hunt.slain.get() || a.value <= 0.0);
                }
            }
            _ => {}
        }
    }

    /// The one we're after, if it's in view.
    pub(super) fn quarry(&self) -> Option<Foe> {
        let kind = self.survival.hunt.quarry.get()?;
        let me = self.position.get();
        let entities = self.entities.borrow();
        let near = entities.iter().filter(|(_, e)| e.kind == kind).min_by(|a, b| distance(a.1.pos, me).total_cmp(&distance(b.1.pos, me)));
        near.map(|(&id, e)| self.mob(id, e))
    }

    fn health_of(&self, id: u64) -> Option<f64> {
        self.entities.borrow().get(&id).and_then(|e| e.mind.health)
    }

    /// Shows how it's going, for each tenth of its health.
    pub(super) fn tell_progress(&self, foe: &Foe) {
        let (hunt, health) = (&self.survival.hunt, self.health_of(foe.id));
        let tenths = (hunt.part(health) * 10.0).ceil() as i64;
        if health.is_some() && hunt.told.replace(Some(tenths)) != Some(tenths) {
            self.now(format!("Fighting the {}, {}% left", spaced(foe.kind), tenths * 10));
        }
    }

    // ---- The order ----

    /// `boss wither [summon [at x y z]] [anyway]`, `boss dragon [anyway]`.
    pub(super) fn order_boss(self: &Rc<Self>, args: &[&str]) {
        let Some(ask) = read(args) else { return self.usage("boss wither [summon [at x y z]], or boss dragon") };
        if !ask.anyway
            && let Some(lacks) = self.lacks_for_boss()
        {
            return self.refuse(format!(
                "For the {} I first need {lacks}. Give me that, or say \"boss {} anyway\".",
                spaced(ask.kind),
                args.join(" ")
            ));
        }
        if ask.kind == DRAGON {
            return self.order_dragon();
        }
        if !ask.summon {
            if !self.entities.borrow().values().any(|e| e.kind == WITHER) {
                return self
                    .refuse("I see no wither here. To make one, give me 4 soul sand and 3 wither skeleton skulls and say \"boss wither summon\".");
            }
            self.stand_down("starting a job");
            self.say("I'll fight the wither. Keep your distance.");
            return self.start_wither_job(None);
        }
        let me = self.position.get();
        let at = match ask.at {
            None => self.feet(),
            Some([x, y, z]) => match (coordinate(x, me.x), coordinate(y, self.feet().y.into()), coordinate(z, me.z)) {
                (Some(x), Some(y), Some(z)) => pos(x.floor() as i32, y.floor() as i32, z.floor() as i32),
                _ => return self.refuse(NO_NUMBERS),
            },
        };
        if self.sand().is_none() || self.count("wither_skeleton_skull") < 3 {
            return self.refuse("To make a wither I need 4 soul sand and 3 wither skeleton skulls in my bag.");
        }
        if self.world.borrow().dimension == OVERWORLD && self.home().is_some_and(|h| apart(h, at) < FROM_HOME) {
            return self.refuse(format!("That's too close to home: a wither blows up everything around it. Take me {FROM_HOME:.0} blocks away."));
        }
        self.stand_down("starting a job");
        self.say(format!("Making a wither near {}, {}, {}. Stay well away from it.", at.x, at.y, at.z));
        self.start_wither_job(Some(at));
    }

    fn start_wither_job(self: &Rc<Self>, summon_at: Option<Pos>) {
        let (tries, is_made) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        self.start_task("fighting a wither", move |bot| {
            let (tries, is_made) = (tries.clone(), is_made.clone());
            async move {
                if let Some(at) = summon_at.filter(|_| !is_made.get()) {
                    bot.make_wither(at).await?;
                    is_made.set(true);
                }
                bot.fight_wither(&tries).await
            }
        });
    }

    /// What's missing to stand a chance, in words.
    fn lacks_for_boss(&self) -> Option<String> {
        let worn = self.our_armour().points();
        let lacks = [
            (worn < ARMOUR).then(|| "a full set of iron armour or better".to_owned()),
            (!self.has_at_least("iron", "sword")).then(|| "an iron sword or better".to_owned()),
            self.bag.has("bow").is_none().then(|| "a bow".to_owned()),
            (self.bag.count(|n| n == "arrow") < ARROWS).then(|| format!("{ARROWS} arrows")),
        ];
        let lacks: Vec<String> = lacks.into_iter().flatten().collect();
        let (last, rest) = lacks.split_last()?;
        Some(if rest.is_empty() { last.clone() } else { format!("{} and {last}", rest.join(", ")) })
    }

    // ---- What both fights have in common ----

    /// A bite if we need one, still moving. None: we don't.
    pub(super) fn snack(&self, push: Option<Push>) -> Option<Step> {
        let left = self.health.get() + self.absorption.get();
        let apple_at = if self.survival.hunt.is_after(DRAGON) { APPLE_IN_END } else { APPLE_AT };
        let wants_apple = left <= apple_at && self.tick.get() >= self.survival.next_rescue.get() && self.bag.healing_food().is_some();
        let wants_meal = self.should_eat() && (self.health.get() <= MEAL_AT || self.hunger.get() <= 14.0);
        if !self.survival.is_eating() && !wants_apple && !wants_meal {
            return None;
        }
        self.eat(None, wants_apple).map(|chew| Step { push, slow: USE_SLOW, ..chew })
    }

    /// Round a point, at about this distance from it: whoever stands still gets hit. None: there's no safe step.
    pub(super) fn circle(&self, round: Vec3, want: f64) -> Option<Push> {
        let (me, fight) = (self.position.get(), &self.survival.fight);
        let far = flat(round, me).max(1e-6);
        let to = ((round.x - me.x) / far, (round.z - me.z) / far);
        let push = ((far - want) * 0.4).clamp(-1.0, 1.0);
        let orbit = 1.0 - push.abs() * 0.6;
        if self.tick.get() % 47 == 0 && rand::random() {
            fight.turn_round();
        }
        for side in [fight.side.get(), -fight.side.get()] {
            let way = (to.0 * push - to.1 * orbit * side, to.1 * push + to.0 * orbit * side);
            if self.is_safe_way(way.0, way.1) {
                fight.side.set(side);
                return Some(way);
            }
        }
        self.safe_push(to.0 * push, to.1 * push)
    }

    /// Away from something, as fast as we can.
    pub(super) fn run_from(&self, at: Vec3) -> Step {
        let me = self.position.get();
        let far = flat(at, me).max(1e-6);
        let away = ((me.x - at.x) / far, (me.z - at.z) / far);
        let ways = [0.0f64, 0.7, -0.7, 1.4, -1.4].map(|turn| {
            let (sin, cos) = turn.sin_cos();
            (away.0 * cos - away.1 * sin, away.0 * sin + away.1 * cos)
        });
        let push = ways.into_iter().find(|w| self.is_safe_way(w.0, w.1));
        let look = push.map(|p| Look { yaw: heading(p.0, p.1), pitch: 0.0 });
        // Up a step on the way.
        let ahead = push.map(|p| pos((me.x + p.0 * 0.8).floor() as i32, self.feet().y, (me.z + p.1 * 0.8).floor() as i32));
        let jump = ahead.is_some_and(|p| self.is_solid(p)) && self.on_ground();
        Step { push, look, jump, sprint: self.is_fresh(), ..Default::default() }
    }

    /// Which way to look so that an arrow hits, past whatever stands in its way: straight at it, or from above.
    pub(super) fn aim_past(&self, mark: Mark) -> Option<Look> {
        const STEP: f64 = 0.015;
        let me = self.position.get();
        let from = vec3(me.x, me.y - 0.1, me.z);
        let mut flight = distance(mark.at, me) / ARROW_SPEED;
        let mut found = None;
        for _ in 0..3 {
            // Something that moves is somewhere else by then.
            let at = vec3(mark.at.x + mark.drift.x * flight, mark.at.y + mark.drift.y * flight, mark.at.z + mark.drift.z * flight);
            let (far, up) = (flat(at, from), at.y - from.y);
            let straight = up.atan2(far);
            let angles = (0..((1.5 - straight) / STEP).max(1.0) as i32).map(|i| straight + f64::from(i) * STEP);
            let good = angles.filter_map(|angle| hits(angle, far, up, mark.wide, mark.tall).map(|(off, ticks)| (angle, off, ticks)));
            // The middle of it, but not by a long detour.
            let mut good: Vec<(f64, f64, f64)> = good.collect();
            good.sort_by(|a, b| (a.1 + a.2 * 0.02).total_cmp(&(b.1 + b.2 * 0.02)));
            let yaw = heading(at.x - from.x, at.z - from.z);
            let clear = good.into_iter().take(12).find(|g| self.is_way_clear(from, yaw, g.0, far - mark.wide));
            let (angle, _, ticks) = clear?;
            flight = ticks;
            found = Some(Look { yaw, pitch: -angle.to_degrees() });
        }
        found
    }

    /// Whether nothing solid stands in an arrow's way until it's so far off.
    fn is_way_clear(&self, from: Vec3, yaw: f64, angle: f64, far: f64) -> bool {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let world = self.world.borrow();
        let (mut x, mut y) = (0.0, 0.0);
        for (nx, ny) in arc(angle, far, -40.0) {
            let parts = ((nx - x).hypot(ny - y) * 2.5).ceil();
            for i in 1..=parts as i32 {
                let part = f64::from(i) / parts;
                let (along, up) = (x + (nx - x) * part, y + (ny - y) * part);
                if along >= far {
                    return true;
                }
                let at = |v: f64| v.floor() as i32;
                let (cx, cy, cz) = (at(from.x - sin * along), at(from.y + up), at(from.z + cos * along));
                if world.kind(cx, cy, cz).is_some_and(|_| !world.passable(cx, cy, cz)) {
                    return false;
                }
            }
            (x, y) = (nx, ny);
        }
        true
    }

    /// Draws the bow, keeps aiming and lets go. Returns whether an arrow is on its way.
    pub(super) async fn loose(&self, aim: &dyn Fn() -> Option<Look>, push: &dyn Fn() -> Option<Push>) -> bool {
        let Some(slot) = self.bag.has("bow").filter(|_| self.has_bow()) else { return false };
        if !self.hold(slot, BOW_SLOT).await {
            return false;
        }
        let Some(mut look) = aim() else { return false };
        turn(Step { push: push(), ..Step::look(look) }).await;
        if self.bag.held_name() != "bow" {
            return false;
        }
        self.use_held(UseOn::Air);
        turn(Step { using: true, push: push(), slow: USE_SLOW, ..Step::look(look) }).await;
        let mut last = self.tick.get();
        for drawn in 1..DRAW_TICKS + 20 {
            if self.is_in_breath() {
                self.hold_weapon();
                return false;
            }
            // Something more urgent came in between, and that lets the string down.
            if self.tick.get() - last != i64::from(drawn > 1) || self.bag.held_name() != "bow" {
                return false;
            }
            last = self.tick.get();
            let next = aim();
            look = next.unwrap_or(look);
            // An arrow that goes up steeply is over everyone's head at once.
            let is_clear = || look.pitch < -25.0 || self.is_clear_shot(self.along(look, 20.0));
            if drawn >= DRAW_TICKS && next.is_some() && is_clear() {
                self.senses.tally.borrow_mut().shots += 1;
                self.send(send::release_item(self.bag.held.get(), &self.bag.held_item(), self.position.get()));
                turn(Step { push: push(), ..Step::look(look) }).await;
                return true;
            }
            turn(Step { push: push(), slow: USE_SLOW, ..Step::look(look) }).await;
        }
        self.hold_weapon();
        false
    }

    /// A point so far off the way we look, on the level.
    fn along(&self, look: Look, far: f64) -> Vec3 {
        let (me, (sin, cos)) = (self.position.get(), look.yaw.to_radians().sin_cos());
        vec3(me.x - sin * far, me.y, me.z + cos * far)
    }

    // ---- The wither ----

    /// Soul sand or soul soil, whichever we have enough of.
    fn sand(&self) -> Option<Token> {
        ["soul_sand", "soul_soil"].into_iter().find(|s| self.count(s) >= 4)
    }

    /// Puts it together: a T of soul sand with three skulls on top. The last skull does it.
    async fn make_wither(self: &Rc<Self>, near: Pos) -> Outcome {
        self.now("Looking for a spot for the wither");
        if apart(self.feet(), near) > 8.0 && !self.travel(Goal::near(near, 6.0, 8), 6).await {
            return GiveUp::because(format!("I can't get to {}, {}, {}", near.x, near.y, near.z));
        }
        if self.is_built_around(near, FROM_BUILDINGS, -6..=10) {
            return GiveUp::because("something is built near here, and a wither would blow it up. Take me further away");
        }
        let Some(sand) = self.sand() else { return GiveUp::because("I don't have 4 soul sand") };
        let Some((base, side)) = self.room_for_wither() else { return GiveUp::because("there's no flat open ground for a wither here") };
        self.now("Making a wither");
        let cell = |across: i32, up: i32| pos(base.x + side.0 * across, base.y + up, base.z + side.1 * across);
        for p in [cell(0, 0), cell(0, 1), cell(1, 1), cell(-1, 1)] {
            if !self.place_against(p, sand).await {
                return GiveUp::because("I couldn't put down the soul sand");
            }
        }
        for across in [1, -1, 0] {
            let under = cell(across, 1);
            let on = cell(across, 2);
            for _ in 0..3 {
                let Some(slot) = self.slot_of("wither_skeleton_skull") else { return GiveUp::because("I don't have 3 wither skeleton skulls") };
                if !self.hold(slot, PLACE_SLOT).await {
                    continue;
                }
                turn(Step::look(self.face(middle(on)))).await;
                self.click(under, 1);
                let is_up = || !self.is_open(on) || self.entities.borrow().values().any(|e| e.kind == WITHER);
                if until(12, is_up).await {
                    break;
                }
            }
        }
        if until(40, || self.entities.borrow().values().any(|e| e.kind == WITHER)).await {
            self.refresh_bag();
            return Ok(());
        }
        GiveUp::because("I put it together, but no wither came. It may be too peaceful here")
    }

    fn is_open(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| k.name == "air")
    }

    /// The foot of the T, two blocks from us, and which way its arms go.
    fn room_for_wither(&self) -> Option<(Pos, (i32, i32))> {
        let f = self.feet();
        [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().find_map(|(dx, dz)| {
            let base = pos(f.x + dx * 2, f.y, f.z + dz * 2);
            let side = (dz.abs(), dx.abs());
            let is_free = (-1..=1).all(|i| (0..3).all(|up| self.is_open(pos(base.x + side.0 * i, base.y + up, base.z + side.1 * i))));
            (is_free && self.is_solid(pos(base.x, base.y - 1, base.z))).then_some((base, side))
        })
    }

    async fn fight_wither(self: &Rc<Self>, tries: &Cell<u32>) -> Outcome {
        tries.set(tries.get() + 1);
        if tries.get() > MOST_TRIES {
            return GiveUp::because("the wither keeps killing me. I need better armour, or help");
        }
        let _after = After::begin(self, WITHER);
        let _patient = self.work.watch.patiently();
        let hunt = &self.survival.hunt;
        let (mut seen, mut last_at) = (self.tick.get(), None);
        // Arrows that hit nothing, and its health before the last one.
        let (mut wasted, mut before) = (0, None);
        loop {
            if hunt.is_won() {
                self.say("The wither is dead.");
                self.pick_up_star(last_at).await;
                return Ok(());
            }
            let tick = self.tick.get();
            let Some(foe) = self.quarry() else {
                if tick - seen > GONE {
                    return GiveUp::because("I've lost sight of the wither");
                }
                match last_at.filter(|_| tick - seen > UNSEEN) {
                    Some(at) if flat(at, self.position.get()) > 8.0 => _ = self.travel(Goal::near(feet_of(at), 6.0, 20), 1).await,
                    _ => {}
                }
                turn(Step::default()).await;
                continue;
            };
            (seen, last_at) = (tick, Some(foe.at));
            self.tell_progress(&foe);
            let health = self.health_of(foe.id);
            if self.is_growing(foe.id) {
                let step = if flat(foe.at, self.position.get()) < BLAST { self.run_from(foe.at) } else { Step::look(self.face(foe.chest())) };
                turn(step).await;
                continue;
            }
            let push = || self.quarry().and_then(|f| self.circle(f.at, SHOOTING));
            if let Some(step) = self.snack(push()) {
                turn(step).await;
                continue;
            }
            if before.is_some_and(|b| health.is_some_and(|h| h < b)) {
                wasted = 0;
            }
            let is_armoured = hunt.part(health) <= ARMOURED || wasted >= WASTED;
            let up = foe.at.y - f64::from(self.feet().y);
            if !is_armoured && self.has_bow() && foe.far > 4.0 {
                before = health;
                let aim = || {
                    let f = self.quarry()?;
                    self.survival.fight.watch(&f, self.tick.get());
                    let m = self.survival.fight.motion_of(f.id);
                    self.aim_past(Mark { at: vec3(f.at.x, f.at.y + 1.6, f.at.z), wide: 0.6, tall: 1.4, drift: vec3(m.0, 0.0, m.1) })
                };
                if self.loose(&aim, &push).await {
                    wasted += 1;
                } else {
                    turn(Step { push: push(), ..Step::look(self.face(foe.chest())) }).await;
                }
                continue;
            }
            self.ready_weapon();
            self.hold_weapon();
            let step = if up < LOW || foe.far <= super::fight::REACH {
                self.close_combat(foe, None)
            } else {
                // Right under it, where it comes down.
                let near = self.travel_to(Errand::Mob(foe.id), vec3(foe.at.x, f64::from(self.feet().y), foe.at.z));
                near.unwrap_or_else(|| Step { push: self.circle(foe.at, 3.0), ..Step::look(self.face(foe.chest())) })
            };
            turn(step).await;
        }
    }

    /// It has only just appeared, and can't be hurt yet.
    fn is_growing(&self, id: u64) -> bool {
        self.entities.borrow().get(&id).is_some_and(|e| e.mind.growing > 0)
    }

    /// The star it leaves behind.
    async fn pick_up_star(self: &Rc<Self>, at: Option<Vec3>) {
        wait(20).await;
        let star = || self.entities.borrow().values().find(|e| e.item.as_ref().is_some_and(|i| self.bag.name_of(i) == "nether_star")).map(|e| e.pos);
        until(40, || star().is_some()).await;
        if let Some(at) = star().or(at) {
            self.travel(Goal::near(feet_of(at), 1.0, 3), 3).await;
            until(40, || self.bag.has("nether_star").is_some()).await;
        }
        if self.bag.has("nether_star").is_some() {
            self.say("I've got its nether star.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_boss_order_asks_for() {
        let wither = |summon, at, anyway| Some(Ask { kind: WITHER, summon, at, anyway });
        assert_eq!(read(&["wither"]), wither(false, None, false));
        assert_eq!(read(&["wither", "summon", "anyway"]), wither(true, None, true));
        assert_eq!(read(&["wither", "summon", "at", "1", "~", "3"]), wither(true, Some(["1", "~", "3"]), false));
        assert_eq!(read(&["dragon"]), Some(Ask { kind: DRAGON, summon: false, at: None, anyway: false }));
        for odd in [&[][..], &["warden"], &["dragon", "summon"], &["wither", "at", "1", "2", "3"], &["wither", "please"]] {
            assert_eq!(read(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn an_arrow_comes_down_on_a_tower_from_above() {
        // A crystal 30 blocks up and 30 off can be hit straight, and from above.
        let angles: Vec<f64> = (0..150).map(|i| f64::from(i) * 0.01).filter(|&a| hits(a, 30.0, 30.0, 1.0, 1.0).is_some()).collect();
        let (low, high) = (angles.first().unwrap(), angles.last().unwrap());
        assert!(*low < 1.0 && *high > 1.2, "{low} {high}");
        assert!(hits(0.2, 30.0, 30.0, 1.0, 1.0).is_none());
        let (_, ticks) = hits(*high, 30.0, 30.0, 1.0, 1.0).unwrap();
        assert!(ticks > 40.0, "the long way round takes a while: {ticks}");
    }
}
