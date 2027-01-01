//! The buildings we've begun or finished, kept in a file that the bots of one program share: nobody digs into one, and a
//! build that was broken off goes on where it was.

use std::cell::Ref;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::life::Watched;
use crate::game::cuboid::Cuboid;
use crate::path::stairs::Stairs;
use crate::proto::{Pos, pos};

/// How far off a build that was broken off may be, and a finished one that's to be looked over.
const RESUME: f64 = 150.0;
const REPAIR: f64 = 48.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Building {
    /// The file or the shape it's built from.
    pub plan: String,
    /// The same spot on another server is something else.
    pub server: String,
    pub dimension: i32,
    /// Its lowest corner, and how far it goes each way.
    pub at: [i32; 3],
    pub size: [i32; 3],
    pub done: bool,
    /// For a shape, the way whoever ordered it looked: 0 south, 1 west, 2 north, 3 east.
    #[serde(default)]
    pub turn: u8,
    /// The first height above the ground around it, as it was at the start. Below it only the rooms are dug out. None: it
    /// hasn't been looked at, or it's a shape.
    #[serde(default)]
    pub ground: Option<i32>,
    /// Older files have only coordinates in "temps". Those aren't proof that a block still belongs to us.
    #[serde(default, rename = "temporary_blocks")]
    pub temps: Vec<Temporary>,
    /// The pieces of ground of a wide building that have been looked over for what somebody built.
    #[serde(default)]
    pub checked: Vec<usize>,
    /// Where the chests with what's been dug out are, once there are any.
    #[serde(default)]
    pub yard: Option<Yard>,
    /// The stairs down into the pit that everybody uses, once there are any.
    #[serde(default)]
    pub stairs: Option<Stairs>,
    /// Whether no layers are begun before those below are done. Not where most of it stood already when we came: there's
    /// a little to do everywhere then, and we'd all be waiting for the last block of each.
    #[serde(default)]
    pub in_turn: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Temporary {
    pub at: [i32; 3],
    pub block: String,
}

impl Temporary {
    pub fn pos(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }

    pub fn matches(&self, name: &str) -> bool {
        self.block == name && (crate::game::kind::is_prop(name) || name == "ladder")
    }
}

/// Apply only what changed since this builder last read the list. Don't bring back a block a teammate has removed.
fn merge_temps(before: &[Temporary], now: Vec<Temporary>, latest: &mut Vec<Temporary>) {
    let before: BTreeMap<_, _> = before.iter().map(|t| (t.at, t.block.as_str())).collect();
    let mut left: BTreeMap<_, _> = latest.drain(..).map(|t| (t.at, t)).collect();
    let now: BTreeMap<_, _> = now.into_iter().map(|t| (t.at, t)).collect();
    left.retain(|at, t| now.contains_key(at) || before.get(at).copied() != Some(t.block.as_str()));
    for (at, t) in now {
        if before.get(&at).copied() != Some(t.block.as_str()) {
            left.insert(at, t);
        }
    }
    *latest = left.into_values().collect();
}

/// The chests beside a site: rows of them that go out from the building.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Yard {
    /// Where the row in the middle begins, by the building.
    pub at: [i32; 3],
    /// Which way is away from the building, along x and z.
    pub out: [i32; 2],
    /// Whether the chests stand in walls. Older yards have single ones, with a block between any two.
    #[serde(default)]
    pub walls: bool,
}

impl Yard {
    pub fn pos(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }
}

impl Building {
    pub fn origin(&self) -> Pos {
        pos(self.at[0], self.at[1], self.at[2])
    }

    pub fn area(&self) -> Cuboid {
        Cuboid::new(self.origin(), pos(self.size[0], self.size[1], self.size[2]))
    }

    fn is_the_same(&self, other: &Building) -> bool {
        (&self.plan, &self.server, self.dimension, self.at) == (&other.plan, &other.server, other.dimension, other.at)
    }
}

/// Puts a building on the list, in place of what was known of it. What other bots have found out meanwhile stays.
fn put(list: &mut Vec<Building>, mut new: Building) {
    if let Some(old) = list.iter().find(|b| b.is_the_same(&new)) {
        // Only save_temps knows which blocks have actually gone.
        new.temps.clone_from(&old.temps);
        new.yard = old.yard.or(new.yard);
        new.stairs = old.stairs.clone().or(new.stairs);
        new.checked.extend(old.checked.iter().copied());
        new.checked.sort_unstable();
        new.checked.dedup();
    }
    list.retain(|b| !b.is_the_same(&new));
    list.push(new);
}

/// The one to go on with: at a given place, or else the nearest that's begun, or one that's finished close by. `is_it`:
/// whether a building of that name is what's asked for.
pub fn find<'a>(
    list: &'a [Building],
    is_it: impl Fn(&str) -> bool,
    server: &str,
    dimension: i32,
    near: Pos,
    at: Option<Pos>,
) -> Option<&'a Building> {
    let ours = list.iter().filter(|b| is_it(&b.plan) && b.server == server && b.dimension == dimension);
    if let Some(at) = at {
        return ours.into_iter().find(|b| b.origin() == at);
    }
    let away = |b: &Building| {
        let m = b.area().middle();
        f64::from(m.x - near.x).hypot(f64::from(m.z - near.z))
    };
    let within = |b: &&Building| away(b) <= if b.done { REPAIR } else { RESUME };
    ours.filter(within).min_by(|a, b| a.done.cmp(&b.done).then(away(a).total_cmp(&away(b))))
}

/// One writer at a time, or one bot's news would undo another's.
static WRITING: Mutex<()> = Mutex::new(());

pub struct Register {
    file: PathBuf,
    watched: Watched<Vec<Building>>,
}

impl Register {
    pub fn new(file: PathBuf) -> Register {
        Register { watched: Watched::new(Some(file.clone())), file }
    }

    pub fn all(&self) -> Ref<'_, Vec<Building>> {
        // No file means no buildings: whoever deletes it wants them forgotten.
        self.watched.look(|text| if text.trim().is_empty() { Some(Vec::new()) } else { serde_json::from_str(text).ok() })
    }

    pub fn save(&self, building: Building) -> std::io::Result<()> {
        self.change(|list| put(list, building))
    }

    /// A builder can only retire the scaffolding it knew about. Another may have recorded more meanwhile.
    pub fn save_temps(&self, site: &mut Building, temps: Vec<Temporary>) -> std::io::Result<()> {
        let mut saved = None;
        self.change(|list| {
            if let Some(known) = list.iter_mut().find(|b| b.is_the_same(site)) {
                merge_temps(&site.temps, temps, &mut known.temps);
                saved = Some(known.temps.clone());
            }
        })?;
        if let Some(saved) = saved {
            site.temps = saved;
        }
        Ok(())
    }

    /// Writes down how high the ground is around a building, unless another bot already has. Returns what's written.
    pub fn settle_ground(&self, building: &Building, ground: i32) -> std::io::Result<i32> {
        let mut settled = ground;
        self.change(|list| {
            if let Some(known) = list.iter_mut().find(|b| b.is_the_same(building)) {
                settled = *known.ground.get_or_insert(ground);
            }
        })?;
        Ok(settled)
    }

    /// The same for where its chests go.
    pub fn settle_yard(&self, building: &Building, yard: Yard) -> std::io::Result<Yard> {
        let mut settled = yard;
        self.change(|list| {
            if let Some(known) = list.iter_mut().find(|b| b.is_the_same(building)) {
                settled = *known.yard.get_or_insert(yard);
            }
        })?;
        Ok(settled)
    }

    /// The same for its stairs.
    pub fn settle_stairs(&self, building: &Building, stairs: Stairs) -> std::io::Result<Stairs> {
        let mut settled = stairs;
        self.change(|list| {
            if let Some(known) = list.iter_mut().find(|b| b.is_the_same(building)) {
                settled = known.stairs.get_or_insert_with(|| settled.clone()).clone();
            }
        })?;
        Ok(settled)
    }

    /// Writes down that its stairs can be used.
    pub fn open_stairs(&self, building: &Building) -> std::io::Result<()> {
        self.change(|list| list.iter_mut().filter(|b| b.is_the_same(building)).filter_map(|b| b.stairs.as_mut()).for_each(|s| s.done = true))
    }

    /// What's written down of a building now, by us or by another bot.
    pub fn latest(&self, building: &Building) -> Option<Building> {
        self.all().iter().find(|b| b.is_the_same(building)).cloned()
    }

    /// Takes a building off the list again, such as one that turned out to be on somebody's land before any of it stood.
    pub fn forget(&self, building: &Building) -> std::io::Result<()> {
        self.change(|list| list.retain(|b| !b.is_the_same(building)))
    }

    fn change(&self, how: impl FnOnce(&mut Vec<Building>)) -> std::io::Result<()> {
        let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        // A file we can't make sense of isn't written over: that would forget every building in it.
        let mut list: Vec<Building> = if text.trim().is_empty() { Vec::new() } else { serde_json::from_str(&text)? };
        how(&mut list);
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        crate::replace_file(&self.file, serde_json::to_string(&list)?)?;
        self.watched.forget();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hut(at: [i32; 3], done: bool) -> Building {
        let (plan, server) = ("hut.schem".into(), "127.0.0.1:19132".into());
        Building { plan, server, dimension: 0, at, size: [4, 3, 5], done, turn: 0, ground: None, temps: Vec::new(), checked: Vec::new(), yard: None, stairs: None, in_turn: false }
    }

    #[test]
    fn a_position_alone_does_not_make_a_block_ours() {
        let mut old = serde_json::to_value(hut([0, 64, 0], false)).unwrap();
        old.as_object_mut().unwrap().remove("temporary_blocks");
        old["temps"] = serde_json::json!([[1, 64, 2]]);
        let mut site: Building = serde_json::from_value(old).unwrap();
        assert!(site.temps.is_empty());
        site.temps.push(Temporary { at: [1, 64, 2], block: "dirt".into() });
        let saved: Building = serde_json::from_str(&serde_json::to_string(&site).unwrap()).unwrap();
        let temp = &saved.temps[0];
        assert_eq!(temp.pos(), pos(1, 64, 2));
        assert!(temp.matches("dirt"));
        assert!(!temp.matches("cobblestone") && !temp.matches("chest") && !temp.matches("air"));
        let unsafe_block = Temporary { at: temp.at, block: "chest".into() };
        assert!(!unsafe_block.matches("chest"));
    }

    #[test]
    fn failed_cleanup_survives_other_builders_and_a_restart() {
        let mut site = hut([0, 64, 0], false);
        let outside = Temporary { at: [-1, 64, 0], block: "scaffolding".into() };
        let other = Temporary { at: [5, 64, 0], block: "ladder".into() };
        merge_temps(&[], vec![outside.clone()], &mut site.temps);
        let before = site.temps.clone();
        merge_temps(&[], vec![other.clone()], &mut site.temps);
        merge_temps(&before, vec![outside.clone()], &mut site.temps);
        let mut resumed: Building = serde_json::from_str(&serde_json::to_string(&site).unwrap()).unwrap();
        assert_eq!(resumed.temps, [outside.clone(), other.clone()]);
        merge_temps(&before, vec![], &mut resumed.temps);
        merge_temps(&before, vec![outside], &mut resumed.temps);
        assert_eq!(resumed.temps, [other]);
    }

    #[test]
    fn goes_on_with_the_one_that_was_begun() {
        let list = [hut([0, 64, 0], true), hut([100, 64, 0], false), hut([400, 64, 0], false)];
        let is_hut = |plan: &str| plan == "hut.schem";
        let find = |near, at| find(&list, is_hut, "127.0.0.1:19132", 0, near, at).map(|b| b.at[0]);
        assert_eq!(find(pos(0, 64, 0), None), Some(100), "begun comes before finished");
        assert_eq!(find(pos(-60, 64, 0), None), None, "too far for either");
        assert_eq!(find(pos(-30, 64, 0), None), Some(100), "still the begun one");
        assert_eq!(find(pos(0, 64, 0), Some(pos(400, 64, 0))), Some(400), "asked for by place");
        assert_eq!(find(pos(0, 64, 0), Some(pos(1, 64, 0))), None);
        assert_eq!(super::find(&list, is_hut, "127.0.0.1:19132", 1, pos(0, 64, 0), None), None, "another dimension");
        let finished = super::find(&list[..1], is_hut, "127.0.0.1:19132", 0, pos(-30, 64, 0), None);
        assert_eq!(finished.map(|b| b.at[0]), Some(0), "one that's finished close by is looked over");
    }

    #[test]
    fn is_kept_in_a_file_that_others_share() {
        let file = std::env::temp_dir().join(format!("bedrock-bot-buildings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let (one, other) = (Register::new(file.clone()), Register::new(file.clone()));
        assert!(one.all().is_empty());
        one.save(hut([0, 64, 0], false)).unwrap();
        other.save(hut([20, 64, 0], false)).unwrap();
        one.save(hut([0, 64, 0], true)).unwrap();
        let all = one.all().clone();
        assert_eq!(all.len(), 2);
        let first = hut([0, 64, 0], true);
        assert_eq!((one.settle_ground(&first, 70).unwrap(), other.settle_ground(&first, 65).unwrap()), (70, 70), "the first one counts");
        // What one bot finds out isn't lost when another writes down what it knows.
        let (here, there) = (Yard { at: [5, 64, 0], out: [1, 0], walls: false }, Yard { at: [0, 64, 9], out: [0, 1], walls: false });
        assert_eq!((one.settle_yard(&first, here).unwrap(), other.settle_yard(&first, there).unwrap()), (here, here));
        one.save(Building { checked: vec![2], ..first.clone() }).unwrap();
        other.save(Building { checked: vec![1], ..first.clone() }).unwrap();
        let latest = one.latest(&first).unwrap();
        assert_eq!((latest.checked, latest.yard), (vec![1, 2], Some(here)));
        other.forget(&hut([20, 64, 0], false)).unwrap();
        assert_eq!(other.all().len(), 1);
        assert!(all.iter().any(|b| b.at[0] == 0 && b.done) && all[0].area().contains(pos(20, 66, 4)));
        std::fs::write(&file, "nonsense").unwrap();
        assert!(one.save(hut([0, 64, 0], true)).is_err(), "not written over");
        std::fs::remove_file(&file).unwrap();
    }
}
