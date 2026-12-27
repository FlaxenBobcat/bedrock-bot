//! Getting away from what kills without a fight: sand on our head, lava, fire, a long fall, a pool with a lid on it, poison.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::build::share;
use super::entities::LONG_AGO;
use super::hands::{PLACE_SLOT, beyond};
use super::mover::underfoot;
use super::script::{Look, Next, Script, Step, turn, until, wait};
use super::senses::effect;
use super::survive::Errand;
use super::walk::{WALK_SPEED, heading, middle};
use crate::game::kind::{Kind, is_filler};
use crate::game::physics::{EYE, HALF_WIDTH};
use crate::proto::{Pos, Vec3, pos, vec3};

/// Ticks we let the server take us for swimming before we push away from what makes it think so.
const FLAT: u32 = 5;
/// Near enough to the middle of a block for its walls not to hold us.
const CENTRED: f64 = 0.1;
/// Steeply up, in degrees.
const UPWARDS: f64 = -80.0;
/// How high our eyes are then.
const FLAT_EYE: f64 = 0.4;
/// So many blocks through a low gap are quicker than digging through its ceiling.
const SQUEEZE: i32 = 12;

/// The place in the hotbar for a bucket.
pub(super) const BUCKET_SLOT: usize = 6;

/// Ticks we have to be inside a block before we take it for real: the server may be about to say we aren't.
const BURIED: u32 = 3;
/// Ticks until we try again to dig ourselves out of something that didn't give way.
const STUCK: i64 = 60;
/// Cells we look at for a way out of lava or fire.
const CELLS: usize = 4000;

/// Blocks we go to put out our clothes.
const POND: f64 = 12.0;
/// Fire goes out by itself, so with more health than this left there's no need for water.
const SINGED: f64 = 17.0;

/// Falls no longer than this don't matter: the first three blocks cost nothing. We only look into one once we're this far
/// below where we stood, which no jump across a gap ever is.
const SHORT_FALL: f64 = 5.0;
const OFF_LEDGE: f64 = 0.3;
/// No jump goes higher.
const JUMP_TOP: f64 = 1.3;
const FREE_FALL: f64 = 3.0;
/// How near the ground has to be for the bucket. From any higher the server takes it for out of reach and does nothing:
/// it took every pour with our feet up to 4.47 above the ground and none from 4.55 up. A fall covers less than 4 blocks
/// a tick, so we never go past this without a tick to pour in.
const POUR: f64 = 4.2;

/// A block on the wall is put there for falls that cost this much. It has to be so many ticks of falling below us for the
/// server to have it there in time, and no farther than this.
const LEDGE_WORTH: f64 = 6.0;
const LEDGE_LEAD: f64 = 3.0;
const LEDGE_REACH: f64 = 4.2;

/// A lid is worth digging through if it's no thicker than this.
const LID: i32 = 8;

pub(super) struct Escapes {
    /// Digging ourselves out, or fetching our water back.
    script: RefCell<Option<Script<bool>>>,
    buried: Cell<u32>,
    /// Till when we leave alone what wouldn't give way.
    pub(super) stuck: Cell<i64>,
    /// The highest our feet have been since we last stood on something.
    top: Cell<f64>,
    /// Where we last stood on something.
    ledge: Cell<f64>,
    /// Where that was, until we've told how we came to fall from there.
    stood: Cell<Option<Vec3>>,
    pub(super) is_burning: Cell<bool>,
    /// The server has us flat in the water.
    pub(super) is_swimming: Cell<bool>,
    flat: Cell<u32>,
    /// When we last poured water beneath us, and where it went.
    poured: Cell<i64>,
    poured_at: Cell<Pos>,
    /// When we last put down a block to save ourselves.
    laid: Cell<i64>,
}

impl Default for Escapes {
    fn default() -> Self {
        Escapes {
            script: RefCell::default(),
            buried: Cell::default(),
            stuck: Cell::new(LONG_AGO),
            top: Cell::new(f64::NEG_INFINITY),
            ledge: Cell::new(f64::NEG_INFINITY),
            stood: Cell::default(),
            is_burning: Cell::default(),
            is_swimming: Cell::default(),
            flat: Cell::default(),
            poured: Cell::new(LONG_AGO),
            poured_at: Cell::default(),
            laid: Cell::new(LONG_AGO),
        }
    }
}

impl Escapes {
    pub(super) fn stop(&self) {
        self.script.take();
        self.is_burning.set(false);
        self.is_swimming.set(false);
        self.top.set(f64::NEG_INFINITY);
    }
}

/// The blocks a body standing with its feet there can rest on: the one under its middle first.
fn under(feet: Vec3) -> [Pos; 5] {
    let y = (feet.y - 0.1).floor() as i32;
    [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .map(|(x, z)| pos((feet.x + x * HALF_WIDTH).floor() as i32, y, (feet.z + z * HALF_WIDTH).floor() as i32))
}

/// Where a fall ends if we push that way.
struct Landing {
    push: Option<(f64, f64)>,
    /// The health it costs.
    harm: f64,
    /// Where our feet will be.
    at: Vec3,
}

/// Health lost by coming down so far.
fn fall_harm(blocks: f64, onto: Option<&Kind>) -> f64 {
    let harm = (blocks - FREE_FALL).ceil().max(0.0);
    match onto.map_or("", |k| k.name) {
        "slime" | "slime_block" | "web" | "powder_snow" => 0.0,
        "hay_block" | "honey_block" => harm * 0.2,
        "bed" => harm * 0.5,
        _ => harm,
    }
}

/// Being in it hurts, or, in a column that drags down, keeps us there.
fn is_harmful(k: &Kind) -> bool {
    k.drags || k.danger && !k.bulk
}

/// There's room for a body, never mind what it does to us.
fn has_room(k: &Kind) -> bool {
    k.open || k.water || is_harmful(k)
}

/// The first cell of the shortest way through a gap to where there's room, if it's not too far.
fn way_through(from: Pos, fits: impl Fn(Pos) -> bool, has_room: impl Fn(Pos) -> bool) -> Option<Pos> {
    let mut seen = FxHashSet::from_iter([from]);
    let mut queue = VecDeque::from([(from, 0, from)]);
    while let Some((at, far, first)) = queue.pop_front() {
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)] {
            let p = pos(at.x + dx, at.y + dy, at.z + dz);
            if !fits(p) || !seen.insert(p) {
                continue;
            }
            let first = if far == 0 { p } else { first };
            if has_room(p) {
                return Some(first);
            }
            if far < SQUEEZE {
                queue.push_back((p, far + 1, first));
            }
        }
    }
    None
}

impl Bot {
    /// What getting away from harm asks for in this tick, if anything.
    pub(super) fn escape(self: &Rc<Self>) -> Option<Step> {
        self.come_loose().or_else(|| self.squeeze_out()).or_else(|| self.go_on_escaping()).or_else(|| self.leave_harm()).or_else(|| self.hold_back_lava()).or_else(|| self.soften_fall()).or_else(|| self.put_out())
    }

    fn feet_height(&self) -> f64 {
        self.position.get().y - EYE
    }

    /// The cell we're in at so much above our feet.
    fn cell(&self, up: f64) -> Pos {
        let me = self.position.get();
        pos(me.x.floor() as i32, (me.y - EYE + up).floor() as i32, me.z.floor() as i32)
    }

    /// Positions in the protocol are only so exact. The server may see us a hair inside the wall of a pool, where there's no
    /// room to stand, so it has us swim. Whoever swims doesn't rise by itself, and drowns.
    fn come_loose(&self) -> Option<Step> {
        let escapes = &self.survival.escapes;
        escapes.flat.set(if escapes.is_swimming.get() && self.in_water() { escapes.flat.get() + 1 } else { 0 });
        if escapes.flat.get() <= FLAT || !self.can_stand_in(self.cell(0.1)) {
            return None;
        }
        let me = self.position.get();
        let push = (me.x.floor() + 0.5 - me.x, me.z.floor() + 0.5 - me.z);
        // Whoever swims goes where it looks, so any push keeps us there unless we look up.
        let look = Look { yaw: self.look.get().yaw, pitch: UPWARDS };
        Some(Step { push: (push.0.hypot(push.1) > CENTRED).then_some(push), look: Some(look), ..Default::default() })
    }

    /// The server has us lying flat in the water. Then we're a third as high, and our head is hardly above our feet.
    pub(super) fn is_flat(&self) -> bool {
        self.survival.escapes.is_swimming.get() && self.in_water()
    }

    /// The cell our head is in.
    pub(super) fn head(&self) -> Pos {
        self.cell(if self.is_flat() { FLAT_EYE } else { EYE })
    }

    /// Whether there's water or air both in this cell and in the one over it.
    fn can_stand_in(&self, p: Pos) -> bool {
        let world = self.world.borrow();
        [p, pos(p.x, p.y + 1, p.z)].iter().all(|&p| world.passable_at(p) || world.at(p).is_some_and(|k| k.water))
    }

    /// Under water in a gap one block high we can only lie flat, and there's no going up: we'd drown under its ceiling. So
    /// this swims to where there's room to stand, or else digs through the ceiling.
    fn squeeze_out(self: &Rc<Self>) -> Option<Step> {
        let escapes = &self.survival.escapes;
        if escapes.flat.get() <= FLAT || escapes.script.borrow().is_some() {
            return None;
        }
        let feet = self.cell(0.1);
        let found = {
            let world = self.world.borrow();
            let fits = |p: Pos| world.passable_at(p) || world.at(p).is_some_and(|k| k.water);
            way_through(feet, fits, |p| self.can_stand_in(p))
        };
        if let Some(next) = found {
            if escapes.flat.get() == FLAT + 1 {
                self.log("No room to stand under water: swimming out");
            }
            let me = self.position.get();
            let (dx, dz) = (f64::from(next.x) + 0.5 - me.x, f64::from(next.z) + 0.5 - me.z);
            let speed = WALK_SPEED / dx.hypot(dz).max(WALK_SPEED);
            let look = Look { yaw: heading(dx, dz), pitch: if next.y < feet.y { -UPWARDS } else { 0.0 } };
            return Some(Step { push: Some((dx * speed, dz * speed)), look: Some(look), dive: next.y < feet.y, ..Default::default() });
        }
        let lid = pos(feet.x, feet.y + 1, feet.z);
        if self.tick.get() < escapes.stuck.get() || !self.may_dig_in_water(lid) {
            return None;
        }
        self.log("Shut in under water: digging through the ceiling");
        let bot = self.clone();
        self.begin_escape(async move { bot.dig_one(lid).await });
        self.go_on_escaping()
    }

    // ---- Digging out ----

    pub(super) fn begin_escape(&self, run: impl Future<Output = bool> + 'static) {
        self.survival.eating.take();
        self.survival.fight.lower_bow();
        self.survival.escapes.script.replace(Some(Script::new(run)));
    }

    pub(super) fn go_on_escaping(self: &Rc<Self>) -> Option<Step> {
        let (escapes, tick) = (&self.survival.escapes, self.tick.get());
        if escapes.script.borrow().is_none() {
            let is_buried = tick >= escapes.stuck.get() && self.buried_by().is_some();
            escapes.buried.set(if is_buried { escapes.buried.get() + 1 } else { 0 });
            if escapes.buried.get() < BURIED {
                return None;
            }
            self.log("Buried: digging myself out");
            let bot = self.clone();
            self.begin_escape(async move { bot.dig_out().await });
        }
        let mut script = escapes.script.take()?;
        match script.step() {
            Next::Step(step) => {
                escapes.script.replace(Some(script));
                Some(step)
            }
            Next::Done(is_out) => {
                escapes.buried.set(0);
                if !is_out {
                    escapes.stuck.set(tick + STUCK);
                }
                None
            }
        }
    }

    /// The block our head is in, or else our legs.
    fn buried_by(&self) -> Option<Pos> {
        let holds = |k: &Kind| k.full && k.bulk && k.natural || k.name == "powder_snow";
        [self.head(), self.cell(0.3)].into_iter().find(|&p| self.kind(p).is_some_and(holds))
    }

    async fn dig_out(self: Rc<Self>) -> bool {
        for _ in 0..16 {
            let Some(p) = self.buried_by() else { return true };
            if !self.dig(p).await {
                return false;
            }
            wait(2).await; // more may come down
        }
        false
    }

    /// Straight up through the lid of the pool we're in. None: there isn't one we could get through.
    pub(super) fn break_lid(self: &Rc<Self>) -> Option<Step> {
        let (escapes, tick) = (&self.survival.escapes, self.tick.get());
        if escapes.script.borrow().is_some() || tick < escapes.stuck.get() {
            return None;
        }
        let way = self.way_to_lid()?;
        let at = way.last()?;
        self.log(format!("No way up for air: digging through the ceiling at {}, {}, {}", at.x, at.y + 1, at.z));
        let bot = self.clone();
        self.begin_escape(async move { bot.dig_up(way).await });
        self.go_on_escaping()
    }

    /// The cells our head swims through to where it takes the least time to dig up to some air. A hole in dry rock over the
    /// water is enough: it stays dry, so we can breathe in it.
    fn way_to_lid(&self) -> Option<Vec<Pos>> {
        /// Digging afloat and under water takes so many times as long, and swimming one block so many ticks.
        const AFLOAT: f64 = 25.0;
        const SWIM: f64 = 10.0;
        const FAR: usize = 24;
        let head = self.head();
        let world = self.world.borrow();
        let is_water = |p: Pos| is_wet(p, |p| world.at(p));
        let can_dig = |p: Pos| world.at(p).is_some_and(|k| k.name == "ice") || self.may_dig_in_water(p);
        let table = self.dig_table();
        // How long it takes to dig up from a cell under the ceiling, in blocks we could swim meanwhile.
        let lid = |from: Pos| {
            let mut effort = 0.0;
            for n in 1..=LID {
                let p = pos(from.x, from.y + n, from.z);
                if world.at(p).is_some_and(|k| k.open) && !is_water(p) {
                    return Some(effort as usize);
                }
                if !can_dig(p) {
                    return None;
                }
                effort += world.at(p).map_or(0.0, |k| table(k)) * AFLOAT / SWIM;
                let over = pos(p.x, p.y + 1, p.z);
                let is_dry = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(x, z)| !is_water(pos(p.x + x, p.y, p.z + z)));
                if is_dry && !is_water(over) && !world.at(over).is_none_or(|k| k.falling) {
                    return Some(effort as usize);
                }
            }
            None
        };
        let mut seen = FxHashSet::from_iter([head]);
        // Each with how far it is, and the one we get to it from.
        let mut cells = vec![(head, 0, 0)];
        let mut best: Option<(usize, usize)> = None;
        let mut next = 0;
        while let Some(&(at, far, _)) = cells.get(next) {
            if best.is_some_and(|b| far >= b.0) || far > FAR {
                break;
            }
            let up = pos(at.x, at.y + 1, at.z);
            if !is_water(up)
                && let Some(effort) = lid(at).map(|effort| far + effort)
                && best.is_none_or(|b| effort < b.0)
            {
                best = Some((effort, next));
            }
            for (dx, dy, dz) in [(0, 1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)] {
                let p = pos(at.x + dx, at.y + dy, at.z + dz);
                // Our legs need room too.
                if is_water(p) && (dy > 0 || is_water(pos(p.x, p.y - 1, p.z))) && seen.insert(p) {
                    cells.push((p, far + 1, next));
                }
            }
            next += 1;
        }
        let mut i = best?.1;
        let mut way = vec![cells[i].0];
        while i > 0 {
            i = cells[i].2;
            way.push(cells[i].0);
        }
        way.reverse();
        Some(way)
    }

    /// Swims until our head is in a cell of the water, or as good as.
    async fn swim_to(&self, to: Pos) {
        for _ in 0..40 {
            let me = self.position.get();
            let (dx, dz) = (f64::from(to.x) + 0.5 - me.x, f64::from(to.z) + 0.5 - me.z);
            if dx.hypot(dz) < 0.25 && me.y > f64::from(to.y) + 0.4 {
                break;
            }
            let speed = WALK_SPEED / dx.hypot(dz).max(WALK_SPEED);
            turn(Step { push: Some((dx * speed, dz * speed)), jump: true, ..Default::default() }).await;
        }
    }

    async fn dig_up(self: Rc<Self>, way: Vec<Pos>) -> bool {
        const FLOWS: u32 = 8;
        for &p in &way {
            self.swim_to(p).await;
        }
        let Some(&from) = way.last() else { return false };
        let is_air = |p: Pos| self.kind(p).is_none_or(|k| k.open) && !is_wet(p, |p| self.kind(p));
        for n in 1..=LID {
            let p = pos(from.x, from.y + n, from.z);
            if !is_air(p) && !self.is_water(p) {
                // Standing on something it goes five times as fast.
                let floor = pos(p.x, p.y - 3, p.z);
                if self.is_water(floor)
                    && let Some(filler) = self.bag.slot_names().into_iter().find(|n| is_filler(n))
                {
                    self.place_against(floor, filler).await;
                }
                if !self.dig(p).await {
                    return false;
                }
                wait(FLOWS).await;
            }
            // Up into it, or right under what's next: holding on to nothing, digging takes long enough.
            self.swim_to(p).await;
            if is_air(p) {
                return true;
            }
        }
        true
    }

    // ---- Lava, fire and the like ----

    /// Out of what hurts whoever is in it or stands on it, by the shortest way.
    fn leave_harm(&self) -> Option<Step> {
        let feet = self.cell(0.1);
        let is_harm = |p| self.kind(p).is_some_and(is_harmful);
        let is_hot_floor = self.on_ground() && self.kind(pos(feet.x, feet.y - 1, feet.z)).is_some_and(|k| k.danger && k.bulk);
        if !is_harm(feet) && !is_harm(self.cell(1.2)) && !is_hot_floor {
            return None;
        }
        if [0.1, 0.5].iter().any(|&up| self.kind(self.cell(up)).is_some_and(|k| k.lava)) {
            self.lay_footing();
        }
        let me = self.position.get();
        let next = self.way_from_harm(feet)?;
        let (dx, dz) = (f64::from(next.x) + 0.5 - me.x, f64::from(next.z) + 0.5 - me.z);
        let is_sunk =
            [0.1, 0.5].iter().any(|&up| self.kind(self.cell(up)).is_some_and(|k| is_harmful(k) && k.name != "fire" && k.name != "soul_fire"));
        let jump = is_sunk || next.y > feet.y && self.on_ground();
        self.survival.eating.take();
        let far = dx.hypot(dz).max(1e-6);
        Some(Step { push: Some((dx / far, dz / far)), jump, sprint: !is_sunk, ..Step::look(self.face(middle(next))) })
    }

    /// Wading out of lava takes a second for every two blocks, and it kills in two. So we put a block beside us to climb
    /// out on, unless there's something to stand on right here already.
    fn lay_footing(&self) {
        let (escapes, tick) = (&self.survival.escapes, self.tick.get());
        if tick - escapes.laid.get() < 5 {
            return;
        }
        let Some(slot) = self.bag.find(is_filler) else { return };
        // It takes a moment to get it from the bag, so that starts at once.
        if !self.bring_to_hand(slot, PLACE_SLOT, || "a block to climb out on".into()) {
            return;
        }
        let Some((p, side)) = self.way_up(self.cell(0.1)) else { return };
        escapes.laid.set(tick);
        self.log("Putting down a block to climb out of the lava");
        self.click_beside(beyond(p, side ^ 1), side);
        self.world.borrow_mut().placed(p, tick);
        self.life.own.borrow_mut().insert(p);
    }

    /// At a dig lava comes running from anywhere, and whoever stands there digging doesn't look round for it. Fills it in
    /// once it's right beside or over us, before it's where we are.
    fn hold_back_lava(&self) -> Option<Step> {
        let (escapes, tick) = (&self.survival.escapes, self.tick.get());
        if self.work.opens.borrow().is_none() || !self.on_ground() || tick - escapes.laid.get() < 5 {
            return None;
        }
        let (p, side) = self.lava_to_fill(self.cell(0.1))?;
        let slot = self.bag.find(is_filler)?;
        let look = self.face(middle(p));
        escapes.laid.set(tick);
        if !self.bring_to_hand(slot, PLACE_SLOT, || "a block to keep the lava out".into()) {
            return Some(Step::look(look));
        }
        self.log(format!("Keeping out the lava at {}, {}, {}", p.x, p.y, p.z));
        self.click_beside(beyond(p, side ^ 1), side);
        self.life.own.borrow_mut().insert(p);
        Some(Step::look(look))
    }

    /// Lava beside our feet or head, or over it, that can be filled from a neighbour, and the side of that to put a block on.
    fn lava_to_fill(&self, feet: Pos) -> Option<(Pos, u8)> {
        let me = self.position.get();
        let world = self.world.borrow();
        let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().flat_map(|(x, z)| [1, 0].map(|up| pos(feet.x + x, feet.y + up, feet.z + z)));
        beside.chain([pos(feet.x, feet.y + 2, feet.z)]).filter(|&p| world.at(p).is_some_and(|k| k.lava)).find_map(|p| {
            // The server takes no block where a body is.
            let off = (f64::from(p.x) + 0.5 - me.x).abs().max((f64::from(p.z) + 0.5 - me.z).abs());
            if p.y < feet.y + 2 && off < 0.5 + HALF_WIDTH {
                return None;
            }
            let holds = |side: u8| {
                let on = beyond(p, side ^ 1);
                world.at(on).is_some_and(|k| k.bulk && k.full) && !self.opens_at(on)
            };
            [1, 4, 5, 2, 3, 0].into_iter().find(|&side| holds(side)).map(|side| (p, side))
        })
    }

    /// The next cell to fill for something to stand on beside us, and the side of its neighbour to put it on.
    fn way_up(&self, feet: Pos) -> Option<(Pos, u8)> {
        let me = self.position.get();
        let world = self.world.borrow();
        let is_lava = |p: Pos| world.at(p).is_some_and(|k| k.lava);
        let is_free = |p: Pos| world.at(p).is_some_and(|k| k.open && !is_harmful(k));
        // The top of the lava, with room for us over it.
        let top = (feet.y..feet.y + 4).find(|&y| !is_lava(pos(feet.x, y, feet.z)))? - 1;
        let columns = [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| pos(feet.x + x, top, feet.z + z));
        if columns.iter().any(|&c| world.at(c).is_some_and(|k| k.bulk) && is_free(pos(c.x, top + 1, c.z)) && is_free(pos(c.x, top + 2, c.z))) {
            return None;
        }
        let cell_to_fill = |c: Pos| {
            let (dx, dz) = ((f64::from(c.x) + 0.5 - me.x).abs(), (f64::from(c.z) + 0.5 - me.z).abs());
            // The server takes no block where a body is.
            let is_clear = dx.max(dz) >= 0.5 + HALF_WIDTH && is_free(pos(c.x, top + 1, c.z)) && is_free(pos(c.x, top + 2, c.z));
            if !is_clear {
                return None;
            }
            // From the top down to the first one that has something to hold on to.
            (0..4).map(|d| pos(c.x, top - d, c.z)).take_while(|&p| is_lava(p)).find_map(|p| {
                let side = [1, 4, 5, 2, 3].into_iter().find(|&side| world.at(beyond(p, side ^ 1)).is_some_and(|k| k.bulk && k.full))?;
                Some((p, side))
            })
        };
        columns.into_iter().filter_map(cell_to_fill).min_by_key(|c| top - c.0.y)
    }

    /// The first cell on the shortest way to where nothing hurts. Water is best, since it puts out fire too.
    fn way_from_harm(&self, feet: Pos) -> Option<Pos> {
        let world = self.world.borrow();
        let fits = |p: Pos| [0, 1].iter().all(|up| world.at(pos(p.x, p.y + up, p.z)).is_some_and(has_room));
        let is_harm = |p: Pos| world.at(p).is_some_and(is_harmful);
        let is_good = |p: Pos| {
            let is_clear = !is_harm(p) && !is_harm(pos(p.x, p.y + 1, p.z));
            is_clear && (world.stand(p.x, p.y, p.z) || world.at(p).is_some_and(|k| k.water))
        };
        let mut first: FxHashMap<Pos, Pos> = FxHashMap::from_iter([(feet, feet)]);
        let mut queue = VecDeque::from([feet]);
        while let Some(at) = queue.pop_front() {
            for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1), (0, -1, 0), (0, 1, 0)] {
                let p = pos(at.x + dx, at.y + dy, at.z + dz);
                // Straight up only through something to swim in.
                let can_rise = dy <= 0 || dx + dz != 0 && fits(pos(at.x, at.y + 1, at.z)) || world.at(at).is_some_and(|k| k.lava || k.water);
                if !can_rise || !fits(p) || first.contains_key(&p) {
                    continue;
                }
                let start = if at == feet { p } else { first[&at] };
                if is_good(p) {
                    return Some(start);
                }
                if first.len() < CELLS {
                    first.insert(p, start);
                    queue.push_back(p);
                }
            }
        }
        None
    }

    /// Our clothes are burning: into the water, if there's some close by, or some of our own.
    fn put_out(self: &Rc<Self>) -> Option<Step> {
        let is_burning = self.survival.escapes.is_burning.get() && !self.has_effect(effect::FIRE_RESISTANCE);
        if !is_burning || self.in_water() || self.health.get() > SINGED || self.survival.duel().is_some() {
            return None;
        }
        if self.on_ground() && !self.is_in_nether() && self.bag.has("water_bucket").is_some() {
            let below = self.cell(-0.5);
            self.log("Putting out the fire with my water");
            let bot = self.clone();
            self.begin_escape(async move { bot.pour_and_fetch(below).await });
            return self.go_on_escaping();
        }
        let me = self.position.get();
        let pond = self.world.borrow().find(|k| k.water, me, 1).into_iter().find(|p| p.1 <= POND && self.is_open_above(p.0))?.0;
        self.travel_to(Errand::Water, vec3(f64::from(pond.x) + 0.5, f64::from(pond.y), f64::from(pond.z) + 0.5))
            .map(|step| Step { sprint: true, ..step })
    }

    fn is_open_above(&self, p: Pos) -> bool {
        self.kind(pos(p.x, p.y + 1, p.z)).is_some_and(|k| k.open)
    }

    // ---- Falls ----

    /// A fall that would hurt: steers for something soft, or pours water where we come down.
    fn soften_fall(self: &Rc<Self>) -> Option<Step> {
        let (escapes, tick, height) = (&self.survival.escapes, self.tick.get(), self.feet_height());
        let is_held = self.on_ground() || self.in_water() || self.kind(self.cell(0.1)).is_some_and(|k| k.climb || k.web);
        if is_held {
            escapes.top.set(height);
            escapes.ledge.set(height);
            escapes.stood.set(self.on_ground().then(|| self.position.get()));
            // The water did its work, so we take it along again.
            if tick - escapes.poured.get() < 40 && self.bag.has("bucket").is_some() {
                escapes.poured.set(LONG_AGO);
                let (bot, at) = (self.clone(), escapes.poured_at.get());
                self.begin_escape(async move { bot.fetch_water(at).await });
                return self.go_on_escaping();
            }
            return None;
        }
        escapes.top.set(escapes.top.get().max(height));
        escapes.ledge.set(escapes.ledge.get().max(height - JUMP_TOP)); // something may have lifted us
        let is_off = self.is_falling() && escapes.ledge.get() - height >= OFF_LEDGE && !self.has_effect(effect::SLOW_FALLING);
        if !is_off || self.survival.duel().is_some() {
            return None;
        }
        let Landing { push: way, harm, at } = self.softest_landing();
        // (The server only lets us sprint the way we look.)
        let me = self.position.get();
        let ahead = way.map_or(self.look.get(), |(x, z)| self.face(vec3(me.x + x * 9.0, me.y, me.z + z * 9.0)));
        let steer = Step { push: way, sprint: way.is_some(), ..Step::look(ahead) };
        if harm <= SHORT_FALL - FREE_FALL {
            // Nothing to fear. But if that's thanks to steering, we have to go on with it.
            return way.map(|_| steer);
        }
        if let Some(at) = escapes.stood.take() {
            self.tell_of_fall(at, harm);
        }
        let Some(slot) = self.bag.has("water_bucket").filter(|_| !self.is_in_nether()) else {
            if let Some(look) = self.make_ledge(height, harm) {
                return Some(Step::look(look));
            }
            return way.map(|_| steer);
        };
        // We may come to rest on the edge of a block, with nothing under our middle.
        let ground = under(at).into_iter().find(|&p| self.is_solid(p));
        if self.bring_to_hand(slot, BUCKET_SLOT, || "water bucket ready to use".into())
            && let Some(ground) = ground.filter(|_| height - at.y <= POUR && tick - escapes.poured.get() > 10)
        {
            self.click(ground, 1);
            self.log("Pouring water to land in");
            escapes.poured.set(tick);
            escapes.poured_at.set(pos(ground.x, ground.y + 1, ground.z));
        }
        // While steering we have to look the way we push.
        let aim = ground.map_or(Look { pitch: 89.9, ..ahead }, |g| {
            let there = self.face(vec3(f64::from(g.x) + 0.5, f64::from(g.y) + 1.0, f64::from(g.z) + 0.5));
            if way.is_some() { Look { yaw: ahead.yaw, ..there } } else { there }
        });
        Some(Step { look: Some(aim), ..steer })
    }

    /// Logs what became of the blocks we stood on, and the step we were taking.
    fn tell_of_fall(&self, at: Vec3, harm: f64) {
        let held_by = underfoot(at).map(|p| {
            let by = share::who_dug(p).map_or(String::new(), |(who, ago)| format!(", dug by {who} {:.1} s ago", ago.as_secs_f64()));
            format!("{} at {}, {}, {}{by}", self.block_name(p), p.x, p.y, p.z)
        });
        let held_by = held_by.collect::<Vec<_>>().join("; ");
        let step = self.mover.current().map_or("no step".into(), |s| format!("{:?} to {}, {}, {}", s.kind, s.at.x, s.at.y, s.at.z));
        self.log(format!("Falling, which may cost {harm:.0}. On the way: {step}. I stood on {held_by}"));
    }

    /// No water, and a fall that costs a lot. Beside a wall we put a block on it below us, and come to rest on that after a
    /// few blocks instead of at the bottom. Returns where to look for that.
    fn make_ledge(&self, height: f64, harm: f64) -> Option<Look> {
        let (escapes, tick) = (&self.survival.escapes, self.tick.get());
        let ahead = -self.velocity().y;
        let so_far = escapes.top.get() - height;
        if harm < LEDGE_WORTH.min(self.health.get()) || tick - escapes.laid.get() < 8 || so_far + LEDGE_REACH - FREE_FALL + 2.0 >= harm {
            return None;
        }
        let slot = self.bag.find(is_filler)?;
        // Which wall: any that goes on down beside us.
        let below = |down: f64| self.cell(-down);
        let first = (ahead * LEDGE_LEAD).max(1.1);
        let cells = [first, first + 1.0, first + 2.0].into_iter().filter(|d| *d <= LEDGE_REACH).map(below);
        let place = |p: Pos| {
            let side = [4, 5, 2, 3].into_iter().find(|&side| self.is_solid(beyond(p, side ^ 1)) && !self.opens_at(beyond(p, side ^ 1)))?;
            self.kind(p).is_some_and(|k| k.open && !k.water).then_some((p, side))
        };
        let (p, side) = cells.filter_map(place).next()?;
        let look = self.face(middle(p));
        if !self.bring_to_hand(slot, PLACE_SLOT, || "a block to land on".into()) {
            return Some(look);
        }
        escapes.laid.set(tick);
        self.log("Putting a block on the wall to land on");
        self.click_beside(beyond(p, side ^ 1), side);
        self.world.borrow_mut().placed(p, tick);
        self.life.own.borrow_mut().insert(p);
        Some(look)
    }

    /// The softest place we can still get to. No push if that makes no difference.
    fn softest_landing(&self) -> Landing {
        const WAYS: u32 = 24;
        const PUSHES: [i64; 5] = [3, 8, 14, 24, 60];
        let (me, world, body, top) = (self.position.get(), self.world.borrow(), self.body.borrow(), self.survival.escapes.top.get());
        let ways = (0..WAYS).map(|i| (f64::from(i) * TAU / f64::from(WAYS)).sin_cos()).flat_map(|(z, x)| PUSHES.map(|n| (Some((x, z)), n)));
        let weigh = |(push, pushes)| {
            let (at, _) = body.landing_after(&*world, me, push, pushes, push.is_some(), f64::NEG_INFINITY);
            let at = vec3(at.x, at.y - EYE, at.z);
            let cell = |up: f64| world.kind(at.x.floor() as i32, (at.y + up).floor() as i32, at.z.floor() as i32);
            let harm = match cell(0.1) {
                Some(k) if k.water || k.climb || k.web => 0.0,
                Some(k) if k.lava => 40.0,
                _ => fall_harm(top - at.y, cell(-0.5)),
            };
            Landing { push, harm, at }
        };
        let straight = weigh((None, 0));
        if straight.harm <= SHORT_FALL - FREE_FALL {
            return straight;
        }
        ways.map(weigh).min_by(|a, b| a.harm.total_cmp(&b.harm)).filter(|best| best.harm + 1.0 < straight.harm).unwrap_or(straight)
    }

    // ---- Water of our own ----

    /// Pours water where we stand, and takes it back once it has done its work.
    async fn pour_and_fetch(self: Rc<Self>, ground: Pos) -> bool {
        if !self.pour_on(ground).await {
            return false;
        }
        until(20, || !self.survival.escapes.is_burning.get()).await;
        self.fetch_water(pos(ground.x, ground.y + 1, ground.z)).await
    }

    /// Takes water back into the bucket.
    async fn fetch_water(self: Rc<Self>, at: Pos) -> bool {
        for _ in 0..3 {
            if self.bag.has("bucket").is_none() || self.take_up(at, "water_bucket").await {
                break;
            }
        }
        true // nothing depends on it
    }

    // ---- Poison ----

    /// Milk against poison and withering.
    pub(super) fn cure(&self) -> Option<Step> {
        let is_ill = [effect::POISON, effect::WITHER].iter().any(|&e| self.has_effect(e));
        if !is_ill || self.survival.is_eating() {
            return None;
        }
        let slot = self.bag.has("milk_bucket")?;
        if self.bring_to_hand(slot, BUCKET_SLOT, || "milk ready to drink".into()) {
            self.log("Drinking milk");
            self.begin_drink(slot);
            return Some(Step { using: true, ..Default::default() });
        }
        None
    }
}

/// Whether there's water in a cell, or may well be. Lichen and the like can stand in water, and our map only has the plant
/// then. So beside water it doesn't count as a place to breathe.
pub(super) fn is_wet(p: Pos, kind: impl Fn(Pos) -> Option<&'static Kind>) -> bool {
    let is_water = |p: Pos| kind(p).is_some_and(|k| k.water);
    let is_plant = |n: &str| matches!(n, "glow_lichen" | "sculk_vein" | "hanging_roots") || n.contains("coral");
    let holds_water = |k: &Kind| is_plant(k.name) || k.name.ends_with("_sign") || k.name.ends_with("rail");
    is_water(p) || kind(p).is_some_and(|k| k.open && holds_water(k)) && (0..6).any(|side| is_water(beyond(p, side)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;
    use crate::game::kind::kind_of;

    #[test]
    fn long_falls_hurt_unless_the_ground_is_soft() {
        let onto = |name: &str, blocks: f64| fall_harm(blocks, Some(kind_of(data().block(name).unwrap().state)));
        assert_eq!((onto("stone", 3.0), onto("stone", 4.0), onto("stone", 23.0)), (0.0, 1.0, 20.0));
        assert_eq!(onto("slime", 60.0), 0.0);
        assert_eq!(onto("hay_block", 23.0), 4.0);
    }

    #[test]
    fn lichen_at_the_water_is_no_place_to_breathe() {
        let named = |name: &str| Some(kind_of(data().block(name).unwrap().state));
        // Water up to y 0, lichen at 1 and 3, and air between them.
        let cave = |p: Pos| named(if p.y <= 0 { "water" } else if p.y == 1 || p.y == 3 { "glow_lichen" } else { "air" });
        let wet: Vec<i32> = (0..=3).filter(|&y| is_wet(pos(5, y, 5), cave)).collect();
        assert_eq!(wet, [0, 1]);
    }

    #[test]
    fn finds_the_end_of_a_low_gap() {
        // Along z = 0 from 0 to 4, with room to stand only at the far end.
        let fits = |p: Pos| p.y == 0 && p.z == 0 && (0..=4).contains(&p.x);
        assert_eq!(way_through(pos(1, 0, 0), fits, |p| p.x == 4), Some(pos(2, 0, 0)));
        assert_eq!(way_through(pos(1, 0, 0), fits, |_| false), None, "shut in");
        assert_eq!(way_through(pos(0, 0, 0), |p| p.y == 0 && p.z == 0, |p| p.x == 40), None, "too far");
    }

    #[test]
    fn a_body_near_an_edge_rests_on_the_block_beside_its_middle() {
        let in_the_middle = under(vec3(2.5, 65.0, 7.5));
        assert!(in_the_middle.iter().all(|&p| p == pos(2, 64, 7)));
        let at_the_edge = under(vec3(2.8, 65.5, 7.5));
        assert_eq!(at_the_edge[0], pos(2, 65, 7), "a slab's top is within its block");
        assert!(at_the_edge.contains(&pos(3, 65, 7)));
    }

    #[test]
    fn lava_leaves_room_for_a_body_and_magma_does_not() {
        let is = |name: &str| kind_of(data().block(name).unwrap().state);
        assert!(is_harmful(is("lava")) && has_room(is("lava")) && has_room(is("fire")));
        assert!(!is_harmful(is("magma")) && !has_room(is("magma")) && !is_harmful(is("water")));
        let drags = (0..data().states.len() as u16).map(kind_of).find(|k| k.drags).expect("a bubble column over magma");
        assert!(is_harmful(drags) && has_room(drags));
    }
}
