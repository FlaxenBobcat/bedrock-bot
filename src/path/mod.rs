pub mod ladders;
pub mod router;
pub mod stairs;
pub mod vehicle;

use std::rc::Rc;

use crate::proto::Pos;
use router::STEP;

/// Whether a feet block is within `range` blocks of a place, and about as high if the height is given.
pub fn goal_near(x: i32, y: Option<i32>, z: i32, range: i32) -> Rc<dyn Fn(Pos) -> bool> {
    Rc::new(move |p| (p.x - x).abs() <= range && (p.z - z).abs() <= range && y.is_none_or(|y| (p.y - y).abs() <= 1))
}

/// Ticks left to a place, at a run.
pub fn guess_to(x: i32, y: Option<i32>, z: i32) -> Rc<dyn Fn(Pos) -> f64> {
    Rc::new(move |p| {
        let (dx, dz) = (f64::from((p.x - x).abs()), f64::from((p.z - z).abs()));
        (dx.max(dz) + 0.414 * dx.min(dz) + y.map_or(0.0, |y| f64::from((p.y - y).abs()) * 0.8)) * STEP
    })
}
