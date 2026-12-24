//! Lighting an area: finds every spot where monsters could come up, and puts down as few torches as light them all.
//!
//! The area is mostly somebody's home, so on the way about it nothing is dug and nothing but torches is put down.
//! Only where walking leads to less than half of it do we dig, and then not near anything that's built.
//!
//! The idea and what's known about light and monsters on Bedrock servers come from RAZKOM's BedrockBot (docs/light.md in
//! https://github.com/RAZKOM/BedrockBot), where it was measured on a real one.

use std::cell::Cell;
use std::collections::BinaryHeap;
use std::rc::Rc;
use std::sync::mpsc::{TryRecvError, channel};

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::hands::{PLACE_SLOT, REACH, beyond, opens};
use super::light::{gives_off, light_lost};
use super::orders::{NO_HOME, coordinate};
use super::script::{Step, turn, until, wait, within};
use super::travel::apart;
use super::walk::{distance, feet_of, middle};
use super::work::{GiveUp, Outcome};
use crate::game::cuboid::Cuboid;
use crate::game::kind::{Kind, kind_of};
use crate::path::router::Goal;
use crate::proto::{Pos, Vec3, pos, vec3};

/// How far an area goes each way from its middle.
pub const USUAL_RADIUS: i32 = 16;
pub const MOST_RADIUS: i32 = 48;
/// How far below and above its middle it goes.
const DOWN: i32 = 8;
const UP: i32 = 16;
/// The light of a torch.
const TORCH: u8 = 14;
/// How far around the area we look, for light that comes in from there and for the ways about it.
const MARGIN: i32 = 14;
/// Blocks looked at in a tick.
const PER_TICK: usize = 60_000;
/// Rounds of looking, planning and placing.
const ROUNDS: u32 = 10;
/// Torches that couldn't be placed before we leave it at that.
const MOST_FAILS: usize = 12;
/// How often we dig our way to another part of the area, where walking leads to less than half of it.
const MOVES: usize = 3;
/// How long to walk to one torch, and to wait for a plan, in ticks.
const WALK: u32 = 900;
const PLANNING: u32 = 1200;

const NO_NUMBERS: &str = "Those coordinates aren't numbers. Say something like light 16 at 100 64 -200.";
const UNKNOWN: u16 = u16::MAX;
const BLOCKED: u8 = u8::MAX;
/// The four sides, as numbered for clicking.
const SIDES: [u8; 4] = [4, 5, 2, 3];

// ---- What blocks mean for this ----

/// Takes up its whole cell.
fn is_whole(k: &Kind) -> bool {
    k.full && k.bulk && k.under == 0.0 && k.door.is_none() && crate::game::data::data().shape(k.state).len() <= 1
}

/// Whether monsters can come up on it. Not on glass, leaves, stairs or lower slabs.
fn is_ground(k: &Kind) -> bool {
    if k.leaves || k.danger || k.name.contains("glass") {
        return false;
    }
    is_whole(k) || k.name.ends_with("_slab") && k.under == 0.5 || name_is!(k.name, r"^(farmland|grass_path|soul_sand|mud)$")
}

/// Whether there's room in it for a monster's legs or head.
fn is_room(k: &Kind) -> bool {
    k.open && !k.name.ends_with("rail")
}

/// Whether a torch stays on it, and a click doesn't open or use it.
fn holds_torch(k: &Kind) -> bool {
    is_whole(k)
        && !k.leaves
        && !opens(k.name)
        && !name_is!(
            k.name,
            r"glass|^(scaffolding|jukebox|noteblock|beehive|bee_nest|jigsaw|\w*command_block|structure_block|tnt|azalea|flowering_azalea)$"
        )
}

/// Beside these a torch would do harm: it gets in the way of machines, sets off observers, and melts ice.
fn is_touchy(k: &Kind) -> bool {
    name_is!(
        k.name,
        r"redstone_(wire|torch)|repeater|comparator|observer|piston|hopper|dropper|dispenser|rail$|lever|_button$|pressure_plate|target|trip_?wire|noteblock|sculk_sensor|daylight_detector|^(frosted_)?ice$"
    )
}

// ---- The plan ----

/// A torch to put down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Torch {
    at: Pos,
    /// The block it goes on, and the side of that block to click.
    on: Pos,
    side: u8,
    /// How many dark spots it was chosen for.
    lights: usize,
}

#[derive(Debug, Default)]
struct Plan {
    torches: Vec<Torch>,
    /// How many spots are dark now, without those in sealed caves.
    dark: usize,
    /// Those of them that none of the torches light: we don't get there on foot, or nothing holds a torch.
    left: Vec<Pos>,
    /// Dark spots in caves that nothing gets in or out of.
    sealed: usize,
    /// Some of the area isn't on our map.
    is_partial: bool,
    /// Where we can walk to and get back from.
    ways: FxHashSet<Pos>,
}

/// The blocks of an area and what's around it, copied so that another thread can go through them.
struct Ground {
    whole: Cuboid,
    area: Cuboid,
    cells: Vec<u16>,
    /// How much light each of them takes away. `BLOCKED`: it doesn't get in.
    lost: Vec<u8>,
    /// How far apart cells that are next to each other are in the list, along z and y.
    row: usize,
    layer: usize,
    /// Torches go only on ground and rock, not on what somebody may have built.
    only_natural: bool,
}

impl Ground {
    fn new(area: Cuboid) -> Ground {
        let whole = area.grown(MARGIN);
        let row = (whole.max.x - whole.min.x + 1) as usize;
        let layer = row * (whole.max.z - whole.min.z + 1) as usize;
        Ground {
            whole,
            area,
            cells: Vec::with_capacity(layer * (whole.max.y - whole.min.y + 1) as usize),
            lost: Vec::new(),
            row,
            layer,
            only_natural: false,
        }
    }

    fn index(&self, p: Pos) -> Option<usize> {
        let m = self.whole.min;
        self.whole.contains(p).then(|| (p.y - m.y) as usize * self.layer + (p.z - m.z) as usize * self.row + (p.x - m.x) as usize)
    }

    fn place(&self, i: usize) -> Pos {
        let m = self.whole.min;
        pos(m.x + (i % self.row) as i32, m.y + (i / self.layer) as i32, m.z + (i % self.layer / self.row) as i32)
    }

    fn at(&self, p: Pos) -> Option<&'static Kind> {
        self.index(p).map(|i| self.cells[i]).filter(|&s| s != UNKNOWN).map(kind_of)
    }

    fn is(&self, p: Pos, test: impl Fn(&Kind) -> bool) -> bool {
        self.at(p).is_some_and(test)
    }

    /// Lets light spread from where it comes from, over whatever light there is already. Notes the cells that were dark
    /// before in `reached`.
    fn spread(&self, levels: &mut [u8], sources: impl IntoIterator<Item = (usize, u8)>, reached: &mut Vec<usize>) {
        let mut waves: [Vec<usize>; 16] = Default::default();
        let mut shine = |levels: &mut [u8], waves: &mut [Vec<usize>; 16], i: usize, level: u8| {
            if levels[i] < level {
                if levels[i] == 0 {
                    reached.push(i);
                }
                levels[i] = level;
                waves[usize::from(level)].push(i);
            }
        };
        for (i, level) in sources {
            shine(levels, &mut waves, i, level.min(15));
        }
        for level in (2..16u8).rev() {
            while let Some(i) = waves[usize::from(level)].pop() {
                if levels[i] != level {
                    continue; // something brighter got here since
                }
                let p = self.place(i);
                for n in (0..6).filter_map(|side| self.index(beyond(p, side))) {
                    if self.lost[n] < level {
                        shine(levels, &mut waves, n, level - self.lost[n]);
                    }
                }
            }
        }
    }

    /// Everywhere that a way leads to from a place, by the steps that `next` gives.
    fn flood(&self, from: Pos, next: impl Fn(Pos, &mut Vec<Pos>)) -> FxHashSet<Pos> {
        let mut seen = FxHashSet::from_iter([from]);
        let (mut edge, mut steps) = (vec![from], Vec::new());
        while let Some(p) = edge.pop() {
            next(p, &mut steps);
            edge.extend(steps.drain(..).filter(|&n| self.whole.contains(n) && seen.insert(n)));
        }
        seen
    }

    fn is_passable(&self, p: Pos) -> bool {
        self.is(p, |k| k.open || k.climb || k.water || k.opens)
    }

    /// Whether we can be in a cell without digging.
    fn can_stand(&self, p: Pos) -> bool {
        let holds = |k: &Kind| k.climb || k.water || k.low > 0.0;
        (self.is_passable(p) || self.is(p, |k| k.low > 0.0))
            && self.is_passable(pos(p.x, p.y + 1, p.z))
            && (self.is(p, holds) || self.is(pos(p.x, p.y - 1, p.z), |k| k.solid))
    }

    /// The steps on foot from a cell: to the side, a block up, a few down, and up and down ladders and water.
    fn steps(&self, p: Pos, to: &mut Vec<Pos>) {
        const MOST_DOWN: i32 = 3;
        let up = pos(p.x, p.y + 1, p.z);
        if self.is(p, |k| k.climb || k.water) {
            to.extend([up, pos(p.x, p.y - 1, p.z)].into_iter().filter(|&n| self.can_stand(n)));
        }
        for side in SIDES {
            let n = beyond(p, side);
            if self.can_stand(n) {
                to.push(n);
                continue;
            }
            let over = pos(n.x, n.y + 1, n.z);
            if self.can_stand(over) && self.is_passable(pos(p.x, p.y + 2, p.z)) {
                to.push(over);
            } else if self.is_passable(n) && self.is_passable(over) {
                let below = (1..=MOST_DOWN).map(|d| pos(n.x, n.y - d, n.z));
                to.extend(below.take_while(|&d| self.is_passable(d) || self.can_stand(d)).find(|&d| self.can_stand(d)));
            }
        }
    }

    /// Everywhere we can walk to from a place and back again: a drop may lead into a hollow there's no way out of.
    fn ways(&self, start: Pos) -> FxHashSet<Pos> {
        let mut back: FxHashMap<Pos, Vec<Pos>> = FxHashMap::default();
        let mut steps = Vec::new();
        for p in self.flood(start, |p, to| self.steps(p, to)) {
            self.steps(p, &mut steps);
            steps.drain(..).for_each(|n| back.entry(n).or_default().push(p));
        }
        self.flood(start, |p, to| to.extend(back.get(&p).into_iter().flatten()))
    }

    /// The block to put a torch on at a place, walls first: there it takes no floor away.
    fn hold(&self, p: Pos, is_low: bool) -> Option<(Pos, u8)> {
        if !self.is(p, |k| k.name == "air") || (0..6).any(|side| self.is(beyond(p, side), is_touchy)) {
            return None;
        }
        let sides = SIDES.into_iter().chain(is_low.then_some(1));
        sides
            .map(|side| (beyond(p, side ^ 1), side))
            .find(|&(on, _)| self.is(on, |k| holds_torch(k) && (!self.only_natural || k.natural && !k.maybe_built)))
    }

    /// Everywhere that we could put a torch: at our feet, or on a wall a block above them. How well it looks there is the
    /// first of each.
    fn spots(&self, ways: &FxHashSet<Pos>, not: &FxHashSet<Pos>) -> Vec<(u8, Torch)> {
        let mut spots = Vec::new();
        let mut feet: Vec<Pos> = ways.iter().copied().filter(|&p| self.area.contains(p)).collect();
        // Always in the same order, so that bots with the same order make the same plan.
        feet.sort_unstable();
        for f in feet {
            for (at, is_low) in [(pos(f.x, f.y + 1, f.z), false), (f, true)] {
                if let Some((on, side)) = self.hold(at, is_low).filter(|_| !not.contains(&at)) {
                    spots.push((if side == 1 { 0 } else { 2 - u8::from(is_low) }, Torch { at, on, side, lights: 0 }));
                }
            }
        }
        spots.sort_unstable_by_key(|s| (s.1.at, s.0));
        spots.dedup_by_key(|s| s.1.at);
        spots
    }

    /// Works out the torches. `from`: where we stand. `not`: where a torch couldn't be put.
    fn plan(mut self, from: Pos, not: &FxHashSet<Pos>) -> Plan {
        let mut known_kinds: FxHashMap<u16, u8> = FxHashMap::from_iter([(UNKNOWN, BLOCKED)]);
        let mut lost = |s: u16| *known_kinds.entry(s).or_insert_with(|| light_lost(kind_of(s)).unwrap_or(BLOCKED));
        self.lost = self.cells.iter().map(|&s| lost(s)).collect();
        let mut levels = vec![0; self.cells.len()];
        let known = || self.cells.iter().enumerate().filter(|c| *c.1 != UNKNOWN);
        self.spread(&mut levels, known().map(|(i, &s)| (i, gives_off(kind_of(s)))).filter(|s| s.1 > 0), &mut Vec::new());

        let start = Cuboid { min: from, max: from }.grown(2).cells().filter(|&p| self.can_stand(p));
        let start = start.min_by_key(|p| (p.x - from.x).abs() + (p.y - from.y).abs() + (p.z - from.z).abs()).unwrap_or(from);
        let ways = self.ways(start);
        let is_open = |p: Pos| self.is_passable(p) || self.is(p, |k| !is_whole(k));
        let air = self.flood(start, |p, to| to.extend((0..6).map(|side| beyond(p, side)).filter(|&n| is_open(n))));

        let mut plan = Plan { is_partial: self.area.cells().any(|p| self.at(p).is_none()), ..Default::default() };
        let mut is_dark = vec![false; self.cells.len()];
        for p in self.area.cells() {
            let can_be = self.is(p, is_room) && self.is(pos(p.x, p.y + 1, p.z), is_room) && self.is(pos(p.x, p.y - 1, p.z), is_ground);
            let Some(i) = self.index(p).filter(|&i| can_be && levels[i] == 0) else { continue };
            if air.contains(&p) {
                is_dark[i] = true;
                plan.dark += 1;
            } else {
                plan.sealed += 1;
            }
        }

        // The torch that lights the most of what's still dark goes first. As others are chosen a torch is only ever worth
        // less, so only the one that looks best has to be worked out again.
        let (mut scratch, mut reached) = (vec![0; self.cells.len()], Vec::new());
        let mut lit_by = |at: Pos| {
            self.spread(&mut scratch, self.index(at).map(|i| (i, TORCH)), &mut reached);
            reached.iter().for_each(|&i| scratch[i] = 0);
            std::mem::take(&mut reached)
        };
        let spots = self.spots(&ways, not);
        let count = |cells: &[usize], is_dark: &[bool]| cells.iter().filter(|&&i| is_dark[i]).count();
        let rated = spots.iter().enumerate().map(|(n, (looks, t))| (count(&lit_by(t.at), &is_dark), *looks, n));
        let mut best: BinaryHeap<(usize, u8, usize)> = rated.filter(|r| r.0 > 0).collect();
        let dark = is_dark.clone();
        let mut chosen: Vec<(Torch, Vec<usize>)> = Vec::new();
        while let Some((_, looks, n)) = best.pop() {
            let mut cells = lit_by(spots[n].1.at);
            cells.retain(|&i| dark[i]);
            let worth = count(&cells, &is_dark);
            if best.peek().is_some_and(|next| (worth, looks, n) < *next) {
                if worth > 0 {
                    best.push((worth, looks, n));
                }
                continue;
            }
            if worth == 0 {
                break;
            }
            cells.iter().for_each(|&i| is_dark[i] = false);
            chosen.push((Torch { lights: worth, ..spots[n].1 }, cells));
        }

        // Those chosen later may have made an earlier one needless.
        let mut times = vec![0u16; self.cells.len()];
        chosen.iter().flat_map(|c| &c.1).for_each(|&i| times[i] += 1);
        chosen.retain(|(_, cells)| {
            let is_needed = cells.iter().any(|&i| times[i] == 1);
            if !is_needed {
                cells.iter().for_each(|&i| times[i] -= 1);
            }
            is_needed
        });
        plan.torches = chosen.into_iter().map(|c| c.0).collect();
        plan.left = is_dark.iter().enumerate().filter(|d| *d.1).map(|(i, _)| self.place(i)).collect();
        plan.ways = ways;
        plan
    }
}

// ---- The job ----

/// We're lighting an area, so no torches are put down on the way.
struct Lighting<'a>(&'a Cell<bool>);

impl Drop for Lighting<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

fn some(n: usize, what: &str) -> String {
    let end = match what {
        _ if n == 1 => "",
        "torch" => "es",
        _ => "s",
    };
    format!("{n} {what}{end}")
}

/// How it ended, in words. `short`: why there were too few torches.
fn report(placed: usize, radius: i32, plan: &Plan, short: Option<&str>) -> String {
    let mut text = match placed {
        0 if plan.dark == 0 && !plan.is_partial => return format!("There are no dark spots within {radius} blocks, so no torches are needed."),
        0 => "I put no torches down.".into(),
        n => format!("Done: I put down {}.", some(n, "torch")),
    };
    if let (Some(p), Some(why)) = (plan.torches.first(), short) {
        text += &format!(" {} still dark, such as by {}, {}, {}: {why}.", are(plan.dark), p.at.x, p.at.y, p.at.z);
    } else if let Some(p) = plan.left.first().or(plan.torches.first().map(|t| &t.at)) {
        text += &format!(" {} still dark that I can't get a torch to on foot, such as {}, {}, {}.", are(plan.dark), p.x, p.y, p.z);
    } else if !plan.is_partial {
        text += &format!(" No dark spot is left within {radius} blocks.");
    }
    if plan.is_partial {
        text += " I couldn't see all of the area, so there may be more.";
    }
    text
}

fn are(n: usize) -> String {
    format!("{} {}", some(n, "spot"), if n == 1 { "is" } else { "are" })
}

/// The words of a `light` order: how far, and where.
#[derive(Debug, PartialEq)]
enum Where<'a> {
    /// By whoever asks.
    Here,
    /// Where the bot is.
    There,
    Home,
    At([&'a str; 3]),
}

/// `light [how far] [home | there | at x y z]`. None: that's not how it's written.
fn read<'a>(args: &[&'a str]) -> Option<(i32, Where<'a>)> {
    let (radius, rest) = match args {
        [first, rest @ ..] if first.parse::<i32>().is_ok() => (first.parse().ok()?, rest),
        _ => (USUAL_RADIUS, args),
    };
    let place = match rest {
        [] => Where::Here,
        ["home"] => Where::Home,
        ["there"] => Where::There,
        ["at", x, y, z] => Where::At([x, y, z]),
        _ => return None,
    };
    (1..=MOST_RADIUS).contains(&radius).then_some((radius, place))
}

pub(super) fn is_order(args: &[&str]) -> bool {
    read(args).is_some()
}

impl Bot {
    /// Lights the area around whoever asks, around home or around a place.
    pub(super) fn order_light(self: &Rc<Self>, args: &[&str], sender: &str) {
        let Some((radius, place)) = read(args) else {
            return self.usage(&format!("light [how far, up to {MOST_RADIUS}] [home | at x y z]"));
        };
        let me = self.position.get();
        let centre = match place {
            Where::Home => match self.home() {
                Some(chest) => chest,
                None => return self.refuse(NO_HOME),
            },
            Where::At([x, y, z]) => {
                let (Some(x), Some(y), Some(z)) = (coordinate(x, me.x), coordinate(y, self.feet().y.into()), coordinate(z, me.z)) else {
                    return self.refuse(NO_NUMBERS);
                };
                pos(x.floor() as i32, y.floor() as i32, z.floor() as i32)
            }
            Where::There => self.feet(),
            Where::Here if self.life.quiet.get() => self.feet(),
            Where::Here => self.find_player(sender).filter(|p| !p.gone).map_or(self.feet(), |p| feet_of(p.pos)),
        };
        self.stand_down("starting a job");
        self.say(format!("Looking for dark spots within {radius} blocks of {}, {}, {}.", centre.x, centre.y, centre.z));
        let is_told = Rc::new(Cell::new(false));
        self.start_task(format!("lighting the area around {}, {}, {}", centre.x, centre.y, centre.z), move |bot| {
            let is_told = is_told.clone();
            async move { bot.light_area(centre, radius, &is_told).await }
        });
    }

    /// `is_told`: whether we've said what it takes, as the job begins again after a death.
    async fn light_area(self: &Rc<Self>, centre: Pos, radius: i32, is_told: &Cell<bool>) -> Outcome {
        let area =
            Cuboid { min: pos(centre.x - radius, centre.y - DOWN, centre.z - radius), max: pos(centre.x + radius, centre.y + UP, centre.z + radius) };
        let mut not = FxHashSet::default();
        let (mut placed, mut short, mut fetched, mut moved) = (0, None, 0, Vec::new());
        for round in 0.. {
            self.go_to_area(area, centre).await?;
            self.now("Looking for dark spots");
            let plan = self.plan_torches(area, &not, false).await?;
            // In a hollow, or on an island: most of the area is somewhere else.
            if plan.left.len() * 2 > plan.dark && moved.len() < MOVES {
                let away = |p: &Pos| distance(middle(*p), middle(centre));
                let other = plan.left.iter().copied().filter(|p| moved.iter().all(|&m| apart(m, *p) > 4.0));
                if let Some(p) = other.min_by(|a, b| away(a).total_cmp(&away(b))) {
                    moved.push(p);
                    self.now(format!("Finding a way to {}, {}, {}", p.x, p.y, p.z));
                    if self.travel_with(Goal::near(p, 1.0, 1), 2, |trip| (trip.options.careful, trip.build) = (true, false)).await {
                        continue;
                    }
                }
            }
            let needed = plan.torches.len();
            if !is_told.replace(true) && needed > 0 {
                let have = self.count("torch").max(0) as usize;
                let get = if have < needed { format!(" I have {have}, so I get the rest first.") } else { String::new() };
                self.say(format!("Monsters could come up on {}. It takes {}.{get}", some(plan.dark, "dark spot"), some(needed, "torch")));
            }
            let have = self.count("torch").max(0) as usize;
            let is_over = needed == 0 || round >= ROUNDS || not.len() >= MOST_FAILS || short.is_some() && have == 0;
            if is_over {
                if plan.sealed > 0 {
                    self.log(format!("Left alone: {} in caves with no way in", some(plan.sealed, "dark spot")));
                }
                self.say(report(placed, radius, &plan, short.as_deref()));
                return Ok(());
            }
            if have < needed && short.is_none() {
                fetched += 1;
                if let Err(why) = self.obtain("torch", needed as i32).await {
                    short = Some(format!("I couldn't get more torches, because {why}"));
                } else if fetched > 2 {
                    short = Some("I keep running out of torches".into());
                }
                continue; // we've been away, so look again
            }
            let mut torches = plan.torches;
            torches.sort_by_key(|t| std::cmp::Reverse(t.lights));
            torches.truncate(have);
            placed += self.place_torches(torches, &Rc::new(plan.ways), &mut not).await;
        }
        Ok(())
    }

    /// Lights what's dark on the ground about home, unasked: only with the torches there are, and on nothing that's built.
    /// `not`: where to put none. Returns where the new ones are.
    pub(super) async fn light_natural_ground(self: &Rc<Self>, home: Pos, mut not: FxHashSet<Pos>) -> Outcome<Vec<Pos>> {
        const AT_ONCE: usize = 24;
        let r = USUAL_RADIUS;
        let area = Cuboid { min: pos(home.x - r, home.y - DOWN, home.z - r), max: pos(home.x + r, home.y + DOWN, home.z + r) };
        let come = async || apart(self.feet(), home) <= 8.0 || self.tread(Goal::near(home, 8.0, 4)).await;
        if !come().await || !until(100, || self.is_mapped(area)).await {
            return GiveUp::because("I can't get home on foot");
        }
        let plan = self.plan_torches(area, &not, true).await?;
        let mut torches = plan.torches;
        torches.sort_by_key(|t| std::cmp::Reverse(t.lights));
        torches.truncate(AT_ONCE);
        let have = self.count("torch");
        let short = torches.len() as i32 - have;
        if short > 0 && self.life.settings.auto_store && self.in_stock("torch") > 0 {
            self.take_from_stock("torch", short).await;
        }
        torches.truncate(self.count("torch").max(0) as usize);
        if torches.is_empty() {
            return Ok(Vec::new());
        }
        let mut places: Vec<Pos> = torches.iter().map(|t| t.at).filter(|&p| self.block_name(p) == "air").collect();
        not.clear(); // from here on it counts the torches that couldn't be placed
        self.place_torches(torches, &Rc::new(plan.ways), &mut not).await;
        places.retain(|&p| self.block_name(p) == "torch");
        Ok(places)
    }

    /// Goes near enough to see all of an area, and into it. We may dig on the way there, but not near what's built.
    async fn go_to_area(self: &Rc<Self>, area: Cuboid, centre: Pos) -> Outcome {
        if !area.contains(self.feet()) {
            self.now(format!("Going to {}, {}, {}", centre.x, centre.y, centre.z));
            let range = f64::from(area.max.x - centre.x).min(8.0);
            let goal = Goal::near(centre, range, 3);
            if !self.travel_with(goal, 6, |trip| trip.options.careful = true).await && apart(self.feet(), centre) > f64::from(area.max.x - centre.x) {
                return GiveUp::because(format!("I can't get to {}, {}, {}", centre.x, centre.y, centre.z));
            }
        }
        until(100, || self.is_mapped(area)).await;
        Ok(())
    }

    /// Copies the area over a few ticks and has another thread work out the torches: it can take a second or more, and
    /// other bots share ours.
    async fn plan_torches(&self, area: Cuboid, not: &FxHashSet<Pos>, only_natural: bool) -> Outcome<Plan> {
        let mut ground = Ground { only_natural, ..Ground::new(area) };
        let whole = ground.whole;
        let mut cells = whole.cells();
        loop {
            let read = {
                let world = self.world.borrow();
                let before = ground.cells.len();
                ground.cells.extend(cells.by_ref().take(PER_TICK).map(|p| world.state(p.x, p.y, p.z).unwrap_or(UNKNOWN)));
                ground.cells.len() - before
            };
            if read < PER_TICK {
                break;
            }
            wait(1).await;
        }
        let (from, not) = (self.feet(), not.clone());
        let (done, result) = channel();
        let started = std::thread::Builder::new().name("torches".into()).spawn(move || done.send(ground.plan(from, &not)));
        if let Err(e) = started {
            return GiveUp::because(format!("I couldn't start working out the torches: {e}"));
        }
        let _patient = self.work.watch.patiently();
        for _ in 0..PLANNING {
            match result.try_recv() {
                Ok(plan) => return Ok(plan),
                Err(TryRecvError::Disconnected) => return GiveUp::because("I made a mistake working out the torches"),
                Err(TryRecvError::Empty) => wait(1).await,
            }
        }
        GiveUp::because("working out the torches took too long. Try a smaller area")
    }

    /// Puts these down, the nearest next. Returns how many are in place, and notes in `not` where it didn't work.
    async fn place_torches(self: &Rc<Self>, mut torches: Vec<Torch>, ways: &Rc<FxHashSet<Pos>>, not: &mut FxHashSet<Pos>) -> usize {
        self.work.lighting.set(true);
        let _lighting = Lighting(&self.work.lighting);
        let mut placed = 0;
        while !torches.is_empty() && not.len() < MOST_FAILS && self.count("torch") > 0 {
            let me = self.position.get();
            let away = |t: &Torch| distance(me, middle(t.at));
            let next = (0..torches.len()).min_by(|&a, &b| away(&torches[a]).total_cmp(&away(&torches[b]))).expect("there are some left");
            let torch = torches.swap_remove(next);
            self.now(format!("Lighting the area: {} to go", some(torches.len() + 1, "torch")));
            // Another bot may have been quicker.
            if self.block_name(torch.at) != "air" {
                continue;
            }
            if within(WALK, self.place_torch(torch, ways.clone())).await == Some(true) {
                placed += 1;
            } else {
                self.mover.stop();
                self.log(format!("I couldn't put a torch at {}, {}, {}", torch.at.x, torch.at.y, torch.at.z));
                not.insert(torch.at);
            }
        }
        placed
    }

    /// Walks to where the side of the block that the torch goes on is in view and in reach, and puts it there.
    async fn place_torch(self: &Rc<Self>, torch: Torch, ways: Rc<FxHashSet<Pos>>) -> bool {
        const TRIES: u32 = 3;
        let Torch { at, on, side, .. } = torch;
        let (a, b) = (middle(on), middle(at));
        let point = vec3(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y), f64::midpoint(a.z, b.z));
        let bot = self.clone();
        let sees = move |eyes: Vec3| {
            let faces = (eyes.x - point.x) * (b.x - a.x) + (eyes.y - point.y) * (b.y - a.y) + (eyes.z - point.z) * (b.z - a.z) > 0.1;
            faces && distance(eyes, point) <= REACH - 0.4 && bot.world.borrow().sees(eyes, on, point)
        };
        let bot = self.clone();
        let sees_too = sees.clone();
        let goal = Goal::around(at, move |f| ways.contains(&f) && bot.eyes_in(f, false).is_some_and(&sees_too));
        for _ in 0..TRIES {
            if !sees(self.position.get()) && !(self.tread(goal.clone()).await && sees(self.position.get())) {
                return false;
            }
            let Some(slot) = self.bag.has("torch") else { return false };
            if !self.hold(slot, PLACE_SLOT).await {
                return false;
            }
            turn(Step::look(self.face(point))).await;
            self.work.watch.changed(at, self.block_name(at), self.tick.get());
            self.click_beside(on, side);
            if until(12, || self.block_name(at) == "torch").await {
                self.refresh_bag(); // the stack we placed from has changed
                return true;
            }
            wait(10).await;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::data::data;

    fn state(name: &str) -> u16 {
        data().block(name).unwrap_or_else(|| panic!("no {name}")).state
    }

    /// Stone everywhere, but for what `name_at` says.
    fn ground(area: Cuboid, name_at: impl Fn(Pos) -> Option<&'static str>) -> Ground {
        let mut ground = Ground::new(area);
        ground.cells = ground.whole.cells().map(|p| state(name_at(p).unwrap_or("stone"))).collect();
        ground
    }

    fn room(size: i32) -> Cuboid {
        Cuboid::new(pos(0, 0, 0), pos(size, 3, size))
    }

    /// The dark spots there are once the torches of a plan stand.
    fn after(mut ground: Ground, plan: &Plan, from: Pos) -> Plan {
        for t in &plan.torches {
            let i = ground.index(t.at).unwrap();
            assert_eq!(kind_of(ground.cells[i]).name, "air");
            ground.cells[i] = state("torch");
        }
        ground.plan(from, &FxHashSet::default())
    }

    fn none() -> FxHashSet<Pos> {
        FxHashSet::default()
    }

    #[test]
    fn a_small_room_takes_one_torch_on_a_wall() {
        let area = room(7);
        let inside = move |p: Pos| area.contains(p).then_some("air");
        let plan = ground(area, inside).plan(pos(3, 0, 3), &none());
        assert_eq!((plan.dark, plan.torches.len(), plan.left.len(), plan.is_partial), (49, 1, 0, false));
        assert_ne!(plan.torches[0].side, 1, "{:?}", plan.torches);
        assert_eq!(after(ground(area, inside), &plan, pos(3, 0, 3)).dark, 0);
    }

    #[test]
    fn unasked_no_torch_goes_on_what_is_built() {
        let area = room(7);
        for (floor, most) in [("oak_planks", 0), ("cobblestone", 0), ("grass_block", 1)] {
            let on = move |p: Pos| {
                Some(if area.contains(p) {
                    "air"
                } else if p.y < 0 {
                    floor
                } else {
                    "oak_planks"
                })
            };
            let plan = Ground { only_natural: true, ..ground(area, on) }.plan(pos(3, 0, 3), &none());
            assert_eq!((plan.torches.len().min(1), plan.torches.iter().all(|t| t.side == 1)), (most, true), "{floor}");
        }
    }

    #[test]
    fn a_hall_with_pillars_and_open_ground_get_all_lit_with_few() {
        let area = room(33);
        let hall = move |p: Pos| (area.contains(p) && !(p.x % 5 == 2 && p.z % 5 == 2)).then_some("air");
        let open = |p: Pos| (p.y >= 0).then_some("air");
        let from = pos(0, 0, 0);
        for (ground, again, most) in [(ground(area, hall), ground(area, hall), 11), (ground(area, open), ground(area, open), 11)] {
            let plan = ground.plan(from, &none());
            assert!(plan.dark > 1000 && plan.left.is_empty(), "{} {}", plan.dark, plan.left.len());
            assert!((4..=most).contains(&plan.torches.len()), "{}", plan.torches.len());
            let left = after(again, &plan, from);
            assert_eq!((left.dark, left.torches.len()), (0, 0));
        }
    }

    #[test]
    fn what_is_lit_already_needs_nothing() {
        let area = room(9);
        let plan = ground(area, move |p| if p == pos(4, 3, 4) { Some("glowstone") } else { area.contains(p).then_some("air") });
        let plan = plan.plan(pos(0, 0, 0), &none());
        assert_eq!((plan.dark, plan.torches.len()), (0, 0));
    }

    #[test]
    fn monsters_need_a_whole_floor_and_room() {
        for (floor, spots) in [("stone", 25), ("grass_block", 25), ("ice", 25), ("glass", 0), ("oak_leaves", 0), ("oak_stairs", 0), ("oak_slab", 0)] {
            let area = room(5);
            let plan = ground(area, move |p| if p.y == -1 { Some(floor) } else { area.contains(p).then_some("air") }).plan(pos(2, 0, 2), &none());
            assert_eq!(plan.dark, spots, "{floor}");
        }
        let area = room(5);
        for (fill, spots) in [("white_carpet", 0), ("water", 0), ("rail", 0), ("short_grass", 25)] {
            let plan = ground(area, move |p| area.contains(p).then_some(if p.y == 0 { fill } else { "air" })).plan(pos(2, 0, 2), &none());
            assert_eq!(plan.dark, spots, "{fill}");
        }
    }

    #[test]
    fn caves_without_a_way_in_are_left_alone() {
        let area = Cuboid::new(pos(0, 0, 0), pos(20, 3, 5));
        // Two rooms with stone between them, and then with a doorway.
        let rooms =
            move |has_door: bool| move |p: Pos| (area.contains(p) && (p.x < 8 || p.x > 11 || has_door && p.z == 2 && p.y < 2)).then_some("air");
        let apart = ground(area, rooms(false)).plan(pos(1, 0, 1), &none());
        assert_eq!((apart.dark, apart.sealed), (40, 40));
        assert!(apart.torches.iter().all(|t| t.at.x < 8));
        let joined = ground(area, rooms(true)).plan(pos(1, 0, 1), &none());
        assert_eq!((joined.dark, joined.sealed, joined.left.len()), (84, 0, 0));
    }

    #[test]
    fn says_what_it_cannot_get_a_torch_to() {
        // A ledge five blocks up in a tall room.
        let area = Cuboid::new(pos(0, 0, 0), pos(45, 9, 5));
        let name_at = move |p: Pos| (area.contains(p) && !(p.x > 24 && p.y < 5)).then_some("air");
        let plan = ground(area, name_at).plan(pos(1, 0, 1), &none());
        assert!(!plan.left.is_empty() && plan.left.iter().all(|p| p.y == 5), "{:?}", plan.left);
        assert!(plan.torches.iter().all(|t| t.at.y < 2));
    }

    #[test]
    fn a_hollow_with_no_way_out_is_not_walked_into() {
        let area = Cuboid::new(pos(0, 0, 0), pos(30, 6, 3));
        // The floor is at 3, and past x 15 at 0.
        let name_at = move |p: Pos| (area.contains(p) && (p.y >= 3 || p.x > 15)).then_some("air");
        let above = ground(area, name_at).plan(pos(1, 3, 1), &none());
        assert!(!above.torches.is_empty() && above.ways.iter().all(|p| p.x <= 15), "{:?}", above.torches);
        let below = ground(area, name_at).plan(pos(20, 0, 1), &none());
        assert!(below.ways.iter().all(|p| p.x > 15));
    }

    #[test]
    fn no_torch_goes_beside_a_machine_or_where_it_failed() {
        let area = room(5);
        let wired = move |p: Pos| if p.y == 0 && p.x == 2 { Some("redstone_wire") } else { area.contains(p).then_some("air") };
        let plan = ground(area, wired).plan(pos(0, 0, 0), &none());
        assert!(!plan.torches.is_empty() && plan.torches.iter().all(|t| t.at.x != 2 && !(t.at.y == 0 && (1..4).contains(&t.at.x))), "{plan:?}");
        let inside = move |p: Pos| area.contains(p).then_some("air");
        let first = ground(area, inside).plan(pos(0, 0, 0), &none()).torches[0];
        let second = ground(area, inside).plan(pos(0, 0, 0), &FxHashSet::from_iter([first.at])).torches[0];
        assert_ne!(first.at, second.at);
    }

    #[test]
    fn what_is_not_on_the_map_is_said() {
        let area = room(5);
        let mut ground = ground(area, move |p| area.contains(p).then_some("air"));
        let i = ground.index(pos(4, 1, 4)).unwrap();
        ground.cells[i] = UNKNOWN;
        let plan = ground.plan(pos(0, 0, 0), &none());
        assert!(plan.is_partial && report(1, 2, &Plan { is_partial: true, ..Default::default() }, None).contains("couldn't see all"));
    }

    #[test]
    fn orders_are_read() {
        assert_eq!(read(&[]), Some((USUAL_RADIUS, Where::Here)));
        assert_eq!(read(&["24"]), Some((24, Where::Here)));
        assert_eq!(read(&["home"]), Some((USUAL_RADIUS, Where::Home)));
        assert_eq!(read(&["8", "at", "1", "~", "-3"]), Some((8, Where::At(["1", "~", "-3"]))));
        for bad in [&["0"][..], &["-4"], &["49"], &["8", "1", "2", "3"], &["at", "1", "2"], &["castle"]] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn says_how_it_ended() {
        let torch = Torch { at: pos(1, 2, 3), on: pos(1, 1, 3), side: 1, lights: 5 };
        let plan = |torches, dark, left| Plan { torches, dark, left, ..Default::default() };
        assert_eq!(report(0, 8, &plan(vec![], 0, vec![]), None), "There are no dark spots within 8 blocks, so no torches are needed.");
        assert_eq!(report(1, 8, &plan(vec![], 0, vec![]), None), "Done: I put down 1 torch. No dark spot is left within 8 blocks.");
        assert_eq!(
            report(3, 8, &plan(vec![], 1, vec![pos(4, 5, 6)]), None),
            "Done: I put down 3 torches. 1 spot is still dark that I can't get a torch to on foot, such as 4, 5, 6."
        );
        assert_eq!(
            report(0, 8, &plan(vec![torch], 5, vec![]), Some("there's no coal")),
            "I put no torches down. 5 spots are still dark, such as by 1, 2, 3: there's no coal."
        );
    }
}
