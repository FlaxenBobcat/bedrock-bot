//! The orders `build <plan> [at x y z]`, `build <shape> <size> [material] [at x y z]` and `build base`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};

use super::shapes::{self, Shape};
use super::{PER_TICK, at_offset, column, parts, plans, site};
use crate::bot::Bot;
use crate::bot::buildings::{self, Building};
use crate::bot::orders::coordinate;
use crate::bot::script::{until, wait};
use crate::bot::walk::feet_of;
use crate::bot::work::{GiveUp, Outcome};
use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::kind::kind_of;
use crate::proto::{Pos, Vec3, pos};

/// How far off trees count as growing nearby.
const WOOD_NEARBY: f64 = 96.0;
const WOODS: [&str; 9] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak"];
/// Planks enough to begin a house with.
const WOOD_ENOUGH: i32 = 32;
/// Glass for the windows is worth it if there's sand this close. Further off it takes minutes to fetch five blocks of it.
const SAND_NEARBY: f64 = 32.0;

/// Room to walk between the buildings of a home that bots share.
const PASSAGE: i32 = 2;

/// Ticks that reading a plan may take. The biggest take seconds, and bots with other plans wait for each other.
const READ_TIME: u32 = 6000;

/// The words before `at x y z`, and those three.
fn split_off_place<'a, 'b>(args: &'a [&'b str]) -> (&'a [&'b str], Option<&'a [&'b str]>) {
    match args.len().checked_sub(4).filter(|&i| args[i].eq_ignore_ascii_case("at")) {
        Some(i) => (&args[..i], Some(&args[i + 1..])),
        None => (args, None),
    }
}

/// Said after the place: everything in the plan's box goes, also the rock around its rooms.
const CLEAR_ALL: &str = "clear-all";

/// The heading a yaw is closest to.
fn heading_of(yaw: f64) -> u8 {
    ((yaw / 90.0).round() as i32).rem_euclid(4) as u8
}

/// An order to build a plan from a file, which is read and placed once the job runs.
#[derive(Clone)]
struct FromFile {
    name: String,
    at: Option<Pos>,
    clear_all: bool,
    /// The eyes of whoever asked, and the way they looked.
    anchor: Vec3,
    yaw: Option<f64>,
    /// Where it goes, once that's chosen: a job begun again stays there.
    origin: Rc<Cell<Option<Pos>>>,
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
        let clear_all = args.last().is_some_and(|w| w.eq_ignore_ascii_case(CLEAR_ALL));
        let (words, place) = split_off_place(&args[..args.len() - usize::from(clear_all)]);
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
        let name = words.join(" ");
        if let Some((file, _)) = plans::find(&self.life.settings.plans(), &name) {
            return self.build_from_file(file, at, clear_all, sender);
        }
        let project = match shapes::parse(words) {
            Some(Ok((shape, material))) => self.shape_project(shape, material.as_deref(), at, sender),
            Some(Err(usage)) => Err(usage),
            None => Err(format!("I can't build that: there's no plan called {name}.")),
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

    /// Free ground in front of whoever asked, or else in front of us, for a shape.
    fn choose_site(&self, plan: &Blueprint, sunk: i32, sender: &str) -> Result<Pos, String> {
        let (anchor, yaw) = self.asker(sender);
        let found = site::choose(&self.world.borrow(), plan.size, sunk, anchor, yaw, &self.kept());
        found.map_err(|why| format!("I can't build that here: {why}. Say where with at x y z."))
    }

    fn build_from_file(self: &Rc<Self>, name: String, at: Option<Pos>, clear_all: bool, sender: &str) {
        let (anchor, yaw) = self.asker(sender);
        let order = FromFile { name: name.clone(), at, clear_all, anchor, yaw, origin: Rc::default() };
        self.stand_down("starting a job");
        self.say(format!("Reading the plan {name}."));
        self.start_task(format!("building {name}"), move |bot| {
            let order = order.clone();
            async move { bot.build_file(order).await }
        });
    }

    async fn build_file(self: &Rc<Self>, order: FromFile) -> Outcome {
        // Reading a big plan and finding room for it take a while, with nothing to show for it.
        let patient = self.work.watch.patiently();
        let read = read_plan(self.life.settings.plans(), order.name.clone()).await;
        let (name, plan, sunk) = read.map_err(|why| GiveUp::Because(format!("I can't build that: {why}")))?;
        let known = |bot: &Bot| bot.known_building(|n| n == name, order.at);
        let was_known = known(self);
        let origin = match order.origin.get().or_else(|| was_known.as_ref().map(Building::origin)).or(order.at) {
            Some(origin) => origin,
            None => {
                let chosen = self.choose_slowly(plan.size, sunk, order.anchor, order.yaw, &self.kept()).await?;
                // Another bot with the same order may have chosen meanwhile.
                known(self).map_or(chosen, |b| b.origin())
            }
        };
        order.origin.set(Some(origin));
        drop(patient);
        if was_known.is_none() {
            self.note_early(&plan, &name, origin, 0);
        }
        let what = if was_known.is_some() { "Going on with" } else { "Building" };
        self.say(format!("{what} {name} at {}, {}, {}.", origin.x, origin.y, origin.z));
        let ground = if order.clear_all { origin.y } else { self.ground_of(&plan, &name, origin).await? };
        let deep = ground - origin.y;
        if deep <= 0 {
            return self.build(plan, name, origin, 0, Some(ground)).await;
        }
        drop(plan);
        let patient = self.work.watch.patiently();
        let folder = self.life.settings.plans();
        let read = away({
            let name = name.clone();
            move || {
                let plan = plans::read_for(&folder, &name, Some(deep))?.1;
                plan.tally();
                Ok(plan)
            }
        });
        let plan = read.await.map_err(|why| GiveUp::Because(format!("I can't build that: {why}")))?;
        drop(patient);
        self.say(format!("It goes {deep} blocks into the ground, so I dig out its rooms and leave the rock around them and behind their walls."));
        self.build(plan, name, origin, 0, Some(ground)).await
    }

    /// The first height above the ground around a building: as it's written down, or as we find it.
    async fn ground_of(self: &Rc<Self>, plan: &Arc<Blueprint>, name: &str, origin: Pos) -> Outcome<i32> {
        let written = |bot: &Bot| bot.building_at(plan, name, origin, 0).0.ground;
        if let Some(ground) = written(self) {
            return Ok(ground);
        }
        let area = self.building_at(plan, name, origin, 0).0.area();
        // A wide site shows enough of itself from anywhere near it.
        if !site::shows_ground(&self.world.borrow(), area) {
            // We may be in a tree on the site. To us that's part of a building as soon as another bot has written the site down.
            let _way = self.open_up(plan, origin, 1);
            self.go_to_site(column(origin, plan.size, parts::split(plan.size)[0])).await?;
        }
        // Another bot may have been there before us.
        if let Some(ground) = written(self) {
            return Ok(ground);
        }
        let site = self.building_at(plan, name, origin, 0).0;
        let Some(ground) = site::ground_around(&self.world.borrow(), site.area()) else {
            return GiveUp::because("I can't see the ground around the building site");
        };
        self.life.buildings.settle_ground(&site, ground).map_err(|e| GiveUp::Because(format!("I can't write down where I build: {e}")))
    }

    /// Looks for a place over as many ticks as it takes.
    async fn choose_slowly(&self, size: Pos, sunk: i32, anchor: Vec3, yaw: Option<f64>, taken: &[Cuboid]) -> Outcome<Pos> {
        let mut search = site::Search::new(size, sunk, anchor, yaw, taken);
        loop {
            let found = search.step(&self.world.borrow(), PER_TICK);
            if let Some(found) = found {
                return found.or_else(|why| GiveUp::because(format!("I can't build that here: {why}. Say where with at x y z.")));
            }
            wait(1).await;
        }
    }

    /// The eyes of whoever asked and the way they look, or else our own.
    fn asker(&self, sender: &str) -> (Vec3, Option<f64>) {
        self.find_player(sender).map_or((self.position.get(), Some(self.facing())), |p| (p.pos, p.yaw))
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
        let (walls, mut floors) = shape.usual_materials();
        // On our own it's to stand soon: there's rock everywhere, and trees can be a long walk apart.
        if self.goal().is_some() && walls == Some("cobblestone") {
            floors = walls;
        }
        // Asking for a material gives the walls that. Floors and roofs too, if they're of the same as usual.
        let floors = shapes::block_of(asked.filter(|_| walls == floors).or(floors), &wood)?;
        Ok((shapes::block_of(asked.or(walls), &wood)?.into(), floors.into()))
    }

    fn shape_project(&self, shape: Shape, material: Option<&str>, at: Option<Pos>, sender: &str) -> Result<Project, String> {
        let key = shape.key();
        let known = self.known_building(|name| name.split('|').next() == Some(key.as_str()), at);
        let (walls, floors) = self.materials(shape, material, known.as_ref())?;
        let asker = self.find_player(sender);
        let yaw = asker.as_ref().and_then(|p| p.yaw).unwrap_or(self.facing());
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

    /// Finds room for a building of a home that bots share, in front of a place, and writes it down. Returns its lowest corner.
    pub(in crate::bot) async fn site_for(&self, shape: Shape, anchor: Vec3, yaw: f64) -> Outcome<Pos> {
        let turn = heading_of(yaw);
        let (walls, floors) = self.materials(shape, None, None).map_err(GiveUp::Because)?;
        let made = shapes::make(shape, turn, &walls, &floors, false);
        let taken: Vec<_> = self.kept().iter().map(|b| b.grown(PASSAGE)).collect();
        let origin = self.choose_slowly(made.plan.size, made.sunk, anchor, Some(yaw), &taken).await?;
        self.note_early(&made.plan, &format!("{}|{walls} {floors}", shape.key()), origin, turn);
        if self.shape_at(shape, origin).is_none() { GiveUp::because("something is in the way") } else { Ok(origin) }
    }

    /// The building of that shape at a place, as it's written down.
    fn shape_at(&self, shape: Shape, origin: Pos) -> Option<Building> {
        self.known_building(|name| name.split('|').next() == Some(shape.key().as_str()), Some(origin))
    }

    /// Takes a building off the list that nobody has begun on.
    pub(in crate::bot) fn forget_site(&self, origin: Pos) {
        if let Some(site) = self.known_building(|_| true, Some(origin))
            && let Err(e) = self.life.buildings.forget(&site)
        {
            self.log(format!("I can't take a building off my list: {e}"));
        }
    }

    /// Builds one of those buildings together with whoever else is at it. One that's finished is left as it is.
    pub(in crate::bot) async fn raise(self: &Rc<Self>, shape: Shape, origin: Pos) -> Outcome {
        let Some(site) = self.shape_at(shape, origin) else { return GiveUp::because("I don't know where it goes any more") };
        let (walls, floors) = self.materials(shape, None, Some(&site)).map_err(GiveUp::Because)?;
        let plan = shapes::make(shape, site.turn, &walls, &floors, false).plan;
        let has_more = matches!(shape, Shape::Stores(pairs) if self.pair_at(origin, pairs - 1).is_some_and(|p| self.block_name(p) != "chest"));
        if site.done && !has_more {
            return Ok(());
        }
        self.build(Arc::new(plan), site.plan, origin, site.turn, None).await
    }

    /// Where a bed goes in one of them: its foot, its head, and where to stand to lay it down.
    pub(in crate::bot) fn bed_in(&self, shape: Shape, origin: Pos, number: usize) -> Option<[Pos; 3]> {
        let cells = shapes::bed_in(shape, self.shape_at(shape, origin)?.turn, number)?;
        Some(cells.map(|c| at_offset(origin, c)))
    }

    /// The first chest of a pair in a chest area.
    pub(in crate::bot) fn pair_at(&self, origin: Pos, number: i32) -> Option<Pos> {
        Some(at_offset(origin, shapes::pair_in(self.shape_at(Shape::Stores(0), origin)?.turn, number)))
    }

    /// The chest in a base.
    pub(in crate::bot) fn chest_in(&self, origin: Pos) -> Option<Pos> {
        let turn = self.shape_at(Shape::Base, origin)?.turn;
        let plan = shapes::make(Shape::Base, turn, "cobblestone", "oak_planks", false).plan;
        plan.cells().find(|c| kind_of(c.1).name == "chest").map(|c| at_offset(origin, c.0))
    }

    fn start_building(self: &Rc<Self>, project: Project) {
        let Project { record, plan, turn, origin, is_known } = project;
        let name = record.split('|').next().unwrap_or(&record).to_string();
        if !is_known {
            self.note_early(&plan, &record, origin, turn);
        }
        let plan = Arc::new(plan);
        self.stand_down("starting a job");
        let what = if is_known { "Going on with" } else { "Building" };
        self.say(format!("{what} {name} at {}, {}, {}.", origin.x, origin.y, origin.z));
        self.start_task(format!("building {name}"), move |bot| {
            let (plan, record) = (plan.clone(), record.clone());
            async move { bot.build(plan, record, origin, turn, None).await }
        });
    }
}

/// Reads a plan. Also gives how many of its layers go into the ground.
async fn read_plan(folder: PathBuf, name: String) -> Result<(String, Arc<Blueprint>, i32), String> {
    away(move || {
        plans::read(&folder, &name).map(|(name, plan)| {
            let sunk = site::sunk_layers(&plan);
            // Counted here, so that no tick has to.
            plan.tally();
            (name, plan, sunk)
        })
    })
    .await
}

/// Works on a plan on a thread of its own: a big one takes far longer than a tick.
pub(super) async fn away<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || _ = send.send(work()));
    let mut answer = None;
    until(READ_TIME, || match receive.try_recv() {
        Ok(done) => {
            answer = Some(done);
            true
        }
        Err(e) => e == TryRecvError::Disconnected,
    })
    .await;
    answer.unwrap_or_else(|| Err("reading it came to nothing".into()))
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
