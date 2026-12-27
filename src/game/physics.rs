//! Works out where the bot will be after each tick, the way the game does: momentum, gravity, jumping and bumping into
//! blocks. The server does its own sums and corrects us when we differ by more than half a block, so the closer this
//! is, the better the bot knows where its feet really are.

use std::sync::LazyLock;

use super::data::data;
use super::kind::{Kind, boxes_at, kind_of};
use super::world::World;
use crate::proto::{Vec3, pos, vec3};

/// How high the eyes are. The game gives positions at that height.
pub const EYE: f64 = 1.62;
pub const HALF_WIDTH: f64 = 0.3;
const HEIGHT: f64 = 1.8;
/// Lying flat in the water.
const FLAT_HEIGHT: f64 = 0.6;
const GRAVITY: f64 = 0.08;
/// The pull downwards in water, measured on a real server.
const SINKING: f64 = 0.005;
const JUMP: f64 = 0.42;
const SPRINT_JUMP_BOOST: f64 = 0.2;
/// How thick the top of scaffolding is, and how fast we go up and down in it.
const FRAME_TOP: f64 = 0.125;
const FRAME_UP: f64 = 0.15;
const FRAME_DOWN: f64 = 0.15;
const STEP_HEIGHT: f64 = 0.5625;
const WALK: f64 = 0.1;
const SPRINT: f64 = 0.13;
const EPS: f64 = 1e-4;

/// What a body bumps into.
pub trait Ground {
    fn kind(&self, x: i32, y: i32, z: i32) -> Option<&'static Kind>;
}

impl Ground for World {
    fn kind(&self, x: i32, y: i32, z: i32) -> Option<&'static Kind> {
        World::kind(self, x, y, z)
    }
}

/// Nothing anywhere: for asking where a jump would go.
pub struct OpenAir;

impl Ground for OpenAir {
    fn kind(&self, _: i32, _: i32, _: i32) -> Option<&'static Kind> {
        static AIR: LazyLock<&'static Kind> = LazyLock::new(|| kind_of(data().block("air").expect("the game has air").state));
        Some(*AIR)
    }
}

/// The way we push, on the level: x and z, of any length.
pub type Push = (f64, f64);

#[derive(Clone, Copy, Debug)]
pub struct Effort {
    pub jump: bool,
    pub sprint: bool,
    /// Holding jump in water.
    pub floating: bool,
    /// Sneaking in water.
    pub diving: bool,
    /// Sneaking on a ladder or a vine.
    pub holding: bool,
    /// The server has us lying flat in the water, as there's no room to stand.
    pub flat: bool,
    /// Below 1 while sneaking or using something.
    pub slow: f64,
}

impl Default for Effort {
    fn default() -> Self {
        Effort { jump: false, sprint: false, floating: false, diving: false, holding: false, flat: false, slow: 1.0 }
    }
}

#[derive(Clone, Copy)]
struct Area {
    from: [f64; 3],
    to: [f64; 3],
}

fn area(p: [f64; 3], height: f64) -> Area {
    Area { from: [p[0] - HALF_WIDTH, p[1], p[2] - HALF_WIDTH], to: [p[0] + HALF_WIDTH, p[1] + height, p[2] + HALF_WIDTH] }
}

fn floor(v: f64) -> i32 {
    v.floor() as i32
}

#[derive(Clone, Debug)]
pub struct Body {
    pub vel: Vec3,
    pub on_ground: bool,
}

impl Default for Body {
    fn default() -> Self {
        Body { vel: Vec3::default(), on_ground: true }
    }
}

impl Body {
    /// Solid boxes touching an area. `on`: how high our feet are, if we stand on scaffolding rather than go down through it.
    fn boxes(ground: &impl Ground, a: &Area, on: Option<f64>, found: &mut Vec<Area>) {
        found.clear();
        for x in floor(a.from[0])..=floor(a.to[0]) {
            for z in floor(a.from[2])..=floor(a.to[2]) {
                // Fences reach up from the block below.
                for y in floor(a.from[1]) - 1..=floor(a.to[1]) {
                    let Some(k) = ground.kind(x, y, z) else { continue };
                    if k.frame {
                        // Only its top is there, and only from above.
                        let (x, top, z) = (f64::from(x), f64::from(y + 1), f64::from(z));
                        if on.is_some_and(|feet| feet >= top - EPS) {
                            found.push(Area { from: [x, top - FRAME_TOP, z], to: [x + 1.0, top, z + 1.0] });
                        }
                        continue;
                    }
                    if k.door.is_none() && !(k.bulk || k.name == "ladder") {
                        continue;
                    }
                    let corner = [f64::from(x), f64::from(y), f64::from(z)];
                    boxes_at(
                        |p| ground.kind(p.x, p.y, p.z),
                        k,
                        pos(x, y, z),
                        |b| {
                            found.push(Area { from: std::array::from_fn(|i| corner[i] + b[i]), to: std::array::from_fn(|i| corner[i] + b[i + 3]) });
                        },
                    );
                }
            }
        }
    }

    /// Moves the feet by `d`, stopping at blocks. Returns where they end up.
    fn slide(ground: &impl Ground, p: [f64; 3], height: f64, d: [f64; 3], sinks: bool, boxes: &mut Vec<Area>) -> [f64; 3] {
        let mut a = area(p, height);
        for i in 0..3 {
            a.from[i] += d[i].min(0.0);
            a.to[i] += d[i].max(0.0);
        }
        Body::boxes(ground, &a, (!sinks).then_some(p[1]), boxes);
        let mut at = p;
        for axis in [1, 0, 2] {
            let mut by = d[axis];
            let me = area(at, height);
            for b in &*boxes {
                if (0..3).any(|o| o != axis && (me.to[o] <= b.from[o] + EPS || me.from[o] >= b.to[o] - EPS)) {
                    continue;
                }
                if by > 0.0 && b.from[axis] >= me.to[axis] - EPS {
                    by = by.min((b.from[axis] - me.to[axis]).max(0.0));
                }
                if by < 0.0 && b.to[axis] <= me.from[axis] + EPS {
                    by = by.max((b.to[axis] - me.from[axis]).min(0.0));
                }
            }
            at[axis] += by;
        }
        at
    }

    /// Where we'd come down if we pushed this way for the rest of the jump, counting only as far as feet height `y`, and in
    /// how many ticks.
    pub fn landing(&self, ground: &impl Ground, from: Vec3, push: Option<Push>, sprint: bool, y: f64) -> (Vec3, i64) {
        self.landing_after(ground, from, push, i64::MAX, sprint, y)
    }

    /// The same if we stop pushing after so many ticks.
    pub fn landing_after(&self, ground: &impl Ground, from: Vec3, push: Option<Push>, pushes: i64, sprint: bool, y: f64) -> (Vec3, i64) {
        let mut ghost = Body { vel: self.vel, on_ground: false };
        let (mut p, mut ticks) = (from, 0);
        while ticks < 60 {
            ticks += 1;
            p = ghost.step(ground, p, push.filter(|_| ticks <= pushes), Effort { sprint, ..Default::default() });
            if ghost.on_ground || ghost.vel.y < 0.0 && p.y - EYE <= y {
                break;
            }
        }
        (p, ticks)
    }

    /// One tick. `from` and what's returned are at the height of the eyes.
    pub fn step(&mut self, ground: &impl Ground, from: Vec3, push: Option<Push>, how: Effort) -> Vec3 {
        let p = [from.x, from.y - EYE, from.z];
        let Some(below) = ground.kind(floor(p[0]), floor(p[1] - 0.1), floor(p[2])) else {
            // We don't have the map here: stay put and let the server say.
            self.vel = Vec3::default();
            return from;
        };
        let (px, pz) = push.unwrap_or_default();
        let len = px.hypot(pz);
        let (ux, uz) = if len > 1e-6 { (px / len, pz / len) } else { (0.0, 0.0) };
        let within = ground.kind(floor(p[0]), floor(p[1] + 0.4), floor(p[2]));
        let hot = within.is_some_and(|k| k.lava);
        let wet = hot || within.is_some_and(|k| k.water);
        let grounded = self.on_ground;

        let slip = match grounded {
            true if below.name == "ice" || below.name.ends_with("_ice") => 0.98,
            true => 0.6,
            false => 1.0,
        };
        let drag = if hot {
            0.5
        } else if wet {
            0.8
        } else {
            slip * 0.91
        };
        let speed = if how.sprint { SPRINT } else { WALK } * how.slow;
        let force = if wet {
            0.02
        } else if grounded {
            speed * 0.98 * (0.546f64 / (slip * 0.91)).powi(3)
        } else {
            (if how.sprint { 0.026 } else { 0.02 }) * 0.98 * how.slow
        };

        let in_frame = ground.kind(floor(p[0]), floor(p[1]), floor(p[2])).is_some_and(|k| k.frame);
        let mut v = [self.vel.x, self.vel.y, self.vel.z];
        if wet {
            if how.jump || how.floating {
                v[1] += 0.04;
            } else if how.diving {
                v[1] -= 0.04;
            }
        } else if how.jump && grounded && !in_frame {
            v[1] = JUMP;
            if how.sprint {
                v[0] += ux * SPRINT_JUMP_BOOST;
                v[2] += uz * SPRINT_JUMP_BOOST;
            }
        }
        v[0] += ux * force;
        v[2] += uz * force;

        // On a ladder or a vine we slide down slowly, unless we hold on.
        let rung = ground.kind(floor(p[0]), floor(p[1]), floor(p[2])).is_some_and(|k| k.climb);
        if rung {
            v[0] = v[0].clamp(-0.15, 0.15);
            v[2] = v[2].clamp(-0.15, 0.15);
            v[1] = v[1].max(if how.holding { 0.0 } else { -0.15 });
        }
        // In scaffolding jumping takes us up and sneaking down.
        let at = |up: f64| ground.kind(floor(p[0]), floor(p[1] + up), floor(p[2])).is_some_and(|k| k.frame);
        let framed = at(0.0) || how.holding && at(-0.1);
        if framed {
            v[1] = if how.jump { FRAME_UP } else if how.holding { -FRAME_DOWN } else { v[1].max(-0.15) };
        }
        let height = if how.flat { FLAT_HEIGHT } else { HEIGHT };
        let mut boxes = Vec::new();
        let mut at = Body::slide(ground, p, height, v, how.holding, &mut boxes);
        // Walk up slabs and stairs without jumping.
        let short = |at: [f64; 3], v: [f64; 3], i: usize| (at[i] - p[i] - v[i]).abs() > EPS;
        if (short(at, v, 0) || short(at, v, 2)) && grounded && v[1] <= 0.0 {
            let up = Body::slide(ground, p, height, [0.0, STEP_HEIGHT, 0.0], how.holding, &mut boxes);
            let over = Body::slide(ground, up, height, [v[0], 0.0, v[2]], how.holding, &mut boxes);
            let down = Body::slide(ground, over, height, [0.0, p[1] - over[1], 0.0], how.holding, &mut boxes);
            let far = |q: [f64; 3]| (q[0] - p[0]).hypot(q[2] - p[2]);
            if far(down) > far(at) + EPS {
                at = down;
            }
        }
        let (bumped_x, bumped_z, stopped) = (short(at, v, 0), short(at, v, 2), short(at, v, 1));
        // Pushing against the bank lifts a swimmer out of the water.
        let hop = (bumped_x || bumped_z) && wet && {
            let lifted = area([p[0] + v[0], at[1] + 0.6, p[2] + v[2]], height);
            Body::boxes(ground, &lifted, None, &mut boxes);
            !boxes.iter().any(|b| (0..3).all(|i| b.from[i] < lifted.to[i] && b.to[i] > lifted.from[i]))
        };
        if bumped_x {
            v[0] = 0.0;
        }
        if bumped_z {
            v[2] = 0.0;
        }
        self.on_ground = stopped && v[1] <= 0.0;
        if stopped {
            v[1] = 0.0;
        }
        if rung && !framed && (bumped_x || bumped_z || how.jump) {
            v[1] = 0.2;
        }
        v[1] = if hot {
            v[1] * 0.5 - GRAVITY / 4.0
        } else if wet {
            v[1] * 0.8 - SINKING
        } else {
            (v[1] - GRAVITY) * 0.98
        };
        if hop {
            v[1] = 0.3;
        }
        self.vel = vec3(v[0] * drag, v[1], v[2] * drag);
        vec3(at[0], at[1] + EYE, at[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ladder without end.
    struct Shaft;

    impl Ground for Shaft {
        fn kind(&self, x: i32, _: i32, z: i32) -> Option<&'static Kind> {
            Some(kind_of(data().block(if (x, z) == (0, 0) { "ladder" } else { "air" })?.state))
        }
    }

    /// Solid up to a height of 50.
    struct Plain;

    impl Ground for Plain {
        fn kind(&self, _: i32, y: i32, _: i32) -> Option<&'static Kind> {
            Some(kind_of(data().block(if y < 50 { "stone" } else { "air" })?.state))
        }
    }

    #[test]
    fn says_when_and_where_a_fall_ends() {
        let body = Body { vel: Vec3::default(), on_ground: false };
        let from = vec3(0.5, 60.0 + EYE, 0.5);
        let (straight, ticks) = body.landing(&Plain, from, None, false, 0.0);
        assert!((straight.y - 50.0 - EYE).abs() < 0.01 && (straight.x, straight.z) == (0.5, 0.5));
        let mut ghost = Body { vel: Vec3::default(), on_ground: false };
        assert!((1..ticks).fold(from, |p, _| ghost.step(&Plain, p, None, Effort::default())).y > straight.y);
        let (steered, _) = body.landing(&Plain, from, Some((1.0, 0.0)), true, 0.0);
        assert!(steered.x > 1.5);
        // No further than the height we ask for.
        assert!(body.landing(&Plain, from, None, false, 55.0).1 < ticks);
    }

    #[test]
    fn a_ladder_holds_whoever_sneaks() {
        let top = vec3(0.5, 50.0 + EYE, 0.5);
        let after_two_seconds = |holding| {
            let mut body = Body::default();
            (0..40).fold(top, |p, _| body.step(&Shaft, p, None, Effort { holding, ..Default::default() })).y
        };
        assert_eq!(after_two_seconds(true), top.y);
        assert!(after_two_seconds(false) < top.y - 5.0);
    }

    /// Scaffolding 10 high on a floor of rock.
    struct Tower;

    impl Ground for Tower {
        fn kind(&self, x: i32, y: i32, z: i32) -> Option<&'static Kind> {
            let name = if y < 50 { "stone" } else if (x, z) == (0, 0) && y < 60 { "scaffolding" } else { "air" };
            Some(kind_of(data().block(name)?.state))
        }
    }

    #[test]
    fn scaffolding_is_climbed_by_jumping_and_left_by_sneaking() {
        let mut body = Body::default();
        let mut go = |p: Vec3, ticks: usize, how: Effort| (0..ticks).fold(p, |p, _| body.step(&Tower, p, None, how));
        let feet = |p: Vec3| p.y - EYE;
        let (up, still, down) = (Effort { jump: true, ..Default::default() }, Effort::default(), Effort { holding: true, ..Default::default() });
        // As measured on a real server: 0.15 of a block a tick, both ways.
        let p = go(vec3(0.5, 50.0 + EYE, 0.5), 10, up);
        assert!((feet(p) - 51.5).abs() < 0.01);
        let p = go(p, 20, still);
        assert!((feet(p) - 51.0).abs() < 0.01, "on the one below");
        let p = go(p, 60, up);
        let p = go(p, 20, still);
        assert!((feet(p) - 60.0).abs() < 0.01, "on top");
        assert!((feet(go(p, 20, down)) - 57.0).abs() < 0.01);
    }
}
