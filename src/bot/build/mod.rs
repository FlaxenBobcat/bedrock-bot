//! Building from a plan: hold the plan against what's there, fetch what the lowest layers take, dig what's wrong, put
//! blocks down from the bottom up, and compare again. So a block that's wrong or blown up is mended by itself, and the
//! job can be broken off and begun again at any time.

pub mod aim;
mod order;
mod own;
pub mod parts;
mod pit;
pub mod plans;
pub mod rooms;
pub mod shapes;
pub(super) mod share;
pub mod site;
mod supply;
pub mod todo;
pub(super) mod wall;
mod yard;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use super::Bot;
use super::bag::spaced;
use super::buildings::{Building, Temporary};
use super::craft::stack_size;
use super::gather::Parts;
use super::hands::{PLACE_SLOT, REACH, beyond};
use super::mover::underfoot;
use super::planner::{Act, Blocked, Token};
use super::script::{Step, turn, until, wait};
use super::travel::apart;
use super::walk::{distance, flat, middle};
use super::work::{GiveUp, Outcome};
use crate::game::blueprint::Blueprint;
use crate::game::cuboid::Cuboid;
use crate::game::data::data;
use crate::game::kind::{Kind, is_filler, is_prop, kind_of};
use crate::game::physics::EYE;
use crate::path::router::{Goal, Opens, Place};
use crate::proto::send::UseOn;
use crate::proto::{Pos, Vec3, pos, vec3};
use aim::{Aim, Click};
use parts::Part;
use supply::Job;

/// Rounds in which nothing gets better before we stop.
const STALLS: u32 = 3;
/// So many blocks at most can be shut in where nobody sees them, and still count as built.
const MOST_SHUT_IN: usize = 8;
/// Rounds of 5 seconds that we wait for the others while nothing of what's left gets done.
const MOST_WAITS: u32 = 6;
/// How often we try to leave a finished building and close it behind us.
const TRIES_TO_LEAVE: usize = 3;
/// The most cells of open space we look through for a way out.
const BIGGEST_ROOM: usize = 8000;
/// Stacks of materials fetched at a time. The rest of the bag is for tools, food and what digging gives.
const STACKS: u32 = 20;
const FEWEST_STACKS: u32 = 3;
/// With no more free slots than this, we empty the bag before a trip for materials.
const ROOM_FOR_A_TRIP: usize = 18;
/// Dirt to climb about on, for anything taller than we can reach from the ground.
const SCAFFOLD: i32 = 24;
/// The same at a big site, where it stays until the end.
const SCAFFOLD_THERE: i32 = 64;
/// The same for something only a little too tall.
const FEW: i32 = 4;
/// Rows of dirt put up to hold floating blocks, in one round.
const MOST_PROPS: u32 = 16;
/// Cells dealt with in one round. More would take too long to go through within a tick, and are more than we carry.
const MOST_TO_PLACE: usize = 1500;
const MOST_TO_DIG: usize = 4000;
/// Blocks looked at in a tick while choosing where a wide plan goes.
const PER_TICK: usize = 40_000;
const SPOTS_PER_TICK: usize = 200;

/// Blocks in a row that we can't get at before we look at the whole site again, and the ticks we leave those alone.
const MOST_MISSED: u32 = 8;
/// The same for our own scaffolding.
const OUT_OF_REACH: u32 = 3;
const NOT_AGAIN: i64 = 2400;
/// So few blocks left of a piece aren't worth long ways round.
const FEW_LEFT: usize = 40;
/// One of us for so many blocks to clear away, and how many rounds the rest of us leave it to them.
const EACH_CLEARS: usize = 4;
const LONGEST_ASIDE: u32 = 24;
/// The same while there's still something to build.
const SHORTLY_ASIDE: u32 = 3;
/// Pieces of a wide building that one of us looks over before going on.
const MOST_LOOKED_AT: usize = 20;
/// With more than this to put down, a block in the way that we can't get at isn't worth much time.
const MUCH: usize = 100;
/// Ticks we'd rather walk than dig through a block that isn't in the way of the building.
const AROUND_ROOMS: f64 = 20.0;
/// Pieces of a plan looked through in a tick, to count what's to do in them.
const COUNTED_PER_TICK: usize = 8;

/// How many of each item something takes.
type Bill = BTreeMap<&'static str, u32>;

/// One build: what, where, and what we've learned on the way.
struct Making<'a> {
    plan: &'a Arc<Blueprint>,
    origin: Pos,
    name: &'a str,
    /// Materials we leave out.
    without: FxHashSet<&'static str>,
    said_stands: bool,
    /// How many pieces of ground it's cut into.
    tiles: usize,
    /// The blocks in place and the blocks there are, of each piece that's done.
    built: Vec<(usize, usize)>,
    /// Stacks fetched at a time. Fewer once that turned out to be more than the bag has room for.
    stacks: u32,
    /// The tick from which we try again to put things in chests by the site.
    no_chests_until: i64,
    /// How many of its layers are under the ground.
    below: i32,
}

/// What makes a block slow to dig out, the worst last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    None,
    /// There's no open space beside it, so we'd have to dig our way to it.
    ShutIn,
    /// There's water beside it, which comes in.
    Wet,
}

/// Whether it's water that others run from: a block put in its place ends that. Plants in water stand in such.
fn stands(k: &Kind) -> bool {
    k.water && (k.source || !k.name.ends_with("water"))
}

/// How far water has run on the level since it last fell: 0 when it's falling, up to 7 at the edge. None: it stands.
fn has_run(k: &Kind) -> Option<i64> {
    let depth = data().property(k.state, "liquid_depth").and_then(|v| v.as_i64()).unwrap_or(0);
    (!stands(k)).then_some(depth % 8)
}

/// Where the water that runs by a block comes from: standing water at the edge of it, which isn't followed any further. Up
/// first and against the stream, as a flood spreads over far more cells than there are on the way to where it begins.
/// `water`: how far the water in a cell has run, if there's any. `most`: how many cells are looked through.
fn springs_of(p: Pos, most: usize, water: impl Fn(Pos) -> Option<Option<i64>>) -> Vec<Pos> {
    let mut seen: FxHashSet<Pos> = FxHashSet::default();
    let mut next = BinaryHeap::new();
    let mut springs = Vec::new();
    let mut at = p;
    loop {
        for c in (0..6).map(|face| beyond(at, face)) {
            // What stands right beside the block is filled in when that's dug.
            match water(c) {
                Some(None) if at != p && seen.insert(c) => springs.push(c),
                Some(Some(run)) if seen.insert(c) => next.push((c.y, Reverse(run), c.x, c.z)),
                _ => {}
            }
        }
        let Some((y, _, x, z)) = next.pop().filter(|_| seen.len() < most) else { return springs };
        at = pos(x, y, z);
    }
}

/// How a piece came out.
enum Left {
    Nothing,
    /// Something is, and no more got done. `better`: whether any did before that.
    Stuck {
        better: bool,
    },
    /// Somebody has built something on that ground.
    Taken,
    /// It's as deep as it may be until the others are too.
    Ahead,
    /// Our strip of it is done, or we can't get to it, and there's other ground to work on.
    ToOthers,
    /// Others are out for all that it still takes.
    ToFetchers,
}

/// What the placing of one block came to.
enum Put {
    Done,
    /// We have none of it.
    Missing,
    Failed,
}

/// We may dig our way through the site for as long as this is around.
pub(super) struct Way<'a>(&'a RefCell<Option<Opens>>);

impl Drop for Way<'_> {
    fn drop(&mut self) {
        self.0.take();
    }
}

/// About how much there is to do in each piece, before anybody has been there: its blocks, and the space to dig out in the
/// layers that go into the ground.
async fn work_in(plan: &Blueprint, pieces: &[Part], below: i32) -> Vec<usize> {
    let mut work = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let to_do = |c: &(Pos, u16)| kind_of(c.1).name != "air" || c.0.y < below;
        work.push(plan.cells_in(piece.fill).filter(to_do).count());
        if i % COUNTED_PER_TICK == COUNTED_PER_TICK - 1 {
            wait(1).await;
        }
    }
    work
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

/// Everywhere one could stand and reach a block.
fn around(p: Pos) -> Cuboid {
    Cuboid::new(pos(p.x - 5, p.y - 6, p.z - 5), pos(11, 10, 11))
}

/// Whether any spot near a block would do. A look through them all takes too long for one tick.
async fn any_around(p: Pos, good: impl Fn(Pos) -> bool) -> bool {
    for (i, spot) in around(p).cells().enumerate() {
        if good(spot) {
            return true;
        }
        if i % SPOTS_PER_TICK == SPOTS_PER_TICK - 1 {
            wait(1).await;
        }
    }
    false
}

/// The item a whole block leaves when it's dug, if that puts the same block back.
fn gives_itself(state: u16) -> Option<&'static str> {
    let (item, count) = todo::needs(state)?;
    let kind = kind_of(state);
    (kind.bulk && count == 1 && !todo::hangs(state) && matches!(kind.block.drops.as_slice(), [only] if only == item)).then_some(item)
}

fn at_offset(origin: Pos, cell: Pos) -> Pos {
    pos(origin.x + cell.x, origin.y + cell.y, origin.z + cell.z)
}

/// The ground a piece stands on, as high as the whole plan.
fn column(origin: Pos, size: Pos, piece: Part) -> Cuboid {
    let fill = piece.fill;
    Cuboid { min: at_offset(origin, pos(fill.min.x, 0, fill.min.z)), max: at_offset(origin, pos(fill.max.x, size.y - 1, fill.max.z)) }
}

/// Whether we can begin with what we hold of a material. Where the count isn't exact, a part of it may already stand, and
/// what we hold may be enough for the rest.
fn will_do(have: i32, needed: i32, is_exact: bool) -> bool {
    have >= needed || have > 0 && !is_exact
}

/// How high a layer of a dig is: as high as we can dig a whole face of while standing on its floor.
const LAYER: i32 = 3;

/// Which layer of a dig a block is in.
fn layer(p: Pos) -> i32 {
    p.y.div_euclid(LAYER)
}

/// Whether a block stands all but free, like those of a pillar or a bridge. After a restart nobody knows any more which ones
/// we put up, and a dig leaves nothing else like it.
fn stands_free(p: Pos, is_open: impl Fn(Pos) -> bool) -> bool {
    const SIDES: usize = 4;
    (0..6).filter(|&side| is_open(beyond(p, side))).count() >= SIDES
}

/// Whether one of the others is nearer to something than we are.
fn is_theirs(at: Vec3, me: Vec3, others: &[Vec3]) -> bool {
    let ours = distance(me, at);
    others.iter().any(|&other| distance(other, at) < ours)
}

/// Whether we'd fall further than one block without `p`. `held_by`: the cells under all of our body, as at an edge what
/// holds us isn't under the middle of it.
fn drops_without(p: Pos, held_by: &[Pos], is_solid: impl Fn(Pos) -> bool) -> bool {
    held_by.contains(&p) && !held_by.iter().any(|&q| q != p && is_solid(q) || is_solid(pos(q.x, q.y - 1, q.z)))
}

/// Whether we'd fall far enough to get hurt without `p`. `held_by`: the cells under all of our body.
fn hurts_without(p: Pos, held_by: &[Pos], is_solid: impl Fn(Pos) -> bool) -> bool {
    /// How far we can fall and not feel it.
    const HARMLESS: i32 = 3;
    let mut below = held_by.iter().flat_map(|q| (0..=HARMLESS).map(|down| pos(q.x, q.y - down, q.z)));
    held_by.contains(&p) && !below.any(|q| q != p && is_solid(q))
}

/// Whether one of those with their eyes here would fall far enough to get hurt without `p`.
fn hurts_others_without(p: Pos, others: &[Vec3], is_solid: impl Fn(Pos) -> bool) -> bool {
    others.iter().any(|&eyes| hurts_without(p, &underfoot(eyes).collect::<Vec<_>>(), &is_solid))
}

/// Whether someone with their eyes here stands on a block, or is about to walk over it.
fn is_crossing(eyes: Vec3, p: Pos) -> bool {
    // At a run with a potion of swiftness it takes them less time than we need for the block.
    const NEAR: f64 = 6.0;
    flat(eyes, middle(p)) < NEAR && (0.4..2.6).contains(&(eyes.y - EYE - f64::from(p.y)))
}

/// Whether whoever was nearer to a drop isn't coming for it: their bag may be full, or they're only passing by. `age`: the
/// ticks it has lain there.
fn is_left_lying(age: i64) -> bool {
    age > 200
}

/// The highest layer with a block that will do. A dig goes down a layer at a time: whoever takes what's in reach below
/// digs a hole of their own, and then everyone has to climb and bridge their way across the holes.
fn top_layer(cells: &[Pos], will_do: impl Fn(Pos) -> bool) -> Option<i32> {
    cells.iter().fold(None, |top, &p| if top.is_none_or(|top| layer(p) > top) && will_do(p) { Some(layer(p)) } else { top })
}

/// The highest layer with more than a few blocks that will do, how many blocks there are in it, and the deepest layer of all.
/// A few that are left over higher up don't hold anybody up.
fn open_layer(cells: &[Pos], will_do: impl Fn(Pos) -> bool) -> (Option<(i32, usize)>, Option<i32>) {
    const A_FEW: usize = 40;
    let mut layers: BTreeMap<i32, Vec<Pos>> = BTreeMap::new();
    cells.iter().for_each(|&p| layers.entry(layer(p)).or_default().push(p));
    let is_open = |cells: &[Pos]| cells.len() > A_FEW && cells.iter().filter(|&&p| will_do(p)).take(A_FEW + 1).count() > A_FEW;
    let top = layers.iter().rev().find(|(_, cells)| is_open(cells)).map(|(&layer, cells)| (layer, cells.len()));
    (top, layers.keys().next().copied())
}

/// Cuts a list down to the first so many, by some order. The rest is for later rounds.
fn keep_first<T, K: Ord>(list: &mut Vec<T>, most: usize, order: impl Fn(&T) -> K) {
    if list.len() > most {
        list.select_nth_unstable_by_key(most, |item| order(item));
        list.truncate(most);
    }
}

/// Whether the open space around a cell stays within an area. One too big to look through counts as open.
fn is_enclosed(from: Pos, area: Cuboid, is_solid: impl Fn(Pos) -> bool) -> bool {
    let (mut seen, mut next) = (FxHashSet::from_iter([from]), vec![from]);
    while let Some(p) = next.pop() {
        if !area.contains(p) || seen.len() > BIGGEST_ROOM {
            return false;
        }
        next.extend((0..6).map(|face| beyond(p, face)).filter(|&c| !is_solid(c) && seen.insert(c)));
    }
    true
}

impl Bot {
    /// The buildings nobody digs into, in the dimension we're in.
    pub fn kept(&self) -> Rc<[Cuboid]> {
        self.buildings_here(|_| true).into()
    }

    /// The houses we've put up ourselves. What lives around them isn't anybody's.
    pub fn houses(&self) -> Vec<Cuboid> {
        self.buildings_here(|b| matches!(b.plan.split('|').next(), Some("base" | "house" | "bunkhouse")))
    }

    fn buildings_here(&self, is_it: impl Fn(&Building) -> bool) -> Vec<Cuboid> {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        self.life.buildings.all().iter().filter(|b| b.server == server && b.dimension == dimension && is_it(b)).map(Building::area).collect()
    }

    pub fn is_in_building(&self, p: Pos) -> bool {
        self.kept().iter().any(|b| b.contains(p))
    }

    /// Whether a block is part of a building, and not in the way of the one we're at work on.
    pub fn is_to_stay(&self, p: Pos) -> bool {
        let is_open = || self.work.opens.borrow().as_ref().zip(self.state_at(p)).is_some_and(|(opens, state)| opens(p, state).is_some());
        self.is_in_building(p) && !is_open() || self.shared_stairs().iter().any(|s| s.is_part(p))
    }

    pub fn state_at(&self, p: Pos) -> Option<u16> {
        self.world.borrow().state(p.x, p.y, p.z)
    }

    // ---- The job ----

    /// Builds a plan with its lowest corner at `origin`. It's written down as `record`, which for a shape goes on after
    /// a "|" with what it's made of. A big plan is built a piece at a time. `ground`: see `Building`.
    pub async fn build(self: &Rc<Self>, plan: Arc<Blueprint>, record: String, origin: Pos, turn: u8, ground: Option<i32>) -> Outcome {
        let name = record.split('|').next().unwrap_or(&record).to_string();
        let area = self.building_at(&plan, &record, origin, turn).0.area();
        let pieces = parts::split(plan.size);
        let tiles = pieces.iter().map(|p| p.tile + 1).max().unwrap_or(1);
        // Of a wide one, we go straight to the ground that's ours.
        if tiles == 1 {
            let _way = self.open_up(&plan, origin, 1);
            self.go_to_site(area).await?;
        }
        // Read again: another bot may have begun it while we were on the way.
        let (mut site, is_new) = self.building_at(&plan, &record, origin, turn);
        if is_new {
            self.check_overlap(area)?;
            // A wide one is checked piece by piece, once each is in view.
            if tiles == 1 {
                self.check_built(&plan, origin, area, false)?;
            }
        }
        site.ground = ground.or(site.ground);
        self.begin_building(&site)?;
        let what = format!("{origin:?} {record}");
        let below = site.ground.map_or(0, |g| g - origin.y);
        let work = if tiles == 1 || self.building_world().is_begun(&what) { Vec::new() } else { work_in(&plan, &pieces, below).await };
        let share = self.building_world().join(what, &self.life.settings.username, &pieces, &work, site.in_turn);
        let _way = self.open_up(&plan, origin, below);
        if !until(200, || self.planner().is_some()).await {
            return GiveUp::because("I have not learned the recipes yet");
        }
        // What we can see of it says what's still missing. Of a wide one we go by the whole plan.
        let is_exact = pieces.len() == 1;
        let bill =
            if is_exact { todo::bill(todo::compare(&plan, origin, |p| self.state_at(p)).place.iter().map(|c| c.1)) } else { todo::bill_of(&plan) };
        let mut making = Making {
            plan: &plan,
            origin,
            name: &name,
            without: self.cannot_get(&bill, is_exact).await,
            said_stands: false,
            tiles,
            built: Vec::new(),
            stacks: STACKS,
            no_chests_until: 0,
            below,
        };
        self.tell_materials(&making, &bill);
        // The base is for the first night, and the bed in it is the part that may not wait.
        if name == "base" {
            self.hunt_first(&bill, &making.without).await;
        }
        // Ground we've left for now, the last piece we got stuck on, and whether anything got better since we last tried it all.
        let (mut aside, mut stuck, mut got_further) = (Vec::new(), None, false);
        let piece_of = |p: Pos| pieces.iter().position(|q| q.fill.contains(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)));
        while !share.is_all_done() || tiles > 1 && share.try_again(piece_of) {
            for p in self.building_world().take_broken(area) {
                let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
                if let Some(broken) = pieces.iter().position(|q| q.fill.contains(cell)) {
                    share.reopen(broken);
                }
            }
            if tiles > 1 {
                self.count_unseen(&mut making, &pieces, &share).await;
                until(100, || !share.is_counting()).await;
            }
            let here = self.feet();
            share.note_stand(pos(here.x - origin.x, here.y - origin.y, here.z - origin.z));
            let chosen = share.choose(&aside);
            if let Some(progress) = share.progress().filter(|_| tiles > 1) {
                self.log(progress);
            }
            let Some(i) = chosen else {
                // While there's ground that waits for the others, we don't give up: it may be ours to dig in a moment.
                match stuck.take_if(|_| !share.is_any_ahead()) {
                    Some(piece) if !got_further => return GiveUp::because(self.what_is_left(&making, piece)),
                    Some(_) => {}
                    // The others are at the last of it, or of a layer.
                    None => {
                        if self.help_out(&making, &site, &share).await || self.fetch_ahead(&mut making, &pieces, &share).await {
                            aside.clear();
                            continue;
                        }
                        self.now(format!("Waiting for the others to finish {name}"));
                        let _patient = self.work.watch.patiently();
                        wait(200).await;
                    }
                }
                got_further = false;
                aside.clear();
                continue;
            };
            let piece = pieces[i];
            match self.work_on(&mut making, &mut site, i, piece, &share).await? {
                Left::Nothing => {
                    making.built.push(self.count_done(&plan, origin, piece.fill));
                    share.note_done(i);
                    got_further = true;
                }
                Left::Taken => {
                    share.note_taken(piece.tile);
                    got_further = true;
                }
                // It isn't chosen again before it may go on, or before there's room for us.
                Left::Ahead => {}
                Left::ToOthers => aside.push(i),
                Left::ToFetchers => {
                    aside.push(i);
                    got_further = true; // that's no reason to give up
                }
                Left::Stuck { better } => {
                    if pieces.len() == 1 {
                        return GiveUp::because(self.what_is_left(&making, piece));
                    }
                    // Somebody else gets on with it.
                    if share.is_moving(i) {
                        aside.push(i);
                        got_further = true;
                        continue;
                    }
                    self.log(format!("Left for later: {}", self.what_is_left(&making, piece)));
                    if share.leave_for_later(i) {
                        got_further = true;
                        continue;
                    }
                    aside.push(i);
                    stuck = Some(piece);
                    got_further |= better;
                }
            }
        }
        // Another bot may have seen to the last of it.
        if pieces.len() == 1 && making.built.is_empty() {
            making.built.push(self.count_done(&plan, origin, pieces[0].fill));
        }
        let taken = share.taken();
        let is_closed = self.step_out(&mut making, &mut site).await;
        self.take_table_back(site.area()).await;
        site.done = taken.is_empty() && is_closed;
        if let Some(yard) = self.life.buildings.latest(&site).and_then(|b| b.yard) {
            self.work.needed.take();
            self.put_by(&mut making, &site, Some(yard)).await;
        }
        self.write_down(&site);
        let report = self.report_of(&making, &bill, &site, making.built.len() >= pieces.len(), taken.len());
        self.say(report);
        Ok(())
    }

    /// Builds one piece until nothing of it is left to do, or no more gets done.
    async fn work_on(
        self: &Rc<Self>,
        making: &mut Making<'_>,
        site: &mut Building,
        number: usize,
        piece: Part,
        share: &share::Share,
    ) -> Outcome<Left> {
        let (plan, origin) = (making.plan, making.origin);
        let area = column(origin, plan.size, piece);
        self.work.plan.replace((Arc::downgrade(plan), origin));
        // On a wide site we'd be walking all over it, and the others with us.
        let tidied = if making.tiles > 1 { area.grown(2) } else { site.area().grown(8) };
        let (mut stalls, mut first, mut fewest) = (0, None, usize::MAX);
        making.without.extend(share.missing());
        // What we couldn't get when we began may have been dug up here since.
        for item in self.on_hand_at_site(making.without.iter().copied().collect()).await {
            making.without.remove(item);
        }
        // How much was left while we waited for the others, and for how many rounds that hasn't changed.
        let mut waited = (0, 0);
        // The same while others clear up.
        let mut cleared = 0;
        // Where we've looked into where the water comes from.
        let mut followed: FxHashSet<Pos> = FxHashSet::default();
        // The rounds in a row that we've stood aside because nothing got better.
        let mut rests = 0;
        let (storey, storeys) = share.storey(number);
        let goes_on = storey < storeys;
        loop {
            // A round that finds nothing to do mustn't go on to the next within the same tick.
            wait(1).await;
            // Another bot may have found out before us. Once we've begun here we see for ourselves, as there may be scaffolding
            // of ours to take away.
            if first.is_none() && share.is_done(number) {
                return Ok(Left::Nothing);
            }
            if share.is_spare() {
                // Whoever stays here takes our scaffolding away too. The next layers are waiting for us.
                self.note_temps(site, plan);
                return Ok(Left::Ahead);
            }
            let went = {
                let _on_the_way = self.turns_round();
                self.go_to_piece(area, &|| !share.is_spare()).await
            };
            if let Err(why) = went {
                if share.is_spare() {
                    return Ok(Left::Ahead);
                }
                share.note_no_way(piece.tile);
                if !share.is_work_beside(piece.tile) {
                    return Err(why);
                }
                return Ok(Left::Stuck { better: first.is_some_and(|at_first| fewest < at_first) });
            }
            // A distant piece may not have been on the map when we resumed the build.
            if first.is_none() {
                self.restore_temps(site, tidied);
            }
            if !self.check_tile(making, site, piece.tile)? {
                return Ok(Left::Taken);
            }
            // Once it's built, what's left may be anywhere, and we'd be climbing up there again every time.
            if making.tiles > 1 && !share.is_digging() && !share.note_built(number, false) {
                self.go_to_level(Cuboid { min: at_offset(origin, piece.fill.min), max: at_offset(origin, piece.fill.max) }).await;
            }
            // These don't wait until somebody has dug a bag full, as there may be nothing left to dig.
            if self.help_with(&[Job::Stairs, Job::Order], making, site, share).await {
                continue;
            }
            let mut todo = self.still_to_do(plan, origin, &making.without, piece);
            wait(1).await;
            // The first layers come with all there is to dig above them, and the last ones with what's below. When it's
            // about these layers alone, that's for whoever is at the others.
            if share.is_rest(number) || storey > 1 && !goes_on && !todo.place.is_empty() {
                let layers = Cuboid { min: at_offset(origin, piece.fill.min), max: at_offset(origin, piece.fill.max) };
                todo.dig.retain(|&p| layers.contains(p));
            }
            // Scaffolding stays until everything is built, unless it stands where something else is to be. Holes we make to get
            // at it are closed once it's all gone, or we'd be shutting each other out and in again.
            let was_built = share.note_built(number, todo.place.is_empty() && todo.unknown == 0);
            let is_built = todo.place.is_empty() || making.tiles > 1 && was_built && todo.place.len() <= FEW_LEFT;
            let is_last_of_all = !goes_on && is_built && !share.is_building_apart_from(number);
            if !is_last_of_all {
                let props = self.building_world().props();
                let is_planned = |p: Pos| {
                    plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)).is_some_and(|s| kind_of(s).name != "air")
                };
                todo.dig.retain(|&p| is_planned(p) || !props.contains_key(&p) && !self.stands_free(p));
            }
            // A tower of scaffolding comes down with its lowest block, so nobody goes for the rest of it.
            if todo.place.is_empty() {
                let all: FxHashSet<Pos> = todo.dig.iter().copied().collect();
                todo.dig.retain(|&p| !(self.is_upper_frame(p) && all.contains(&pos(p.x, p.y - 1, p.z))));
            }
            // When several build, a wall sometimes goes up over a bit of floor that isn't right yet. Nobody can get at it then,
            // and nobody can see it either.
            let mut wrong = todo.dig.len() + todo.place.len() + todo.unknown;
            if todo.unknown == 0 && wrong <= MOST_SHUT_IN && self.are_out_of_sight(plan, origin, &todo) {
                wrong = 0;
            }
            // The pillars and bridges of the others don't count, or we'd climb up to take them down on pillars of our own.
            let props = self.building_world().props();
            let is_prop = |p: &Pos| props.contains_key(p) || self.stands_free(*p);
            let rock: Vec<Pos> = todo.dig.iter().copied().filter(|p| !is_prop(p)).collect();
            let (to_place, loose) = (todo.place.len(), todo.dig.len() - rock.len());
            share.note_left(number, wrong.saturating_sub(loose));
            share.note_loose(number, if is_last_of_all { loose } else { 0 });
            if wrong == 0 && !goes_on && !is_last_of_all && making.tiles > 1 {
                share.note_left(number, 0);
                if share.is_building_apart_from(number) {
                    return Ok(Left::ToOthers);
                }
                continue;
            }
            if wrong == 0 {
                let _shut = (making.tiles > 1 && !goes_on).then(|| self.break_through());
                // What hung on our scaffolding comes down with it, so we look again after taking any away.
                if !goes_on && self.tidy(site, plan, tidied, true).await {
                    continue;
                }
                return Ok(Left::Nothing);
            }
            // Nobody goes deeper than the layer that's open here or right beside.
            let parts = format!("{} to dig, {to_place} to put down, {loose} of scaffolding", rock.len());
            let (top, lowest) = open_layer(&rock, |p| self.trouble_with(p) == Trouble::None && !self.is_skipped(p));
            // The rest of a lower band is little, and nobody has to wait for it, nor it for them.
            let (floor, is_ahead) = if share.is_rest(number) { (None, false) } else { share.note_dig(piece.tile, top, lowest) };
            if is_ahead {
                // Our scaffolding here goes with the next layer, whoever digs it.
                self.life.own.borrow_mut().retain(|&p| !area.contains(p));
                return Ok(Left::Ahead);
            }
            let (open, below): (Vec<Pos>, Vec<Pos>) = todo.dig.iter().partition(|&&p| floor.is_none_or(|floor| layer(p) >= floor));
            todo.dig = open;
            let is_layered = !below.is_empty();
            // They go when we come by, and the rest of them at the very end.
            let mut standing = Vec::new();
            if is_layered && lowest.is_some() {
                (standing, todo.dig) = todo.dig.into_iter().partition(is_prop);
            }
            let (part, strips) = share.team(number);
            // For a handful a few of us do: with everybody at it, more is put up to climb on than comes down, and we stand on
            // what the others want to dig.
            let (each, longest) = if is_last_of_all { (EACH_CLEARS, LONGEST_ASIDE) } else { (1, SHORTLY_ASIDE) };
            if making.tiles > 1 && !goes_on && part as usize >= wrong.div_ceil(each) && cleared < longest {
                cleared += 1;
                if !is_last_of_all && share.is_open_beside(piece.tile) {
                    return Ok(Left::ToOthers);
                }
                // What we put up beside the building is nobody else's to take away.
                if is_last_of_all && self.tidy(site, plan, tidied, true).await {
                    continue;
                }
                self.now(format!("Waiting for the others to finish the last of {}", making.name));
                let _patient = self.work.watch.patiently();
                self.clear_off(&todo).await;
                wait(100).await;
                continue;
            }
            // Whoever is done with their strip of a layer helps with the rest of it, as there's more to come below.
            let lends_a_hand = is_layered && !todo.dig.iter().any(|&p| share::strip(p, area, strips) == part);
            // When the others are nearer to all that's left, we'd only be walking behind them. Then we begin on the next one.
            let mut leaves_rest = false;
            if strips > 1 && lends_a_hand {
                let next = below.iter().copied().filter(|&p| floor.is_some_and(|floor| layer(p) == floor - 1));
                let next: Vec<Pos> = next.filter(|&p| share::strip(p, area, strips) == part && !self.is_skipped(p)).collect();
                leaves_rest = !next.is_empty();
                if leaves_rest && self.are_all_theirs(&todo.dig) {
                    (todo.dig, leaves_rest) = (next, false);
                }
            }
            if strips > 1 && !lends_a_hand {
                let whole = if making.tiles == 1 { site.area() } else { area };
                let is_ours = |p: Pos| share::strip(p, whole, strips) == part;
                let has_work = todo.dig.iter().any(|&p| is_ours(p)) || todo.place.iter().any(|c| is_ours(c.0));
                // Done with ours, we help the others here with what none of them is close to.
                let (me, others) = (self.position.get(), self.fellows());
                let is_free = |p: Pos| !is_theirs(middle(p), me, &others);
                let helps = !has_work && todo.place.iter().any(|c| is_free(c.0) && !making.without.contains(todo::needs(c.1).map_or("", |n| n.0)));
                if helps {
                    todo.place.retain(|c| is_free(c.0));
                    todo.dig.retain(|&p| is_free(p));
                }
                if !has_work && !helps {
                    // To the others our scaffolding is in the way, and they'd wait for us to take it down.
                    if self.tidy(site, plan, tidied, false).await {
                        continue;
                    }
                    // There may be something to do on other ground, or beside the building.
                    if making.tiles > 1 && (share.is_open_beside(piece.tile) || goes_on) {
                        return Ok(Left::ToOthers);
                    }
                    if waited.0 != wrong {
                        waited = (wrong, 0);
                    }
                    waited.1 += 1;
                }
                // When they get no further, we lend a hand with what's left.
                if has_work {
                    todo.dig.retain(|&p| is_ours(p));
                    todo.place.retain(|c| is_ours(c.0));
                } else if helps {
                    // We've picked it already.
                } else if waited.1 <= MOST_WAITS {
                    self.now(format!("Waiting for the others to finish {}", making.name));
                    let _patient = self.work.watch.patiently();
                    self.clear_off(&todo).await;
                    wait(100).await;
                    continue;
                }
            }
            let at_first = *first.get_or_insert(wrong);
            stalls = if wrong < fewest { 0 } else { stalls + 1 };
            if wrong < fewest {
                rests = 0;
            }
            fewest = fewest.min(wrong);
            // With others at work here, one of them may just be in the way.
            if stalls >= STALLS && strips > 1 && rests < MOST_WAITS {
                rests += 1;
                self.tidy(site, plan, tidied, false).await;
                let _patient = self.work.watch.patiently();
                wait(100).await;
                continue;
            }
            if stalls >= STALLS {
                self.tidy(site, plan, tidied, false).await;
                return Ok(Left::Stuck { better: fewest < at_first });
            }
            let which = if making.tiles > 1 { format!(", layers {} to {}, piece {} of {}", piece.fill.min.y + 1, piece.fill.max.y + 1, piece.tile + 1, making.tiles) } else { String::new() };
            // The last of it may be behind walls and floors that are done. We go in by the shortest way, and what we break for
            // that is put back like anything else that's missing.
            let _shut = (making.tiles > 1 && (wrong <= FEW_LEFT || is_last_of_all) && !share.is_digging()).then(|| self.break_through());
            let status = format!("Building {}{which}: {wrong} blocks to go ({parts})", making.name);
            self.now(&*status);
            // What takes an animal may be a long way off. The rest of the building doesn't wait for it.
            // Unless the rest got stuck: then we go for it all, rather than give up with it never tried.
            let animals = if stalls == 0 { self.hunted(&todo.place) } else { Vec::new() };
            // Neither does it wait for ladders and torches that we'd first have to go and find wood or coal for. All of a
            // base is fetched in one go, as that begins with nothing.
            let last = if making.name == "base" {
                animals.clone()
            } else if stalls == 0 {
                [animals.clone(), self.fittings_we_lack(&todo.place)].concat()
            } else {
                Vec::new()
            };
            // Asking how to get each thing takes a few milliseconds, so the round goes on in the next tick.
            wait(1).await;
            if todo::put_off(&mut todo.place, &last) && todo.dig.is_empty() {
                // The base is for the first night: it's no time to wander off after animals that aren't around.
                if making.name == "base" && self.leave_out_unseen(&todo.place, &mut making.without) {
                    continue;
                }
                if !making.said_stands && !animals.is_empty() {
                    making.said_stands = true;
                    let names = animals.iter().map(|&item| spaced(item)).collect::<Vec<_>>().join(", ");
                    self.say(format!("It stands. Still to come is what takes an animal: {names}."));
                }
            }
            let mut in_the_way = [todo.dig, standing, self.leaves_above(area)].concat();
            // What we couldn't get at a moment ago waits until there's nothing else. Neither do we go on trying, or try what
            // another bot just did, while there's a lot to put down.
            let has_much_to_place = making.tiles > 1 && to_place > MUCH;
            if has_much_to_place {
                let missed = self.building_world().missed();
                in_the_way.retain(|p| !missed.contains(p));
            } else if in_the_way.iter().any(|&p| !self.is_skipped(p)) {
                in_the_way.retain(|&p| !self.is_skipped(p));
            }
            let tried = if has_much_to_place { in_the_way.clone() } else { Vec::new() };
            // Wet blocks are dug last, and by then the water runs over everything below. So one of us shuts it off first.
            if part == 0 && self.filler_count() > 0 {
                let is_wet = |p: &Pos| !followed.contains(p) && self.trouble_with(*p) == Trouble::Wet;
                let wet = in_the_way.iter().copied().filter(is_wet).max_by_key(|p| p.y);
                if let Some(wet) = wet {
                    followed.insert(wet);
                    if self.stop_flow(wet).await {
                        continue;
                    }
                }
            }
            let is_more = is_layered || in_the_way.len() > MOST_TO_DIG;
            keep_first(&mut in_the_way, MOST_TO_DIG, |&p| (self.trouble_with(p), Reverse(p.y)));
            self.work.needed.replace(self.next_batch(&todo.place, area, making));
            let (mut no_tool, mut picks_up) = (FxHashSet::default(), true);
            while !in_the_way.is_empty() {
                // With no chest for it, what we dig is left lying, but only for as long as it takes to try again.
                let may_try = making.no_chests_until;
                let jobs = self.jobs_for_us(making, share);
                let is_full = || {
                    // A bot with nothing in its hands to put away is as good as any for a job that's open.
                    share.is_job_open(&jobs) || if picks_up { self.has_a_load(yard::FILLING_UP) } else { may_try > 0 && self.tick.get() >= may_try }
                };
                let is_left = |cells: &[Pos]| share.is_spare() || tried.iter().any(|&p| self.is_skipped(p)) || leaves_rest && self.are_all_theirs(cells) || is_layered && self.are_all_props(cells);
                {
                    let _on_the_way = self.turns_round();
                    in_the_way = self.clear_site(&in_the_way, &mut no_tool, picks_up, &is_full, &is_left).await;
                }
                self.take_back(None).await;
                if !in_the_way.is_empty() {
                    let has_helped = self.help_out(making, site, share).await;
                    if self.has_a_load(yard::FILLING_UP) || !picks_up {
                        picks_up = self.make_space(making, site).await;
                    } else if !has_helped {
                        continue; // somebody else took that job
                    }
                    self.go_to_site(area).await?;
                    self.now(&*status);
                }
            }
            // Nothing is put down while there's a lot to dig: we'd only be walking up and down in between.
            if is_more || share.is_spare() {
                continue;
            }
            let is_left_to_others = self.fetch_materials(&todo.place, area, making, site, Some(share)).await;
            self.go_to_site(area).await?;
            self.now(&*status);
            let next = self.next_to_place(&todo.place, making, strips == 1);
            // The rest is fetched once there's nothing left to dig.
            if next.is_empty() && share.is_digging() && share.is_work_beside(piece.tile) {
                self.tidy(site, plan, tidied, false).await;
                return Ok(Left::ToOthers);
            }
            if next.is_empty() && is_left_to_others {
                self.tidy(site, plan, tidied, false).await;
                if share.is_work_beside(piece.tile) {
                    return Ok(Left::ToFetchers);
                }
                self.now(format!("Waiting for the others to fetch what {} takes", making.name));
                stalls = 0;
                let _patient = self.work.watch.patiently();
                wait(100).await;
                continue;
            }
            let began = self.tick.get();
            self.place_cells(&next, &making.without).await;
            self.take_back(None).await;
            self.note_temps(site, plan);
            // Nothing could be done just now. Trying again at once would come to the same.
            if self.tick.get() - began < 10 {
                wait(20).await;
            }
            // As soon as its chest stands, so that we're at home there even if something else can't be had.
            if making.name == "base" {
                self.move_in(plan, origin);
            }
        }
    }

    /// Whether all that's left are solid blocks of the plan with nothing but solid blocks round them.
    fn are_out_of_sight(&self, plan: &Blueprint, origin: Pos, left: &todo::Todo) -> bool {
        let left: FxHashSet<Pos> = left.dig.iter().copied().chain(left.place.iter().map(|c| c.0)).collect();
        let planned = |p: Pos| plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z));
        let is_solid = |state: u16| kind_of(state).bulk && !kind_of(state).name.contains("glass");
        let is_covered = |p: Pos| left.contains(&p) || self.state_at(p).is_some_and(is_solid);
        left.iter().all(|&p| planned(p).is_some_and(is_solid) && (0..6).all(|side| is_covered(beyond(p, side))))
    }

    fn has_pickaxe(&self) -> bool {
        self.pick_level() > 0
    }

    /// The lowest of these cells that we hold something for, as many as one round deals with. Of those at one height, the
    /// ones with something to click now come first: the others may have to wait for them.
    fn next_to_place(&self, cells: &[(Pos, u16)], making: &Making<'_>, is_alone: bool) -> Vec<(Pos, u16)> {
        let held: FxHashSet<&str> = self.bag.slot_names().into_iter().collect();
        let can: Vec<(Pos, u16)> = cells.iter().copied().filter(|c| todo::needs(c.1).is_some_and(|n| held.contains(n.0))).collect();
        // Put on top of a cell that isn't dug out yet, or that we've nothing for, a block would shut that in: a floor under a
        // wall can't be seen from anywhere any more.
        // Nor may it count on one that somebody else is to put there.
        let planned = |p: Pos| making.plan.at(pos(p.x - making.origin.x, p.y - making.origin.y, p.z - making.origin.z));
        let covers = |p: Pos| {
            let below = pos(p.x, p.y - 1, p.z);
            let missing = planned(below).filter(|&w| kind_of(w).bulk && self.state_at(below).is_some_and(|s| !todo::is_done(w, s)));
            let is_open = self.kind(below).is_some_and(|k| k.replaceable) && cells.iter().any(|c| c.0 == below);
            missing.and_then(todo::needs).is_some_and(|n| !making.without.contains(n.0) && !(is_open && held.contains(n.0)))
        };
        let shuts_in = |&(p, w): &(Pos, u16)| {
            // The other half of a bed lies beside it.
            let is_bed = |p: &Pos| planned(*p).is_some_and(|w| kind_of(w).name == "bed");
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| pos(p.x + x, p.y, p.z + z));
            covers(p) || kind_of(w).name == "bed" && beside.into_iter().filter(is_bed).any(covers)
        };
        let mut next: Vec<(Pos, u16)> = can.iter().copied().filter(|c| !shuts_in(c)).collect();
        // By ourselves we'd get no further. With others about, one of them is at it, or stands in the way for a moment.
        if next.is_empty() && is_alone {
            next = can;
        }
        keep_first(&mut next, 3 * MOST_TO_PLACE, |c| c.0.y);
        let mut rated: Vec<(bool, (Pos, u16))> = next.into_iter().map(|c| (!self.has_support(c.0, c.1), c)).collect();
        keep_first(&mut rated, MOST_TO_PLACE, |r| (r.1.0.y, r.0));
        rated.into_iter().map(|r| r.1).collect()
    }

    /// Looks over a piece of ground of a wide building, once, for what somebody built: that's never dug away. Returns
    /// whether we may build on it.
    fn check_tile(&self, making: &Making<'_>, site: &mut Building, tile: usize) -> Outcome<bool> {
        if making.tiles == 1 || site.checked.contains(&tile) {
            return Ok(true);
        }
        // By another bot, perhaps: what it has left standing there since is no stranger's.
        if self.life.buildings.latest(site).is_some_and(|b| b.checked.contains(&tile)) {
            site.checked.push(tile);
            return Ok(true);
        }
        let pieces = parts::split(making.plan.size);
        let ground = pieces.iter().find(|p| p.tile == tile).expect("there's a piece on every tile");
        let area = column(making.origin, making.plan.size, *ground);
        if let Err(why) = self.check_built(making.plan, making.origin, area, true) {
            // Nothing of it stands yet, so it needn't be remembered.
            if site.checked.is_empty() && self.count_done(making.plan, making.origin, ground.fill).0 == 0 {
                self.life.buildings.forget(site).map_err(|e| GiveUp::Because(format!("I can't write down where I build: {e}")))?;
                return Err(why);
            }
            self.say(format!("I leave out one piece of the ground: {why}."));
            return Ok(false);
        }
        site.checked.push(tile);
        self.write_down(site);
        Ok(true)
    }

    /// Our crafting table, left standing from the gathering, would make whatever lives around here look like somebody's.
    async fn take_table_back(self: &Rc<Self>, building: Cuboid) {
        let is_left = |t: &Pos| !building.contains(*t) && self.distance_to(*t) < 32.0 && self.block_name(*t) == "crafting_table";
        if let Some(t) = self.work.table.get().filter(is_left)
            && self.travel(Goal::beside(t), 2).await
        {
            self.pack_up().await;
        }
    }

    /// The chest of our base is the one we fill from now on.
    fn move_in(&self, plan: &Blueprint, origin: Pos) {
        let chest = plan.cells().find(|c| kind_of(c.1).name == "chest").map(|c| at_offset(origin, c.0));
        if let Some(chest) = chest.filter(|&c| self.block_name(c) == "chest" && self.home() != Some(c)) {
            self.set_home(chest);
        }
    }

    /// The record of this plan at this place, and whether it's a new one.
    pub(super) fn building_at(&self, plan: &Blueprint, name: &str, origin: Pos, turn: u8) -> (Building, bool) {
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
        let new =
            || Building { plan: name.into(), server, dimension, at, size, done: false, turn, ground: None, temps: Vec::new(), checked: Vec::new(), yard: None, stairs: None, in_turn: true };
        let mut site = known.unwrap_or_else(new);
        (site.size, site.done) = (size, false);
        (site, is_new)
    }

    /// Two buildings of ours don't go into the same space.
    fn check_overlap(&self, area: Cuboid) -> Outcome {
        if self.kept().iter().any(|other| other.overlaps(&area)) {
            return GiveUp::because("I can't build there: another building of mine stands there");
        }
        Ok(())
    }

    /// Nothing that somebody built may be in the way of a new building, apart from what the plan has there anyway.
    /// `is_wide`: whether it's a piece of a wide site, with all there is in the rock below it.
    fn check_built(&self, plan: &Blueprint, origin: Pos, area: Cuboid, is_wide: bool) -> Outcome {
        let world = self.world.borrow();
        let is_wild = |p: Pos| is_wide && world.at(p).is_some_and(|k| site::is_found_in_rock(k.name));
        let planned = |p: Pos| {
            let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
            plan.at(cell).zip(world.state(p.x, p.y, p.z)).is_some_and(|(wanted, is)| todo::is_done(wanted, is))
        };
        // What the plan has nothing to say about is left alone anyway.
        let is_left = |p: Pos| plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)).is_none();
        match site::built_in(&world, area, |p| planned(p) || is_left(p) || is_wild(p) || self.life.own.borrow().contains(&p)) {
            Some((p, name)) => {
                GiveUp::because(format!("I can't build there: something is built, such as {} at {}, {}, {}", spaced(name), p.x, p.y, p.z))
            }
            None => Ok(()),
        }
    }

    /// Writes the building down, so that it's left alone from now on and can be gone on with.
    fn begin_building(&self, site: &Building) -> Outcome {
        self.restore_temps(site, site.area().grown(8));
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

    /// Writes a new building down before we set off, if nothing speaks against it that we can see from here, so that another
    /// bot with the same order joins us there.
    pub(super) fn note_early(&self, plan: &Blueprint, record: &str, origin: Pos, turn: u8) {
        let (site, is_new) = self.building_at(plan, record, origin, turn);
        let area = site.area();
        // A wide one is checked piece by piece later.
        let is_wide = parts::split(plan.size).iter().any(|p| p.tile > 0);
        let looks_free = is_wide || self.is_mapped(area) && self.check_built(plan, origin, area, false).is_ok();
        if is_new && self.check_overlap(area).is_ok() && looks_free {
            self.write_down(&site);
        }
    }

    /// Whether the server has shown us all of a box.
    pub(super) fn is_mapped(&self, area: Cuboid) -> bool {
        let corners = [(area.min.x, area.min.z), (area.min.x, area.max.z), (area.max.x, area.min.z), (area.max.x, area.max.z)];
        corners.iter().all(|c| self.kind(pos(c.0, area.middle().y, c.1)).is_some())
    }

    /// Gets near enough that all of a box is on the map.
    async fn go_to_site(self: &Rc<Self>, area: Cuboid) -> Outcome {
        self.go_to_piece(area, &|| true).await
    }

    /// The same, for as long as we're needed there.
    async fn go_to_piece(self: &Rc<Self>, area: Cuboid, is_needed: &dyn Fn() -> bool) -> Outcome {
        let centre = area.middle();
        let (wide, high) = ((area.max.x - area.min.x + 1).max(area.max.z - area.min.z + 1), area.max.y - area.min.y + 1);
        let range = f64::from(wide) / 2.0 + 12.0;
        if apart(self.feet(), centre) > range || !self.is_mapped(area) {
            self.pack_up().await; // the plan may need the table, and it's a long way back for the wood
            self.now(format!("Going to the building site at {}, {}, {}", centre.x, area.min.y, centre.z));
            self.travel_far_while(Goal::near(centre, range - 4.0, high + 16), centre, is_needed).await;
            until(100, || self.is_mapped(area) || !is_needed()).await;
        }
        if self.is_mapped(area) { Ok(()) } else { GiveUp::because("I can't get to the building site") }
    }

    /// Counts what's left of the pieces in view that nobody has looked at yet. After a restart much of it may be there
    /// already, and to some of it there may be no way.
    async fn count_unseen(&self, making: &mut Making<'_>, pieces: &[Part], share: &share::Share) {
        let area = |i: usize| column(making.origin, making.plan.size, pieces[i]);
        for _ in 0..MOST_LOOKED_AT {
            let Some(i) = share.look_at(|i| self.is_mapped(area(i))) else { return };
            let todo = self.still_to_do(making.plan, making.origin, &making.without, pieces[i]);
            let props = self.building_world().props();
            let to_dig = todo.dig.iter().filter(|&p| !props.contains_key(p) && !self.stands_free(*p)).count();
            match to_dig + todo.place.len() {
                _ if todo.unknown > 0 => share.look_again(i),
                0 => {
                    making.built.push(self.count_done(making.plan, making.origin, pieces[i].fill));
                    share.note_done(i);
                }
                left => share.note_left(i, left),
            }
            wait(1).await;
        }
    }

    /// What a piece of the plan lacks against what's there, without what we leave out.
    fn still_to_do(&self, plan: &Blueprint, origin: Pos, without: &FxHashSet<&str>, piece: Part) -> todo::Todo {
        let mut todo = todo::compare_within(plan, origin, piece.clear, piece.fill, |p| self.state_at(p));
        todo.place.retain(|c| todo::needs(c.1).is_some_and(|n| !without.contains(n.0)));
        let own = self.life.own.borrow();
        let wants_nothing = |p: Pos| {
            let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
            plan.at(cell).is_some_and(|s| kind_of(s).name == "air")
        };
        // Our own scaffolding stays until the end. Some blocks can't be broken at all.
        // Water and lava can't be dug away, and neither can blocks like bedrock.
        let can_go = |k: &Kind| !k.water && !k.lava && k.block.hardness.is_some_and(|h| h >= 0.0);
        // A ladder that none of us put up is somebody's way in, and ours too. So what it hangs on stays as well.
        let props = self.building_world().props();
        let is_ladder = |p: Pos| self.block_name(p) == "ladder" && !props.contains_key(&p) && !own.contains(&p);
        let hangs_there = |p: Pos, side: u8| {
            let q = beyond(p, side);
            is_ladder(q) && self.state_at(q).is_some_and(|s| data().property(s, "facing_direction").and_then(|v| v.as_u64()) == Some(side.into()))
        };
        let is_somebodys = |p: Pos| is_ladder(p) || (2..6).any(|side| hangs_there(p, side));
        let put_off = self.building_world().put_off();
        let is_let_be = |p: Pos| put_off.contains(&p) || self.is_on_a_pole(plan, origin, p);
        todo.dig.retain(|&p| !is_let_be(p));
        todo.place.retain(|c| !is_let_be(c.0));
        todo.dig.retain(|&p| !((own.contains(&p) || is_somebodys(p)) && wants_nothing(p)) && self.kind(p).is_some_and(can_go));
        todo
    }

    /// Whether a block is part of a ladder that somebody put up on something of their own, which is neither in the plan nor
    /// rock, or of what that hangs on. All of it stays, even where the plan has something else.
    fn is_on_a_pole(&self, plan: &Blueprint, origin: Pos, p: Pos) -> bool {
        let hung_on = |q: Pos| {
            let faces = self.state_at(q).filter(|_| self.block_name(q) == "ladder").and_then(|s| data().property(s, "facing_direction")).and_then(|v| v.as_u64());
            faces.filter(|f| (2..6).contains(f)).map(|f| beyond(q, f as u8 ^ 1))
        };
        let is_a_pole = |q: Pos| {
            let wanted = plan.at(pos(q.x - origin.x, q.y - origin.y, q.z - origin.z));
            let is_planned = self.state_at(q).zip(wanted).is_some_and(|(s, w)| todo::is_done(w, s));
            let name = self.block_name(q);
            !is_planned && !is_filler(name) && !site::is_rock(name) && !self.building_world().is_prop_at(q)
        };
        hung_on(p).is_some_and(is_a_pole) || (2..6).any(|side| hung_on(beyond(p, side)) == Some(p)) && is_a_pole(p)
    }

    /// Materials there is no way for us to get. `is_exact`: whether the bill says what's still missing, and not what the
    /// whole plan takes.
    async fn cannot_get(&self, bill: &Bill, is_exact: bool) -> FxHashSet<&'static str> {
        let mut out = FxHashSet::default();
        for (&item, &n) in bill {
            // Water and lava only if we have them in a bucket.
            let is_liquid = item.ends_with("_bucket");
            // What runs out later on is left out then.
            if will_do(self.count(item), n as i32, is_exact && !is_liquid) || !self.parts_at_home(&[(item, n as i32)], Parts::Anything).is_empty() {
                continue;
            }
            if is_liquid || self.plan_for(&[(item, n as i32)], &Blocked::default()).is_err() {
                out.insert(item);
            }
            // Planning takes a moment, and a big plan has many materials.
            wait(1).await;
        }
        out
    }

    fn tell_materials(&self, making: &Making<'_>, bill: &Bill) {
        let have = bill.iter().filter_map(|(&item, &n)| Some((item, (self.count(item).max(0) as u32).min(n))).filter(|h| h.1 > 0));
        let out = bill.iter().filter(|c| making.without.contains(c.0)).map(|(&item, &n)| (item, n));
        let s = making.plan.size;
        let mut text = format!("To build {} ({} x {} x {}) I need {}.", making.name, s.x, s.y, s.z, list(bill.iter().map(|(&i, &n)| (i, n))));
        text += &format!(" I have {}.", list(have));
        if !making.without.is_empty() {
            // Too long for the chat, but somebody who wants to bring them has to know them all.
            let all: Vec<String> = out.clone().map(|(item, n)| format!("{n} {}", spaced(item))).collect();
            self.log(format!("All that I can't get for {}: {}", making.name, all.join(", ")));
            text += &format!(" I can't get {}, so I leave that out.", list(out));
        }
        self.say(text);
    }

    /// How many blocks of a piece of the plan are as they should be, and how many there are.
    fn count_done(&self, plan: &Blueprint, origin: Pos, piece: Cuboid) -> (usize, usize) {
        let blocks = plan.cells_in(piece).filter(|c| kind_of(c.1).name != "air");
        blocks.fold((0, 0), |(done, all), (cell, wanted)| {
            let is = self.state_at(at_offset(origin, cell)).is_some_and(|s| todo::is_done(wanted, s));
            (done + usize::from(is), all + 1)
        })
    }

    /// `is_all`: whether we've seen the whole of it, and not only the pieces that were ours.
    fn report_of(&self, making: &Making<'_>, bill: &Bill, site: &Building, is_all: bool, taken: usize) -> String {
        let (done, all) = making.built.iter().fold((0, 0), |sum, b| (sum.0 + b.0, sum.1 + b.1));
        let whose = if is_all { "" } else { " of my pieces" };
        let mut text = format!("Done: {done} of {all} blocks{whose}.");
        let out = bill.iter().filter(|c| making.without.contains(c.0)).map(|(&item, &n)| (item, n));
        let out: Vec<(&str, u32)> = if making.tiles == 1 {
            let left = todo::compare(making.plan, making.origin, |p| self.state_at(p));
            let missing = left.place.iter().map(|c| c.1).filter(|&s| todo::needs(s).is_some_and(|n| making.without.contains(n.0)));
            todo::bill(missing).into_iter().collect()
        } else {
            out.collect()
        };
        if !out.is_empty() {
            text += &format!(" Left out: {}.", list(out));
        }
        if taken > 0 {
            text += &format!(" I left out {taken} pieces of the ground, as something is built there.");
        }
        if !site.temps.is_empty() {
            text += &format!(" I couldn't take away {} of my scaffolding blocks.", site.temps.len());
        }
        let unknown: u32 = making.plan.unknown.values().sum();
        if unknown > 0 {
            text += &format!(" The file also has {unknown} blocks I don't know.");
        }
        text
    }

    fn what_is_left(&self, making: &Making<'_>, piece: Part) -> String {
        let (plan, origin) = (making.plan, making.origin);
        let (done, all) = self.count_done(plan, origin, piece.fill);
        let todo = self.still_to_do(plan, origin, &making.without, piece);
        let example = todo.place.first().map(|c| (c.0, format!("put {} at", spaced(kind_of(c.1).name))));
        let example = example.or_else(|| todo.dig.first().map(|&p| (p, format!("dig the {} at", spaced(self.block_name(p))))));
        let example = example.map_or(String::new(), |(p, what)| format!(", for one I can't {what} {}, {}, {}", p.x, p.y, p.z));
        let full = if self.bag.free_slots() == 0 { ". My bag is full too" } else { "" };
        format!("I'm getting no further: {done} of {all} blocks are in place{example}{full}")
    }

    // ---- Materials ----

    /// The animals we'd have to go after for a material, and how much of what they drop. None: it takes none.
    fn animals_for(&self, item: &'static str, n: u32) -> Option<(Vec<&'static str>, i32)> {
        let at_home: i32 = self.parts_at_home(&[(item, n as i32)], Parts::Anything).iter().filter(|p| p.0 == item).map(|p| p.1).sum();
        if self.count(item) + at_home >= n as i32 {
            return None;
        }
        let plan = self.plan_for(&[(item, n as i32)], &Blocked::default()).unwrap_or_default();
        plan.into_iter().find_map(|s| match s.act {
            Act::Hunt { mobs } => Some((mobs, s.count)),
            // Four make wool. Far from sheep the string would have to come from webs in a mine, which can take all night.
            Act::Gather { .. } if s.token == "string" => Some((vec!["sheep"], (s.count + 3) / 4)),
            _ => None,
        })
    }

    /// The materials for these cells that take an animal.
    fn hunted(&self, place: &[(Pos, u16)]) -> Vec<&'static str> {
        todo::bill(place.iter().map(|c| c.1)).into_iter().filter(|&(item, n)| self.animals_for(item, n).is_some()).map(|c| c.0).collect()
    }

    /// What hangs or stands on other blocks in these cells and that we have none of.
    fn fittings_we_lack(&self, place: &[(Pos, u16)]) -> Vec<&'static str> {
        let fittings = todo::bill(place.iter().map(|c| c.1).filter(|&s| todo::hangs(s)));
        fittings.into_keys().filter(|&item| self.count(item) == 0).collect()
    }

    /// Whether enough of these animals are about for what they drop.
    fn are_about(&self, mobs: &[&str], drops: i32) -> bool {
        // One from each animal, unless there are shears to take more.
        let wanted = if self.count("shears") > 0 { 1 } else { drops as usize };
        self.prey(Some(mobs), true).len() >= wanted
    }

    /// Fetches what takes an animal before anything else, if there are enough of them about now.
    async fn hunt_first(self: &Rc<Self>, bill: &Bill, without: &FxHashSet<&str>) {
        for (&item, &n) in bill.iter().filter(|c| !without.contains(c.0)) {
            if let Some((mobs, drops)) = self.animals_for(item, n)
                && self.are_about(&mobs, drops)
            {
                self.now(format!("Getting {} first, while the {} are about", spaced(item), mobs[0]));
                if let Err(why) = self.obtain(item, n as i32).await {
                    self.log(format!("No {} yet: {why}", spaced(item)));
                }
            }
        }
    }

    /// Gives up on materials that there aren't enough animals in sight for. Returns whether there were any.
    fn leave_out_unseen(&self, place: &[(Pos, u16)], without: &mut FxHashSet<&'static str>) -> bool {
        let before = without.len();
        for (item, n) in todo::bill(place.iter().map(|c| c.1)) {
            let Some((mobs, drops)) = self.animals_for(item, n) else { continue };
            if !self.are_about(&mobs, drops) {
                let (mob, item_name) = (mobs[0], spaced(item));
                self.say(format!("There aren't enough {mob} about, so I leave out the {item_name}. Order build base again when there are more."));
                without.insert(item);
            }
        }
        without.len() > before
    }

    /// The blocks to get about on at a big site: those we have most of apart from what we're about to build with, or else
    /// those there are most of in the chests by the site.
    fn to_climb_on(&self, batch: &[(Token, i32)]) -> Token {
        const GOOD: [Token; 3] = ["cobblestone", "cobbled_deepslate", "dirt"];
        let to_spare = |item: Token| self.count(item) - batch.iter().find(|t| t.0 == item).map_or(0, |t| t.1);
        let most = |have: &dyn Fn(Token) -> i32| GOOD.into_iter().rev().map(|item| (have(item), item)).max_by_key(|h| h.0).filter(|h| h.0 > 0);
        if let Some((_, item)) = most(&to_spare).filter(|h| h.0 >= SCAFFOLD_THERE / 2) {
            return item;
        }
        let stock = self.site_stock();
        most(&|item| stock.iter().find(|s| s.0 == item).map_or(0, |s| s.1)).or_else(|| most(&to_spare)).map_or("dirt", |h| h.1)
    }

    /// What the lowest cells take, as much as we fetch in one go, and some blocks to climb about on.
    fn next_batch(&self, place: &[(Pos, u16)], area: Cuboid, making: &Making<'_>) -> Vec<(Token, i32)> {
        let mut batch = todo::batch(place, |item| u32::from(stack_size(item)), making.stacks);
        batch.retain(|c| !making.without.contains(c.0));
        let has_dirt = self.world.borrow().dimension == 0; // elsewhere it uses whatever blocks it carries
        if has_dirt && making.tiles > 1 {
            // On a big site what we climb on stays there until the end, and the chests are full of rock.
            let climbed_on = self.to_climb_on(&batch);
            match batch.iter_mut().find(|t| t.0 == climbed_on) {
                Some(t) => t.1 += SCAFFOLD_THERE,
                None => batch.push((climbed_on, SCAFFOLD_THERE)),
            }
        } else if has_dirt && area.max.y - area.min.y > 2 && !batch.iter().any(|t| t.0 == "dirt") {
            batch.push(("dirt", SCAFFOLD));
        } else if has_dirt && area.max.y - area.min.y == 2 && !batch.iter().any(|t| t.0 == "dirt") && !self.has_pickaxe() {
            // Its top is just too high to click from the ground, and rock we stand on is lost when it's dug by hand.
            batch.push(("dirt", FEW));
        }
        batch
    }

    /// Fetches the next materials. A bag that's too full for them is no reason to stop: placing what we have makes room.
    /// `share`: with those we build with. While they dig, we only get what's in the chests by the site. Returns whether we
    /// went for nothing because enough others are after all of it.
    async fn fetch_materials(
        self: &Rc<Self>,
        place: &[(Pos, u16)],
        area: Cuboid,
        making: &mut Making<'_>,
        site: &Building,
        share: Option<&share::Share>,
    ) -> bool {
        let batch = self.next_batch(place, area, making);
        // What's only for climbing isn't fetched again for every block of it we've used.
        let is_built_with = |item: &str| place.iter().any(|c| todo::needs(c.1).is_some_and(|n| n.0 == item));
        let is_enough = |&(item, n): &(Token, i32)| self.count(item) >= if is_filler(item) && !is_built_with(item) { n / 2 } else { n };
        let targets: Vec<(Token, i32)> = batch.iter().copied().filter(|c| !is_enough(c)).collect();
        self.work.needed.replace(batch);
        if targets.is_empty() {
            return false;
        }
        let stays = share.is_some_and(share::Share::is_digging);
        if stays && self.on_hand_at_site(targets.iter().map(|t| t.0).collect()).await.is_empty() {
            return false;
        }
        self.get_out(area).await;
        // What we dig on a trip needs room, or it's left lying.
        let room = if stays || share.is_none() { yard::FILLING_UP } else { ROOM_FOR_A_TRIP };
        if self.has_a_load(room) {
            self.make_space(making, site).await;
        }
        if stays {
            self.fetch_near(&targets).await;
            return false;
        }
        self.take_materials(&targets).await;
        let mut targets = targets;
        let mut errand = None;
        if let Some(share) = share {
            targets.retain(|&(item, n)| self.count(item) < n);
            // There's no need to go far for something to climb on.
            if self.filler_count() > 0 {
                targets.retain(|t| !is_filler(t.0) || is_built_with(t.0));
            }
            // Somebody may have looked for it since we began here.
            let missing = share.missing();
            making.without.extend(targets.iter().map(|t| t.0).filter(|item| missing.contains(item) && self.count(item) == 0));
            targets.retain(|t| !making.without.contains(t.0));
            if targets.is_empty() {
                return false;
            }
            // What has to be found for it is what the others may be after as well.
            let made_from = |t: &(Token, i32)| {
                let plan = self.plan_for(&[*t], &Blocked::default()).unwrap_or_default();
                plan.iter().filter(|s| matches!(s.act, Act::Gather { .. } | Act::Hunt { .. })).map(|s| s.token).collect()
            };
            let ours = errand.insert(share.go_for(targets.iter().map(|t| (t.0, made_from(t)))));
            targets.retain(|t| ours.items.contains(&t.0));
            if targets.is_empty() {
                return true;
            }
        }
        let before = making.without.clone();
        if let Err(GiveUp::Full) = self.fetch_all(targets, &mut making.without).await {
            self.log("My bag is full, so I build with what I have first");
            making.stacks = (making.stacks / 2).max(FEWEST_STACKS);
            self.close_screen();
            self.make_space(making, site).await;
        }
        if let Some(share) = share {
            making.without.difference(&before).for_each(|item| share.note_missing(item));
        }
        drop(errand);
        false
    }

    /// Gets materials for the layers that come next, from the chests by the site, while there's no room for us at these.
    /// Returns whether we got any.
    async fn fetch_ahead(self: &Rc<Self>, making: &mut Making<'_>, pieces: &[Part], share: &share::Share) -> bool {
        let next = share.next_band();
        if next.is_empty() || share.is_digging() || self.bag.free_slots() <= yard::FILLING_UP {
            return false;
        }
        let piece = pieces[next[rand::random_range(0..next.len())]];
        let todo = self.still_to_do(making.plan, making.origin, &making.without, piece);
        let batch = self.next_batch(&todo.place, column(making.origin, making.plan.size, piece), making);
        let targets: Vec<(Token, i32)> = batch.into_iter().filter(|&(item, n)| self.count(item) < n).collect();
        if self.on_hand_at_site(targets.iter().map(|t| t.0).collect()).await.is_empty() {
            return false;
        }
        self.now("Getting materials for the next layers");
        let before = self.bag.free_slots();
        self.take_materials(&targets).await;
        self.bag.free_slots() < before
    }

    async fn fetch_all(self: &Rc<Self>, targets: Vec<(Token, i32)>, without: &mut FxHashSet<&'static str>) -> Outcome {
        let failed = self.obtain_all(targets.clone()).await;
        match &failed {
            Err(why) if *why != GiveUp::Full => self.log(format!("Fetching materials: {why}")),
            _ => return failed,
        }
        // One at a time, to find what can't be had. Looking for the one thing we just tried again wouldn't help.
        let only_one = targets.len() == 1;
        for (item, n) in targets {
            if self.count(item) >= n {
                continue;
            }
            match if only_one { failed.clone() } else { self.obtain(item, n).await } {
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

    /// Digging out a site with bare hands takes far longer than making a shovel or an axe for it first.
    async fn tools_for_site(self: &Rc<Self>, cells: &[Pos], gave_up: &mut FxHashSet<&'static str>) {
        /// Ticks of digging a tool has to save to be worth going for wood.
        const WORTH_IT: f64 = 600.0;
        /// How many blocks a wooden tool lasts for, and one of stone.
        const WOOD_LASTS: usize = 59;
        const STONE_LASTS: usize = 131;
        /// Pickaxes made in one go for a big site. Down there it's a long way to the next tree.
        const MOST_SPARE: usize = 4;
        let status = self.job_status();
        for (kind, wooden, stone) in
            [("shovel", "wooden_shovel", "stone_shovel"), ("axe", "wooden_axe", "stone_axe"), ("pickaxe", "wooden_pickaxe", "stone_pickaxe")]
        {
            let has_one = || self.uses_left(kind, 1) > 0;
            if has_one() || gave_up.contains(kind) {
                continue;
            }
            let saved = |&p: &Pos| {
                let block = self.kind(p)?.block;
                Some(self.best_tool(block)?.1 - self.ticks_with(block, wooden)).filter(|&ticks| ticks > 0.0)
            };
            let saves: Vec<f64> = cells.iter().filter_map(saved).collect();
            if saves.iter().sum::<f64>() >= WORTH_IT {
                if self.take_tool_at_site(stone).await {
                    self.now(&*status);
                    continue;
                }
                let count = if kind == "pickaxe" { (saves.len() / STONE_LASTS).clamp(1, MOST_SPARE) } else { 1 };
                self.try_for(if saves.len() > WOOD_LASTS { stone } else { wooden }, count as i32).await;
                if !has_one() {
                    gave_up.insert(kind);
                }
                self.now(&*status);
            }
        }
    }

    /// The highest block we can get at from where we stand, so that we walk as little as we can. Else the highest of all
    /// of them, the closest first, but those that are more trouble last. What somebody else is nearer to we leave to them
    /// while there's anything else, or we'd all be standing round the same last few blocks.
    fn next_to_dig(&self, cells: &[Pos]) -> usize {
        let me = self.position.get();
        let others = self.fellows();
        let is_afloat = self.digs_slowly();
        // What somebody stands on comes last: without it they'd fall, in a pit a long way.
        let held = self.under_others();
        let props = self.building_world().props();
        let is_prop = |p: Pos| props.contains_key(&p) || self.stands_free(p);
        let top = top_layer(cells, |p| !held.contains(&p) && !is_prop(p) && self.trouble_with(p) == Trouble::None);
        let in_reach = |p: Pos| {
            let is_next = props.get(&p).copied().unwrap_or_else(|| top.is_none_or(|top| layer(p) >= top) || self.stands_free(p));
            let is_close = !is_afloat && !held.contains(&p) && is_next && self.distance_to(p) <= REACH - 0.4;
            is_close
                && !is_theirs(middle(p), me, &others)
                && self.trouble_with(p) == Trouble::None
                && self.stays_up_without(p)
                && !self.carries_others(p)
                && self.view(p).is_ok()
        };
        // Towers go one after the other. By height we'd be walking from one to the next for a single block of each.
        let are_props = cells.iter().all(|&p| is_prop(p));
        let best = |only_reachable: bool| {
            let trouble = |i: usize| if only_reachable { Trouble::None } else { self.trouble_with(cells[i]) };
            // Of what's in reach the highest, and otherwise the nearest of the layer.
            let height = |p: Pos| if only_reachable { p.y } else if are_props { 0 } else { layer(p) };
            let is_last = |p: &Pos| held.contains(p) || !only_reachable && is_prop(*p);
            let key = |i: usize| (is_last(&cells[i]), trouble(i), Reverse(height(cells[i])));
            let fit: Vec<(usize, _)> = (0..cells.len()).filter(|&i| !only_reachable || in_reach(cells[i])).map(|i| (i, key(i))).collect();
            let first = fit.iter().map(|&(_, key)| key).min()?;
            let last = |i: usize| (!only_reachable && is_theirs(middle(cells[i]), me, &others), distance(me, middle(cells[i])));
            let fit = fit.into_iter().filter(|f| f.1 == first).map(|(i, _)| (i, last(i)));
            fit.min_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(i, _)| i)
        };
        best(true).or_else(|| best(false)).expect("there are some left")
    }

    /// Which of our own scaffolding goes next: the highest that we can get at from here, or else the nearest.
    fn next_to_take(&self, cells: &[Pos]) -> usize {
        let me = self.position.get();
        let in_reach = |&i: &usize| self.distance_to(cells[i]) <= REACH && self.stays_up_without(cells[i]) && self.view(cells[i]).is_ok();
        let far = |i: usize| distance(me, middle(cells[i]));
        let nearest = || (0..cells.len()).min_by(|&a, &b| far(a).total_cmp(&far(b)));
        (0..cells.len()).filter(in_reach).max_by_key(|&i| cells[i].y).or_else(nearest).expect("there are some left")
    }

    /// Where the other bots are that we can see.
    fn fellows(&self) -> Vec<Vec3> {
        self.players.borrow().iter().filter(|p| !p.gone && self.life.friends.include(&p.name)).map(|p| p.pos).collect()
    }

    /// Whether another bot is nearer to each of these than we are.
    fn are_all_theirs(&self, cells: &[Pos]) -> bool {
        let (me, others) = (self.position.get(), self.fellows());
        cells.iter().all(|&p| is_theirs(middle(p), me, &others))
    }

    /// Picks up what lies about, except what another bot is nearer to and may still come for.
    async fn collect_ours(self: &Rc<Self>, range: f64) {
        let is_ours = |id: u64, _: &'static str| {
            let drop = self.entities.borrow().get(&id).map(|e| (e.pos, self.tick.get() - e.born));
            let me = self.position.get();
            drop.is_some_and(|(at, age)| distance(at, me) <= range + EYE && (is_left_lying(age) || !is_theirs(at, me, &self.fellows())))
        };
        self.collect_where(&is_ours, range).await;
    }

    /// Leaves just over the top of a building, which would keep us from working on its roof. Leaves that somebody put
    /// there stay.
    fn leaves_above(&self, area: Cuboid) -> Vec<Pos> {
        let mut over = area.grown(1);
        (over.min.y, over.max.y) = (area.max.y + 1, area.max.y + 2);
        let is_wild = |k: &Kind| k.leaves && data().property(k.state, "persistent_bit").and_then(|v| v.as_u64()) != Some(1);
        over.cells().filter(|&p| self.kind(p).is_some_and(is_wild) && !self.kept().iter().any(|other| *other != area && other.contains(p))).collect()
    }

    /// Takes out what's in the way, and picks up what comes of it unless told not to. `no_tool`: the tools there's no way to
    /// get. `is_enough`: asked now and then whether to stop. Returns what's left then. `is_left`: asked whether what's left can
    /// be left to the others.
    pub(super) async fn clear_site(
        self: &Rc<Self>,
        cells: &[Pos],
        no_tool: &mut FxHashSet<&'static str>,
        picks_up: bool,
        is_enough: &dyn Fn() -> bool,
        is_left: &dyn Fn(&[Pos]) -> bool,
    ) -> Vec<Pos> {
        let mut pending = cells.to_vec();
        let also: FxHashSet<Pos> = cells.iter().copied().collect();
        let (mut dug, mut missed) = (0, 0);
        // Where we've looked into where the water comes from.
        let mut followed: FxHashSet<Pos> = FxHashSet::default();
        while !pending.is_empty() {
            // Again and again, as tools wear out.
            if dug % 24 == 0 {
                self.eat_at_site().await;
                self.tools_for_site(&pending, no_tool).await;
            }
            pending.retain(|&p| self.block_name(p) != "air");
            if pending.is_empty() || is_left(&pending) {
                pending.clear();
                break;
            }
            let p = pending.swap_remove(self.next_to_dig(&pending));
            if self.trouble_with(p) == Trouble::Wet && self.filler_count() > 0 && followed.insert(p) && self.stop_flow(p).await {
                pending.push(p);
                continue;
            }
            self.take_back(Some(p)).await;
            if !self.dig_cell(p, &also).await {
                let held = self.players.borrow().iter().filter(|o| !o.gone && underfoot(o.pos).any(|q| q == p)).count();
                self.log(format!("I couldn't dig the {} at {}, {}, {}, with {held} standing on it. In view: {}", spaced(self.block_name(p)), p.x, p.y, p.z, self.view(p).is_ok()));
                self.skip(p, NOT_AGAIN);
                self.building_world().note_missed(p);
                // Somebody who only stands on it for a moment doesn't count.
                if held == 0 {
                    self.note_failed(p, "dig");
                }
                missed += 1;
                // The rest are likely behind the same rock. Time to look at it all again.
                if missed >= MOST_MISSED {
                    return Vec::new();
                }
                continue;
            }
            missed = 0;
            dug += 1;
            if dug % 24 == 0 && picks_up {
                self.collect_ours(5.0).await;
            }
            if dug % 8 == 0 && is_enough() {
                return pending;
            }
        }
        if dug > 0 && picks_up {
            self.collect_ours(6.0).await;
        }
        pending
    }

    fn stands_free(&self, p: Pos) -> bool {
        let world = self.world.borrow();
        stands_free(p, |c| world.passable_at(c))
    }

    /// Whether there's nothing left but what one of us put down.
    fn are_all_props(&self, cells: &[Pos]) -> bool {
        let props = self.building_world().props();
        cells.iter().all(|p| props.contains_key(p) || self.stands_free(*p))
    }

    fn trouble_with(&self, p: Pos) -> Trouble {
        let world = self.world.borrow();
        let beside = || (0..6).map(|face| beyond(p, face));
        let mut water = beside().filter_map(|c| world.at(c)).filter(|k| k.water).peekable();
        // What stands there is filled in first. What runs comes from somewhere else.
        if water.peek().is_some() && (!water.all(stands) || self.filler_count() == 0) {
            Trouble::Wet
        } else if beside().any(|c| world.passable_at(c)) {
            Trouble::None
        } else {
            Trouble::ShutIn
        }
    }

    /// Whether we're afloat or have our head under water, where digging takes several times as long.
    fn digs_slowly(&self) -> bool {
        self.is_water(self.head()) || self.in_water() && !self.on_ground()
    }

    fn is_skipped(&self, p: Pos) -> bool {
        self.work.skip.borrow().get(&p).is_some_and(|&until| until > self.tick.get())
    }

    /// Digs a way through the ground to within reach of a block in it. Only for a building that goes into the ground.
    async fn dig_way_in(self: &Rc<Self>, p: Pos) -> bool {
        self.work.opens.borrow().is_some() && self.travel(Goal::in_reach_of(p, REACH - 1.5), 2).await
    }

    /// Until the result is dropped, we may dig our way through the ground a building goes into, for the lowest `below` of
    /// its layers. What's as planned stays, and rather through what's to go than through the rock around it.
    pub(super) fn open_up(&self, plan: &Arc<Blueprint>, origin: Pos, below: i32) -> Way<'_> {
        if below > 0 {
            let plan = plan.clone();
            let opens = move |p: Pos, found: u16| {
                let cell = pos(p.x - origin.x, p.y - origin.y, p.z - origin.z);
                match plan.at(cell) {
                    Some(wanted) if kind_of(wanted).name == "air" => Some(0.0),
                    // Above the ground too, or whoever stands on a pillar there can't get down, and builds bridges on and on.
                    None => Some(AROUND_ROOMS),
                    _ if cell.y >= below => None,
                    Some(wanted) => (!todo::is_done(wanted, found)).then_some(AROUND_ROOMS),
                }
            };
            self.work.opens.replace(Some(Rc::new(opens)));
        }
        Way(&self.work.opens)
    }

    /// Until the result is dropped, we turn round on the way once others will do where we're going.
    fn turns_round(&self) -> impl Drop + use<'_> {
        struct OnTheWay<'a>(&'a std::cell::Cell<bool>);
        impl Drop for OnTheWay<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        self.work.turns_round.set(true);
        OnTheWay(&self.work.turns_round)
    }

    /// Whether digging a block from these feet won't drop us further than one block.
    fn keeps_footing(&self, feet: Pos, p: Pos) -> bool {
        p != pos(feet.x, feet.y - 1, feet.z) || self.is_solid(pos(p.x, p.y - 1, p.z))
    }

    /// The same from where we are now.
    fn stays_up_without(&self, p: Pos) -> bool {
        let held_by: Vec<Pos> = underfoot(self.position.get()).collect();
        self.keeps_footing(self.feet(), p) && !drops_without(p, &held_by, |q| self.is_solid(q))
    }

    /// Digs a block in view, unless we or somebody else would fall and get hurt without it. For somebody who's walking over
    /// it we wait a moment.
    async fn dig_with_care(self: &Rc<Self>, p: Pos, temporary: bool) -> bool {
        const ACROSS: u32 = 20;
        let allowed = || !temporary || self.verified_prop(p);
        if !allowed() {
            return false;
        }
        let hurts = || {
            let held_by: Vec<Pos> = underfoot(self.position.get()).collect();
            !self.in_water() && (hurts_without(p, &held_by, |q| self.is_solid(q)) || self.hurts_without_tower(p))
        };
        // At the edge of the next block we only have to step onto it.
        let f = self.feet();
        let under = pos(f.x, f.y - 1, f.z);
        if hurts() && under != p && self.is_solid(under) {
            self.to_the_middle().await;
        }
        if hurts() || !allowed() || !self.shut_out(p).await {
            return false;
        }
        // If they don't get off it, it stays for another time.
        let tower = self.tower_on(p);
        let is_gone = until(ACROSS, || !self.carries_others(p)).await && !hurts() && !self.lets_others_fall(p) && allowed() && self.dig_one(p).await;
        if is_gone && !tower.is_empty() {
            self.gather_tower(&tower).await;
        }
        is_gone
    }

    /// Whether somebody else stands on a block, and would fall and get hurt without it.
    fn lets_others_fall(&self, p: Pos) -> bool {
        let others: Vec<Vec3> = self.players.borrow().iter().filter(|o| !o.gone).map(|o| o.pos).collect();
        self.is_tower_in_use(p) || hurts_others_without(p, &others, |q| self.is_solid(q))
    }

    /// Whether a block with nothing under it is one that somebody else is walking over.
    fn carries_others(&self, p: Pos) -> bool {
        self.is_tower_in_use(p) || !self.is_solid(pos(p.x, p.y - 1, p.z)) && self.players.borrow().iter().any(|o| !o.gone && is_crossing(o.pos, p))
    }

    /// Fills the lava and the standing water that touch a block, before that block goes and it runs out over us. What's in
    /// the way of the plan is dug out again later. Returns whether there's no lava left.
    async fn shut_out(self: &Rc<Self>, p: Pos) -> bool {
        const TRIES: u32 = 3;
        const ANSWER: u32 = 10;
        // A click on grass and the like would put the block right there.
        if self.kind(p).is_none_or(|k| k.replaceable) {
            return true;
        }
        for side in 0..6 {
            let at = beyond(p, side);
            let is_lava = || self.kind(at).is_some_and(|k| k.lava);
            let comes_in = || self.kind(at).is_some_and(|k| k.lava || stands(k));
            for _ in 0..TRIES {
                if !comes_in() || !self.hold_filler().await {
                    break;
                }
                self.put_down(Place { on: p, at, side });
                until(ANSWER, || !comes_in()).await;
            }
            if is_lava() {
                self.log(format!("I can't fill in the lava at {}, {}, {}", at.x, at.y, at.z));
                return false;
            }
        }
        true
    }

    /// Follows the water that runs by a block to where it comes from, and puts blocks there. Then the rest runs dry by itself.
    /// Returns whether any of it is shut off now.
    async fn stop_flow(self: &Rc<Self>, p: Pos) -> bool {
        /// Water that we look through, and springs that we close in one go.
        const FOLLOWED: usize = 800;
        const SPRINGS: usize = 6;
        const DRAINS: u32 = 30;
        let mut springs = {
            let world = self.world.borrow();
            springs_of(p, FOLLOWED, |c| world.at(c).filter(|k| k.water).map(has_run))
        };
        let here = self.position.get();
        springs.sort_by(|&a, &b| distance(here, middle(a)).total_cmp(&distance(here, middle(b))));
        let (found, mut closed) = (springs.len(), 0);
        for at in springs.into_iter().take(SPRINGS) {
            let names = self.bag.slot_names();
            let Some(filler) = names.into_iter().find(|n| is_filler(n)) else { break };
            let is_near = self.distance_to(at) <= REACH - 0.4 && self.feet() != at || self.travel(Goal::in_reach_of(at, REACH - 0.8), 2).await;
            if is_near && self.get_in_view(at).await && self.place_against(at, filler).await {
                closed += 1;
            }
        }
        if closed > 0 {
            self.log(format!("Closed {closed} springs that ran to {}, {}, {}", p.x, p.y, p.z));
            wait(DRAINS).await;
        } else {
            self.log(format!("I couldn't close any of the {found} springs I know of that run to {}, {}, {}", p.x, p.y, p.z));
        }
        closed > 0
    }

    /// Takes away one block of the site. `also`: blocks that are to go as well, if they're in front of it.
    async fn dig_cell(self: &Rc<Self>, p: Pos, also: &FxHashSet<Pos>) -> bool {
        self.dig_cell_for(p, also, false).await
    }

    async fn dig_cell_for(self: &Rc<Self>, p: Pos, also: &FxHashSet<Pos>, cleanup: bool) -> bool {
        if self.block_name(p) == "air" {
            return true;
        }
        let is_in_reach = self.distance_to(p) <= REACH && self.view(p).is_ok() && self.stays_up_without(p);
        if self.digs_slowly() || !is_in_reach {
            let bot = self.clone();
            let good = move |f: Pos| {
                let eyes = bot.eyes_in(f, false);
                eyes.is_some_and(|eyes| {
                    distance(eyes, middle(p)) <= REACH - 0.4 && bot.keeps_footing(f, p) && bot.world.borrow().view(eyes, p).is_ok()
                })
            };
            // In water it takes up to 25 times as long, so we'd rather stand where it's dry.
            let (bot, on) = (self.clone(), good.clone());
            let is_dry = move |f: Pos| !bot.is_water(f) && !bot.is_water(pos(f.x, f.y + 1, f.z)) && on(f);
            let is_there = any_around(p, &is_dry).await && self.reach_spot(Goal::around(p, is_dry)).await
                || is_in_reach
                || any_around(p, &good).await && self.reach_spot(Goal::around(p, good)).await;
            // With rock all round there's nowhere to stand yet, so we dig our way to it.
            if !is_there && !self.dig_way_in(p).await {
                return false;
            }
        }
        for _ in 0..4 {
            let Err(before) = self.view(p) else { return self.dig_with_care(p, cleanup).await };
            let Some(&first) = before.iter().find(|&&b| also.contains(&b) || !cleanup && self.work.gather.may_dig_at(b) && self.may_dig(b)) else { return false };
            if !self.dig_with_care(first, cleanup).await {
                return false;
            }
        }
        false
    }

    /// Where our eyes would be if we stood in a cell. None: we couldn't stand there. `raised`: there needn't be anything
    /// under us yet, as we can put it up on the way.
    pub(super) fn eyes_in(&self, f: Pos, raised: bool) -> Option<Vec3> {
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
            // On top of one that has to wait, a block would shut that in.
            let is_open = |c: &(Pos, u16)| !pending.iter().any(|b| b.0 == pos(c.0.x, c.0.y - 1, c.0.z) && kind_of(b.1).bulk);
            let ready = pending.iter().enumerate().filter(|(_, c)| have(c.1) && self.has_support(c.0, c.1) && is_open(c));
            let next = ready.min_by(|a, b| {
                let (a, b) = (a.1, b.1);
                todo::rank(a.0, a.1).cmp(&todo::rank(b.0, b.1)).then(distance(me, middle(a.0)).total_cmp(&distance(me, middle(b.0))))
            });
            let Some((i, _)) = next else {
                let lowest = pending.iter().filter(|c| have(c.1) && is_open(c)).min_by_key(|c| todo::rank(c.0, c.1)).copied();
                props += 1;
                if let Some((p, wanted)) = lowest.filter(|_| props <= MOST_PROPS)
                    && self.prop_up(p, wanted).await
                {
                    continue;
                }
                if let Some((p, _)) = lowest.filter(|_| props <= MOST_PROPS) {
                    self.note_failed(p, "put down");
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
            self.take_back(Some(p)).await;
            if kind_of(wanted).name == "cactus" {
                self.clear_beside(p).await;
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
                Put::Failed => {
                    if let Some(lid) = self.take_lid(p).await {
                        let is_in = matches!(self.put(p, wanted, true).await, Put::Done);
                        pending.push(lid);
                        if is_in {
                            continue;
                        }
                    }
                    self.log(format!("I couldn't put {} at {}, {}, {}", spaced(kind_of(wanted).name), p.x, p.y, p.z));
                    self.note_failed(p, "put down");
                    // Whatever goes on top of it would only make it harder to get at.
                    pending.retain(|c| c.0 != pos(p.x, p.y + 1, p.z));
                }
            }
        }
    }

    /// Whoever comes next needn't find out all over again that there's no doing it.
    fn note_failed(&self, p: Pos, what: &str) {
        // Walled in we'd manage nothing at all, and that says nothing about the block.
        if self.mover.is_shut_in() {
            return;
        }
        if self.building_world().note_failed(p, &self.life.settings.username) {
            self.log(format!("Nobody manages to {what} the block at {}, {}, {} ({} there now), so it waits until all the rest is done", p.x, p.y, p.z, spaced(self.block_name(p))));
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

    /// Takes away what we've put up beside a cell, for what breaks with anything solid next to it.
    async fn clear_beside(self: &Rc<Self>, p: Pos) {
        for q in (2..6).map(|side| beyond(p, side)) {
            if self.kind(q).is_some_and(|k| k.bulk && is_filler(k.name)) && !self.is_needed(q) {
                self.dig_cell(q, &FxHashSet::default()).await;
            }
        }
    }

    /// What was missing when its surroundings were built can be shut in on all sides by now. Takes away a block beside it
    /// that we can get at and that we get back whole. Returns that one, to put it back.
    async fn take_lid(self: &Rc<Self>, p: Pos) -> Option<(Pos, u16)> {
        let sides: Vec<Pos> = (0..6).map(|side| beyond(p, side)).collect();
        if !sides.iter().all(|&q| self.holds_others(q)) {
            return None;
        }
        for q in sides {
            let Some((state, item)) = self.state_at(q).and_then(|s| Some((s, gives_itself(s)?))) else { continue };
            let bot = self.clone();
            let good = move |f: Pos| {
                let eyes = bot.eyes_in(f, false).filter(|&eyes| distance(eyes, middle(q)) <= REACH - 0.4);
                eyes.is_some_and(|eyes| bot.keeps_footing(f, q) && bot.world.borrow().view(eyes, q).is_ok())
            };
            if !self.opens_at(q) && any_around(q, good).await && self.dig_cell(q, &FxHashSet::default()).await {
                self.collect(&|n| n == item, 5.0).await;
                return Some((q, state));
            }
        }
        None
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
            self.building_world().note_prop(cell, filler);
            self.note_step(cell);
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
            self.work.watch.changed(p, kind_of(found).name, self.tick.get());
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
        let any_way = any_way && !aim::is_well_known(kind_of(wanted).name);
        // The likely clicks first, from where one can stand and then from on top of something.
        for (worst, raised) in [(2, false), (2, true), (3, false), (3, true)].into_iter().take(if any_way { 4 } else { 2 }) {
            // Over a drop the next block of a bridge or a flat roof is put against the far side of the one we stand on,
            // which beats building something up to stand on.
            if (worst, raised) == (2, true)
                && !self.holds_others(beyond(p, 0))
                && let Some(aim) = self.lean_over(p, wanted, tried).await
            {
                return Some(aim);
            }
            for _ in 0..3 {
                if let Some(aim) = self.best_aim(self.position.get(), p, wanted, more, worst, tried) {
                    return Some(aim);
                }
                let (bot, tried_so_far, not) = (self.clone(), tried.to_vec(), poor.clone());
                let good = move |f: Pos| {
                    let eyes = bot.eyes_in(f, raised).filter(|&eyes| !not.contains(&f) && distance(eyes, middle(p)) <= REACH + 0.3);
                    eyes.is_some_and(|eyes| bot.best_aim(eyes, p, wanted, more, worst, &tried_so_far).is_some())
                };
                // Looking for a way is no use if nowhere near would do.
                let goal = Goal::around(p, good.clone());
                // What's raised takes in the rest, so whatever is quickest to build comes out of that.
                let is_there = around(p).cells().any(&good) && if raised { self.reach_spot(goal).await } else { self.spot_on_foot(goal).await };
                if !is_there {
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

    /// Stands on the block beside a cell and leans out over its edge, far enough to see the side that faces the cell.
    async fn lean_over(self: &Rc<Self>, p: Pos, wanted: u16, tried: &[Click]) -> Option<Aim> {
        let hint = aim::hint(wanted);
        // Leaning out we look down and back at the block we stand on, so the way we look follows from the side.
        let can_give = |face: u8| {
            let heading = [0, 2, 3, 1][usize::from(face - 2)];
            let lessons = self.work.lessons.borrow();
            [false, true].into_iter().any(|high| lessons.rate(wanted, Click { face, high, heading, tilt: 1 }).is_some_and(|r| r <= 2))
        };
        for face in (2..6u8).filter(|&face| hint.allows_face(face) && can_give(face)) {
            let on = beyond(p, face ^ 1);
            let up = pos(on.x, on.y + 1, on.z);
            if !self.holds_others(on) || self.eyes_in(up, false).is_none() {
                continue;
            }
            if !self.spot_on_foot(Goal::around(up, move |f| f == up)).await {
                continue;
            }
            self.to_the_middle().await;
            // A body is held by 0.3 of its width, so its middle can go that far past the edge.
            let (at, out) = (middle(up), vec3(f64::from(p.x - on.x), 0.0, f64::from(p.z - on.z)));
            let edge = vec3(at.x + out.x * 0.72, at.y, at.z + out.z * 0.72);
            for _ in 0..30 {
                if flat(self.position.get(), edge) < 0.05 {
                    break;
                }
                turn(Step { sneak: true, ..self.head_for(edge.x, edge.z, false, 0.3) }).await;
            }
            // It takes a few ticks to come to a stop, and what we'd see while still moving isn't what we'd click.
            for _ in 0..4 {
                turn(Step { sneak: true, ..Default::default() }).await;
            }
            let found = aim::aims(&self.world.borrow(), self.position.get(), p, false);
            let lessons = self.work.lessons.borrow();
            let good = |a: &Aim| a.click.face == face && !tried.contains(&a.click) && lessons.rate(wanted, a.click).is_some_and(|r| r <= 2);
            if let Some(aim) = found.into_iter().find(good) {
                return Some(aim);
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
        // Sneaking, or a chest or a door would open instead, or we'd slip off an edge we lean over.
        let f = self.feet();
        let sneak = self.opens_at(aim.on) || !self.holds_others(beyond(f, 0));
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

    /// Nobody can put a block where we stand. So while others work we go and stand where nothing is left to do.
    async fn clear_off(self: &Rc<Self>, todo: &todo::Todo) {
        let busy: FxHashSet<Pos> = todo.dig.iter().copied().chain(todo.place.iter().map(|c| c.0)).collect();
        let is_clear = move |f: Pos| (-1..=2).all(|up| !busy.contains(&pos(f.x, f.y + up, f.z)));
        let here = self.feet();
        if !is_clear(here) {
            self.stroll(Goal::around(here, is_clear)).await;
        }
    }

    /// Whether the room we stand in has no way out of the building, not even one too small for us.
    fn is_shut_in(&self, area: Cuboid) -> bool {
        is_enclosed(self.feet(), area, |p| self.is_solid(p))
    }

    /// Leaves a finished building that has no door: opens a wall, goes out, and closes it again from there. Returns
    /// whether the wall is whole again.
    async fn step_out(self: &Rc<Self>, making: &mut Making<'_>, site: &mut Building) -> bool {
        let (area, origin, plan) = (site.area(), making.origin, making.plan);
        let mut open: Vec<(Pos, u16)> = Vec::new();
        for _ in 0..TRIES_TO_LEAVE {
            if self.is_shut_in(area) {
                self.now(format!("Going out of {}", making.name));
                let planned = |p: Pos| plan.at(pos(p.x - origin.x, p.y - origin.y, p.z - origin.z)).map(|w| (p, w));
                open.extend(self.get_out(area).await.into_iter().filter_map(planned));
            }
            open.retain(|&(p, w)| kind_of(w).name != "air" && !self.state_at(p).is_some_and(|s| todo::is_done(w, s)));
            if open.is_empty() {
                break;
            }
            self.now(format!("Closing the wall of {}", making.name));
            self.fetch_materials(&open, area, making, site, None).await;
            self.place_cells(&open, &making.without).await;
            self.tidy(site, plan, site.area().grown(8), true).await;
        }
        open.retain(|&(p, w)| !self.state_at(p).is_some_and(|s| todo::is_done(w, s)));
        if let Some((p, _)) = open.first() {
            self.say(format!("I had to open a wall to get out, and couldn't close it again at {}, {}, {}.", p.x, p.y, p.z));
        }
        open.is_empty()
    }

    /// Goes out of the building before going off, through the door if there is one. Returns the cells of the walls it
    /// opened for that.
    async fn get_out(self: &Rc<Self>, area: Cuboid) -> Vec<Pos> {
        let mut opened = Vec::new();
        let f = self.feet();
        // On top of it counts as in it: the way down may be a drop.
        if !area.grown(2).contains(f) {
            return opened;
        }
        let half = |low: i32, high: i32| f64::from(high - low + 1) / 2.0;
        let far = half(area.min.x, area.max.x).hypot(half(area.min.z, area.max.z)) + 1.5;
        let centre = area.middle();
        if self.reach_spot(Goal::off(centre, far)).await {
            return opened;
        }
        // Walled in: open a wall, which gets filled again on the next round, or by `step_out`.
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let cells = (1..64).map(|d| pos(f.x + dx * d, f.y, f.z + dz * d)).take_while(|&c| area.contains(c));
            let Some(wall) = cells.into_iter().find(|&c| self.is_solid(c) || self.is_solid(pos(c.x, c.y + 1, c.z))) else { continue };
            let none = FxHashSet::default();
            for p in [pos(wall.x, wall.y + 1, wall.z), wall] {
                if self.block_name(p) != "air" && self.dig_cell(p, &none).await {
                    opened.push(p);
                }
            }
            if self.reach_spot(Goal::off(centre, far)).await {
                return opened;
            }
        }
        opened
    }

    /// A remembered position alone isn't enough. A player may have replaced our block while we were away.
    fn restore_temps(&self, site: &Building, within: Cuboid) {
        let world = self.building_world();
        for temp in &site.temps {
            let p = temp.pos();
            if !within.contains(p) {
                continue;
            }
            let name = self.block_name(p);
            if temp.matches(name) {
                if world.prop_name(p).is_none() {
                    world.note_prop(p, name);
                }
                self.life.own.borrow_mut().insert(p);
            }
        }
    }

    fn verified_prop(&self, p: Pos) -> bool {
        let name = self.block_name(p);
        (is_prop(name) || name == "ladder") && self.building_world().prop_name(p) == Some(name)
    }

    /// The blocks of ours about a site that aren't part of the plan.
    fn scaffolding(&self, area: Cuboid, plan: &Blueprint) -> Vec<Pos> {
        let around = area.grown(8);
        let is_planned = |p: Pos| {
            let cell = pos(p.x - area.min.x, p.y - area.min.y, p.z - area.min.z);
            plan.at(cell).zip(self.state_at(p)).is_some_and(|(w, s)| kind_of(w).name != "air" && todo::is_done(w, s))
        };
        let is_ours = |p: Pos| !is_planned(p) && !self.is_on_a_pole(plan, area.min, p);
        self.life.own.borrow().iter().copied().filter(|&p| around.contains(p) && is_ours(p)).collect()
    }

    fn note_temps(&self, site: &mut Building, plan: &Blueprint) {
        let world = self.building_world();
        let mut temps: Vec<_> = self.scaffolding(site.area(), plan).into_iter().filter_map(|p| {
            let block = world.prop_name(p)?;
            let temp = Temporary { at: [p.x, p.y, p.z], block: block.into() };
            self.kind(p).is_none_or(|k| temp.matches(k.name)).then_some(temp)
        }).collect();
        // Another builder's scaffolding can be outside our piece, or beyond the map for now.
        let ours = self.life.own.borrow();
        temps.extend(site.temps.iter().filter(|t| {
            let p = t.pos();
            self.kind(p).is_none_or(|k| !ours.contains(&p) && t.matches(k.name))
        }).cloned());
        drop(ours);
        if let Err(why) = self.life.buildings.save_temps(site, temps) {
            self.log(format!("I can't write down the scaffolding: {why}"));
        }
    }

    /// Takes our scaffolding within a box away, from the top down. Returns whether any of it went. `is_last`: the ladders
    /// go too, whoever put them up, as nobody needs them any more.
    async fn tidy(self: &Rc<Self>, site: &mut Building, plan: &Blueprint, within: Cuboid, is_last: bool) -> bool {
        if self.building_world().is_building(&self.life.settings.username) {
            self.note_temps(site, plan);
            return false;
        }
        let mut temps = self.scaffolding(site.area(), plan);
        const ACROSS: u32 = 60;
        if is_last {
            let props = self.building_world().props();
            let is_planned = |p: Pos| plan.at(pos(p.x - site.at[0], p.y - site.at[1], p.z - site.at[2])).is_some_and(|w| kind_of(w).name == "ladder");
            temps.extend(self.climbs().iter().flat_map(|l| l.cells()).filter(|p| props.contains_key(p) && !is_planned(*p)));
        }
        temps.retain(|&p| within.contains(p) && self.verified_prop(p) && (is_last || self.block_name(p) != "ladder") && !self.is_upper_frame(p));
        temps.sort_unstable();
        temps.dedup();
        let mut went = false;
        if !temps.is_empty() {
            self.now("Taking away my scaffolding");
            let also: FxHashSet<Pos> = temps.iter().copied().collect();
            let mut attempted = Vec::new();
            let (mut patience, mut missed) = (ACROSS, 0);
            while !temps.is_empty() {
                let p = temps.swap_remove(self.next_to_take(&temps));
                // With this much out of reach we'd only be looking for ways to the rest. It goes later, or somebody else takes it.
                if !is_last && (missed >= OUT_OF_REACH || self.building_world().is_spare(&self.life.settings.username)) {
                    break;
                }
                // The others walk over it too. If they don't get off it soon, it stays for the next time.
                if !until(patience, || !self.carries_others(p)).await {
                    patience = 0;
                    continue;
                }
                let block = self.block_name(p);
                if !self.verified_prop(p) {
                    continue;
                }
                let is_gone = self.dig_cell_for(p, &also, true).await;
                missed = if is_gone { 0 } else { missed + 1 };
                attempted.push((p, block, is_gone));
            }
            self.collect(&|n| is_prop(n), 6.0).await;
            // Check once more after collecting. The server may have put a block back after we predicted its removal.
            let world = self.building_world();
            for (p, block, dug) in attempted {
                if self.kind(p).is_none_or(|k| k.name == block) {
                    // Try again on the next pass or on resuming the build. A failure alone never starts another pass.
                    if world.prop_name(p).is_none() {
                        world.note_prop(p, block);
                    }
                    self.life.own.borrow_mut().insert(p);
                } else {
                    went |= dug;
                    self.life.own.borrow_mut().remove(&p);
                }
            }
        }
        self.note_temps(site, plan);
        went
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

    #[test]
    fn only_what_we_get_back_whole_is_opened_up() {
        let state = |name: &str| data().block(name).unwrap().state;
        assert_eq!(gives_itself(state("cobbled_deepslate")), Some("cobbled_deepslate"));
        for name in ["deepslate", "stone", "glass", "torch", "air"] {
            assert_eq!(gives_itself(state(name)), None, "{name}");
        }
    }

    #[test]
    fn at_an_edge_the_block_that_holds_us_stays() {
        // Our middle is past the edge of the block at 0, 64, 0, with nothing under it.
        let held_by: Vec<Pos> = underfoot(vec3(1.2, 65.0 + EYE, 0.5)).collect();
        let edge = pos(0, 64, 0);
        assert!(held_by.contains(&edge));
        assert!(drops_without(edge, &held_by, |q| q == edge));
        assert!(!drops_without(edge, &held_by, |q| q == edge || q == pos(1, 64, 0)), "the next one holds us too");
        assert!(!drops_without(edge, &held_by, |q| q == edge || q == pos(0, 63, 0)), "one block down");
        assert!(!drops_without(pos(-1, 64, 0), &held_by, |q| q == edge), "not under us");
    }

    #[test]
    fn pillars_and_bridges_stand_free_and_the_ground_doesnt() {
        let pillar = |p: Pos| (p.x, p.z) == (0, 0) && p.y < 70;
        assert!(stands_free(pos(0, 69, 0), |p| !pillar(p)), "the top of it");
        assert!(stands_free(pos(0, 65, 0), |p| !pillar(p)), "halfway up");
        let bridge = |p: Pos| (p.y, p.z) == (64, 0);
        assert!(stands_free(pos(3, 64, 0), |p| !bridge(p)));
        let ground = |p: Pos| p.y < 64;
        assert!(!stands_free(pos(0, 63, 0), |p| !ground(p)));
        let corner = |p: Pos| p.y < 64 && p.x <= 0 && p.z <= 0;
        assert!(!stands_free(pos(0, 63, 0), |p| !corner(p)), "the edge of what's left of a layer");
    }

    #[test]
    fn we_dont_dig_away_what_keeps_us_from_a_long_fall() {
        let ledge = pos(0, 64, 0);
        let held_by: Vec<Pos> = underfoot(vec3(0.5, 65.0 + EYE, 0.5)).collect();
        assert!(hurts_without(ledge, &held_by, |q| q == ledge || q.y == 60), "four blocks down");
        assert!(!hurts_without(ledge, &held_by, |q| q == ledge || q.y == 61), "three don't hurt");
        assert!(!hurts_without(pos(1, 64, 0), &held_by, |q| q.y == 64), "not under us");
        let at_the_edge: Vec<Pos> = underfoot(vec3(1.2, 65.0 + EYE, 0.5)).collect();
        assert!(hurts_without(ledge, &at_the_edge, |q| q == ledge));
        assert!(!hurts_without(ledge, &at_the_edge, |q| q == ledge || q == pos(1, 64, 0)), "the next one holds us too");
    }

    #[test]
    fn we_dont_dig_away_what_keeps_others_from_a_long_fall() {
        let ledge = pos(0, 64, 0);
        let (on_it, beside) = (vec3(0.5, 65.0 + EYE, 0.5), vec3(2.5, 65.0 + EYE, 0.5));
        assert!(hurts_others_without(ledge, &[beside, on_it], |q| q.y == 64 || q.y == 60), "four blocks down");
        assert!(!hurts_others_without(ledge, &[beside, on_it], |q| q.y == 64 || q.y == 61), "three don't hurt");
        assert!(!hurts_others_without(ledge, &[beside], |q| q.y == 64), "nobody's on it");
        assert!(!hurts_others_without(ledge, &[], |q| q.y == 64));
    }

    #[test]
    fn a_bridge_stays_while_someone_is_on_it() {
        let bridge = pos(5, 64, 0);
        assert!(is_crossing(vec3(3.5, 65.0 + EYE, 0.5), bridge));
        assert!(!is_crossing(vec3(-3.5, 65.0 + EYE, 0.5), bridge), "far off");
        assert!(!is_crossing(vec3(5.5, 61.0 + EYE, 0.5), bridge), "under it");
    }

    #[test]
    fn a_dig_goes_down_a_layer_at_a_time() {
        let cells = [pos(0, 4, 0), pos(1, 8, 0), pos(2, 6, 0), pos(3, 9, 0)];
        assert_eq!(top_layer(&cells, |_| true), Some(3));
        assert_eq!(top_layer(&cells, |p| p.y < 9), Some(2), "the top one can't be got at yet");
        assert_eq!(layer(pos(0, 8, 0)), layer(pos(0, 6, 0)));
        assert_ne!(layer(pos(0, 0, 0)), layer(pos(0, -1, 0)));
        assert_eq!(top_layer(&cells, |_| false), None);
    }

    #[test]
    fn a_drop_nobody_comes_for_is_anyones() {
        assert!(!is_left_lying(20), "whoever is nearer gets a chance first");
        assert!(is_left_lying(400));
    }

    #[test]
    fn two_on_one_spot_each_have_a_side_of_their_own() {
        let (ann, bob) = (Vec3 { x: 4.4, y: 65.6, z: 0.5 }, Vec3 { x: 4.6, y: 65.6, z: 0.5 });
        let ours = |me, others: &[Vec3]| (0..9).filter(|&x| !is_theirs(middle(pos(x, 64, 0)), me, others)).collect::<Vec<_>>();
        assert_eq!(ours(ann, &[bob]), [0, 1, 2, 3, 4]);
        assert_eq!(ours(bob, &[ann]), [4, 5, 6, 7, 8]);
        assert_eq!(ours(bob, &[]).len(), 9);
    }

    #[test]
    fn a_few_left_over_blocks_dont_hold_up_a_layer() {
        let slab = |y: i32, n: i32| (0..n).map(move |x| pos(x, y, 0));
        let cells: Vec<Pos> = slab(9, 5).chain(slab(6, 100)).chain(slab(0, 100)).collect();
        assert_eq!(open_layer(&cells, |_| true), (Some((2, 100)), Some(0)));
        assert_eq!(open_layer(&cells, |p| p.y < 6), (Some((0, 100)), Some(0)), "nor what can't be got at");
        assert_eq!(open_layer(&cells, |_| false), (None, Some(0)));
        assert_eq!(open_layer(&[], |_| true), (None, None));
    }

    #[test]
    fn a_room_with_a_gap_in_its_wall_isnt_enclosed() {
        let area = Cuboid { min: pos(0, 0, 0), max: pos(4, 4, 4) };
        let inside = Cuboid { min: pos(1, 1, 1), max: pos(3, 3, 3) };
        let wall = |p: Pos| area.contains(p) && !inside.contains(p);
        let gap = pos(4, 1, 2);
        assert!(is_enclosed(pos(2, 1, 2), area, wall));
        assert!(!is_enclosed(pos(2, 1, 2), area, |p| wall(p) && p != gap));
        assert!(!is_enclosed(pos(9, 1, 2), area, wall), "we're outside already");
    }

    #[test]
    fn water_is_followed_up_to_its_spring() {
        // Down twelve steps, over all of each: far more than is looked through.
        const STEPS: i32 = 12;
        let spring = pos(7 * STEPS, 4 * STEPS, 0);
        let water = |p: Pos| {
            let run = i64::from((p.x - 7 * p.y.div_euclid(4)).abs() + p.z.abs());
            let is_there = (0..=4 * STEPS).contains(&p.y) && run <= if p.y % 4 == 0 { 7 } else { 0 };
            is_there.then_some((p != spring).then_some(run))
        };
        assert_eq!(springs_of(pos(0, 1, 3), 800, water), [spring]);
        assert!(springs_of(pos(0, 2, 3), 800, water).is_empty(), "there's no water beside it");
        assert!(springs_of(pos(spring.x, spring.y + 1, 0), 1, water).is_empty(), "that one is filled in as it's dug");
    }

    #[test]
    fn what_we_hold_may_do_for_the_rest_of_a_wide_plan() {
        assert!(will_do(500, 500, true) && !will_do(378, 500, true));
        assert!(will_do(378, 500, false), "some of it may stand already");
        assert!(!will_do(0, 500, false));
    }
}
