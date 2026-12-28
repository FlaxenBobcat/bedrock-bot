//! Plans the quickest way to get somewhere. Every move is costed in game ticks, so walking round, digging through,
//! bridging over and climbing up are weighed against each other by how long they really take. Used for all travel: the
//! follower of these routes is `mover`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};

use super::stairs::Stairs;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::{Axis, Half, Kind};
use crate::game::world::World;
use super::ladders::Ladder;
use crate::proto::{Pos, pos};

/// Ticks to cross one block at a run.
pub const STEP: f64 = 3.6;
/// And in water.
const SWIM: f64 = 9.0;
/// Digging takes so many times longer under water, and as many again with nothing to stand on.
const SLOWED: f64 = 5.0;
/// And up a ladder.
const CLIMB: f64 = 8.5;
/// Ticks to put up a ladder.
const RUNG: f64 = 5.0;
/// Ticks to go up or down a block in scaffolding, and to put one up.
const IN_FRAME: f64 = 6.7;
const FRAME: f64 = 1.0;
/// Ticks we'd rather walk to a ladder that's there already, for each block that a new one is high: 25 blocks for one 10 high.
/// It has to stay cheaper than a pillar at every step, or the search only ever keeps the pillar.
const NEW_LADDER: f64 = 9.0;
/// The same for scaffolding. For a block or two we put up our own, rather than dirt.
const NEW_TOWER: f64 = 4.0;
/// A wall lower than this isn't worth a ladder.
const LOW: i32 = 4;
/// To open a door and shut it behind us.
const DOOR: f64 = 12.0;
/// The widest gap to jump.
const MAX_GAP: i32 = 4;
const SIDES: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const CORNERS: [(i32, i32); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
const DIAGONAL: f64 = 1.414;
const NEVER: f64 = f64::INFINITY;
/// Ticks we'd rather walk than come down on a field, and than dig beside the land that we were told to dig out.
const TRAMPLES: f64 = 60.0;
const OFF_THE_LAND: f64 = 200.0;
/// And than leave scaffolding before we're at the bottom of it, where we can take it back.
const JUMPS_OUT: f64 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Start,
    Walk,
    Up,
    Drop,
    Swim,
    Climb,
    Mount,
    Down,
    Gap,
    Door,
    Bridge,
    Pillar,
    /// Up a wall, on a ladder that we put there.
    Rung,
    /// Up through scaffolding that we put there.
    Tower,
}

/// A block to put down: against the `side` of block `on`, so that it's at `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub on: Pos,
    pub at: Pos,
    pub side: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub sprint: bool,
    /// So wide that it needs a run-up.
    pub far: bool,
}

/// Cells that have to be empty for a move.
#[derive(Clone, Copy, Debug, Default)]
pub struct Need {
    count: u8,
    cells: [Pos; 5],
}

impl Need {
    pub const NONE: Need = Need { count: 0, cells: [Pos { x: 0, y: 0, z: 0 }; 5] };

    pub fn of(cells: &[Pos]) -> Need {
        let mut need = Need::NONE;
        for &c in cells {
            need.add(c);
        }
        need
    }

    fn add(&mut self, cell: Pos) {
        self.cells[usize::from(self.count)] = cell;
        self.count += 1;
    }

    pub fn iter(&self) -> impl Iterator<Item = Pos> + '_ {
        self.cells[..usize::from(self.count)].iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// What a move is besides getting from one block to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct More {
    pub place: Option<Place>,
    pub gap: Option<Gap>,
    /// For a door, whether it has to be open.
    pub want_open: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct RouteStep {
    /// The block our feet are in afterwards.
    pub at: Pos,
    pub kind: Move,
    pub cost: f64,
    pub need: Need,
    /// How many of those cells have something in them to dig.
    pub dig: usize,
    pub more: More,
}

#[derive(Clone, Debug, Default)]
pub struct Route {
    pub steps: Vec<RouteStep>,
    /// It only goes part of the way.
    pub partial: bool,
    /// Ticks left from its end, at a guess.
    pub left: f64,
}

/// Where to go: a test for being there, and a guess of the ticks left.
#[derive(Clone)]
pub struct Goal {
    pub reached: Rc<dyn Fn(Pos) -> bool>,
    pub guess: Rc<dyn Fn(Pos) -> f64>,
}

#[derive(Clone)]
pub struct Options {
    pub dig: bool,
    /// Down into the water, not just across it.
    pub dive: bool,
    /// Touch nothing near a building.
    pub careful: bool,
    /// Dig beside water too, and go down into it, for whoever is shut in with it.
    pub flood: bool,
    pub dig_penalty: f64,
    /// How many blocks we can put down.
    pub blocks: u16,
    pub place_penalty: f64,
    /// How many ladders we can put up.
    pub ladders: u16,
    /// How many blocks of scaffolding we can put up.
    pub frames: u16,
    /// Those that are up already, scaffolding too. Close to one we don't begin another, but go up that one, and make it longer if need be.
    pub climbs: Rc<[Ladder]>,
    /// Stairs that everybody uses: their steps are never dug, and nothing is put down on them.
    pub stairs: Rc<[Stairs]>,
    pub max_drop: i32,
    pub longest: Duration,
    /// Stop after this many ticks' worth of progress.
    pub section: f64,
    /// Blocks that are dearer to go to than they look.
    pub bad: FxHashMap<Pos, f64>,
    /// The ends of earlier routes that led nowhere.
    pub avoid: Vec<Pos>,
    /// Buildings: nothing in them is ever dug.
    pub keep: Rc<[Cuboid]>,
    /// Apart from this.
    pub opens: Option<Opens>,
    /// And of what's to stay, this, whatever it's made of, for whoever has been walled in.
    pub breaks: Option<Opens>,
    /// Blocks in a building that others put down to stand on, which may go as well.
    pub loose: Rc<FxHashSet<Pos>>,
    /// The land we're digging out: beside it we dig only if there's no other way.
    pub land: Option<Cuboid>,
    /// What players stand on: digging it away would drop them.
    pub underfoot: FxHashSet<Pos>,
    /// Keep a block away from lava, fire and long drops where there's room, and off edges over them.
    pub wary: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            dig: false,
            dive: false,
            careful: false,
            flood: false,
            dig_penalty: 2.0,
            blocks: 0,
            place_penalty: 8.0,
            ladders: 0,
            frames: 0,
            climbs: Rc::default(),
            stairs: Rc::default(),
            max_drop: 3,
            longest: Duration::from_millis(1500),
            section: NEVER,
            bad: FxHashMap::default(),
            avoid: Vec::new(),
            keep: Rc::default(),
            opens: None,
            breaks: None,
            loose: Rc::default(),
            land: None,
            underfoot: FxHashSet::default(),
            wary: false,
        }
    }
}

/// How long the bot needs to dig a block with its best tool, in ticks.
pub type DigTicks = Rc<dyn Fn(&'static Kind) -> f64>;

/// What we may dig of a building we're at work on, by the cell and the block in it, and the ticks we'd rather walk than do
/// it. None: that's to stay.
pub type Opens = Rc<dyn Fn(Pos, u16) -> Option<f64>>;

/// Blocks we've put down ourselves, which we may always take away.
pub type Own = FxHashSet<Pos>;

// ---- What a body can do ----

impl World {
    /// Room for a body to pass.
    pub fn passable(&self, x: i32, y: i32, z: i32) -> bool {
        self.kind(x, y, z).is_some_and(|k| k.open || k.climb)
    }

    pub fn passable_at(&self, p: Pos) -> bool {
        self.passable(p.x, p.y, p.z)
    }

    /// Whether the ground under a feet block holds us up.
    pub fn floor(&self, x: i32, y: i32, z: i32) -> bool {
        self.kind(x, y, z).is_some_and(|k| k.low > 0.0 || k.climb || self.kind(x, y - 1, z).is_some_and(|b| b.solid || b.frame))
    }

    /// Whether the bot can be in a feet block without doing anything to it first.
    pub fn stand(&self, x: i32, y: i32, z: i32) -> bool {
        self.kind(x, y, z).is_some_and(|k| {
            (k.open || k.climb || k.low > 0.0) && self.passable(x, y + 1, z) && (k.low <= 0.2 || self.passable(x, y + 2, z)) && self.floor(x, y, z)
        })
    }

    /// Whether the water in a cell reaches up to air.
    fn is_open_above(&self, p: Pos) -> bool {
        let top = (p.y..).find(|&y| !self.kind(p.x, y, p.z).is_some_and(|k| k.water)).unwrap_or(p.y);
        self.passable(p.x, top, p.z)
    }

    pub fn float(&self, x: i32, y: i32, z: i32) -> bool {
        self.kind(x, y, z).is_some_and(|k| k.water) && self.passable(x, y + 1, z)
    }

    fn low(&self, x: i32, y: i32, z: i32) -> f64 {
        self.kind(x, y, z).map_or(0.0, |k| k.low)
    }

    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.kind(x, y, z).is_some_and(|k| k.solid)
    }

    /// How to go through a door or gate this way: whether it has to be open. A door fitted sideways is in the way
    /// when it's open. None: we can't.
    fn doorway(&self, x: i32, y: i32, z: i32, along_x: bool) -> Option<bool> {
        let k = self.kind(x, y, z)?;
        if k.door.is_none() || k.upper || !self.solid(x, y - 1, z) {
            return None;
        }
        let open = (k.axis == Axis::X) == along_x;
        if !k.opens && open != k.is_open {
            return None;
        }
        if k.door == Some(Half::Door) {
            return self.kind(x, y + 1, z).is_some_and(|k| k.door == Some(Half::Door)).then_some(open);
        }
        (open && self.passable(x, y + 1, z)).then_some(open)
    }
}

/// Ticks we'd rather walk than go right beside lava or fire, or along an edge that it's under.
const SCORCHING: f64 = 40.0;
const OVER_LAVA: f64 = 15.0;
/// Whether a drop won't hurt more than was meant: a deep one needs water to land in.
pub fn lands_well(w: &World, from: Pos, to: Pos, max_drop: i32) -> bool {
    from.y - to.y <= max_drop || w.at(to).is_some_and(|k| k.swims())
}

/// How far down lava under an edge counts.
const DEEP: i32 = 24;

/// What it's worth to stay out of a feet block, for the lava and fire around it.
fn heat(w: &World, p: Pos) -> f64 {
    let is_hot = |x: i32, y: i32, z: i32| w.kind(x, y, z).is_some_and(|k| k.danger);
    let around = || SIDES.into_iter().chain(CORNERS).map(|(dx, dz)| (p.x + dx, p.z + dz));
    // Lava that runs or drips comes from above.
    if around().any(|(x, z)| (-1..=2).any(|y| is_hot(x, p.y + y, z))) || is_hot(p.x, p.y + 2, p.z) {
        return SCORCHING;
    }
    let falls_in = |(x, z): (i32, i32)| {
        let below = (0..=DEEP).map(|d| p.y - d).find(|&y| !w.passable(x, y, z));
        below.is_some_and(|y| is_hot(x, y, z))
    };
    if around().any(falls_in) { OVER_LAVA } else { 0.0 }
}

/// The same for putting something up over it, where a knock from somebody else is the end.
const BUILT_OVER_LAVA: f64 = 200.0;

fn is_over_lava(w: &World, p: Pos) -> bool {
    let below = (2..=DEEP).map(|d| p.y - d).find(|&y| !w.passable(p.x, y, p.z));
    below.is_some_and(|y| w.kind(p.x, y, p.z).is_some_and(|k| k.danger))
}

/// A fall from this high costs half our health, and what we'd rather walk than go along the edge of one.
const HIGH: i32 = 12;
const ON_THE_EDGE: f64 = 5.0;
/// The same for a jump, by how far down it is under it. About one jump in twenty falls short, and then we have to climb
/// back up, or worse: a death costs minutes. So where there are blocks for it we'd rather lay a bridge.
const JUMP_TOLLS: [(i32, f64); 3] = [(3, 0.0), (7, 30.0), (HIGH, 80.0)];
const DEADLY_JUMP: f64 = 300.0;

/// Whether whoever goes over the edge into this column, from these feet, falls a long way.
fn is_drop(w: &World, x: i32, y: i32, z: i32) -> bool {
    let below = (0..=HIGH).map(|d| w.kind(x, y - d, z)).find(|k| k.is_none_or(|k| !k.open || k.low > 0.0));
    below.is_none()
}

/// What it's worth to stay away from an edge, for the height of it.
fn height(w: &World, p: Pos) -> f64 {
    if SIDES.iter().any(|&(dx, dz)| is_drop(w, p.x + dx, p.y, p.z + dz)) { ON_THE_EDGE } else { 0.0 }
}

/// Whether a wary route keeps out of a feet block.
pub fn is_risky(w: &World, p: Pos) -> bool {
    heat(w, p) + height(w, p) > 0.0
}

/// What it's worth not to make a jump, for the fall under it.
fn jump_toll(w: &World, from: Pos, to: Pos) -> f64 {
    let n = (to.x - from.x).abs().max((to.z - from.z).abs());
    let fall = |i: i32| {
        let (x, z) = (from.x + (to.x - from.x) * i / n, from.z + (to.z - from.z) * i / n);
        (0..=HIGH).find(|d| w.kind(x, from.y - 1 - d, z).is_none_or(|k| !k.open || k.low > 0.0)).unwrap_or(HIGH + 1)
    };
    let deepest = (1..n).map(fall).max().unwrap_or(0);
    JUMP_TOLLS.into_iter().find(|&(most, _)| deepest <= most).map_or(DEADLY_JUMP, |(_, toll)| toll)
}

/// Whether there's lava or fire under a jump. Falling short of the other side would be the end.
fn jumps_over_fire(w: &World, from: Pos, to: Pos) -> bool {
    let n = (to.x - from.x).abs().max((to.z - from.z).abs());
    (1..n).any(|i| {
        let (x, z) = (from.x + (to.x - from.x) * i / n, from.z + (to.z - from.z) * i / n);
        (0..=DEEP).map(|d| from.y - d).find(|&y| !w.passable(x, y, z)).is_none_or(|y| w.kind(x, y, z).is_none_or(|k| k.danger))
    })
}

/// What digging would cost, for one search.
struct Digging<'a> {
    world: &'a World,
    own: &'a Own,
    options: &'a Options,
    ticks: &'a dyn Fn(&'static Kind) -> f64,
    times: &'a RefCell<FxHashMap<u16, f64>>,
    /// How many times longer it takes from where we are: under water, afloat, and on a ladder.
    slower: Cell<f64>,
}

impl Digging<'_> {
    /// Ticks to empty a cell: 0 if it's open, `NEVER` if it must be left alone.
    fn clear(&self, x: i32, y: i32, z: i32) -> f64 {
        let w = self.world;
        let Some(k) = w.kind(x, y, z) else { return NEVER };
        if k.open || k.climb {
            return 0.0;
        }
        let o = self.options;
        // In a building only what we put up ourselves to stand on may go.
        let p = pos(x, y, z);
        let in_building = !self.own.contains(&p) && !o.loose.contains(&p) && o.keep.iter().any(|b| b.contains(p));
        let allows = |by: &Option<Opens>| by.as_ref().and_then(|by| by(p, k.state));
        let opened = if in_building { allows(&o.opens) } else { Some(0.0) };
        let broken = if in_building && (opened.is_none() || !k.natural) { allows(&o.breaks) } else { None };
        let opened = opened.or(broken);
        let kept = o.underfoot.contains(&p) || opened.is_none() || o.stairs.iter().any(|s| s.is_part(p));
        // Nobody can stand in powder snow, but it's quickly dug.
        let is_snow = k.danger && k.name == "powder_snow";
        if !o.dig || !k.natural && !is_snow && broken.is_none() || k.water || k.danger && !is_snow || k.web || kept {
            return NEVER;
        }
        if o.careful && k.maybe_built && !self.own.contains(&pos(x, y, z)) {
            return NEVER;
        }
        // At a building the ladders are everybody's way up, so what they hang on stays.
        let hangs_on_it = |side: u8, (dx, dz): (i32, i32)| {
            w.kind(x + dx, y, z + dz).is_some_and(|n| n.name == "ladder" && data().property(n.state, "facing_direction").and_then(|v| v.as_u64()) == Some(side.into()))
        };
        if o.opens.is_some() && [(2, (0, -1)), (3, (0, 1)), (4, (-1, 0)), (5, (1, 0))].into_iter().any(|(side, by)| hangs_on_it(side, by)) {
            return NEVER;
        }
        // Never open the side of a lake or a lava pool, nor touch a building.
        for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)] {
            match w.kind(x + dx, y + dy, z + dz) {
                // A torch on its own is how a mine is lit, not a building.
                Some(n) if !(dy >= 0 && n.water && !o.flood || n.lava || o.careful && n.built && n.name != "torch") => {}
                _ => return NEVER,
            }
        }
        let mut t = *self.times.borrow_mut().entry(k.state).or_insert_with(|| (self.ticks)(k)) * self.slower.get() + 4.0 + o.dig_penalty + broken.or(opened).unwrap_or(0.0);
        if o.land.is_some_and(|l| !l.contains(pos(x, y, z))) {
            t += OFF_THE_LAND;
        }
        for i in 1..8 {
            if !w.kind(x, y + i, z).is_some_and(|k| k.falling) {
                break;
            }
            t += 25.0;
        }
        t
    }

    fn clear_at(&self, p: Pos) -> f64 {
        self.clear(p.x, p.y, p.z)
    }

    fn sum(&self, cells: &[Pos]) -> f64 {
        let mut t = 0.0;
        for &c in cells {
            t += self.clear_at(c);
            if t == NEVER {
                break;
            }
        }
        t
    }

    /// The same for the cell our feet will be in, which may have a carpet or slab in it.
    fn feet(&self, x: i32, y: i32, z: i32) -> f64 {
        if self.world.low(x, y, z) > 0.0 { 0.0 } else { self.clear(x, y, z) }
    }

    /// Hands over every move from one feet block.
    fn expand(&self, c: From, price: f64, mut reach: impl FnMut(Move, Pos, f64, Need, More)) {
        let w = self.world;
        let o = self.options;
        // Coming down on a field tramples it.
        let mut reach = |kind: Move, to: Pos, cost: f64, need: Need, more: More| {
            let tramples = matches!(kind, Move::Drop | Move::Gap) && w.kind(to.x, to.y - 1, to.z).is_some_and(|k| k.name == "farmland");
            // Jumping out of scaffolding halfway leaves it standing.
            let jumps_out = kind == Move::Drop && w.at(c.at).is_some_and(|k| k.frame);
            reach(kind, to, cost + if tramples { TRAMPLES } else { 0.0 } + if jumps_out { JUMPS_OUT } else { 0.0 }, need, more);
        };
        let Pos { x, y, z } = c.at;
        let k0 = w.kind(x, y, z);
        let wet = k0.is_some_and(|k| k.water);
        let under = wet && w.kind(x, y + 1, z).is_some_and(|k| k.water);
        let hanging = c.rung || k0.is_some_and(|k| k.climb);
        self.slower.set(if under { SLOWED } else { 1.0 } * if (wet || hanging) && !w.solid(x, y - 1, z) { SLOWED } else { 1.0 });
        // Under water we float up before anything else, unless there's a roof over it.
        if under {
            let (up, head) = (pos(x, y + 1, z), pos(x, y + 2, z));
            if w.at(head).is_some_and(|k| k.water) || w.passable_at(head) {
                reach(Move::Swim, up, SWIM, Need::NONE, More::default());
                if !o.dive && !o.flood && w.is_open_above(head) {
                    return;
                }
            } else {
                let t = self.clear_at(head);
                if t < NEVER {
                    reach(Move::Swim, up, SWIM + t, Need::of(&[head]), More::default());
                }
            }
        }
        let down = pos(x, y - 1, z);
        // Shut in with our head out of the water, the way on may be under it.
        if (under || wet && (o.dive || o.flood)) && w.at(down).is_some_and(|k| k.swims()) {
            reach(Move::Swim, down, SWIM, Need::NONE, More::default());
        }
        let low = k0.map_or(0.0, |k| k.low);
        let on_frame = w.kind(x, y - 1, z).is_some_and(|k| k.frame);
        let in_frame = k0.is_some_and(|k| k.frame);
        let full = c.placed || on_frame || w.solid(x, y - 1, z);
        let can_place = c.used < o.blocks && !o.stairs.iter().any(|s| s.area().contains(c.at));
        let run = if wet { SWIM } else { STEP };
        let door = k0.filter(|k| k.door.is_some());
        // In a doorway the only ways are on and back.
        let lane_x = door.map(|k| c.through_x.unwrap_or((k.axis == Axis::X) == k.is_open));

        for (dx, dz) in SIDES {
            let (nx, nz) = (x + dx, z + dz);
            let Some(kn) = w.kind(nx, y, nz) else { continue };
            let along_x = dx != 0;
            if lane_x.is_some_and(|lane| lane != along_x) {
                continue;
            }
            if !wet && !hanging {
                let level = w.doorway(nx, y, nz, along_x).map(|want| (y, want));
                let step = level.or_else(|| {
                    let above = kn.solid && door.is_none() && w.passable(x, y + 2, z);
                    above.then(|| w.doorway(nx, y + 1, nz, along_x).map(|want| (y + 1, want))).flatten()
                });
                if let Some((ny, want)) = step {
                    let ready = w.kind(nx, ny, nz).is_some_and(|k| k.is_open) == want;
                    let cost = run + f64::from(ny - y) * 3.0 + if ready { 0.0 } else { DOOR };
                    reach(Move::Door, pos(nx, ny, nz), cost, Need::NONE, More { want_open: Some(want), ..Default::default() });
                    continue;
                }
            }
            let above = pos(nx, y + 1, nz);
            if kn.swims() {
                let under = w.at(above).is_some_and(|k| k.water);
                if under || w.passable_at(above) {
                    let need = if under { Need::NONE } else { Need::of(&[above]) };
                    reach(Move::Swim, pos(nx, y, nz), SWIM, need, More::default());
                    continue;
                }
            }
            // Half a block higher, on a slab, the head reaches into one more cell: there, and at the other end of the step too.
            let mut need = Need::of(&[above, pos(nx, y, nz)]);
            let mut t = self.feet(nx, y, nz) + self.clear_at(above);
            for (is_higher, p) in [(kn.low.max(low) > 0.2, pos(nx, y + 2, nz)), (kn.low - low > 0.2, pos(x, y + 2, z))] {
                if is_higher && !w.passable_at(p) {
                    need.add(p);
                    t += self.clear_at(p);
                }
            }
            let mut gap = false;
            if t < NEVER {
                let below = w.kind(nx, y - 1, nz);
                if kn.low > 0.0 || kn.climb || below.is_some_and(|k| k.solid || k.frame) {
                    reach(Move::Walk, pos(nx, y, nz), run + t, need, More::default());
                } else {
                    gap = t == 0.0;
                    for d in 1..=100 {
                        let Some(b) = w.kind(nx, y - d, nz) else { break };
                        let deep = f64::from(d).sqrt();
                        if b.swims() {
                            // Running water may be gone by the time we land in it.
                            let risk = if d > HIGH && b.name.ends_with("water") && !b.source { DEADLY_JUMP } else { 0.0 };
                            reach(Move::Drop, pos(nx, y - d, nz), run + t + 2.0 + 5.0 * deep + risk, need, More::default());
                            break;
                        }
                        // We come down on top of scaffolding, not in it.
                        if b.frame {
                            if d - 1 <= o.max_drop {
                                reach(Move::Drop, pos(nx, y - d + 1, nz), run + t + 2.0 + 4.0 * f64::from(d - 1).sqrt(), need, More::default());
                            }
                            break;
                        }
                        let holds = if b.climb { d <= 3 } else { d <= o.max_drop && (b.low > 0.0 || b.open && w.solid(nx, y - d - 1, nz)) };
                        if holds {
                            reach(Move::Drop, pos(nx, y - d, nz), run + t + 2.0 + 4.0 * deep, need, More::default());
                            break;
                        }
                        if !b.open {
                            break;
                        }
                    }
                    // Put down a floor and carry on.
                    if can_place && full && low == 0.0 && !wet && below.is_some_and(|b| b.replaceable && !b.lava) {
                        let side = match (dx, dz) {
                            (1, _) => 5,
                            (-1, _) => 4,
                            (_, 1) => 3,
                            _ => 2,
                        };
                        let place = Some(Place { on: pos(x, y - 1, z), at: pos(nx, y - 1, nz), side });
                        reach(Move::Bridge, pos(nx, y, nz), STEP + 2.0 + t + price, need, More { place, ..Default::default() });
                    }
                }
            }
            // Step up, as on a staircase.
            let low_above = w.low(nx, y + 1, nz);
            let rise = 1.0 + low_above - low;
            if kn.solid && rise <= 1.2 {
                // Onto a slab we end up half a block higher, and the head reaches into one more cell at both ends.
                let head = low_above - 0.2;
                let mut need = Need::of(&[pos(x, y + 2, z), pos(nx, y + 2, nz), pos(nx, y + 1, nz)]);
                let mut over = 0.0;
                for p in [pos(x, y + 3, z), pos(nx, y + 3, nz)] {
                    if w.at(p).map_or(0.0, |k| k.under) < head {
                        need.add(p);
                        over += self.clear_at(p);
                    }
                }
                t = self.feet(nx, y + 1, nz) + self.clear(nx, y + 2, nz) + self.clear(x, y + 2, z) + over;
                if t < NEVER {
                    let (kind, cost) = if hanging { (Move::Mount, CLIMB + 4.0) } else { (Move::Up, run + 3.0) };
                    reach(kind, pos(nx, y + 1, nz), cost + t, need, More::default());
                }
            }
            // Step down, cutting a stair.
            if o.dig && w.kind(nx, y - 1, nz).is_some_and(|k| !k.open) && w.solid(nx, y - 2, nz) {
                let cells = [pos(nx, y + 1, nz), pos(nx, y, nz), pos(nx, y - 1, nz)];
                t = self.sum(&cells);
                if t < NEVER {
                    reach(Move::Drop, pos(nx, y - 1, nz), run + 5.0 + t, Need::of(&cells), More::default());
                }
            }
            // (In scaffolding a jump only takes us up.)
            if gap && full && !in_frame && !wet && low == 0.0 {
                self.jumps(c.at, dx, dz, &mut reach);
            }
        }

        if door.is_some() {
            return;
        }
        let through = |a: i32, b: i32| {
            w.kind(a, y, b).is_some_and(|k| {
                (k.open || k.climb || k.low > 0.0 || k.swims()) && w.passable(a, y + 1, b) && (k.low.max(low) <= 0.2 || w.passable(a, y + 2, b)) && (k.low - low <= 0.2 || w.passable(x, y + 2, z))
            })
        };
        for (dx, dz) in CORNERS {
            let (nx, nz) = (x + dx, z + dz);
            let Some(kn) = w.kind(nx, y, nz) else { continue };
            if !through(nx, nz) || !through(nx, z) || !through(x, nz) {
                continue;
            }
            if kn.swims() {
                reach(Move::Swim, pos(nx, y, nz), SWIM * DIAGONAL, Need::NONE, More::default());
            } else if w.floor(nx, y, nz) {
                reach(Move::Walk, pos(nx, y, nz), run * DIAGONAL, Need::NONE, More::default());
            } else if full && !in_frame && !wet && low == 0.0 {
                self.corner_jump(c.at, dx, dz, &mut reach);
            }
        }

        // Straight down, onto something safe.
        let below = pos(x, y - 1, z);
        if let Some(kb) = w.at(below) {
            if kb.climb || hanging && kb.open && w.floor(x, y - 1, z) {
                reach(Move::Climb, below, if kb.frame { IN_FRAME } else { CLIMB }, Need::NONE, More::default());
            } else if !kb.open && !c.placed && (low == 0.0 || o.opens.is_none()) && w.solid(x, y - 2, z) {
                // (From a slab it would be the slab that is in the way. Seen to at buildings only, so other ways stay as they were.)
                let t = self.clear_at(below);
                if t < NEVER {
                    reach(Move::Down, below, 6.0 + t, Need::of(&[below]), More::default());
                }
            }
        }
        // Straight up: a ladder, or a block under our feet.
        let (up, head) = (pos(x, y + 1, z), pos(x, y + 2, z));
        if hanging && w.at(up).is_some_and(|k| k.climb || in_frame && k.open) {
            let t = self.clear_at(head);
            if t < NEVER {
                reach(Move::Climb, up, if in_frame { IN_FRAME } else { CLIMB } + t, Need::of(&[head]), More::default());
            }
        } else if can_place && full && !wet && low == 0.0 && !hanging && k0.is_some_and(|k| k.replaceable) {
            let t = self.clear_at(head);
            if t < NEVER {
                let place = Some(Place { on: below, at: c.at, side: 1 });
                reach(Move::Pillar, up, 11.0 + t + price, Need::of(&[head]), More { place, ..Default::default() });
            }
        }
        // The same with scaffolding, which we climb from the inside, and which comes down as soon as its lowest block goes.
        if c.used < o.frames
            && full
            && !wet
            && low == 0.0
            && !hanging
            && k0.is_some_and(|k| k.replaceable)
            && w.at(up).is_some_and(|k| k.open)
            && !o.stairs.iter().any(|s| s.area().contains(c.at))
        {
            let t = self.clear_at(head);
            if t < NEVER {
                let place = Some(Place { on: below, at: c.at, side: 1 });
                let another = if !on_frame && o.climbs.iter().any(|l| l.serves(c.at)) { NEW_TOWER } else { 0.0 };
                reach(Move::Tower, up, IN_FRAME + FRAME + another + price / 2.0 + t, Need::of(&[head]), More { place, ..Default::default() });
            }
        }
        // Up a wall, on ladders that stay there for the others.
        // (Not from where a torch is: the lowest one goes where our feet are.)
        let has_ladder = hanging;
        let has_room = has_ladder || k0.is_some_and(|k| k.replaceable);
        if c.used < o.ladders && (full || hanging) && has_room && !wet && low == 0.0 && w.at(up).is_some_and(|k| k.open && k.replaceable) {
            let holds = |p: Pos| w.at(p).is_some_and(|k| k.bulk && !k.leaves && !k.falling);
            // Up a block or two we go some other way, and take back what we put down for it.
            let goes_up = |dx: i32, dz: i32| (0..LOW).all(|up| holds(pos(x + dx, y + up, z + dz)) && (up == 0 || w.at(pos(x, y + up, z)).is_some_and(|k| k.open)));
            let wall = SIDES.into_iter().find(|&(dx, dz)| if has_ladder { holds(pos(x + dx, y + 1, z + dz)) } else { goes_up(dx, dz) });
            let t = self.clear_at(head);
            if let Some((dx, dz)) = wall
                && t < NEVER
                && !o.stairs.iter().any(|s| s.area().contains(c.at))
                && (has_ladder || !o.climbs.iter().any(|l| l.serves(c.at)))
            {
                let side = match (dx, dz) {
                    (1, _) => 4,
                    (-1, _) => 5,
                    (_, 1) => 2,
                    _ => 3,
                };
                let place = Some(Place { on: pos(x + dx, y + 1, z + dz), at: up, side });
                let first = if hanging { 0.0 } else { RUNG };
                reach(Move::Rung, up, CLIMB + RUNG + NEW_LADDER + first + t, Need::of(&[head]), More { place, ..Default::default() });
            }
        }
    }

    /// Jumps across a gap of 1 to `MAX_GAP` blocks, down one, (up to 3) on the level or (up to 2) up one. More falls
    /// a hair short. The longest need a run-up of two blocks.
    fn jumps(&self, from: Pos, dx: i32, dz: i32, reach: &mut impl FnMut(Move, Pos, f64, Need, More)) {
        let w = self.world;
        let Pos { x, y, z } = from;
        if !w.passable(x, y + 2, z) {
            return;
        }
        let runway = w.stand(x - dx, y, z - dz) && w.stand(x - 2 * dx, y, z - 2 * dz);
        let mut high = w.passable(x, y + 3, z);
        for gap in 1..=MAX_GAP {
            let (gx, gz) = (x + dx * gap, z + dz * gap);
            if w.floor(gx, y, gz) || (0..3).any(|h| !w.passable(gx, y + h, gz)) {
                return;
            }
            high = high && w.passable(gx, y + 3, gz);
            let (lx, lz) = (gx + dx, gz + dz);
            let heights: &[i32] = match gap {
                1 | 2 => &[0, -1, 1],
                3 => &[0, -1],
                _ => &[-1],
            };
            for ly in heights.iter().map(|h| y + h) {
                let sprint = gap > 1 || ly > y;
                let far = gap == 4 || gap > 1 && ly > y;
                if far && !(runway && high) {
                    continue;
                }
                if !w.stand(lx, ly, lz) || w.low(lx, ly, lz) > 0.0 || ly <= y && !w.passable(lx, y + 2, lz) {
                    continue;
                }
                let cost = f64::from(gap + 1) * STEP + 5.0 + f64::from(gap) * 2.0 + if far { 10.0 } else { 0.0 };
                reach(Move::Gap, pos(lx, ly, lz), cost, Need::NONE, More { gap: Some(Gap { sprint, far }), ..Default::default() });
                break;
            }
        }
    }

    /// A sprinting jump across one block diagonally. The corner block and those beside it must be open air, since the
    /// body passes close to them.
    fn corner_jump(&self, from: Pos, dx: i32, dz: i32, reach: &mut impl FnMut(Move, Pos, f64, Need, More)) {
        let w = self.world;
        let Pos { x, y, z } = from;
        let beside = [(x + dx, z + dz), (x + dx, z), (x, z + dz), (x + dx, z + 2 * dz), (x + 2 * dx, z + dz)];
        if !w.passable(x, y + 2, z) || beside.iter().any(|&(a, b)| (0..3).any(|h| !w.passable(a, y + h, b))) {
            return;
        }
        let (lx, lz) = (x + 2 * dx, z + 2 * dz);
        if !w.passable(lx, y + 2, lz) {
            return;
        }
        if let Some(ly) = [y, y - 1].into_iter().find(|&ly| w.stand(lx, ly, lz)) {
            let gap = Some(Gap { sprint: true, far: false });
            reach(Move::Gap, pos(lx, ly, lz), 2.83 * STEP + 8.0, Need::NONE, More { gap, ..Default::default() });
        }
    }
}

/// A place that moves start from.
#[derive(Clone, Copy)]
struct From {
    at: Pos,
    /// We got here by putting a block down.
    placed: bool,
    /// We got here by putting up a ladder.
    rung: bool,
    /// How many blocks have been put down to get here.
    used: u16,
    /// If we got here through a door: whether that was along x.
    through_x: Option<bool>,
}

/// The one plain step from a feet block into the column `x`, `z`, or None. It digs and builds nothing, opens no door,
/// and ends on firm ground (not on leaves, nor holding on to a ladder) or in water.
pub fn step_into(w: &World, own: &Own, from: Pos, x: i32, z: i32) -> Option<RouteStep> {
    let options = Options { max_drop: 1, ..Default::default() };
    let digging = Digging { world: w, own, options: &options, ticks: &|_| NEVER, times: &RefCell::default(), slower: Cell::new(1.0) };
    let mut step = None;
    digging.expand(From { at: from, placed: false, rung: false, used: 0, through_x: None }, 0.0, |kind, to, cost, need, more| {
        if step.is_some() || to.x != x || to.z != z || kind == Move::Door || (to.y - from.y).abs() > 1 {
            return;
        }
        let low = w.low(to.x, to.y, to.z);
        let firm = w.kind(to.x, to.y - 1, to.z).is_some_and(|k| k.solid && !k.leaves);
        if low == 0.0 && !w.float(to.x, to.y, to.z) && !firm {
            return;
        }
        // On a slab the head is higher, also on the way there and across the corner of one.
        if low > 0.2 && !w.passable(from.x, from.y + 2, from.z) {
            return;
        }
        if to.x != from.x && to.z != from.z && (w.low(to.x, from.y, from.z) > 0.2 || w.low(from.x, from.y, to.z) > 0.2) {
            return;
        }
        if need.iter().all(|p| w.passable_at(p) || low > 0.0 && p == to) {
            step = Some(RouteStep { at: to, kind, cost, need, dig: 0, more });
        }
    });
    step
}

// ---- The search ----

struct Node {
    at: Pos,
    g: f64,
    cost: f64,
    from: u32,
    kind: Move,
    done: bool,
    used: u16,
    need: Need,
    more: More,
}

/// How far to lean towards the target, and after how many blocks to lean harder. A running pace is a hopeful guess
/// when the way is solid rock.
const ROUNDS: [(f64, u32); 3] = [(1.05, 5000), (4.0, 6000), (12.0, u32::MAX)];
/// The first one for a long way.
const LONG_WAY: f64 = 1.4;

/// A search for a route (A*). It runs in slices, so that no tick has to wait for it.
pub struct Search {
    goal: Goal,
    pub options: Options,
    dig_ticks: DigTicks,
    times: RefCell<FxHashMap<u16, f64>>,
    start: Pos,
    distance: f64,
    round: usize,
    nodes: Vec<Node>,
    known: FxHashMap<Pos, u32>,
    heap: Heap,
    /// What we've found of the heat and the drops around each place, if we're wary of them.
    hot: FxHashMap<Pos, f64>,
    /// The most helpful place found so far, as the end of a route that goes part of the way.
    best: Option<Best>,
    best_score: f64,
    seen: u32,
    total: u32,
    spent: Duration,
}

struct Best {
    route: Route,
    node: u32,
    round: usize,
}

pub enum Turn {
    /// It needs another slice.
    More,
    Done(Option<Route>),
}

impl Search {
    pub fn new(start: Pos, goal: Goal, options: Options, dig_ticks: DigTicks) -> Search {
        let distance = (goal.guess)(start);
        let mut search = Search {
            goal,
            options,
            dig_ticks,
            times: RefCell::default(),
            start,
            distance,
            round: 0,
            nodes: Vec::new(),
            known: FxHashMap::default(),
            heap: Heap::default(),
            hot: FxHashMap::default(),
            best: None,
            best_score: distance - 3.0 * STEP,
            seen: 0,
            total: 0,
            spent: Duration::ZERO,
        };
        search.begin();
        search
    }

    fn begin(&mut self) {
        self.nodes.clear();
        self.known.clear();
        self.heap = Heap::default();
        self.seen = 0;
        let start =
            Node { at: self.start, g: 0.0, cost: 0.0, from: 0, kind: Move::Start, done: false, used: 0, need: Need::NONE, more: More::default() };
        self.nodes.push(start);
        self.known.insert(self.start, 0);
        self.heap.push(0.0, 0);
    }

    /// Goes on for about `slice`.
    pub fn run(&mut self, world: &World, own: &Own, slice: Duration) -> Turn {
        let began = Instant::now();
        while self.round < ROUNDS.len() {
            // Look carefully first. If that takes too long, lean harder towards the target.
            let (mut weight, limit) = ROUNDS[self.round];
            if self.round == 0 && self.distance > 40.0 * STEP {
                weight = LONG_WAY;
            }
            let mut late = false;
            while !self.heap.is_empty() {
                if self.seen & 15 == 0 && began.elapsed() > slice {
                    if self.spent + began.elapsed() > self.options.longest {
                        late = true;
                        break;
                    }
                    self.spent += began.elapsed();
                    return Turn::More;
                }
                let i = self.heap.pop();
                let c = &mut self.nodes[i as usize];
                if c.done || self.known.get(&c.at) != Some(&i) {
                    continue;
                }
                c.done = true;
                self.seen += 1;
                let (at, g, kind, placed) = (c.at, c.g, c.kind, c.more.place.is_some());
                if (self.goal.reached)(at) {
                    self.total += self.seen;
                    self.spent += began.elapsed();
                    return Turn::Done(Some(self.trace(world, i)));
                }
                let left = (self.goal.guess)(at);
                if !matches!(kind, Move::Climb | Move::Start) {
                    let score = left + g * 0.15;
                    let far = |a: &Pos| (a.x - at.x).abs() + (a.y - at.y).abs() + (a.z - at.z).abs() >= 4;
                    let better = score < self.best_score && self.options.avoid.iter().all(far);
                    if better {
                        self.best_score = score;
                        self.best = Some(Best { route: Route { left, ..Default::default() }, node: i, round: self.round });
                        if self.distance - left >= self.options.section && !placed {
                            break;
                        }
                    }
                }
                if self.seen > limit {
                    late = true;
                    break;
                }
                self.expand(world, own, i, weight);
            }
            self.total += self.seen;
            self.keep_best(world);
            if !late || self.spent + began.elapsed() > self.options.longest {
                break;
            }
            self.round += 1;
            if self.round < ROUNDS.len() {
                self.begin();
            }
        }
        self.spent += began.elapsed();
        // Out of time or options: go as far as helps and look again from there.
        Turn::Done(self.best.take().map(|b| b.route))
    }

    fn expand(&mut self, world: &World, own: &Own, i: u32, weight: f64) {
        let c = &self.nodes[i as usize];
        let (g, used) = (c.g, c.used);
        let through_x = (c.kind == Move::Door).then(|| c.at.x != self.nodes[c.from as usize].at.x);
        let from = From { at: c.at, placed: c.more.place.is_some() && c.kind != Move::Rung, rung: c.kind == Move::Rung, used, through_x };
        let price = self.options.place_penalty + f64::from(used) * 0.3;
        let digging = Digging { world, own, options: &self.options, ticks: &*self.dig_ticks, times: &self.times, slower: Cell::new(1.0) };
        let (nodes, known, heap, goal, hot) = (&mut self.nodes, &mut self.known, &mut self.heap, &self.goal, &mut self.hot);
        digging.expand(from, price, |kind, at, cost, need, more| {
            let cost = cost + if digging.options.bad.is_empty() { 0.0 } else { digging.options.bad.get(&at).copied().unwrap_or(0.0) };
            let mut cost = cost;
            if digging.options.wary {
                if matches!(kind, Move::Bridge | Move::Pillar) && is_over_lava(world, at) {
                    cost += BUILT_OVER_LAVA;
                }
                if kind == Move::Gap && jumps_over_fire(world, from.at, at) {
                    return;
                }
                if kind == Move::Gap {
                    cost += jump_toll(world, from.at, at);
                }
                cost += *hot.entry(at).or_insert_with(|| heat(world, at) + height(world, at));
            }
            let g = g + cost;
            let next = nodes.len() as u32;
            let place = known.entry(at).or_insert(next);
            if *place != next && nodes[*place as usize].g <= g {
                return;
            }
            *place = next;
            let f = g + weight * (goal.guess)(at);
            nodes.push(Node { at, g, cost, from: i, kind, done: false, used: used + u16::from(more.place.is_some()), need, more });
            heap.push(f, next);
        });
    }

    /// The nodes go when the next round begins, so write down the best route so far.
    fn keep_best(&mut self, world: &World) {
        if let Some(Best { node, round, .. }) = self.best
            && round == self.round
        {
            let steps = self.trace(world, node).steps;
            let best = self.best.as_mut().expect("it was there just now");
            best.route.steps = steps;
            best.route.partial = true;
        }
    }

    fn trace(&self, world: &World, end: u32) -> Route {
        let mut steps = Vec::new();
        let mut i = end;
        while i != 0 {
            let n = &self.nodes[i as usize];
            let dig = n.need.iter().filter(|&p| !world.passable_at(p) && world.low(p.x, p.y, p.z) == 0.0).count();
            steps.push(RouteStep { at: n.at, kind: n.kind, cost: n.cost, need: n.need, dig, more: n.more });
            i = n.from;
        }
        steps.reverse();
        Route { steps, partial: false, left: 0.0 }
    }

    /// It looked at so few places that we must be shut in.
    pub fn is_shut_in(&self) -> bool {
        self.total < 60
    }

    pub fn stats(&self) -> String {
        format!("{} looked at, {} ms", self.total, self.spent.as_millis())
    }
}

/// Whether a cell could be dug on the way, by these rules.
pub fn can_dig(world: &World, own: &Own, options: &Options, dig_ticks: &DigTicks, p: Pos) -> bool {
    let options = Options { dig: true, bad: FxHashMap::default(), avoid: Vec::new(), ..options.clone() };
    Digging { world, own, options: &options, ticks: &**dig_ticks, times: &RefCell::default(), slower: Cell::new(1.0) }.clear_at(p) < NEVER
}

/// The nodes still to look at, the most hopeful first.
#[derive(Default)]
struct Heap(Vec<(f64, u32)>);

impl Heap {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn push(&mut self, f: f64, node: u32) {
        let a = &mut self.0;
        let mut i = a.len();
        a.push((f, node));
        while i > 0 {
            let p = (i - 1) >> 1;
            if a[p].0 <= f {
                break;
            }
            a[i] = a[p];
            i = p;
        }
        a[i] = (f, node);
    }

    fn pop(&mut self) -> u32 {
        let a = &mut self.0;
        let last = a.pop().expect("only called when there's something in it");
        let Some(&top) = a.first() else { return last.1 };
        let mut i = 0;
        loop {
            let mut m = 2 * i + 1;
            if m >= a.len() {
                break;
            }
            if m + 1 < a.len() && a[m + 1].0 < a[m].0 {
                m += 1;
            }
            if a[m].0 >= last.0 {
                break;
            }
            a[i] = a[m];
            i = m;
        }
        a[i] = last;
        top.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;
    use crate::game::kind::kind_of;

    /// Rock from y 40 to 60 with air above it, and what's put in it.
    fn rock(boxes: &[(&str, [i32; 3], [i32; 3])]) -> World {
        let mut world = World::new(0, true);
        for (x, z) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            world.add_empty(x, z);
        }
        for (name, from, to) in [&[("stone", [0, 40, 0], [31, 60, 31])], boxes].concat() {
            let state = data().block(name).unwrap().state;
            for (x, y, z) in (from[0]..=to[0]).flat_map(|x| (from[1]..=to[1]).flat_map(move |y| (from[2]..=to[2]).map(move |z| (x, y, z)))) {
                world.set(pos(x, y, z), state);
            }
        }
        world
    }

    fn route(world: &World, from: Pos, options: Options, reached: fn(Pos) -> bool) -> Vec<RouteStep> {
        let goal = Goal { reached: Rc::new(reached), guess: Rc::new(|_| 0.0) };
        let mut search = Search::new(from, goal, options, Rc::new(|_| 12.0));
        let Turn::Done(route) = search.run(world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
        route.expect("there's a way").steps
    }

    #[test]
    fn swims_down_and_out_from_under_a_roof() {
        let pocket = ("water", [10, 45, 10], [10, 48, 10]);
        let world = rock(&[pocket, ("water", [7, 45, 10], [10, 46, 10]), ("water", [7, 45, 10], [7, 60, 10])]);
        let options = Options { dig: true, ..Default::default() };
        let steps = route(&world, pos(10, 47, 10), options, |p| p.y == 61);
        assert!(steps.iter().all(|s| s.dig == 0));
        assert!(steps.iter().any(|s| s.at == pos(8, 45, 10)));
    }

    #[test]
    fn gets_out_of_a_bubble_of_air_under_the_roof() {
        // Water all round, up to our chest, and rock above that. The way on is down and along, and up at the far end.
        let rooms = [("water", [6, 53, 6], [14, 54, 14]), ("air", [10, 55, 10], [10, 55, 10]), ("water", [6, 53, 6], [6, 60, 6])];
        let world = rock(&rooms);
        let search = |dig, flood| {
            let goal = Goal { reached: Rc::new(|p: Pos| p.y == 61), guess: Rc::new(|_| 0.0) };
            let options = Options { dig, flood, ..Default::default() };
            let mut search = Search::new(pos(10, 54, 10), goal, options, Rc::new(|_| 12.0));
            let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
            (route.filter(|r| !r.partial).map(|r| r.steps), search.is_shut_in())
        };
        let (way, is_shut_in) = search(true, false);
        assert!(way.is_none() && is_shut_in);
        assert_eq!(search(false, true).0.expect("there's a way")[0].at, pos(10, 53, 10));
    }

    #[test]
    fn digs_beside_water_only_when_told_to() {
        // Shut in with our feet in the water, and all rock about us touches it. The lake is on the other side.
        let world = rock(&[("water", [10, 45, 10], [11, 45, 10]), ("air", [10, 46, 10], [10, 46, 10]), ("water", [11, 46, 10], [11, 47, 10]), ("water", [12, 47, 10], [12, 60, 10])]);
        let search = |flood| {
            let goal = Goal { reached: Rc::new(|p: Pos| p.y == 61), guess: Rc::new(|_| 0.0) };
            let options = Options { dig: true, flood, ..Default::default() };
            let mut search = Search::new(pos(10, 45, 10), goal, options, Rc::new(|_| 12.0));
            let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
            (route.is_some_and(|r| !r.partial), search.is_shut_in())
        };
        assert_eq!(search(false), (false, true));
        assert!(search(true).0);
    }

    #[test]
    fn digs_through_a_roof_when_there_is_no_other_way() {
        let world = rock(&[("water", [10, 45, 10], [10, 48, 10])]);
        let options = Options { dig: true, ..Default::default() };
        let steps = route(&world, pos(10, 45, 10), options, |p| p.y == 61);
        let roof = steps.iter().find(|s| s.at == pos(10, 48, 10)).expect("up to the roof");
        assert!(roof.need.iter().any(|p| p == pos(10, 49, 10)));
    }

    #[test]
    fn digs_into_a_building_only_where_it_is_opened() {
        // A room deep in the rock, and the site around it all counts as a building.
        let world = rock(&[("air", [10, 45, 10], [12, 47, 12])]);
        let search = |opens: Option<Opens>| {
            let keep = Rc::from([Cuboid { min: pos(0, 40, 0), max: pos(31, 60, 31) }]);
            let goal = Goal { reached: Rc::new(|p: Pos| p.y == 45), guess: Rc::new(|_| 0.0) };
            let options = Options { dig: true, keep, opens, ..Default::default() };
            let mut search = Search::new(pos(10, 61, 10), goal, options, Rc::new(|_| 12.0));
            let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
            route.filter(|r| !r.partial)
        };
        assert!(search(None).is_none());
        assert!(search(Some(Rc::new(|_, _| None))).is_none());
        // The column right under us stays.
        let way = search(Some(Rc::new(|p: Pos, _| (p.x != 10 || p.z != 10).then_some(0.0)))).expect("a way in");
        assert!(way.steps.iter().flat_map(|s| s.need.iter()).filter(|c| c.y <= 60).all(|c| (c.x, c.z) != (10, 10) || c.y <= 47));
    }

    #[test]
    fn gets_out_of_a_room_that_was_closed_around_it() {
        // Bricks all round, and rock beyond them.
        let world = rock(&[("deepslate_bricks", [9, 44, 9], [13, 48, 13]), ("air", [10, 45, 10], [12, 47, 12])]);
        let search = |breaks: Option<Opens>| {
            let keep = Rc::from([Cuboid { min: pos(9, 44, 9), max: pos(13, 48, 13) }]);
            let goal = Goal { reached: Rc::new(|p: Pos| p.x >= 16), guess: Rc::new(|_| 0.0) };
            let options = Options { dig: true, keep, breaks, ..Default::default() };
            let mut search = Search::new(pos(11, 45, 11), goal, options, Rc::new(|_| 12.0));
            let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
            route.filter(|r| !r.partial)
        };
        assert!(search(None).is_none());
        assert!(search(Some(Rc::new(|_, _| Some(300.0)))).is_some());
    }

    #[test]
    fn goes_round_a_column_that_would_drag_it_down() {
        let mut world = rock(&[("water", [5, 60, 4], [15, 60, 6])]);
        let drags = (0..data().states.len() as u16).find(|&s| kind_of(s).drags).expect("a bubble column over magma");
        world.set(pos(10, 60, 5), drags);
        let steps = route(&world, pos(5, 60, 5), Options::default(), |p| p.x >= 15);
        assert!(steps.iter().all(|s| (s.at.x, s.at.z) != (10, 5)), "round it, not through it");
    }

    #[test]
    fn a_long_way_down_ends_in_water_that_stays() {
        // Two shafts down to a room, each with water at the bottom. In the nearer one it runs.
        let (near, far) = (pos(10, 42, 8), pos(14, 42, 8));
        let shaft = |p: Pos| ("air", [p.x, 42, p.z], [p.x, 60, p.z]);
        let mut world = rock(&[("air", [8, 42, 8], [16, 44, 8]), shaft(near), shaft(far), ("water", [14, 42, 8], [14, 42, 8])]);
        let runs = |s: &u16| kind_of(*s).name.ends_with("water") && !kind_of(*s).source;
        world.set(near, (0..data().states.len() as u16).find(runs).expect("running water"));
        let steps = route(&world, pos(8, 61, 8), Options::default(), |p| p.y == 42);
        assert_eq!(steps.last().map(|s| s.at), Some(far));
        assert!(lands_well(&world, pos(14, 61, 8), far, 3) && lands_well(&world, pos(10, 61, 8), near, 3));
        world.set(near, data().block("air").unwrap().state);
        assert!(!lands_well(&world, pos(10, 61, 8), near, 3), "it ran dry");
        assert!(lands_well(&world, pos(10, 45, 8), near, 3), "not far down");
    }

    #[test]
    fn dives_when_told_to() {
        let world = rock(&[("water", [5, 50, 5], [15, 60, 15])]);
        let steps = route(&world, pos(5, 60, 5), Options { dive: true, ..Default::default() }, |p| p.y == 50);
        assert_eq!(steps.len(), 10);
    }

    #[test]
    fn a_route_goes_round_rather_than_drop_onto_a_field() {
        // A step down along the whole way, with a field below it but for one place.
        let world = rock(&[("air", [0, 60, 8], [31, 60, 31]), ("farmland", [0, 59, 8], [31, 59, 8]), ("stone", [13, 59, 8], [13, 59, 8])]);
        let goal = Goal { reached: crate::path::goal_near(8, Some(60), 8, 0), guess: crate::path::guess_to(8, Some(60), 8) };
        let mut search = Search::new(pos(8, 61, 4), goal, Options::default(), Rc::new(|_| NEVER));
        let Turn::Done(Some(route)) = search.run(&world, &Own::default(), Duration::from_secs(1)) else { panic!("there's a way") };
        assert!(route.steps.iter().filter(|s| s.kind == Move::Drop).all(|s| s.at.x == 13));
    }

    #[test]
    fn beside_the_land_to_dig_out_a_route_digs_only_if_it_must() {
        // A wall across the way, with an opening at its far end or none.
        let digs = |opening: bool| {
            let mut boxes = vec![("stone", [0, 61, 8], [31, 63, 8])];
            if opening {
                boxes.push(("air", [20, 61, 8], [20, 63, 8]));
            }
            let world = rock(&boxes);
            let goal = Goal { reached: crate::path::goal_near(8, Some(61), 12, 0), guess: crate::path::guess_to(8, Some(61), 12) };
            let land = Some(Cuboid { min: pos(0, 61, 11), max: pos(31, 64, 14) });
            let mut search = Search::new(pos(8, 61, 4), goal, Options { dig: true, land, ..Default::default() }, Rc::new(|_| 10.0));
            loop {
                if let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(1)) {
                    return route.expect("there's a way").steps.iter().any(|s| s.at.z == 8 && s.at.x != 20);
                }
            }
        };
        assert!(!digs(true) && digs(false));
    }

    #[test]
    fn a_wary_route_keeps_off_the_edge_of_a_cliff() {
        // A pit 40 deep, one block beside the straight way.
        let world = rock(&[("air", [9, 20, 2], [20, 60, 14])]);
        let goal = Goal { reached: crate::path::goal_near(8, Some(61), 16, 0), guess: crate::path::guess_to(8, Some(61), 16) };
        let mut search = Search::new(pos(8, 61, 0), goal, Options { wary: true, ..Default::default() }, Rc::new(|_| NEVER));
        let Turn::Done(Some(route)) = search.run(&world, &Own::default(), Duration::from_secs(1)) else { panic!("there's a way") };
        assert!(route.steps.iter().filter(|s| (3..14).contains(&s.at.z)).all(|s| s.at.x < 8));
    }

    #[test]
    fn a_wary_route_bridges_a_deep_gap_and_jumps_a_shallow_one() {
        let cross = |bottom: i32, blocks: u16| {
            let world = rock(&[("air", [10, bottom, 0], [11, 60, 31])]);
            let options = Options { wary: true, blocks, ..Default::default() };
            let steps = route(&world, pos(8, 61, 8), options, |p| p == pos(13, 61, 8));
            (steps.iter().any(|s| s.kind == Move::Gap), steps.iter().any(|s| s.kind == Move::Bridge))
        };
        assert_eq!(cross(58, 20), (true, false), "a short fall");
        assert_eq!(cross(54, 20), (false, true), "a fall that hurts");
        assert_eq!(cross(41, 20), (false, true), "a deadly fall");
        assert_eq!(cross(41, 0), (true, false), "no blocks to lay");
    }

    #[test]
    fn a_wary_route_goes_round_the_lava() {
        // Two ways across a pool: one block wide in the middle, and a broad one at the side.
        let world = rock(&[("lava", [0, 60, 4], [31, 60, 10]), ("stone", [8, 60, 4], [8, 60, 10]), ("stone", [15, 60, 4], [20, 60, 10])]);
        let route = |wary: bool| {
            let goal = Goal { reached: crate::path::goal_near(8, Some(61), 14, 0), guess: crate::path::guess_to(8, Some(61), 14) };
            let mut search = Search::new(pos(8, 61, 0), goal, Options { wary, ..Default::default() }, Rc::new(|_| NEVER));
            loop {
                if let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(1)) {
                    return route.expect("there's a way").steps;
                }
            }
        };
        assert!(route(false).iter().all(|s| (s.at.x - 8).abs() <= 1), "straight on");
        assert!(route(true).iter().any(|s| s.at.x >= 16) && route(true).iter().all(|s| s.kind != Move::Gap));
    }

    #[test]
    fn a_slab_takes_half_a_block_of_headroom_at_both_ends() {
        // A passage two high that ends at a slab under a high ceiling.
        let passes = |roof: i32| {
            let slab = [12, 45, 10];
            let world = rock(&[("air", [8, 45, 10], [11, roof, 10]), ("air", [12, 45, 10], [12, 48, 10]), ("smooth_sandstone_slab", slab, slab)]);
            let goal = Goal { reached: Rc::new(|p: Pos| p.x == 12), guess: Rc::new(|_| 0.0) };
            let mut search = Search::new(pos(8, 45, 10), goal, Options::default(), Rc::new(|_| 12.0));
            let Turn::Done(route) = search.run(&world, &Own::default(), Duration::from_secs(60)) else { panic!("still looking") };
            route.is_some_and(|r| !r.partial)
        };
        assert!(!passes(46) && passes(47));
    }

    #[test]
    fn what_a_ladder_hangs_on_is_not_dug_at_a_building() {
        let mut world = rock(&[("smooth_stone", [14, 61, 14], [14, 70, 14])]);
        let may_dig = |world: &World| {
            let keep = Rc::from([Cuboid { min: pos(0, 60, 0), max: pos(31, 75, 31) }]);
            let any = || Some(Rc::new(|_, _| Some(0.0)) as Opens);
            let options = Options { dig: true, keep, opens: any(), breaks: any(), ..Default::default() };
            let ticks: DigTicks = Rc::new(|_| 12.0);
            can_dig(world, &Own::default(), &options, &ticks, pos(14, 65, 14))
        };
        assert!(may_dig(&world));
        let east = data().state_with("ladder", &[("facing_direction".into(), "5".into())]).expect("a ladder on the east side");
        world.set(pos(15, 65, 14), east);
        assert!(!may_dig(&world));
    }

    #[test]
    fn a_wall_is_climbed_on_ladders_and_stairs_are_left_whole() {
        // A pit 8 deep, and a shared staircase whose steps nobody may dig.
        let world = rock(&[("air", [8, 52, 8], [20, 60, 20])]);
        let steps = |options: Options| route(&world, pos(14, 52, 14), options, |p| p.y == 61);
        let kinds = |steps: &[RouteStep], kind: Move| steps.iter().filter(|s| s.kind == kind).count();
        let on_ladders = steps(Options { ladders: 20, blocks: 60, place_penalty: 20.0, ..Default::default() });
        assert!(kinds(&on_ladders, Move::Rung) >= 8 && kinds(&on_ladders, Move::Pillar) == 0, "{on_ladders:?}");
        for s in on_ladders.iter().filter(|s| s.kind == Move::Rung) {
            let place = s.more.place.unwrap();
            assert!(place.at == s.at && world.at(place.on).unwrap().bulk, "it hangs on the wall");
        }
        // A ladder that's there already is taken, rather than piling up blocks beside it.
        let world = rock(&[("cobblestone", [14, 61, 14], [14, 70, 14]), ("ladder", [15, 61, 14], [15, 70, 14])]);
        let up = route(&world, pos(15, 61, 16), Options { blocks: 60, place_penalty: 20.0, ..Default::default() }, |p| p.y == 63);
        assert_eq!((kinds(&up, Move::Climb), kinds(&up, Move::Pillar)), (2, 0), "{up:?}");
        // Nor is a new one put up when there's one a little further on.
        let world = rock(&[("air", [2, 50, 8], [28, 60, 20]), ("ladder", [2, 50, 14], [2, 60, 14])]);
        let options = Options { ladders: 60, blocks: 60, ..Default::default() };
        let up = route(&world, pos(14, 50, 9), options, |p| p.y == 61);
        assert_eq!((kinds(&up, Move::Rung), kinds(&up, Move::Pillar)), (0, 0), "{up:?}");
        let world = rock(&[]);
        let stairs = Stairs { at: [22, 45, 8], high: 16, doors: Vec::new(), done: true };
        let step = stairs.cells().1[0];
        let options = Options { stairs: [stairs].into(), ..Default::default() };
        let ticks: DigTicks = Rc::new(|_| 12.0);
        assert!(!can_dig(&world, &Own::default(), &options, &ticks, step));
        assert!(can_dig(&world, &Own::default(), &options, &ticks, pos(step.x, step.y + 1, step.z)));
    }

    #[test]
    fn scaffolding_is_climbed_from_the_inside() {
        let kinds = |steps: &[RouteStep], kind: Move| steps.iter().filter(|s| s.kind == kind).count();
        let world = rock(&[("air", [8, 52, 8], [20, 60, 20])]);
        // Out of a pit 9 deep.
        let options = || Options { frames: 20, ladders: 20, blocks: 60, ..Default::default() };
        let up = route(&world, pos(14, 52, 14), options(), |p| p.y == 61);
        assert_eq!((kinds(&up, Move::Tower), kinds(&up, Move::Pillar), kinds(&up, Move::Rung)), (9, 0, 0), "{up:?}");
        // Not when nothing is to be put down.
        let up = route(&world, pos(14, 52, 14), Options { place_penalty: 1000.0, dig: true, ..options() }, |p| p.y == 61);
        assert_eq!(kinds(&up, Move::Tower), 0, "{up:?}");
        // One that's there already is gone up to its top and down again, and made higher if need be.
        let world = rock(&[("air", [2, 50, 8], [28, 60, 20]), ("scaffolding", [10, 50, 14], [10, 60, 14])]);
        let up = route(&world, pos(14, 50, 14), Options::default(), |p| p == pos(10, 61, 14));
        assert_eq!(kinds(&up, Move::Climb), 11, "{up:?}");
        let down = route(&world, pos(10, 61, 14), Options { max_drop: 0, ..Default::default() }, |p| p.y == 50);
        assert_eq!(kinds(&down, Move::Climb), 11, "{down:?}");
        let climbs = [Ladder { x: 10, z: 14, low: 50, high: 60 }].into();
        let up = route(&world, pos(14, 50, 14), Options { climbs, ..options() }, |p| p.y == 63);
        assert_eq!((kinds(&up, Move::Climb), kinds(&up, Move::Tower)), (11, 2), "{up:?}");
    }
}
