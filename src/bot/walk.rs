//! Walking from one block to the next and jumping gaps, and short routes that are worked out at once.

use std::time::Duration;

use super::Bot;
use super::script::{Look, Step};
use crate::game::physics::EYE;
use crate::path::router::{Gap, Goal, Options, Route, Search, Turn};
use crate::path::{goal_near, guess_to};
use crate::proto::{Pos, Vec3, pos, vec3};

/// Blocks per tick: walking, sprinting and in water.
pub const WALK_SPEED: f64 = 0.2158;
const SPRINT_SPEED: f64 = 0.2806;
const SWIM_SPEED: f64 = 0.1;
/// Jump when the bot's centre is this close to a step's edge.
const JUMP_EDGE_DISTANCE: f64 = 0.55;
/// Jump a gap once the bot's centre is this far past the take-off block's centre. The body hangs 0.3 over the edge
/// before it falls, so at 0.5 (the edge) there's still time for one more tick of movement.
const GAP_JUMP_AT: f64 = 0.4;
/// How long a short route may take to work out. The bot can't do anything else meanwhile.
const AT_ONCE: Duration = Duration::from_millis(3);
const MAX_DROP: i32 = 3;

/// The yaw to look along a direction on the level.
pub fn heading(dx: f64, dz: f64) -> f64 {
    (-dx).atan2(dz).to_degrees()
}

pub fn flat(a: Vec3, b: Vec3) -> f64 {
    (a.x - b.x).hypot(a.z - b.z)
}

pub fn distance(a: Vec3, b: Vec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// The middle of a block.
pub fn middle(p: Pos) -> Vec3 {
    vec3(f64::from(p.x) + 0.5, f64::from(p.y) + 0.5, f64::from(p.z) + 0.5)
}

/// The block a player's feet are in, from a position at eye level.
pub fn feet_of(eyes: Vec3) -> Pos {
    pos(eyes.x.floor() as i32, (eyes.y - EYE + 0.05).floor() as i32, eyes.z.floor() as i32)
}

/// How far a number is outside of a block's side.
fn outside(p: f64, side: i32) -> f64 {
    (f64::from(side) - p).max(p - f64::from(side) - 1.0).max(0.0)
}

/// How far a point is from the nearest edge of a block, on the level.
pub fn to_edge(from: Vec3, block: Pos) -> f64 {
    outside(from.x, block.x).hypot(outside(from.z, block.z))
}

impl Bot {
    /// The direction to look at a point from where we are.
    pub fn face(&self, p: Vec3) -> Look {
        let me = self.position.get();
        let (dx, dy, dz) = (p.x - me.x, p.y - me.y, p.z - me.z);
        Look { yaw: heading(dx, dz), pitch: -dy.atan2(dx.hypot(dz)).to_degrees() }
    }

    /// Straight towards a point, looking that way.
    pub fn head_for(&self, x: f64, z: f64, jump: bool, speed: f64) -> Step {
        let me = self.position.get();
        let (dx, dz) = (x - me.x, z - me.z);
        let far = dx.hypot(dz);
        if far < 1e-6 {
            return Step { push: Some((0.0, 0.0)), jump, ..Default::default() };
        }
        let step = if self.in_water() { SWIM_SPEED } else { speed }.min(far);
        Step { push: Some((dx / far * step, dz / far * step)), look: Some(Look { yaw: heading(dx, dz), pitch: 0.0 }), jump, ..Default::default() }
    }

    /// One tick of the way to the next block of a route, from the one before it.
    pub fn walk_to(&self, to: Pos, from: Pos, gap: Option<Gap>) -> Step {
        let me = self.position.get();
        let (cx, cz) = (f64::from(to.x) + 0.5, f64::from(to.z) + 0.5);
        let Some(gap) = gap else {
            // Jump when the next point is a block up and we're about to touch its edge. Measured to the block's nearest
            // edge, not its centre: the body is 0.6 wide, so it meets the block 0.3 before the edge.
            let jump = f64::from(to.y) > me.y - EYE + 0.5 && to_edge(me, to) < JUMP_EDGE_DISTANCE;
            return self.head_for(cx, cz, jump, WALK_SPEED);
        };
        // Run straight at the landing spot and jump as the body reaches the edge of the take-off block.
        let (dx, dz) = (f64::from(to.x - from.x), f64::from(to.z - from.z));
        let len = if dx == 0.0 && dz == 0.0 { 1.0 } else { dx.hypot(dz) };
        let (ux, uz) = (dx / len, dz / len);
        // How far past the take-off block's centre we are, along each axis we're moving. The bot falls once either one
        // passes 0.8 (centre to edge, plus half the body), so that's the deadline, also on diagonal jumps.
        let past_centre = |p: f64, from: i32, u: f64| if u == 0.0 { f64::NEG_INFINITY } else { (p - f64::from(from) - 0.5) * u.signum() };
        let along = past_centre(me.x, from.x, ux).max(past_centre(me.z, from.z, uz));
        let body = self.body.borrow();
        // For the longest jumps wait for the last tick on the edge.
        let pace = (body.vel.x * ux + body.vel.z * uz).abs() + 0.127;
        let jump = (GAP_JUMP_AT..0.8).contains(&along) && (!gap.far || along + pace >= 0.79);
        let mut step = self.head_for(cx, cz, jump, if gap.sprint { SPRINT_SPEED } else { WALK_SPEED });
        step.sprint = gap.sprint;
        if !body.on_ground && along > GAP_JUMP_AT {
            // In the air: steer so that we come down on the landing block, not past it.
            let world = self.world.borrow();
            let past = |push, sprint| {
                let (p, _) = body.landing(&*world, me, push, sprint, f64::from(to.y));
                (p.x - cx) * ux + (p.z - cz) * uz
            };
            if past(step.push, step.sprint) > 0.1 {
                step.sprint = false;
                step.push = (past(None, false) > 0.1).then_some((-ux * WALK_SPEED, -uz * WALK_SPEED));
            }
        }
        step
    }

    /// Where the bot ends up after moving sideways from a feet block to the column next to it: the new height of its
    /// feet, or nothing if it can't.
    pub fn side_step(&self, from: Pos, x: i32, z: i32) -> Option<i32> {
        let world = self.world.borrow();
        let fits = |y| world.stand(x, y, z) || world.float(x, y, z);
        let y = from.y;
        if fits(y) {
            return Some(y);
        }
        if world.stand(x, y + 1, z) && world.passable(from.x, y + 2, from.z) {
            return Some(y + 1);
        }
        if !world.passable(x, y, z) || !world.passable(x, y + 1, z) {
            return None;
        }
        for drop in 1..=MAX_DROP {
            if fits(y - drop) {
                return Some(y - drop);
            }
            if !world.passable(x, y - drop, z) {
                return None;
            }
        }
        None
    }

    /// A route to within `range` blocks of a place, or as near as it gets, for short ways in a hurry.
    pub fn short_route(&self, start: Pos, x: i32, y: Option<i32>, z: i32, range: i32) -> Option<Route> {
        let goal = Goal { reached: goal_near(x, y, z, range), guess: guess_to(x, y, z) };
        let mut search = Search::new(start, goal, Options { longest: AT_ONCE, ..Default::default() }, std::rc::Rc::new(|_| f64::INFINITY));
        loop {
            if let Turn::Done(route) = search.run(&self.world.borrow(), &self.life.own.borrow(), AT_ONCE) {
                return route;
            }
        }
    }
}
