//! The orders `build <plan> [at x y z]`, `build <shape> <size> [material] [at x y z]` and `build base`.

use std::rc::Rc;

use super::shapes::{self, Shape};
use super::{plans, site};
use crate::bot::Bot;
use crate::bot::buildings::{self, Building};
use crate::bot::orders::coordinate;
use crate::bot::walk::feet_of;
use crate::game::blueprint::Blueprint;
use crate::proto::{Pos, pos};

/// How far off trees count as growing nearby.
const WOOD_NEARBY: f64 = 96.0;
const WOODS: [&str; 9] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak"];
/// Planks enough to begin a house with.
const WOOD_ENOUGH: i32 = 32;
/// Glass for the windows is worth it if there's sand this close. Further off it takes minutes to fetch five blocks of it.
const SAND_NEARBY: f64 = 32.0;

/// The words before `at x y z`, and those three.
fn split_off_place<'a, 'b>(args: &'a [&'b str]) -> (&'a [&'b str], Option<&'a [&'b str]>) {
    match args.len().checked_sub(4).filter(|&i| args[i].eq_ignore_ascii_case("at")) {
        Some(i) => (&args[..i], Some(&args[i + 1..])),
        None => (args, None),
    }
}

/// The heading a yaw is closest to.
fn heading_of(yaw: f64) -> u8 {
    ((yaw / 90.0).round() as i32).rem_euclid(4) as u8
}

/// A building about to be begun or gone on with.
struct Project {
    /// What it's written down as.
    record: String,
    plan: Blueprint,
    turn: u8,
    origin: Pos,
    /// Whether it's written down already.
    is_known: bool,
}

impl Bot {
    pub(in crate::bot) fn order_build(self: &Rc<Self>, args: &[&str], sender: &str) {
        let (words, place) = split_off_place(args);
        if words.is_empty() {
            return self.say_plans();
        }
        let at = match place {
            Some([x, y, z]) => {
                let me = self.feet();
                let number = |text: &str, here: i32| coordinate(text, here.into()).map(|v| v.floor() as i32);
                let (Some(x), Some(y), Some(z)) = (number(x, me.x), number(y, me.y), number(z, me.z)) else {
                    return self.refuse("Those coordinates aren't numbers.");
                };
                Some(pos(x, y, z))
            }
            _ => None,
        };
        // A file of that name comes before a shape.
        let project = match plans::read(&self.life.settings.plans(), &words.join(" ")) {
            Ok((name, plan)) => self.plan_project(name, plan, at, sender),
            Err(why) => match shapes::parse(words) {
                Some(Ok((shape, material))) => self.shape_project(shape, material.as_deref(), at, sender),
                Some(Err(usage)) => Err(usage),
                None => Err(format!("I can't build that: {why}.")),
            },
        };
        match project {
            Ok(project) => self.start_building(project),
            Err(why) => self.refuse(why),
        }
    }

    fn say_plans(&self) {
        let names = plans::names(&self.life.settings.plans());
        let p = &self.life.settings.command_prefix;
        let shapes = format!("I can also build a wall, floor, tower, bridge, stairs or house with a size, or {p}build base.");
        if names.is_empty() {
            return self.say(format!("I have no plans in the folder \"plans\". {shapes}"));
        }
        const MOST: usize = 12;
        let more = if names.len() > MOST { format!(" and {} more", names.len() - MOST) } else { String::new() };
        self.say(format!("Plans: {}{more}. {shapes}", names[..names.len().min(MOST)].join(", ")));
    }

    /// The building we have written down that this order is about.
    fn known_building(&self, is_it: impl Fn(&str) -> bool, at: Option<Pos>) -> Option<Building> {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        buildings::find(&self.life.buildings.all(), is_it, &server, dimension, self.feet(), at).cloned()
    }

    /// Free ground in front of whoever asked, or else in front of us.
    fn choose_site(&self, plan: &Blueprint, sunk: i32, sender: &str) -> Result<Pos, String> {
        let (anchor, yaw) = self.find_player(sender).map_or((self.position.get(), Some(self.look.get().yaw)), |p| (p.pos, p.yaw));
        let found = site::choose(&self.world.borrow(), plan.size, sunk, anchor, yaw, &self.kept());
        found.map_err(|why| format!("I can't build that here: {why}. Say where with at x y z."))
    }

    fn plan_project(&self, record: String, plan: Blueprint, at: Option<Pos>, sender: &str) -> Result<Project, String> {
        let known = self.known_building(|name| name == record, at);
        let is_known = known.is_some();
        let origin = match known.map(|b| b.origin()).or(at) {
            Some(origin) => origin,
            None => self.choose_site(&plan, site::sunk_layers(&plan), sender)?,
        };
        Ok(Project { record, plan, turn: 0, origin, is_known })
    }

    /// The wood of the nearest log, for shapes that are made of what grows here.
    fn wood_here(&self) -> String {
        let is_log = |name: &str| name.ends_with("_log") && !name.starts_with("stripped_");
        let found = self.world.borrow().find(|k| is_log(k.name), self.position.get(), 1);
        let nearest = found.first().filter(|f| f.1 <= WOOD_NEARBY).map(|f| self.block_name(f.0));
        nearest.and_then(|log| log.strip_suffix("_log").map(str::to_string)).unwrap_or_else(|| "oak".into())
    }

    /// The materials of a shape's walls, and of its floors and roofs.
    fn materials(&self, shape: Shape, asked: Option<&str>, begun: Option<&Building>) -> Result<(String, String), String> {
        // One that's begun is gone on with in what it was begun with.
        let written = begun.filter(|_| asked.is_none()).and_then(|b| b.plan.split_once('|')?.1.split_once(' '));
        if let Some((walls, floors)) = written {
            return Ok((walls.into(), floors.into()));
        }
        let wood = wood_held(|name| self.count(name)).map_or_else(|| self.wood_here(), str::to_string);
        let (walls, floors) = shape.usual_materials();
        // Asking for a material gives the walls that. Floors and roofs too, if they're of the same as usual.
        let floors = shapes::block_of(asked.filter(|_| walls == floors).or(floors), &wood)?;
        Ok((shapes::block_of(asked.or(walls), &wood)?.into(), floors.into()))
    }

    fn shape_project(&self, shape: Shape, material: Option<&str>, at: Option<Pos>, sender: &str) -> Result<Project, String> {
        let key = shape.key();
        let known = self.known_building(|name| name.split('|').next() == Some(key.as_str()), at);
        let (walls, floors) = self.materials(shape, material, known.as_ref())?;
        let asker = self.find_player(sender);
        let yaw = asker.as_ref().and_then(|p| p.yaw).unwrap_or(self.look.get().yaw);
        let turn = known.as_ref().map_or_else(|| heading_of(yaw), |b| b.turn);
        // Without sand close by there's no glass, and the windows stay open.
        let sand = self.world.borrow().find(|k| k.name == "sand", self.position.get(), 1);
        let glazed = self.count("glass") >= 5 || sand.first().is_some_and(|f| f.1 <= SAND_NEARBY);
        let mut made = shapes::make(shape, turn, &walls, &floors, glazed);
        let origin = match known.as_ref().map(Building::origin).or(at) {
            Some(origin) => origin,
            None => match made.from_feet {
                Some((start, up)) => {
                    // Right ahead of whoever asked.
                    let feet = asker.map_or_else(|| self.feet(), |p| feet_of(p.pos));
                    let (dx, dz) = [(0, 1), (-1, 0), (0, -1), (1, 0)][usize::from(turn)];
                    pos(feet.x + dx - start.x, feet.y + up, feet.z + dz - start.z)
                }
                None => self.choose_site(&made.plan, made.sunk, sender)?,
            },
        };
        if matches!(shape, Shape::Bridge(..)) {
            // Where there's ground already there's nothing to bridge.
            let world = self.world.borrow();
            let is_ground = |c: &Pos| world.at(pos(origin.x + c.x, origin.y + c.y, origin.z + c.z)).is_some_and(|k| k.bulk && !k.replaceable);
            let solid: Vec<Pos> = made.plan.cells().map(|c| c.0).filter(is_ground).collect();
            solid.into_iter().for_each(|c| made.plan.unset(c));
            if made.plan.count() == 0 {
                return Err("There's ground all the way there, so there's nothing to bridge.".into());
            }
        }
        Ok(Project { record: format!("{key}|{walls} {floors}"), plan: made.plan, turn, origin, is_known: known.is_some() })
    }

    fn start_building(self: &Rc<Self>, project: Project) {
        let Project { record, plan, turn, origin, is_known } = project;
        let name = record.split('|').next().unwrap_or(&record).to_string();
        if !is_known {
            // Written down at once if we can see that it's free, so that another bot with the same order joins us here.
            let (site, _) = self.building_at(&plan, &record, origin, turn);
            if self.is_mapped(site.area()) && self.check_free(&plan, origin, site.area()).is_ok() {
                self.write_down(&site);
            }
        }
        let plan = Rc::new(plan);
        self.stand_down("starting a job");
        let what = if is_known { "Going on with" } else { "Building" };
        self.say(format!("{what} {name} at {}, {}, {}.", origin.x, origin.y, origin.z));
        self.start_task(format!("building {name}"), move |bot| {
            let (plan, record) = (plan.clone(), record.clone());
            async move { bot.build(plan, record, origin, turn).await }
        });
    }
}

/// The wood the bag holds most of, counted in planks, if that's enough to build with.
fn wood_held(count: impl Fn(&str) -> i32) -> Option<&'static str> {
    let planks = |wood: &str| count(&format!("{wood}_planks")) + 4 * count(&format!("{wood}_log"));
    WOODS.into_iter().map(|wood| (planks(wood), wood)).max_by_key(|held| held.0).filter(|held| held.0 >= WOOD_ENOUGH).map(|held| held.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_with_the_wood_it_has_enough_of() {
        let bag = |held: &'static [(&str, i32)]| wood_held(|name| held.iter().filter(|h| h.0 == name).map(|h| h.1).sum());
        assert_eq!(bag(&[("oak_planks", 40), ("spruce_log", 16)]), Some("spruce"));
        assert_eq!(bag(&[("oak_planks", 40)]), Some("oak"));
        assert_eq!(bag(&[("birch_planks", 12)]), None);
    }

    #[test]
    fn a_place_comes_after_the_name() {
        let split = |args: &'static str| {
            let args: Vec<&str> = args.split(' ').collect();
            let (name, place) = split_off_place(&args);
            (name.join(" "), place.map(|p| p.join(" ")))
        };
        assert_eq!(split("my house at 1 64 -3"), ("my house".into(), Some("1 64 -3".into())));
        assert_eq!(split("hut"), ("hut".into(), None));
        assert_eq!(split("look at this"), ("look at this".into(), None));
        assert_eq!([heading_of(10.0), heading_of(-100.0), heading_of(170.0), heading_of(400.0)], [0, 3, 2, 0]);
    }
}
