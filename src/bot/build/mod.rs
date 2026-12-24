//! Building from a plan: hold the plan against what's there, fetch what the lowest layers take, dig what's wrong, put
//! blocks down from the bottom up, and compare again. So a block that's wrong or blown up is mended by itself, and the
//! job can be broken off and begun again at any time.

pub mod aim;
mod order;
pub mod plans;
mod share;
pub mod site;
pub mod todo;

use std::cmp::Reverse;
use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::Bot;
use super::bag::spaced;
use super::buildings::Building;
use super::craft::stack_size;
use super::hands::{PLACE_SLOT, REACH, beyond};
use super::planner::{Blocked, Token};
use super::script::{Step, turn, until, wait};
use super::travel::apart;
use super::walk::{distance, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::{is_filler, kind_of};
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::send::UseOn;
use crate::proto::{Pos, Vec3, pos, vec3};
use aim::{Aim, Click};

/// Rounds in which nothing gets better before we stop.
const STALLS: u32 = 3;
/// Stacks of materials fetched at a time. The rest of the bag is for tools, food and what digging gives.
const STACKS: u32 = 20;
/// Dirt to climb about on, for anything taller than we can reach from the ground.
const SCAFFOLD: i32 = 24;
/// Rows of dirt put up to hold floating blocks, in one round.
const MOST_PROPS: u32 = 16;

/// What the placing of one block came to.
enum Put {
    Done,
    /// We have none of it.
    Missing,
    Failed,
}

/// The first few things on a list, and how many more there are.
fn list<'a>(items: impl IntoIterator<Item = (&'a str, u32)>) -> String {
    const MOST: usize = 8;
    let all: Vec<(&str, u32)> = items.into_iter().collect();
    let mut text: Vec<String> = all.iter().take(MOST).map(|(name, n)| format!("{n} {}", spaced(name))).collect();
    if all.len() > MOST {
        text.push(format!("{} more kinds", all.len() - MOST));
    }
    if text.is_empty() { "nothing".into() } else { text.join(", ") }
}

fn at_offset(origin: Pos, cell: Pos) -> Pos {
    pos(origin.x + cell.x, origin.y + cell.y, origin.z + cell.z)
}

impl Bot {
    /// The buildings nobody digs into, in the dimension we're in.
    pub fn kept(&self) -> Rc<[Cuboid]> {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        self.life.buildings.all().iter().filter(|b| b.server == server && b.dimension == dimension).map(Building::area).collect()
    }

    pub fn is_in_building(&self, p: Pos) -> bool {
        self.kept().iter().any(|b| b.contains(p))
    }

    pub fn state_at(&self, p: Pos) -> Option<u16> {
        self.world.borrow().state(p.x, p.y, p.z)
    }

    // ---- The job ----

    /// Builds a plan with its lowest corner at `origin`.
    pub async fn build(self: &Rc<Self>, plan: Rc<Blueprint>, name: String, origin: Pos) -> Outcome {
        let area = self.building_at(&plan, &name, origin).0.area();
        self.go_to_site(&self.building_at(&plan, &name, origin).0).await?;
        // Read again: another bot may have begun it while we were on the way.
        let (mut site, is_new) = self.building_at(&plan, &name, origin);
        if is_new {
            self.check_free(&plan, origin, area)?;
        }
        self.begin_building(&site)?;
        let share = share::join(format!("{} {} {origin:?} {name}", site.server, site.dimension), &self.life.settings.username);
        if !until(200, || self.planner().is_some()).await {
            return GiveUp::because("I have not learned the recipes yet");
        }
        let mut without = self.cannot_get(&plan, origin);
        self.tell_materials(&name, &plan, origin, &without);
        let (mut stalls, mut fewest) = (0, usize::MAX);
        loop {
            self.go_to_site(&site).await?;
            let mut todo = self.still_to_do(&plan, origin, &without);
            let wrong = todo.dig.len() + todo.place.len() + todo.unknown;
            if wrong == 0 {
                break;
            }
            let (part, parts) = share.part();
            if parts > 1 {
                todo.dig.retain(|&p| share::strip(p, area, parts) == part);
                todo.place.retain(|c| share::strip(c.0, area, parts) == part);
                if todo.dig.is_empty() && todo.place.is_empty() {
                    self.now(format!("Waiting for the others to finish {name}"));
                    wait(100).await;
                    continue;
                }
            }
            stalls = if wrong < fewest { 0 } else { stalls + 1 };
            fewest = fewest.min(wrong);
            if stalls >= STALLS {
                self.tidy(&mut site, &plan).await;
                return GiveUp::because(self.what_is_left(&plan, origin, &without));
            }
            self.now(format!("Building {name}: {wrong} blocks to go"));
            self.clear_site(&todo.dig).await;
            self.fetch_materials(&todo.place, area, &mut without).await?;
            self.go_to_site(&site).await?;
            self.place_cells(&todo.place, &without).await;
            self.note_temps(&mut site, &plan);
        }
        self.tidy(&mut site, &plan).await;
        site.done = true;
        self.write_down(&site);
        let report = self.report_of(&plan, origin, &without, &site);
        self.say(report);
        Ok(())
    }

    /// The record of this plan at this place, and whether it's a new one.
    pub(super) fn building_at(&self, plan: &Blueprint, name: &str, origin: Pos) -> (Building, bool) {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        let known = self
            .life
            .buildings
            .all()
            .iter()
            .find(|b| b.plan == name && b.server == server && b.dimension == dimension && b.origin() == origin)
            .cloned();
        let size = [plan.size.x, plan.size.y, plan.size.z];
        let at = [origin.x, origin.y, origin.z];
        let is_new = known.is_none();
        let new = || Building { plan: name.into(), server, dimension, at, size, done: false, temps: Vec::new() };
        let mut site = known.unwrap_or_else(new);
        (site.size, site.done) = (size, false);
        (site, is_new)
    }

    /// Nothing that somebody built may be in the way of a new building, apart from what the plan has there anyway.
    fn check_free(&self, plan: &Blueprint, origin: Pos, area: Cuboid) -> Outcome {
        if self.kept().iter().any(|other| other.overlaps(&area)) {
            return GiveUp::because("I can't build there: another building of mine stands there");
        }
        let world = self.world.borrow();
        let planned = |p: Pos| {
            let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
            plan.at(cell).zip(world.state(p.x, p.y, p.z)).is_some_and(|(wanted, is)| todo::is_done(wanted, is))
        };
        match site::built_in(&world, area, |p| planned(p) || self.life.own.borrow().contains(&p)) {
            Some((p, name)) => {
                GiveUp::because(format!("I can't build there: something is built, such as {} at {}, {}, {}", spaced(name), p.x, p.y, p.z))
            }
            None => Ok(()),
        }
    }

    /// Writes the building down, so that it's left alone from now on and can be gone on with.
    fn begin_building(&self, site: &Building) -> Outcome {
        // What we put up before a restart is still ours to take away.
        self.life.own.borrow_mut().extend(site.temps.iter().map(|t| pos(t[0], t[1], t[2])));
        match self.life.buildings.save(site.clone()) {
            Ok(()) => Ok(()),
            Err(e) => GiveUp::because(format!("I can't write down where I build: {e}")),
        }
    }

    pub(super) fn write_down(&self, site: &Building) {
        if let Err(e) = self.life.buildings.save(site.clone()) {
            self.log(format!("I can't write down the building: {e}"));
        }
    }

    /// Gets near enough that the whole site is on the map.
    async fn go_to_site(self: &Rc<Self>, site: &Building) -> Outcome {
        let area = site.area();
        let centre = area.middle();
        let corners = [(area.min.x, area.min.z), (area.min.x, area.max.z), (area.max.x, area.min.z), (area.max.x, area.max.z)];
        let is_mapped = || corners.iter().all(|c| self.kind(pos(c.0, centre.y, c.1)).is_some());
        let range = f64::from(site.size[0].max(site.size[2])) / 2.0 + 12.0;
        if apart(self.feet(), centre) > range || !is_mapped() {
            self.now(format!("Going to the building site at {}, {}, {}", centre.x, area.min.y, centre.z));
            self.travel(Goal::near(centre, range - 4.0, site.size[1] + 16), 8).await;
            until(100, is_mapped).await;
        }
        if is_mapped() { Ok(()) } else { GiveUp::because("I can't get to the building site") }
    }

    /// The plan held against what's there, without what we leave out.
    fn still_to_do(&self, plan: &Blueprint, origin: Pos, without: &FxHashSet<&str>) -> todo::Todo {
        let mut todo = todo::compare(plan, origin, |p| self.state_at(p));
        todo.place.retain(|c| todo::needs(c.1).is_some_and(|n| !without.contains(n.0)));
        let own = self.life.own.borrow();
        let wants_nothing = |p: Pos| {
            let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
            plan.at(cell).is_some_and(|s| kind_of(s).name == "air")
        };
        // Our own scaffolding stays until the end. Some blocks can't be broken at all.
        todo.dig.retain(|&p| !(own.contains(&p) && wants_nothing(p)) && self.kind(p).is_some_and(|k| k.block.hardness.is_some_and(|h| h >= 0.0)));
        todo
    }

    /// Materials there is no way for us to get.
    fn cannot_get(&self, plan: &Blueprint, origin: Pos) -> FxHashSet<&'static str> {
        let todo = todo::compare(plan, origin, |p| self.state_at(p));
        let cannot = |&(item, n): &(&'static str, u32)| {
            let have = self.count(item);
            // Water and lava only if we have them in a bucket.
            let is_liquid = item.ends_with("_bucket");
            have < n as i32 && if is_liquid { have == 0 } else { self.plan_for(&[(item, n as i32)], &Blocked::default()).is_err() }
        };
        todo::bill(todo.place.iter().map(|c| c.1)).into_iter().filter(cannot).map(|c| c.0).collect()
    }

    fn tell_materials(&self, name: &str, plan: &Blueprint, origin: Pos, without: &FxHashSet<&str>) {
        let todo = todo::compare(plan, origin, |p| self.state_at(p));
        let bill = todo::bill(todo.place.iter().map(|c| c.1));
        let have = bill.iter().filter_map(|(&item, &n)| Some((item, (self.count(item).max(0) as u32).min(n))).filter(|h| h.1 > 0));
        let out = bill.iter().filter(|c| without.contains(c.0)).map(|(&item, &n)| (item, n));
        let s = plan.size;
        let mut text = format!("To build {name} ({} x {} x {}) I need {}.", s.x, s.y, s.z, list(bill.iter().map(|(&i, &n)| (i, n))));
        text += &format!(" I have {}.", list(have));
        if !without.is_empty() {
            text += &format!(" I can't get {}, so I leave that out.", list(out));
        }
        self.say(text);
    }

    /// How many blocks of the plan are as they should be, and how many there are.
    fn count_done(&self, plan: &Blueprint, origin: Pos) -> (usize, usize) {
        let blocks = plan.cells().filter(|c| kind_of(c.1).name != "air");
        blocks.fold((0, 0), |(done, all), (cell, wanted)| {
            let is = self.state_at(at_offset(origin, cell)).is_some_and(|s| todo::is_done(wanted, s));
            (done + usize::from(is), all + 1)
        })
    }

    fn report_of(&self, plan: &Blueprint, origin: Pos, without: &FxHashSet<&str>, site: &Building) -> String {
        let (done, all) = self.count_done(plan, origin);
        let mut text = format!("Done: {done} of {all} blocks.");
        let left = todo::compare(plan, origin, |p| self.state_at(p));
        let out: Vec<u16> = left.place.iter().map(|c| c.1).filter(|&s| todo::needs(s).is_some_and(|n| without.contains(n.0))).collect();
        if !out.is_empty() {
            text += &format!(" Left out: {}.", list(todo::bill(out).iter().map(|(&i, &n)| (i, n))));
        }
        if !site.temps.is_empty() {
            text += &format!(" I couldn't take away {} of my scaffolding blocks.", site.temps.len());
        }
        let unknown: u32 = plan.unknown.values().sum();
        if unknown > 0 {
            text += &format!(" The file also has {unknown} blocks I don't know.");
        }
        text
    }

    fn what_is_left(&self, plan: &Blueprint, origin: Pos, without: &FxHashSet<&str>) -> String {
        let (done, all) = self.count_done(plan, origin);
        let todo = self.still_to_do(plan, origin, without);
        let example = todo.place.first().map(|c| (c.0, format!("put {} at", spaced(kind_of(c.1).name))));
        let example = example.or_else(|| todo.dig.first().map(|&p| (p, format!("dig the {} at", spaced(self.block_name(p))))));
        let example = example.map_or(String::new(), |(p, what)| format!(", for one I can't {what} {}, {}, {}", p.x, p.y, p.z));
        format!("I'm getting no further: {done} of {all} blocks are in place{example}")
    }

    // ---- Materials ----

    async fn fetch_materials(self: &Rc<Self>, place: &[(Pos, u16)], area: Cuboid, without: &mut FxHashSet<&'static str>) -> Outcome {
        let batch = todo::batch(place, |item| u32::from(stack_size(item)), STACKS);
        let mut targets: Vec<(Token, i32)> = batch.into_iter().filter(|c| !without.contains(c.0) && self.count(c.0) < c.1).collect();
        if area.max.y - area.min.y > 2 && self.count("dirt") < SCAFFOLD / 2 && !targets.iter().any(|t| t.0 == "dirt") {
            targets.push(("dirt", SCAFFOLD));
        }
        if targets.is_empty() {
            return Ok(());
        }
        self.get_out(area).await;
        match self.obtain_all(targets.clone()).await {
            Err(why) if why != GiveUp::Full => self.log(format!("Fetching materials: {why}")),
            other => return other,
        }
        // One at a time, to find what can't be had.
        for (item, n) in targets {
            if self.count(item) >= n {
                continue;
            }
            match self.obtain(item, n).await {
                Err(GiveUp::Full) => return Err(GiveUp::Full),
                Err(why) => {
                    self.say(format!("I can't get {}: {why}. I build without it.", spaced(item)));
                    without.insert(item);
                }
                Ok(()) => {}
            }
        }
        Ok(())
    }

    // ---- Digging ----

    /// Takes out what's in the way, from the top down.
    async fn clear_site(self: &Rc<Self>, cells: &[Pos]) {
        let mut pending = cells.to_vec();
        let also: FxHashSet<Pos> = cells.iter().copied().collect();
        let mut dug = 0;
        while !pending.is_empty() {
            let me = self.position.get();
            let key = |p: &Pos| (Reverse(p.y), distance(me, middle(*p)));
            let next = (0..pending.len()).min_by(|&a, &b| {
                let (a, b) = (key(&pending[a]), key(&pending[b]));
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
            });
            let p = pending.swap_remove(next.expect("there are some left"));
            if !self.dig_cell(p, &also).await {
                self.log(format!("I couldn't dig at {}, {}, {}", p.x, p.y, p.z));
                continue;
            }
            dug += 1;
            if dug % 24 == 0 {
                self.collect(&|_| true, 5.0).await;
            }
        }
        if dug > 0 {
            self.collect(&|_| true, 6.0).await;
        }
    }

    /// Whether digging a block from these feet won't drop us further than one block.
    fn keeps_footing(&self, feet: Pos, p: Pos) -> bool {
        p != pos(feet.x, feet.y - 1, feet.z) || self.is_solid(pos(p.x, p.y - 1, p.z))
    }

    /// Takes away one block of the site. `also`: blocks that are to go as well, if they're in front of it.
    async fn dig_cell(self: &Rc<Self>, p: Pos, also: &FxHashSet<Pos>) -> bool {
        if self.block_name(p) == "air" {
            return true;
        }
        if self.distance_to(p) > REACH || self.view(p).is_err() || !self.keeps_footing(self.feet(), p) {
            let bot = self.clone();
            let good = move |f: Pos| {
                let eyes = bot.eyes_in(f, false);
                eyes.is_some_and(|eyes| {
                    distance(eyes, middle(p)) <= REACH - 0.4 && bot.keeps_footing(f, p) && bot.world.borrow().view(eyes, p).is_ok()
                })
            };
            if !self.reach_spot(Goal::around(p, good)).await {
                return false;
            }
        }
        for _ in 0..4 {
            let Err(before) = self.view(p) else { return self.dig_one(p).await };
            let Some(&first) = before.iter().find(|&&b| also.contains(&b) || self.may_dig(b)) else { return false };
            if !self.dig_one(first).await {
                return false;
            }
        }
        false
    }

    /// Where our eyes would be if we stood in a cell. None: we couldn't stand there. `raised`: there needn't be anything
    /// under us yet, as we can put it up on the way.
    fn eyes_in(&self, f: Pos, raised: bool) -> Option<Vec3> {
        let world = self.world.borrow();
        (world.stand(f.x, f.y, f.z) || raised && world.passable(f.x, f.y, f.z) && world.passable(f.x, f.y + 1, f.z)).then(|| {
            let low = world.at(f).map_or(0.0, |k| k.low);
            vec3(f64::from(f.x) + 0.5, f64::from(f.y) + low + EYE, f64::from(f.z) + 0.5)
        })
    }

    // ---- Placing ----

    /// Puts down what we have of these, each when there's something to put it against.
    async fn place_cells(self: &Rc<Self>, cells: &[(Pos, u16)], without: &FxHashSet<&str>) {
        let mut pending: Vec<(Pos, u16)> = cells.to_vec();
        let mut props = 0;
        let mut propped = FxHashSet::default();
        loop {
            pending
                .retain(|&(p, w)| !self.state_at(p).is_some_and(|s| todo::is_done(w, s)) && todo::needs(w).is_some_and(|n| !without.contains(n.0)));
            let have = |w: u16| todo::needs(w).is_some_and(|n| self.count(n.0) > 0);
            let me = self.position.get();
            let ready = pending.iter().enumerate().filter(|(_, c)| have(c.1) && self.has_support(c.0, c.1));
            let next = ready.min_by(|a, b| {
                let (a, b) = (a.1, b.1);
                todo::rank(a.0, a.1).cmp(&todo::rank(b.0, b.1)).then(distance(me, middle(a.0)).total_cmp(&distance(me, middle(b.0))))
            });
            let Some((i, _)) = next else {
                let lowest = pending.iter().filter(|c| have(c.1)).min_by_key(|c| todo::rank(c.0, c.1)).copied();
                props += 1;
                if let Some((p, wanted)) = lowest.filter(|_| props <= MOST_PROPS)
                    && self.prop_up(p, wanted).await
                {
                    continue;
                }
                return;
            };
            let (p, wanted) = pending.remove(i);
            // A layer is finished before the next: what hangs in the air in it gets something under it now.
            let floating = pending.iter().copied().filter(|c| c.0.y < p.y && have(c.1) && !todo::hangs(c.1) && !self.has_support(c.0, c.1));
            if let Some((low, what)) = floating.min_by_key(|c| c.0.y)
                && props < MOST_PROPS
                && propped.insert(low)
            {
                props += 1;
                pending.push((p, wanted));
                self.prop_up(low, what).await;
                continue;
            }
            // Ways of clicking that the rules don't speak of are for when all else has failed.
            match self.put(p, wanted, propped.contains(&p)).await {
                Put::Done => {}
                Put::Missing => pending.retain(|c| todo::needs(c.1).map(|n| n.0) != todo::needs(wanted).map(|n| n.0)),
                Put::Failed if propped.insert(p) => {
                    // Something to click on the far side may be what's missing.
                    if props < MOST_PROPS && self.prop_up(p, wanted).await {
                        props += 1;
                    }
                    pending.push((p, wanted));
                }
                Put::Failed => self.log(format!("I couldn't put {} at {}, {}, {}", spaced(kind_of(wanted).name), p.x, p.y, p.z)),
            }
        }
    }

    fn holds_others(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| k.bulk && !k.replaceable)
    }

    /// Whether there's something to click that would give the block.
    fn has_support(&self, p: Pos, wanted: u16) -> bool {
        let hint = aim::hint(wanted);
        self.state_at(p).is_some_and(|s| todo::takes_more(wanted, s))
            || (0..6).any(|face| hint.allows_face(face) && self.holds_others(beyond(p, face ^ 1)))
    }

    /// Puts up dirt for a block that would hang in the air, to take away again at the end.
    async fn prop_up(self: &Rc<Self>, p: Pos, wanted: u16) -> bool {
        let Some(filler) = ["dirt"].into_iter().find(|&n| self.count(n) > 0).or_else(|| self.bag.slot_names().into_iter().find(|n| is_filler(n)))
        else {
            return false;
        };
        let Some(state) = data().block(filler).map(|b| b.state) else { return false };
        let hint = aim::hint(wanted);
        let free = |c: Pos| c != p && self.kind(c).is_some_and(|k| k.replaceable && !k.water && !k.lava);
        // Where we look is what we click the near side of.
        let ahead = hint.heading.map(|way| [2, 5, 3, 4][usize::from(way)]);
        let rows = (0..6).filter(|&face| hint.allows_face(face)).filter_map(|face| {
            let beside = beyond(p, face ^ 1);
            let mut row = todo::prop(beside, |c| self.holds_others(c), free).filter(|_| free(beside))?;
            row.push(beside);
            Some((ahead != Some(face), row))
        });
        let Some((_, row)) = rows.min_by_key(|r| (r.0, r.1.len())) else { return false };
        for cell in row {
            if !matches!(self.put(cell, state, false).await, Put::Done) {
                return false;
            }
            self.life.own.borrow_mut().insert(cell);
        }
        true
    }

    /// Fills one cell, and breaks and tries another way if it comes out wrong. `any_way`: also ways of clicking the rules
    /// don't speak of.
    async fn put(self: &Rc<Self>, p: Pos, wanted: u16, any_way: bool) -> Put {
        let Some((item, _)) = todo::needs(wanted) else { return Put::Failed };
        let mut tried: Vec<Click> = Vec::new();
        let mut silent = 0;
        for _ in 0..8 {
            let Some(found) = self.state_at(p) else { return Put::Failed };
            if todo::is_done(wanted, found) {
                return Put::Done;
            }
            let more = todo::takes_more(wanted, found);
            if !more && !kind_of(found).replaceable {
                if !self.dig_cell(p, &FxHashSet::default()).await {
                    return Put::Failed;
                }
                self.collect(&|n| n == item, 5.0).await;
                continue;
            }
            if self.count(item) == 0 {
                return Put::Missing;
            }
            let Some(aim) = self.aim_for(p, wanted, more, &tried, any_way).await else { return Put::Failed };
            if !self.hold_item(item).await {
                return Put::Failed;
            }
            self.click_aim(aim, wanted).await;
            until(12, || self.state_at(p) != Some(found)).await;
            self.refresh_bag(); // the stack we placed from has changed
            let Some(got) = self.state_at(p) else { return Put::Failed };
            if got == found {
                // Perhaps someone was in the way, or we no longer had it. Twice, and it's the click.
                silent += 1;
                if silent > 1 {
                    tried.push(aim.click);
                }
                wait(10).await;
                continue;
            }
            self.work.lessons.borrow_mut().learn(wanted, aim.click, got);
            if todo::is_done(wanted, got) {
                // It's part of the building now, even where we once stood on something.
                self.life.own.borrow_mut().remove(&p);
                return Put::Done;
            }
            if !todo::takes_more(wanted, got) {
                self.log(format!("That came out wrong: {} at {}, {}, {}", spaced(kind_of(got).name), p.x, p.y, p.z));
                tried.push(aim.click);
            }
        }
        Put::Failed
    }

    async fn hold_item(&self, item: &str) -> bool {
        if self.bag.held_name() == item {
            return true;
        }
        match self.bag.has(item) {
            Some(slot) => self.hold(slot, PLACE_SLOT).await,
            None => false,
        }
    }

    /// The best click from a place, no worse than `worst`.
    fn best_aim(&self, eyes: Vec3, p: Pos, wanted: u16, more: bool, worst: u8, tried: &[Click]) -> Option<Aim> {
        if kind_of(wanted).bulk && aim::is_in_the_way(eyes, p) {
            return None;
        }
        let lessons = self.work.lessons.borrow();
        let rated = aim::aims(&self.world.borrow(), eyes, p, more).into_iter().filter(|a| !tried.contains(&a.click));
        let rated = rated.filter_map(|a| Some((lessons.rate(wanted, a.click)?, a))).filter(|r| r.0 <= worst);
        rated.min_by(|a, b| a.0.cmp(&b.0).then(distance(eyes, a.1.point).total_cmp(&distance(eyes, b.1.point)))).map(|r| r.1)
    }

    /// Finds a click for a block, stepping to where there is one.
    async fn aim_for(self: &Rc<Self>, p: Pos, wanted: u16, more: bool, tried: &[Click], any_way: bool) -> Option<Aim> {
        if !self.has_support(p, wanted) {
            return None;
        }
        // Spots that looked right from their middle, and weren't once we stood there.
        let mut poor: Vec<Pos> = Vec::new();
        // The likely clicks first, from where one can stand and then from on top of something.
        for (worst, raised) in [(2, false), (2, true), (3, false), (3, true)].into_iter().take(if any_way { 4 } else { 2 }) {
            for _ in 0..3 {
                if let Some(aim) = self.best_aim(self.position.get(), p, wanted, more, worst, tried) {
                    return Some(aim);
                }
                let (bot, tried_so_far, not) = (self.clone(), tried.to_vec(), poor.clone());
                let good = move |f: Pos| {
                    let eyes = bot.eyes_in(f, raised).filter(|&eyes| !not.contains(&f) && distance(eyes, middle(p)) <= REACH + 0.3);
                    eyes.is_some_and(|eyes| bot.best_aim(eyes, p, wanted, more, worst, &tried_so_far).is_some())
                };
                if !self.reach_spot(Goal::around(p, good)).await {
                    break;
                }
                self.to_the_middle().await;
                if let Some(aim) = self.best_aim(self.position.get(), p, wanted, more, worst, tried) {
                    return Some(aim);
                }
                poor.push(self.feet());
            }
        }
        None
    }

    /// Steps to the middle of the block we're in, which is where the way to it was worked out from.
    async fn to_the_middle(&self) {
        let f = self.feet();
        for _ in 0..20 {
            if flat(self.position.get(), middle(f)) < 0.05 {
                break;
            }
            turn(self.walk_to(f, f, None)).await;
        }
    }

    async fn click_aim(&self, aim: Aim, wanted: u16) {
        let look = self.face(aim.point);
        // Sneaking, or a chest or a door would open instead.
        let sneak = self.opens_at(aim.on);
        let still = Step { sneak, ..Step::look(look) };
        // The server needs a moment to see us turn, which matters for a block that faces by the way we look.
        let hint = aim::hint(wanted);
        let ticks = if hint.heading.is_some() || hint.tilt.is_some() { 3 } else { 1 + u8::from(sneak) };
        for _ in 0..ticks {
            turn(still.clone()).await;
        }
        let block = self.world.borrow().network_id(aim.on);
        self.use_held(UseOn::Block { at: aim.on, face: aim.click.face, click: aim.cursor(), block });
        turn(still).await;
    }

    // ---- Getting about, and tidying up ----

    /// Goes out of the building before going off, through the door if there is one.
    async fn get_out(self: &Rc<Self>, area: Cuboid) {
        let f = self.feet();
        // On top of it counts as in it: the way down may be a drop.
        if !area.grown(2).contains(f) {
            return;
        }
        let half = |low: i32, high: i32| f64::from(high - low + 1) / 2.0;
        let far = half(area.min.x, area.max.x).hypot(half(area.min.z, area.max.z)) + 1.5;
        let centre = area.middle();
        if self.reach_spot(Goal::off(centre, far)).await {
            return;
        }
        // Walled in: open a wall, which gets filled again on the next round.
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let cells = (1..64).map(|d| pos(f.x + dx * d, f.y, f.z + dz * d)).take_while(|&c| area.contains(c));
            let Some(wall) = cells.into_iter().find(|&c| self.is_solid(c) || self.is_solid(pos(c.x, c.y + 1, c.z))) else { continue };
            let none = FxHashSet::default();
            for p in [pos(wall.x, wall.y + 1, wall.z), wall] {
                self.dig_cell(p, &none).await;
            }
            if self.reach_spot(Goal::off(centre, far)).await {
                return;
            }
        }
    }

    /// The blocks of ours about a site that aren't part of the plan.
    fn scaffolding(&self, area: Cuboid, plan: &Blueprint) -> Vec<Pos> {
        let around = area.grown(8);
        let is_planned = |p: Pos| {
            let cell = pos(p.x - area.min.x, p.y - area.min.y, p.z - area.min.z);
            plan.at(cell).zip(self.state_at(p)).is_some_and(|(w, s)| kind_of(w).name != "air" && todo::is_done(w, s))
        };
        self.life.own.borrow().iter().copied().filter(|&p| around.contains(p) && !is_planned(p)).collect()
    }

    fn note_temps(&self, site: &mut Building, plan: &Blueprint) {
        let mut temps = self.scaffolding(site.area(), plan);
        temps.retain(|&p| self.block_name(p) != "air");
        temps.sort_unstable();
        site.temps = temps.into_iter().map(|p| [p.x, p.y, p.z]).collect();
        self.write_down(site);
    }

    /// Takes our scaffolding away, from the top down.
    async fn tidy(self: &Rc<Self>, site: &mut Building, plan: &Blueprint) {
        let mut temps = self.scaffolding(site.area(), plan);
        temps.retain(|&p| self.block_name(p) != "air");
        if !temps.is_empty() {
            self.now("Taking away my scaffolding");
            temps.sort_unstable_by_key(|p| (Reverse(p.y), p.x, p.z));
            let also: FxHashSet<Pos> = temps.iter().copied().collect();
            for p in temps {
                if self.dig_cell(p, &also).await {
                    self.life.own.borrow_mut().remove(&p);
                }
            }
            self.collect(&|n| is_filler(n), 6.0).await;
        }
        self.note_temps(site, plan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_is_cut_short() {
        assert_eq!(list([("oak_log", 3), ("dirt", 1)]), "3 oak log, 1 dirt");
        let many: Vec<(&str, u32)> = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"].into_iter().map(|n| (n, 1)).collect();
        assert!(list(many).ends_with(", 1 h, 2 more kinds"));
        assert_eq!(list([]), "nothing");
    }
}
