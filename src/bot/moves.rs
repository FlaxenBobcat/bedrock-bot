//! Moves for a fight, on top of the route planner: up on a pillar, away over a bridge, a wall between us and them, to
//! high ground and down again, and to a spot while facing someone. One is under way at a time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::Bot;
use super::mover::{Facing, Mover, State, Trip};
use super::script::{Next, Script, Step, turn};
use super::walk::middle;
use crate::path::router::{Goal, More, Move, Need, Place, RouteStep, STEP};
use crate::path::{goal_near, guess_to};
use crate::proto::{Pos, Vec3, pos, vec3};

/// The four ways on the level, and the side of a block that faces each.
const SIDES: [(i32, i32, u8); 4] = [(1, 0, 5), (-1, 0, 4), (0, 1, 3), (0, -1, 2)];

struct Going {
    name: String,
    /// The tick to give up at.
    until: i64,
    last: i64,
    /// What to do, if it isn't following a route.
    run: Option<Script<bool>>,
}

#[derive(Default)]
pub struct Moves {
    /// One of their own, so that a trip under way isn't disturbed.
    mover: Rc<Mover>,
    going: RefCell<Option<Going>>,
    /// The step of a tick, since fighting and the main loop may both ask for it.
    made: RefCell<Option<(i64, Option<Step>)>>,
    /// Whether to finish it whatever comes along.
    ordered: Cell<bool>,
}

fn route_step(at: Pos, kind: Move, cost: f64, need: &[Pos], place: Option<Place>) -> RouteStep {
    RouteStep { at, kind, cost, need: Need::of(need), dig: 0, more: More { place, ..Default::default() } }
}

impl Moves {
    pub fn is_going(&self) -> bool {
        self.going.borrow().is_some()
    }

    pub fn is_ordered(&self) -> bool {
        self.is_going() && self.ordered.get()
    }

    pub fn is_jumping(&self, tick: i64) -> bool {
        self.is_going() && self.mover.is_jumping(tick)
    }

    /// On a jump over a gap or the run-up to one.
    pub fn is_leaping(&self) -> bool {
        self.mover.is_leaping()
    }

    pub fn stop(&self) {
        self.mover.stop();
        self.going.take();
        self.made.take();
        self.ordered.set(false);
    }

    pub fn ponder(&self, bot: &Bot) -> bool {
        self.is_going() && self.mover.ponder(bot)
    }

    fn end(&self, bot: &Bot, name: &str, ok: bool) {
        bot.log(format!("Move: {name} {}", if ok { "done" } else { "failed" }));
        self.stop();
    }
}

impl Bot {
    fn begin_move(&self, name: String, limit: i64, run: Option<Script<bool>>) -> bool {
        let tick = self.tick.get();
        self.log(format!("Move: {name}"));
        *self.moves.going.borrow_mut() = Some(Going { name, until: tick + limit, last: tick, run });
        true
    }

    /// This tick's step of the move under way. Asking twice in a tick gives the same answer.
    pub fn move_step(self: &Rc<Self>) -> Option<Step> {
        let (moves, tick) = (&self.moves, self.tick.get());
        if let Some((at, step)) = &*moves.made.borrow()
            && *at == tick
        {
            return step.clone();
        }
        let mut going = moves.going.take()?;
        // Time spent on something else, such as a mob, doesn't count.
        if tick - going.last > 1 {
            going.until += tick - going.last;
        }
        going.last = tick;
        let late = tick > going.until && !moves.mover.is_jumping(tick);
        let result = if late {
            Err(false)
        } else if let Some(run) = &mut going.run {
            match run.step() {
                Next::Step(step) => Ok(Some(step)),
                Next::Done(ok) => Err(ok),
            }
        } else {
            let step = moves.mover.step(self);
            if moves.mover.is_going() { Ok(step) } else { Err(moves.mover.state() == State::Arrived) }
        };
        let step = match result {
            Ok(step) => {
                *moves.going.borrow_mut() = Some(going);
                step
            }
            Err(ok) => {
                moves.end(self, &going.name, ok);
                None
            }
        };
        *moves.made.borrow_mut() = Some((tick, step.clone()));
        step
    }

    fn is_steady(&self) -> bool {
        self.on_ground() && !self.in_water()
    }

    /// Up on our own blocks, as high as there's room and blocks for.
    pub fn pillar_up(&self, height: usize) -> bool {
        let f = self.footing();
        let path: Vec<RouteStep> = {
            let world = self.world.borrow();
            let has_base = world.kind(f.x, f.y - 1, f.z).is_some_and(|k| k.solid) && world.at(f).is_some_and(|k| k.replaceable && !k.water);
            if !self.is_steady() || !has_base {
                return false;
            }
            (0..height.min(self.filler_count() as usize) as i32)
                .map(|i| f.y + i)
                .take_while(|y| world.passable(f.x, y + 2, f.z))
                .map(|y| {
                    let place = Place { on: pos(f.x, y - 1, f.z), at: pos(f.x, y, f.z), side: 1 };
                    route_step(pos(f.x, y + 1, f.z), Move::Pillar, 11.0, &[pos(f.x, y + 2, f.z)], Some(place))
                })
                .collect()
        };
        if path.is_empty() {
            return false;
        }
        let n = path.len();
        self.moves.mover.take(self, f, path, None);
        self.begin_move(format!("up {n}"), 30 + n as i64 * 20, None)
    }

    /// Out over a drop, away from someone: up to `length` new blocks, or to the other side. False if there's no edge
    /// close by on the far side from them.
    pub fn bridge_away(&self, from: (f64, f64), length: i32) -> bool {
        if !self.is_steady() {
            return false;
        }
        let (f, me) = (self.footing(), self.position.get());
        let (ax, az) = (me.x - from.0, me.z - from.1);
        let far = ax.hypot(az).max(1e-6);
        let away = |s: &(i32, i32, u8)| (ax * f64::from(s.0) + az * f64::from(s.1)) / far;
        let most = length.min(self.filler_count() as i32);
        let mut best: Option<(i32, Vec<RouteStep>, f64)> = None;
        let world = self.world.borrow();
        for side in SIDES.iter().filter(|s| away(s) > 0.0) {
            let &(dx, dz, face) = side;
            let mut path = Vec::new();
            let mut laid = 0;
            let mut is_across = false;
            for i in 1..6 + length {
                let (x, z) = (f.x + dx * i, f.z + dz * i);
                if world.stand(x, f.y, z) {
                    if laid == 0 && i > 5 {
                        break;
                    }
                    path.push(route_step(pos(x, f.y, z), Move::Walk, STEP, &[], None));
                    is_across = laid > 0;
                    if is_across {
                        break;
                    }
                    continue;
                }
                let has_room =
                    world.passable(x, f.y, z) && world.passable(x, f.y + 1, z) && world.kind(x, f.y - 1, z).is_some_and(|k| k.replaceable && !k.lava);
                let on = pos(x - dx, f.y - 1, z - dz);
                if laid >= most || !has_room || laid == 0 && !world.at(on).is_some_and(|k| k.solid) {
                    break;
                }
                laid += 1;
                path.push(route_step(pos(x, f.y, z), Move::Bridge, 8.0, &[], Some(Place { on, at: pos(x, f.y - 1, z), side: face })));
            }
            // Straight away from them first, then the longest or the one that gets across.
            let score = away(side) * 10.0 + f64::from(laid) + if is_across { 4.0 } else { 0.0 };
            if laid > 0 && best.as_ref().is_none_or(|b| score > b.2) {
                best = Some((laid, path, score));
            }
        }
        drop(world);
        let Some((laid, path, _)) = best else { return false };
        let limit = 60 + path.len() as i64 * 20;
        self.moves.mover.take(self, f, path, None);
        self.begin_move(format!("bridge {laid}"), limit, None)
    }

    /// Two blocks, one on the other, between us and someone. Prefers a narrow place just behind us (a doorway, a
    /// tunnel, a bridge), up to 2 blocks away.
    pub fn block_off(self: &Rc<Self>, from: (f64, f64)) -> bool {
        if !self.is_steady() {
            return false;
        }
        let (f, me) = (self.footing(), self.position.get());
        let (tx, tz) = (from.0 - me.x, from.1 - me.z);
        let far = tx.hypot(tz).max(1e-6);
        let mut best: Option<(i32, i32, f64)> = None;
        let world = self.world.borrow();
        let is_full = |x, y, z| world.kind(x, y, z).is_some_and(|k| k.full);
        for (dx, dz, _) in SIDES {
            let toward = tx * f64::from(dx) + tz * f64::from(dz);
            if toward <= 0.5 {
                continue;
            }
            for i in 1..=2 {
                let (x, z) = (f.x + dx * i, f.z + dz * i);
                let has_room = [f.y, f.y + 1].iter().all(|&y| is_full(x, y, z) || world.kind(x, y, z).is_some_and(|k| k.replaceable && !k.water));
                // Nobody can be walled in: the server refuses a block where someone stands.
                let is_taken = (from.0 - f64::from(x) - 0.5).abs() < 0.85 && (from.1 - f64::from(z) - 0.5).abs() < 0.85;
                if !has_room || is_taken || !is_full(x, f.y, z) && !is_full(x, f.y - 1, z) {
                    break;
                }
                let is_shut = |x, z| !world.passable(x, f.y, z) || !world.floor(x, f.y, z);
                let is_narrow = is_shut(x + dz, z + dx) && is_shut(x - dz, z - dx);
                let score = toward / far + if is_narrow { 2.0 } else { 0.0 } - f64::from(i) * 0.1;
                if best.is_none_or(|b| score > b.2) {
                    best = Some((x, z, score));
                }
            }
        }
        let Some((x, z, _)) = best else { return false };
        let cells: Vec<Pos> = [f.y, f.y + 1].iter().filter(|&&y| !is_full(x, y, z)).map(|&y| pos(x, y, z)).collect();
        drop(world);
        if cells.is_empty() || (self.filler_count() as usize) < cells.len() {
            return false;
        }
        let bot = self.clone();
        self.begin_move(format!("wall at {x},{},{z}", f.y), 80, Some(Script::new(async move { bot.wall(f, cells).await })))
    }

    async fn wall(self: &Rc<Self>, f: Pos, cells: Vec<Pos>) -> bool {
        let c = middle(cells[0]);
        let look = self.face(vec3(c.x, f64::from(f.y) + 0.5, c.z));
        for at in cells {
            let is_up = || self.kind(at).is_some_and(|k| k.full);
            for i in 0..24 {
                if is_up() {
                    break;
                }
                let me = self.position.get();
                let is_clear = (me.x - c.x).abs() > 0.82 || (me.z - c.z).abs() > 0.82;
                if is_clear && i % 6 == 0 && self.hold_filler().await {
                    self.put_down(Place { on: pos(at.x, at.y - 1, at.z), side: 1, at });
                }
                turn(self.moves.mover.settle(self, f, Step::look(look))).await;
            }
            if !is_up() {
                return false;
            }
        }
        true
    }

    /// To somewhere at least `rise` above all of them and within `radius` of us: a hill, a ledge, or a pillar if
    /// that's quicker.
    pub fn high_ground(&self, foes: &[Vec3], rise: i32, radius: f64) -> bool {
        let f = self.footing();
        let top = (foes.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) + 0.1).floor() as i32 + rise;
        if f.y >= top {
            return false;
        }
        let reached = move |p: Pos| p.y >= top && super::travel::apart(p, f) <= radius;
        let guess = move |p: Pos| f64::from((top - p.y).max(0)) * (STEP + 3.0);
        let mut trip = Trip::new(Goal { reached: Rc::new(reached), guess: Rc::new(guess) });
        trip.options.dig = false;
        trip.options.place_penalty = 2.0;
        trip.options.longest = Duration::from_millis(60);
        self.moves.mover.go(self, trip);
        self.begin_move(format!("high ground, {top} or up"), 240, None)
    }

    /// Quickly to a spot, dropping further than usual: `hurt` is how many health points a fall may cost.
    pub fn jump_down(&self, spot: Pos, hurt: i32) -> bool {
        self.make_for(spot, 1, 3 + hurt, false, None, "down")
    }

    /// To a spot, facing someone all the way.
    pub fn reach(&self, spot: Pos, facing: Option<Vec3>) -> bool {
        self.make_for(spot, 0, 3, false, facing, "reach")
    }

    fn make_for(&self, to: Pos, range: i32, max_drop: i32, build: bool, facing: Option<Vec3>, name: &str) -> bool {
        let goal = Goal { reached: goal_near(to.x, Some(to.y), to.z, range), guess: guess_to(to.x, Some(to.y), to.z) };
        let mut trip = Trip::new(goal);
        trip.options.dig = false;
        trip.options.max_drop = max_drop;
        trip.options.longest = Duration::from_millis(60);
        trip.build = build;
        trip.look = facing.map(|p| Rc::new(move |bot: &Bot| Some(bot.face(vec3(p.x, p.y + 1.2, p.z)))) as Facing);
        self.moves.mover.go(self, trip);
        self.begin_move(format!("{name} {},{},{}", to.x, to.y, to.z), 400, None)
    }

    pub fn order_move(&self) {
        self.moves.ordered.set(true);
    }
}
