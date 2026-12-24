//! What a building plan looks like from above, for the console's map: all of it, or one layer. The page asks for a plan by
//! name once, and gets a number that its pictures go by.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};

use super::map::{colour_of, png_of};
use super::solid;
use crate::bot::build::{plans, site};
use crate::game::blueprint::Blueprint;
use crate::game::kind::kind_of;
use crate::proto::pos;

/// A plan nobody has looked at in this long is let go.
const IDLE: Duration = Duration::from_secs(300);
/// The most cells of all the plans we hold on to. The newest stays, however big.
const MOST_CELLS: usize = 100_000_000;

struct Held {
    id: u64,
    plan: Arc<Blueprint>,
    used: Instant,
}

/// The plans that pages are looking at. Reading a big one takes seconds, so it isn't done for every picture.
#[derive(Default)]
pub struct Previews {
    held: Mutex<VecDeque<Held>>,
}

fn cells(plan: &Blueprint) -> usize {
    plan.size.x as usize * plan.size.y as usize * plan.size.z as usize
}

impl Previews {
    fn held(&self) -> MutexGuard<'_, VecDeque<Held>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads a plan and tells about it. Its number changes with the file, so pictures may be kept for good.
    pub fn open(&self, folder: &Path, name: &str) -> Result<Value, String> {
        let (name, plan) = plans::read(folder, name)?;
        let about = std::fs::metadata(folder.join(&name)).map_err(|e| format!("{name} can't be read: {e}"))?;
        let mut hasher = DefaultHasher::new();
        let saved = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        (&name, about.len(), saved).hash(&mut hasher);
        // The page's numbers are exact up to 53 bits.
        let id = hasher.finish() >> 11;
        let s = plan.size;
        let told = json!({ "id": id, "name": name, "size": [s.x, s.y, s.z], "sunk": site::sunk_layers(&plan) });
        let mut held = self.held();
        held.retain(|h| h.id != id);
        held.push_front(Held { id, plan, used: Instant::now() });
        let mut sum = 0;
        let fits = held.iter().take_while(|h| {
            sum += cells(&h.plan);
            sum <= MOST_CELLS
        });
        let fits = fits.count().max(1);
        held.truncate(fits);
        Ok(told)
    }

    /// Lets go of what nobody looks at any more.
    pub fn tidy(&self) {
        self.held().retain(|h| h.used.elapsed() < IDLE);
    }

    fn plan(&self, id: u64) -> Option<Arc<Blueprint>> {
        let mut held = self.held();
        let found = held.iter_mut().find(|h| h.id == id)?;
        found.used = Instant::now();
        Some(found.plan.clone())
    }

    /// The outsides of a plan, or None in it if there's too much to it. None: we no longer hold that plan.
    pub fn faces(&self, id: u64) -> Option<Option<Vec<u8>>> {
        Some(solid::faces(&*self.plan(id)?))
    }

    /// The picture of a layer, counted from 0 at the bottom, or of the whole plan. None: we no longer hold that plan.
    pub fn picture(&self, id: u64, layer: Option<i32>) -> Option<Vec<u8>> {
        let plan = self.plan(id)?;
        let pixels = match layer {
            Some(y) if (0..plan.size.y).contains(&y) => layer_of(&plan, y),
            Some(_) => return None,
            None => top_of(&plan),
        };
        png_of(&pixels, plan.size.x, plan.size.z)
    }
}

/// The block in a cell, unless that's air or the plan says nothing about it.
fn block_at(plan: &Blueprint, x: i32, y: i32, z: i32) -> Option<u16> {
    plan.at(pos(x, y, z)).filter(|&s| kind_of(s).name != "air")
}

fn layer_of(plan: &Blueprint, y: i32) -> Vec<[u8; 4]> {
    let columns = (0..plan.size.z).flat_map(|z| (0..plan.size.x).map(move |x| (x, z)));
    columns.map(|(x, z)| block_at(plan, x, y, z).map_or([0; 4], |s| colour_of(s, 1.0))).collect()
}

/// Everything from above, with slopes shaded as on the map.
fn top_of(plan: &Blueprint) -> Vec<[u8; 4]> {
    let (wide, all) = (plan.size.x as usize, (plan.size.x * plan.size.z) as usize);
    let mut tops: Vec<Option<(u16, i32)>> = vec![None; all];
    // From the top down, a layer at a time, as that's how a plan lies in memory.
    for y in (0..plan.size.y).rev() {
        for (at, top) in tops.iter_mut().enumerate().filter(|t| t.1.is_none()) {
            *top = block_at(plan, (at % wide) as i32, y, (at / wide) as i32).map(|s| (s, y));
        }
    }
    let shade = |at: usize| {
        let Some((state, height)) = tops[at] else { return [0; 4] };
        let north = at.checked_sub(wide).and_then(|n| tops[n]).map_or(height, |n| n.1);
        colour_of(
            state,
            if north == height {
                0.88
            } else if height > north {
                1.0
            } else {
                0.74
            },
        )
    };
    (0..all).map(shade).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;

    fn named(name: &str) -> u16 {
        data().block(name).unwrap().state
    }

    #[test]
    fn shows_the_top_and_each_layer() {
        let mut plan = Blueprint::new(pos(3, 2, 2));
        plan.set(pos(0, 0, 0), named("stone"));
        plan.set(pos(1, 0, 0), named("stone"));
        plan.set(pos(1, 1, 0), named("gold_block"));
        plan.set(pos(2, 1, 1), named("air"));
        let (low, high, top) = (layer_of(&plan, 0), layer_of(&plan, 1), top_of(&plan));
        let (stone, gold) = (colour_of(named("stone"), 1.0), colour_of(named("gold_block"), 1.0));
        assert_eq!((low[0], low[1], low[2]), (stone, stone, [0; 4]));
        assert_eq!((high[0], high[1], high[5]), ([0; 4], gold, [0; 4]), "air is left out");
        assert_eq!((top[0], top[1]), (colour_of(named("stone"), 0.88), colour_of(named("gold_block"), 0.88)));
        assert!(top[2..].iter().all(|p| *p == [0; 4]));
    }

    #[test]
    fn holds_a_plan_for_its_pictures() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let previews = Previews::default();
        let told = previews.open(&folder, "hut-2").unwrap();
        let id = told["id"].as_u64().unwrap();
        assert_eq!((&told["name"], &told["size"][0]), (&json!("hut-2.schem"), &json!(4)));
        assert_eq!(previews.open(&folder, "hut-2.schem").unwrap()["id"], id);
        assert_eq!(previews.held().len(), 1);
        assert!(previews.picture(id, None).is_some() && previews.picture(id, Some(0)).is_some());
        assert!(previews.picture(id, Some(-1)).is_none() && previews.picture(id, Some(500)).is_none());
        assert!(previews.picture(id + 1, None).is_none() && previews.open(&folder, "../../Cargo.toml").is_err());
    }
}
