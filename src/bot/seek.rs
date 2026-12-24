//! Following someone who's out of sight: on to where they were last seen, and then a look around from there.

use std::rc::Rc;

use super::Bot;
use super::course::Target;
use super::entities::Player;
use super::script::Step;
use super::walk::flat;
use crate::proto::Vec3;

/// How far past where we lost them we look: on the way they were going, then to either side of it.
const ON: f64 = 32.0;
const ASIDE: f64 = 24.0;
/// This near the last spot we've been there.
const THERE: f64 = 3.0;
/// Ticks for each of those looks.
const EACH: i64 = 400;

#[derive(Clone, Copy, Debug)]
pub(super) struct Search {
    last: Vec3,
    leg: usize,
    since: i64,
}

fn spots(last: Vec3, heading: (f64, f64)) -> [(f64, f64); 3] {
    let (x, z) = if heading == (0.0, 0.0) { (1.0, 0.0) } else { heading };
    [(last.x + ON * x, last.z + ON * z), (last.x - ASIDE * z, last.z + ASIDE * x), (last.x + ASIDE * z, last.z - ASIDE * x)]
}

impl Bot {
    /// The step towards finding someone out of sight. None: we aren't where they were yet, so follow as always.
    pub(super) fn seek(self: &Rc<Self>, p: &Player) -> Option<Option<Step>> {
        let tick = self.tick.get();
        let search = match self.course.search.get() {
            Some(search) if flat(search.last, p.pos) < 1.0 => search,
            _ if flat(p.pos, self.position.get()) > THERE => return None,
            _ => {
                self.log(format!("Looking around for {}", p.name));
                let search = Search { last: p.pos, leg: 0, since: tick };
                self.look_from(search, p);
                return Some(self.walk_step());
            }
        };
        let spots = spots(search.last, self.course.heading.get());
        if search.leg >= spots.len() {
            return Some(None);
        }
        let is_over = self.course.target().is_none_or(|t| self.is_at(&t)) || tick - search.since > EACH;
        if is_over {
            self.look_from(Search { leg: search.leg + 1, since: tick, ..search }, p);
        }
        Some(self.walk_step())
    }

    /// Sets out for the next spot to look from, or gives up and waits.
    fn look_from(&self, search: Search, p: &Player) {
        self.course.search.set(Some(search));
        self.mover.stop();
        match spots(search.last, self.course.heading.get()).get(search.leg) {
            Some(&(x, z)) => self.course.head_for(Target::place(x, None, z, p.name.clone()), self.tick.get()),
            None => {
                self.say(format!("I've lost sight of you, {}. I'll wait here.", p.name));
                return self.course.drop_target();
            }
        }
        self.set_out();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    #[test]
    fn looks_on_the_way_they_went_first() {
        let [on, left, right] = spots(vec3(10.0, 64.0, 10.0), (0.0, 1.0));
        assert_eq!(on, (10.0, 42.0));
        assert_eq!(left, (-14.0, 10.0));
        assert_eq!(right, (34.0, 10.0));
        assert_eq!(spots(vec3(0.0, 0.0, 0.0), (0.0, 0.0))[0], (32.0, 0.0), "no way seen");
    }
}
