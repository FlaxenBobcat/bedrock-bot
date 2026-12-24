//! Fishing with a rod.
//!
//! What the game server (1.26.71) says about it, measured with 11 casts into a pond:
//! - A cast shows up as a `fishing_hook` entity whose owner (metadata 5) is our unique id. It flies as `flight` has it.
//! - While a fish is on its way, the server sends entity event 12 for the hook in every tick. Event 14 now and then is a
//!   nibble that means nothing.
//! - Entity event 13 for the hook is the bite, sent as the hook starts to dip. Reeling in 4 to 15 ticks later brought up
//!   the catch every time (4 of 4), 21 to 41 ticks later never (4 of 4).
//! - The bite came 8 to 32 seconds after the cast, in clear weather.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::ops::RangeInclusive;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::spaced;
use super::entities::{Entity, detail};
use super::planner::{Act, PlanStep, Token};
use super::script::{Look, Step, turn, until, wait};
use super::travel::apart;
use super::walk::{flat, heading, middle};
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::game::world::World;
use crate::path::router::Goal;
use crate::proto::packets::{Event, meta};
use crate::proto::send::UseOn;
use crate::proto::{Pos, Vec3, pos, vec3};

/// The entity event on our hook that says a fish has bitten.
const BITE: u8 = 13;
/// The rod has its own place on the hotbar.
const ROD_SLOT: usize = 7;
/// A player sees the hook dip and pulls, after this many ticks.
const REACTION: RangeInclusive<u32> = 5..=8;
/// Ticks after the bite that it's still worth reeling in.
const WINDOW: i64 = 14;
/// Ticks for a cast to come down and settle.
const SETTLE: u32 = 30;
/// Ticks without a bite that count as a long time.
const PATIENCE: u32 = 900;
/// So many casts in a row without a bite, and we try somewhere else.
const DRY_CASTS: u32 = 2;
/// Without a catch for this many ticks we give up.
const HOPELESS: i64 = 6000;
/// Still water stops this far up its cell.
const SURFACE: f64 = 8.0 / 9.0;
/// This little above the water the hook already drags in it.
const TOUCHES: f64 = 0.1;
/// Steeper than this we don't cast: the hook dives, and what we measured ends here.
const STEEPEST: i32 = 40;
const STRING: Token = "string";

pub(super) const NO_ROD: &str = "I need a fishing rod, or 2 string for one, and I see no spider or cobweb. Give me string or a rod.";

/// What we know about our own line.
#[derive(Default)]
pub struct Line {
    /// The hook's runtime and unique ids.
    hook: Cell<Option<(u64, i64)>>,
    /// The tick of a bite that we haven't answered.
    bite: Cell<Option<i64>>,
}

/// What fishing has brought up.
#[derive(Default)]
pub struct Tally {
    /// How many catches were asked for. None: until told to stop.
    wanted: Option<u32>,
    /// Times the line came in with something on it.
    catches: Cell<u32>,
    caught: RefCell<Vec<(&'static str, u32)>>,
}

impl Tally {
    pub fn new(wanted: Option<u32>) -> Tally {
        Tally { wanted, ..Default::default() }
    }

    /// One catch, which may be more than one thing: ink comes ten at a time.
    fn add(&self, new: &[(&'static str, u32)]) {
        self.catches.set(self.catches.get() + 1);
        let mut caught = self.caught.borrow_mut();
        for &(name, n) in new {
            match caught.iter_mut().find(|c| c.0 == name) {
                Some(c) => c.1 += n,
                None => caught.push((name, n)),
            }
        }
    }

    pub fn catches(&self) -> u32 {
        self.catches.get()
    }

    pub fn is_enough(&self) -> bool {
        self.wanted.is_some_and(|w| self.catches() >= w)
    }

    pub fn words(&self) -> String {
        in_words(&self.caught.borrow())
    }
}

/// "6 cod, 3 salmon".
fn in_words(list: &[(&str, u32)]) -> String {
    list.iter().map(|(name, n)| format!("{n} {}", spaced(name))).collect::<Vec<_>>().join(", ")
}

/// What there's more of now than before.
fn gained(before: &FxHashMap<&'static str, u32>, now: &FxHashMap<&'static str, u32>) -> Vec<(&'static str, u32)> {
    let mut new: Vec<_> =
        now.iter().filter_map(|(&name, &n)| n.checked_sub(before.get(name).copied().unwrap_or(0)).filter(|&d| d > 0).map(|d| (name, d))).collect();
    new.sort_unstable();
    new
}

// ---- Where to cast from ----

/// Where to stand, and the water to cast at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    stand: Pos,
    water: Pos,
}

fn up(p: Pos, by: i32) -> Pos {
    pos(p.x, p.y + by, p.z)
}

fn is_air(world: &World, p: Pos) -> bool {
    world.at(p).is_some_and(|k| !k.bulk && !k.water && !k.lava)
}

fn is_surface(world: &World, p: Pos) -> bool {
    world.at(p).is_some_and(|k| k.name == "water") && is_air(world, up(p, 1)) && is_air(world, up(p, 2))
}

/// Still water with room around it and nothing built over it: somewhere for a fish and our hook.
fn is_open_water(world: &World, w: Pos) -> bool {
    (-1..=1).all(|x| (-1..=1).all(|z| is_surface(world, pos(w.x + x, w.y, w.z + z)))) && (3..=8).all(|d| is_air(world, up(w, d)))
}

/// Firm ground to stand on.
fn is_footing(world: &World, s: Pos) -> bool {
    world.at(up(s, -1)).is_some_and(|k| k.solid && !k.leaves && !k.danger) && is_air(world, s) && is_air(world, up(s, 1))
}

/// A cast from `height` above the water at this pitch: its path as (distance, height above the water) for each of the
/// server's steps, up to where it gets to the water, and how far off it comes to rest. Fitted to what the server sends.
fn flight(height: f64, pitch: f64) -> (Vec<(f64, f64)>, f64) {
    let (sin, cos) = pitch.to_radians().sin_cos();
    let mut at = (0.15, height - 0.38);
    let mut step = (2.392 * cos, -2.392 * sin - 0.0736);
    let mut path = vec![at];
    while path.len() < 40 {
        let next = (at.0 + step.0, at.1 + step.1);
        if next.1 <= TOUCHES {
            let share = if next.1 < 0.0 { at.1 / (at.1 - next.1) } else { 1.0 };
            path.push((at.0 + step.0 * share, next.1.max(0.0)));
            // In the water it slows down fast, and drifts on for so much of its last step. Only grazing the surface,
            // it loses less.
            let drift = if next.1 < -0.2 { 1.62 } else { 2.17 };
            return (path, next.0 + drift * step.0);
        }
        at = next;
        path.push(at);
        step = (0.911 * step.0, 0.911 * step.1 - 0.1656);
    }
    (path, at.0)
}

/// Points along a straight line, a quarter of a block apart or less.
fn along(a: (f64, f64), b: (f64, f64)) -> impl Iterator<Item = (f64, f64)> {
    let n = ((b.0 - a.0).hypot(b.1 - a.1) * 4.0).ceil().max(1.0);
    (0..=n as u32).map(move |i| (a.0 + (b.0 - a.0) * f64::from(i) / n, a.1 + (b.1 - a.1) * f64::from(i) / n))
}

/// How to look to put the hook on this water from eyes here. None: it's out of range, or something is in the way.
fn aim(world: &World, eye: Vec3, water: Pos) -> Option<Look> {
    let (dx, dz) = (f64::from(water.x) + 0.5 - eye.x, f64::from(water.z) + 0.5 - eye.z);
    let far = dx.hypot(dz);
    let surface = f64::from(water.y) + SURFACE;
    let height = eye.y - surface;
    if !(4.0..=11.0).contains(&far) || height < 1.0 {
        return None;
    }
    let off = |pitch: f64| (flight(height, pitch).1 - far).abs();
    let mut pitches: Vec<(f64, f64)> = (-5..=STEEPEST).map(f64::from).map(|p| (off(p), p)).filter(|p| p.0 < 2.0).collect();
    pitches.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // So far along the line of the cast, so far to the side of it, and so high above the water.
    let cell = |d: f64, side: f64, h: f64| {
        let (x, z) = (eye.x + (dx * d - dz * side) / far, eye.z + (dz * d + dx * side) / far);
        pos(x.floor() as i32, (surface + h).floor() as i32, z.floor() as i32)
    };
    let is_water = |p: Pos| world.at(p).is_some_and(|k| k.water);
    let is_free = |p: Pos| is_air(world, p) || p.y == water.y && is_water(p);
    // The hook has some width: what's just beside its path stops it too.
    let gets_there = |pitch: f64| {
        let (path, end) = flight(height, pitch);
        let is_clear = path.windows(2).flat_map(|w| along(w[0], w[1])).all(|(d, h)| [-0.2, 0.2].into_iter().all(|side| is_free(cell(d, side, h))));
        let stays_wet = |entry: f64| along((entry, -0.01), (end + 0.5, -0.01)).all(|(d, h)| is_water(cell(d, 0.0, h)));
        // A little off is fine, as long as the hook still has room there.
        let is_there = (end - far).abs() < 0.75 || is_open_water(world, cell(end, 0.0, -0.01));
        is_there && is_clear && path.last().is_some_and(|p| stays_wet(p.0))
    };
    // The best angle may just graze the bank where the next one doesn't.
    pitches.into_iter().map(|p| p.1).find(|&p| gets_there(p)).map(|pitch| Look { yaw: heading(dx, dz), pitch })
}

fn eye_at(s: Pos) -> Vec3 {
    vec3(f64::from(s.x) + 0.5, f64::from(s.y) + EYE, f64::from(s.z) + 0.5)
}

/// Looks for places to cast at these waters from, and keeps the one that takes the least to get to.
fn best_spot(world: &World, waters: &[Pos], walk: impl Fn(Pos) -> f64, allowed: impl Fn(Pos) -> bool, best: &mut Option<(f64, Spot)>) {
    for &water in waters {
        for far in [7.0, 6.0, 8.0, 5.0] {
            for i in 0..16 {
                let (sin, cos) = (f64::from(i) * TAU / 16.0).sin_cos();
                let (x, z) = (f64::from(water.x) + 0.5 + cos * far, f64::from(water.z) + 0.5 + sin * far);
                for stand in (1..=3).map(|d| pos(x.floor() as i32, water.y + d, z.floor() as i32)) {
                    let cost = walk(stand);
                    if best.is_none_or(|b| cost < b.0) && is_footing(world, stand) && allowed(stand) && aim(world, eye_at(stand), water).is_some() {
                        *best = Some((cost, Spot { stand, water }));
                    }
                }
            }
        }
    }
}

/// How a cast ended.
enum Cast {
    Caught,
    /// Nothing bit for a long time.
    Dry,
    /// It didn't come down in the water, or we can't cast from there.
    Bad,
    /// Something got in the way, such as a fight.
    Cut,
}

impl Bot {
    /// Keeps an eye on our hook.
    pub(super) fn watch_line(&self, event: &Event) {
        let hook = self.line.hook.get();
        match event {
            Event::AddEntity { unique_id, id, kind, metadata, .. }
                if kind.ends_with("fishing_hook") && detail(metadata, meta::OWNER) == Some(self.unique.get()) =>
            {
                self.line.hook.set(Some((*id, *unique_id)));
                self.line.bite.set(None);
            }
            Event::EntityEvent { id, event: BITE, .. } if hook.is_some_and(|h| h.0 == *id) => self.line.bite.set(Some(self.tick.get())),
            Event::RemoveEntity { unique_id } if hook.is_some_and(|h| h.1 == *unique_id) => self.line.hook.set(None),
            _ => {}
        }
    }

    /// Whether we have a rod, or the string for one, or can see where to get it.
    pub fn can_rig(&self) -> bool {
        self.count("fishing_rod") > 0 || self.count("string") >= 2 || self.sight().has_string()
    }

    /// The string lying about close by.
    fn loose_string(&self) -> Vec<u64> {
        let me = self.position.get();
        let entities = self.entities.borrow();
        let is_string = |e: &Entity| e.item.as_ref().is_some_and(|i| self.bag.name_of(i) == STRING);
        entities.iter().filter(|(_, e)| is_string(e) && flat(me, e.pos) < 32.0).map(|(&id, _)| id).collect()
    }

    /// Gets the string for a rod from the spiders and cobwebs close by. It doesn't go looking for others.
    async fn get_string(self: &Rc<Self>) -> Outcome {
        for tries in 0.. {
            // A spider killed in a fight leaves its string lying where it died.
            self.collect(&|n| n == STRING, 32.0).await;
            let short = 2 - self.count(STRING);
            if short <= 0 {
                return Ok(());
            }
            if tries >= 6 {
                break;
            }
            let loose = self.loose_string();
            if !loose.is_empty() {
                // It may still be coming up through water.
                wait(100).await;
                for id in loose {
                    self.work.lost.borrow_mut().remove(&id);
                }
                continue;
            }
            if !self.sight().has_string() {
                break;
            }
            if self.sight().blocks.contains_key("web") {
                self.make_sword().await;
            }
            let job = |act| PlanStep { token: STRING, count: short, act };
            let spiders = job(Act::Hunt { mobs: vec!["spider", "cave_spider"] });
            self.fetch(vec![spiders, job(Act::Gather { pick: 0, blocks: vec!["web"] })]).await?;
        }
        GiveUp::because(NO_ROD)
    }

    /// The `fish` order: so many catches, or until told to stop.
    pub async fn go_fishing(self: &Rc<Self>, tally: Rc<Tally>) -> Outcome {
        let result = self.fish(&tally, &|| tally.is_enough()).await;
        if tally.catches() > 0 {
            self.say(format!("I caught {}.", tally.words()));
        }
        result.map_err(|why| match why {
            GiveUp::Full => GiveUp::Because("my bag is full. Empty it with deposit or give, then say fish again.".into()),
            other => other,
        })
    }

    /// Fishes until that's enough, making a rod when there's none, and moving on when nothing bites.
    pub(super) async fn fish(self: &Rc<Self>, tally: &Tally, is_enough: &dyn Fn() -> bool) -> Outcome {
        let mut spot: Option<Spot> = None;
        let mut tried: Vec<Pos> = Vec::new();
        let mut dry = 0;
        let mut caught_at = self.tick.get();
        while !is_enough() {
            if self.bag.free_slot().is_none() {
                return Err(GiveUp::Full);
            }
            if self.tick.get() - caught_at > HOPELESS {
                return GiveUp::because("nothing is biting here. Take me to other water and try again.");
            }
            // Sleep, a sword before dark, something to eat.
            if self.look_after(&[PlanStep { token: "cod", count: 1, act: Act::Fish }]).await? {
                continue;
            }
            self.ready_rod().await?;
            let Some(at) = spot else {
                self.now("Looking for a place to fish");
                spot = self.find_spot(&tried).await;
                if spot.is_none() && !tried.is_empty() {
                    // It's a small pond. What didn't work a while ago may work now.
                    tried.clear();
                    wait(100).await;
                } else if spot.is_none() {
                    return GiveUp::because("I found no open water with firm ground to cast from. Take me to a lake or the sea.");
                }
                continue;
            };
            if !self.stand_at(at.stand).await {
                dry = DRY_CASTS;
            } else {
                match self.cast(at.water, tally).await {
                    Cast::Caught => {
                        caught_at = self.tick.get();
                        dry = 0;
                    }
                    Cast::Dry | Cast::Bad => dry += 1,
                    Cast::Cut => wait(10).await,
                }
            }
            if dry >= DRY_CASTS {
                self.log("Trying another spot");
                tried.push(at.water);
                (spot, dry) = (None, 0);
            }
        }
        Ok(())
    }

    async fn ready_rod(self: &Rc<Self>) -> Outcome {
        if self.bag.has("fishing_rod").is_some() {
            return Ok(());
        }
        self.now("Making a fishing rod");
        Box::pin(self.get_string()).await?;
        Box::pin(self.obtain("fishing_rod", 1)).await
    }

    /// Looks over the water around us, a few patches in each tick.
    async fn find_spot(&self, tried: &[Pos]) -> Option<Spot> {
        let me = self.position.get();
        let waters: Vec<Pos> = {
            let world = self.world.borrow();
            let is_new = |p: Pos| tried.iter().all(|&t| apart(t, p) >= 8.0) && is_open_water(&world, p);
            world.find_where(|k| k.name == "water", is_new, me, 48).into_iter().filter(|w| w.1 <= 64.0).map(|w| w.0).collect()
        };
        let mut best = None;
        for some in waters.chunks(6) {
            {
                let world = self.world.borrow();
                let walk = |s: Pos| flat(me, middle(s)) + 4.0 * (me.y - EYE - f64::from(s.y)).abs();
                // Not by somebody's house.
                let allowed = |s: Pos| !self.is_forbidden(s.x.into(), s.z.into()) && !self.is_built_around(s, 5, -2..=3);
                best_spot(&world, some, walk, allowed, &mut best);
            }
            turn(Step::default()).await;
        }
        best.map(|b| b.1)
    }

    async fn stand_at(self: &Rc<Self>, stand: Pos) -> bool {
        if self.feet() != stand {
            self.now("Going to the water");
            if !self.stand_firm(Goal::around(stand, move |p| p == stand), false).await {
                return false;
            }
        }
        // The cast was worked out from the middle of the block. Picking up a catch may have led us to its edge.
        for _ in 0..20 {
            if flat(self.position.get(), middle(stand)) < 0.1 {
                break;
            }
            turn(self.walk_to(stand, stand, None)).await;
        }
        self.feet() == stand
    }

    fn is_hook_in_water(&self) -> bool {
        let Some((id, _)) = self.line.hook.get() else { return false };
        let Some(at) = self.entities.borrow().get(&id).map(|e| e.pos) else { return false };
        // It floats with its top above the surface.
        let cell = pos(at.x.floor() as i32, (at.y - 0.2).floor() as i32, at.z.floor() as i32);
        self.kind(cell).is_some_and(|k| k.water)
    }

    async fn reel_back(&self) {
        self.use_held(UseOn::Air);
        wait(10).await;
    }

    /// One cast: out, wait for the bite, reel in.
    async fn cast(self: &Rc<Self>, water: Pos, tally: &Tally) -> Cast {
        let Some(slot) = self.bag.has("fishing_rod") else { return Cast::Cut };
        if !self.hold(slot, ROD_SLOT).await {
            return Cast::Cut;
        }
        let Some(look) = aim(&self.world.borrow(), self.position.get(), water) else {
            let p = self.position.get();
            self.log(format!("Can't cast at {}, {}, {} from {:.2}, {:.2}, {:.2}", water.x, water.y, water.z, p.x, p.y, p.z));
            return Cast::Bad;
        };
        // The server casts the way we looked last.
        for _ in 0..4 {
            turn(Step::look(look)).await;
        }
        if self.line.hook.get().is_some() {
            self.reel_back().await;
        }
        self.now(if tally.catches() == 0 { "Fishing".into() } else { format!("Fishing ({} caught)", tally.catches()) });
        self.use_held(UseOn::Air);
        if !until(20, || self.line.hook.get().is_some()).await {
            self.log("The line didn't go out");
            return Cast::Bad;
        }
        for _ in 0..SETTLE {
            turn(Step::look(look)).await;
        }
        if !self.is_hook_in_water() {
            self.log("The hook did not come down in the water");
            self.reel_back().await;
            return Cast::Bad;
        }
        let mut waited = 0;
        let _patient = self.work.watch.patiently();
        loop {
            // Another thing in the hand takes the line in.
            if self.line.hook.get().is_none() || self.bag.held_name() != "fishing_rod" {
                return Cast::Cut;
            }
            if let Some(bitten) = self.line.bite.take() {
                wait(rand::random_range(REACTION)).await;
                // Too late after a fight: there'll be another.
                if self.tick.get() - bitten <= WINDOW && self.line.hook.get().is_some() {
                    return self.reel_in(tally).await;
                }
                continue;
            }
            waited += 1;
            if waited > PATIENCE {
                self.reel_back().await;
                return Cast::Dry;
            }
            turn(Step::look(look)).await;
        }
    }

    /// What's in the bag, but for rods, which wear out and break.
    fn holdings(&self) -> FxHashMap<&'static str, u32> {
        let mut all = FxHashMap::default();
        for (name, item) in self.bag.slot_names().into_iter().zip(self.bag.items().iter()) {
            if !name.is_empty() && name != "fishing_rod" {
                *all.entry(name).or_default() += u32::from(item.count);
            }
        }
        all
    }

    /// Pulls the catch out and waits for it to get to us.
    async fn reel_in(self: &Rc<Self>, tally: &Tally) -> Cast {
        let before = self.holdings();
        self.use_held(UseOn::Air);
        if !until(40, || !gained(&before, &self.holdings()).is_empty()).await {
            self.collect(&|_| true, 6.0).await;
        }
        let new = gained(&before, &self.holdings());
        if new.is_empty() {
            self.log("Reeled in, but nothing got to me");
            return Cast::Cut;
        }
        tally.add(&new);
        self.log(format!("Caught {}", in_words(&new)));
        wait(rand::random_range(10..=20)).await;
        Cast::Caught
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat ground at height 63 with a pond in it, water up to the same height.
    fn pond() -> World {
        let mut world = World::new(0, false);
        for x in -2..3 {
            for z in -2..3 {
                world.add_empty(x, z);
            }
        }
        for x in -20_i32..=20 {
            for z in -20_i32..=20 {
                let name = if (0..=12).contains(&x) && z.abs() <= 6 { "water" } else { "grass_block" };
                world.set_named(pos(x, 63, z), name);
                world.set_named(pos(x, 62, z), name);
                world.set_named(pos(x, 61, z), "stone");
            }
        }
        world
    }

    #[test]
    fn a_cast_comes_down_where_the_server_put_it() {
        // Measured from eyes this high above the water: how far off the hook came to rest at each pitch.
        let low = 151.62 - (149.0 + SURFACE);
        let measured = [(low, [12.84, 9.79, 7.78, 6.69, 4.97]), (low + 1.0, [14.10, 11.28, 9.35, 7.18, 6.37])];
        for (height, fars) in measured {
            for (pitch, far) in [0.0, 10.0, 20.0, 30.0, 40.0].into_iter().zip(fars) {
                let rest = flight(height, pitch).1;
                assert!((rest - far).abs() < 0.05, "from {height} at {pitch}: {rest}, not {far}");
            }
        }
    }

    #[test]
    fn open_water_is_wide_and_under_the_sky() {
        let mut world = pond();
        assert!(is_open_water(&world, pos(5, 63, 0)));
        assert!(!is_open_water(&world, pos(0, 63, 0)), "at the edge");
        assert!(!is_open_water(&world, pos(5, 62, 0)), "below the surface");
        world.set_named(pos(5, 68, 0), "stone");
        assert!(!is_open_water(&world, pos(5, 63, 0)), "roofed over");
    }

    #[test]
    fn aims_only_where_the_way_is_clear() {
        let mut world = pond();
        let eye = eye_at(pos(-2, 64, 0));
        let look = aim(&world, eye, pos(4, 63, 0)).expect("clear over the grass");
        assert!((look.yaw - heading(1.0, 0.0)).abs() < 1.0 && look.pitch > 10.0 && look.pitch < 40.0, "{look:?}");
        assert_eq!(aim(&world, eye, pos(0, 63, 0)), None, "too close");
        assert_eq!(aim(&world, eye, pos(11, 63, 0)), None, "too far");
        for y in 64..=67 {
            world.set_named(pos(0, y, 0), "stone");
        }
        assert_eq!(aim(&world, eye, pos(4, 63, 0)), None, "a wall in the way");
    }

    #[test]
    fn a_small_step_does_not_spoil_the_aim() {
        let world = pond();
        // From three blocks back, a step of a twentieth of a block at a time.
        let from = |x: f64| aim(&world, vec3(x, 64.0 + EYE, 0.5), pos(4, 63, 0));
        let missed: Vec<f64> = (0..20).map(|i| -4.0 + f64::from(i) * 0.05).filter(|&x| from(x).is_none()).collect();
        assert!(missed.is_empty(), "no way to cast from {missed:?}");
    }

    #[test]
    fn stands_on_the_nearest_firm_ground() {
        let world = pond();
        let waters = [pos(5, 63, 0)];
        let from = vec3(-6.5, 65.62, 0.5);
        let walk = |s: Pos| flat(from, middle(s));
        let mut best = None;
        best_spot(&world, &waters, walk, |_| true, &mut best);
        let spot = best.expect("a place to stand").1;
        assert!(spot.stand.x < 0 && spot.stand.y == 64 && is_footing(&world, spot.stand), "{spot:?}");
        let mut none = None;
        best_spot(&world, &waters, walk, |_| false, &mut none);
        assert_eq!(none, None, "nowhere that's allowed");
    }

    #[test]
    fn counts_what_came_up() {
        let bag = |list: &[(&'static str, u32)]| list.iter().copied().collect::<FxHashMap<_, _>>();
        assert_eq!(gained(&bag(&[("cod", 2), ("dirt", 4)]), &bag(&[("cod", 3), ("bowl", 1)])), [("bowl", 1), ("cod", 1)]);
        let tally = Tally::new(Some(3));
        tally.add(&[("cod", 1)]);
        tally.add(&[("ink_sac", 10)]);
        assert!(!tally.is_enough(), "two catches, however many things");
        tally.add(&[("cod", 1)]);
        assert_eq!((tally.is_enough(), tally.words().as_str()), (true, "2 cod, 10 ink sac"));
        assert!(!Tally::new(None).is_enough(), "until told to stop");
    }
}
