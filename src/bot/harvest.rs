//! Harvesting a field: row by row, and each plant is in the ground again right after it's cut. Whatever happens on the
//! way, little of the field lies bare. Nothing is dug or put down on the way, and what's on the field is only walked on.

use std::cell::Cell;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::gather::is_ripe;
use super::hands::{PLACE_SLOT, REACH};
use super::planner::{CROPS, Token, crop};
use super::script::{Step, turn, wait};
use super::walk::{middle, to_edge};
use super::work::Outcome;
use crate::path::router::Goal;
use crate::proto::{Pos, pos, vec3};

/// Fields to harvest on one order, and plants looked at for one field.
const MOST_FIELDS: usize = 64;
const MOST_PLANTS: usize = 4096;
/// Plants with no more than this between them, such as a path or a ditch, are one field.
const GAP: i32 = 3;
/// We stop in the middle of squares of this size: what we cut there falls close enough to pick up by itself.
const SQUARE: i32 = 3;
/// How long a planted seed may take to show, in ticks, before we plant it again.
const SHOWS: i64 = 12;
/// How often we try to cut or plant in the same place.
const TRIES: u32 = 4;

/// The plants of a field, and what each grows from.
type Field = FxHashMap<Pos, Token>;

/// The first field, and with it all plants that are close to another of its plants.
fn field_from(ripe: &[(Pos, Token)]) -> Field {
    let mut left: FxHashMap<Pos, Token> = ripe.iter().copied().collect();
    let mut field = Field::default();
    let mut edge: Vec<Pos> = ripe.first().map(|r| r.0).into_iter().collect();
    edge.iter().for_each(|p| {
        field.extend(left.remove_entry(p));
    });
    while let Some(p) = edge.pop() {
        for (x, y, z) in (-GAP..=GAP).flat_map(|x| (-1..=1).flat_map(move |y| (-GAP..=GAP).map(move |z| (x, y, z)))) {
            if let Some((n, seed)) = left.remove_entry(&pos(p.x + x, p.y + y, p.z + z)) {
                field.insert(n, seed);
                edge.push(n);
            }
        }
    }
    field
}

/// The middles of the squares that cover a field, going back and forth along its longer side, from the corner nearest to us.
fn squares(field: &Field, from: Pos) -> Vec<Pos> {
    let Some(low) = field.keys().copied().reduce(|a, b| pos(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))) else { return Vec::new() };
    let high = field.keys().copied().reduce(|a, b| pos(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))).unwrap_or(low);
    let is_long_in_x = high.x - low.x >= high.z - low.z;
    let is_far = |at: i32, low: i32, high: i32| (at - low).abs() > (at - high).abs();
    let (back_x, back_z) = (is_far(from.x, low.x, high.x), is_far(from.z, low.z, high.z));
    let mut all: Vec<(i32, i32, i32)> = field
        .keys()
        .map(|p| ((p.x - low.x) / SQUARE, (p.z - low.z) / SQUARE, p.y))
        .collect::<FxHashSet<_>>()
        .into_iter()
        .collect();
    let (wide_x, wide_z) = ((high.x - low.x) / SQUARE, (high.z - low.z) / SQUARE);
    all.sort_unstable_by_key(|&(x, z, y)| {
        let x = if back_x { wide_x - x } else { x };
        let z = if back_z { wide_z - z } else { z };
        let (row, along, wide) = if is_long_in_x { (z, x, wide_x) } else { (x, z, wide_z) };
        (row, if row % 2 == 1 { wide - along } else { along }, y)
    });
    all.into_iter().map(|(x, z, y)| pos(low.x + x * SQUARE + SQUARE / 2, y, low.z + z * SQUARE + SQUARE / 2)).collect()
}

fn is_in_square(p: Pos, square: Pos) -> bool {
    p.y == square.y && (p.x - square.x).abs() <= SQUARE / 2 && (p.z - square.z).abs() <= SQUARE / 2
}

/// What we've tried so far, by place.
#[derive(Default)]
struct Tried {
    cuts: FxHashMap<Pos, u32>,
    /// How often we planted there, and when last.
    sown: FxHashMap<Pos, (u32, i64)>,
}

impl Bot {
    /// Harvests until there's nothing ripe in view, plants it again, and adds up how much it gave.
    pub(super) async fn harvest_all(self: &Rc<Self>, total: &Cell<i32>) -> Outcome {
        let had = || CROPS.iter().map(|c| self.count(c.yields)).sum::<i32>();
        let _gently = self.work.pens.gently();
        for _ in 0..MOST_FIELDS {
            let field = field_from(&self.ripe_crops());
            if field.is_empty() {
                break;
            }
            let before = had();
            let result = self.harvest_field(&field).await;
            total.set(total.get() + (had() - before).max(0));
            // What's still ripe we don't get at.
            field.keys().filter(|&&p| self.is_ripe_crop(p)).for_each(|&p| self.skip(p, 1200));
            result?;
        }
        Ok(())
    }

    fn is_ripe_crop(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| crop(k.name).is_some() && is_ripe(k))
    }

    /// The ripe plants that we may take, nearest first, and what they grow from.
    fn ripe_crops(&self) -> Vec<(Pos, Token)> {
        let kept = self.kept();
        let may_take = |p: Pos| self.may_go(p) && self.may_gather(p) && !kept.iter().any(|b| b.contains(p));
        let world = self.world.borrow();
        let found = world.find_where(|k| crop(k.name).is_some() && is_ripe(k), may_take, self.position.get(), MOST_PLANTS);
        found.into_iter().filter_map(|(p, _)| world.at(p).and_then(|k| crop(k.name)).map(|c| (p, c.seed))).collect()
    }

    async fn harvest_field(self: &Rc<Self>, field: &Field) -> Outcome {
        let mut tried = Tried::default();
        for square in squares(field, self.feet()) {
            self.make_room_for_crops().await?;
            let left = field.keys().filter(|&&p| self.is_ripe_crop(p)).count();
            self.now(format!("Harvesting: {left} plants to go"));
            self.work_square(field, square, &mut tried).await;
        }
        // What fell out of reach, and then what's still bare. More seeds may turn up while we're at it.
        for _ in 0..3 {
            wait(6).await;
            self.pick_up_from(field).await;
            let bare: Field = field.iter().filter(|p| self.is_bare(*p.0)).map(|(&p, &s)| (p, s)).collect();
            if !bare.values().any(|s| self.slot_of(s).is_some()) {
                break;
            }
            tried = Tried::default();
            for square in squares(&bare, self.feet()) {
                self.work_square(field, square, &mut tried).await;
            }
            // Until the last of them show.
            wait(SHOWS as u32).await;
        }
        let bare = field.keys().filter(|&&p| self.is_bare(p)).count();
        if bare > 0 {
            self.log(format!("{bare} places in the field are still bare"));
        }
        Ok(())
    }

    /// A place in a field with nothing on it.
    fn is_bare(&self, p: Pos) -> bool {
        self.block_name(p) == "air" && self.block_name(pos(p.x, p.y - 1, p.z)) == "farmland"
    }

    async fn make_room_for_crops(self: &Rc<Self>) -> Outcome {
        let wanted: Vec<Token> = CROPS.iter().flat_map(|c| [c.seed, c.yields]).collect();
        if self.bag.free_slots() == 0 { self.drop_junk(&wanted).await } else { Ok(()) }
    }

    /// Cuts what's ripe in a square, and plants whatever is bare within reach.
    async fn work_square(self: &Rc<Self>, field: &Field, square: Pos, tried: &mut Tried) {
        let is_open = |p: Pos| self.is_ripe_crop(p) || self.is_bare(p);
        let mine: Vec<Pos> = field.keys().copied().filter(|&p| is_in_square(p, square) && is_open(p)).collect();
        if mine.is_empty() {
            return;
        }
        self.work.watch.aim_at(mine.iter().copied());
        let bot = self.clone();
        let beside = move |f: Pos| {
            (f.x - square.x).abs() + (f.z - square.z).abs() <= 1 && (f.y - square.y).abs() <= 1 && !bot.is_water(f) && !bot.is_water(pos(f.x, f.y - 1, f.z))
        };
        if !beside(self.feet()) && !self.tread(Goal::around(square, beside)).await && !self.tread(Goal::in_reach_of(mine[0], REACH - 0.6)).await {
            return;
        }
        // One tick or two for each, so there's no end to it only if the server keeps undoing what we do.
        for _ in 0..200 {
            if let Some((p, seed)) = self.next_to_sow(field, tried) {
                if !self.sow_at_once(p, seed, tried).await {
                    break;
                }
                continue;
            }
            let ripe = mine.iter().copied().filter(|p| self.is_ripe_crop(*p) && tried.cuts.get(p).is_none_or(|&n| n < TRIES));
            let next = ripe.filter(|&p| self.distance_to(p) <= REACH).min_by(|&a, &b| {
                let rank = |p: Pos| (field[&p], self.distance_to(p));
                let (a, b) = (rank(a), rank(b));
                a.0.cmp(b.0).then(a.1.total_cmp(&b.1))
            });
            let Some(p) = next else { break };
            *tried.cuts.entry(p).or_default() += 1;
            self.dig(p).await;
        }
    }

    /// The nearest bare place that we have something to plant in, what's in our hand first.
    fn next_to_sow(&self, field: &Field, tried: &Tried) -> Option<(Pos, Token)> {
        let (t, held) = (self.tick.get(), self.bag.held_name());
        let is_due = |p: &Pos| tried.sown.get(p).is_none_or(|&(n, at)| n < TRIES && t - at > SHOWS);
        let bare = field.iter().filter(|(p, seed)| {
            self.distance_to(**p) <= REACH && is_due(p) && self.is_bare(**p) && self.slot_of(seed).is_some()
        });
        let rank = |p: &Pos, seed: Token| (seed != held, self.distance_to(*p));
        bare.map(|(&p, &seed)| (p, seed)).min_by(|a, b| {
            let (a, b) = (rank(&a.0, a.1), rank(&b.0, b.1));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        })
    }

    /// Plants without waiting for it to show: whether it did, the next look at the field tells.
    async fn sow_at_once(self: &Rc<Self>, p: Pos, seed: Token, tried: &mut Tried) -> bool {
        let Some(slot) = self.slot_of(seed) else { return false };
        if self.bag.held_name() != seed && !self.hold(slot, PLACE_SLOT).await {
            return false;
        }
        turn(Step::look(self.face(vec3(f64::from(p.x) + 0.5, p.y.into(), f64::from(p.z) + 0.5)))).await;
        if self.bag.held_name() != seed || !self.is_bare(p) {
            return true;
        }
        self.work.watch.changed(p, "air", self.tick.get());
        self.click(pos(p.x, p.y - 1, p.z), 1);
        let sown = tried.sown.entry(p).or_default();
        *sown = (sown.0 + 1, self.tick.get());
        true
    }

    /// Picks up what lies about on a field.
    async fn pick_up_from(self: &Rc<Self>, field: &Field) {
        let is_crop = |n: &str| CROPS.iter().any(|c| c.seed == n || c.yields == n) || n == "poisonous_potato";
        let far = field.keys().map(|p| to_edge(self.position.get(), *p)).fold(0.0, f64::max) + 3.0;
        for _ in 0..8 {
            let lying = || {
                let on_field = |e: &super::entities::Entity| field.keys().any(|p| super::walk::distance(e.pos, middle(*p)) < 3.0);
                let lost = self.work.lost.borrow();
                let t = self.tick.get();
                self.entities.borrow().iter().any(|(id, e)| {
                    e.item.as_ref().is_some_and(|i| is_crop(self.bag.name_of(i))) && on_field(e) && lost.get(id).is_none_or(|&until| until <= t)
                })
            };
            if !lying() {
                return;
            }
            self.collect(&|n| is_crop(n), far).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(x: i32, z: i32, wide: i32, long: i32) -> Vec<(Pos, Token)> {
        (0..wide).flat_map(|a| (0..long).map(move |b| (pos(x + a, 64, z + b), "wheat_seeds"))).collect()
    }

    #[test]
    fn a_path_does_not_split_a_field_but_open_ground_does() {
        let plants = [patch(0, 0, 9, 9), patch(11, 0, 9, 9), patch(40, 0, 3, 3)].concat();
        assert_eq!(field_from(&plants).len(), 162);
        assert_eq!(field_from(&plants[162..]).len(), 9);
        assert!(field_from(&[]).is_empty());
    }

    #[test]
    fn rows_go_back_and_forth_and_cover_every_plant() {
        let field = field_from(&patch(-4, 10, 9, 12));
        let way = squares(&field, pos(-10, 64, 0));
        assert_eq!(way.len(), 12);
        assert_eq!(way[0], pos(-3, 64, 11), "from the corner we're at");
        assert!(way.windows(2).all(|w| (w[0].x - w[1].x).abs() + (w[0].z - w[1].z).abs() == SQUARE), "{way:?}");
        assert!(field.keys().all(|&p| way.iter().filter(|&&s| is_in_square(p, s)).count() == 1));
    }
}
