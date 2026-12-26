//! Keeping something to eat: where food comes from, how much of it to have, and when to see to it.
//!
//! Food is counted in hunger points. A steak is 8, a full bar 20, and a busy day takes about 70.

use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{food_points, is_raw, spaced};
use super::fish::Tally;
use super::gather::{Choice, Quarry};
use super::planner::{Act, PlanStep, Token, fits};
use super::script::unless;
use super::stores::{Chest, away, now};
use super::travel::apart;
use super::walk::{flat, middle};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::{Pos, Vec3};

/// With less than this we top up during a job, and that's how far.
const LOW: f64 = 24.0;
/// Enough while there's a home or iron gear still to get: two or three meals.
const FOR_NOW: f64 = 12.0;
pub(super) const JOB: f64 = 80.0;
/// The same for when there's nothing to do.
const IDLE_LOW: f64 = 64.0;
pub(super) const FULL: f64 = 160.0;

/// At this many points of hunger we can't run any more. Without anything to eat, nothing is spared then.
const STARVING: f64 = 6.0;
/// With nothing to eat we set out to look for some before that, even during a job.
const SET_OUT: f64 = 8.0;
/// We eat at this many, so that's when it has to be ready.
const HUNGRY: f64 = 14.0;
/// With less health than this we're hurt, and it only comes back with this much food in us.
const HURT: f64 = 10.0;
const HEALS_FROM: f64 = 18.0;

/// How far food may be, in blocks: when it's right by our way, when passing by, and when it's what we're out for.
const HANDY: f64 = 10.0;
const PASSING: f64 = 24.0;
const NEARBY: f64 = 60.0;
/// The same for our own chest.
const CHEST: f64 = 100.0;

/// How near water has to be to go fishing for a meal.
const WATERSIDE: f64 = 32.0;

/// So many of each kind of animal are left, to have more of them later.
pub(super) const PAIR: usize = 2;
/// So much is cooked at a time, to have something to show for it if we're interrupted.
const BATCH: i32 = 10;
/// Orders may be waiting, so it's over after this many ticks.
const LONGEST: i64 = 6000;
/// The same when gathering food is the order, with a night in it.
const LONGEST_ASKED: i64 = 36000;
/// The points in a steak, to say how much there is.
const STEAK: f64 = 8.0;

/// Something that takes a little work before it's worth eating.
struct Dish {
    raw: Token,
    meal: Token,
    /// How many it takes for one meal.
    takes: i32,
    points: f64,
}

const DISHES: [Dish; 5] = [
    Dish { raw: "raw_meat", meal: "cooked_meat", takes: 1, points: 7.0 },
    Dish { raw: "potato", meal: "baked_potato", takes: 1, points: 5.0 },
    Dish { raw: "wheat", meal: "bread", takes: 3, points: 5.0 },
    Dish { raw: "cod", meal: "cooked_cod", takes: 1, points: 5.0 },
    Dish { raw: "salmon", meal: "cooked_salmon", takes: 1, points: 6.0 },
];

/// Peaceful animals that are food, and the points in one of them once it's cooked.
const GAME: [(&str, f64); 6] = [("cow", 16.0), ("mooshroom", 16.0), ("pig", 16.0), ("sheep", 9.0), ("chicken", 6.0), ("rabbit", 2.5)];

pub(super) fn is_game(kind: &str) -> bool {
    GAME.iter().any(|g| g.0 == kind)
}

/// Plants that are food, and the points in one block of them.
const PLANTS: [(&str, Token, f64); 6] = [
    ("wheat", "wheat", 1.6),
    ("carrots", "carrot", 7.5),
    ("potatoes", "potato", 12.5),
    ("sweet_berry_bush", "sweet_berries", 4.0),
    ("cave_vines_head_with_berries", "glow_berries", 2.0),
    ("melon_block", "melon_slice", 10.0),
];

/// Animals this close together are one herd, and one we're busy with may run this far while we are.
const HERD: f64 = 12.0;
const SCATTERED: f64 = 20.0;
/// This much raw meat is enough to carry, also with more of the herd left.
const LOAD: i32 = 32;
/// Raw food worth cooking before we go looking for more.
const WORTH_COOKING: i32 = 4;
/// Ticks to walk a block on the way to an animal, and what a rabbit costs on top, as it outruns us.
const WALK: f64 = 10.0;
const RABBIT: f64 = 400.0;

/// Ticks to catch an animal, to harvest a plant, and to cook a piece of meat with several furnaces going.
const CATCH_TICKS: f64 = 100.0;
const HARVEST_TICKS: f64 = 15.0;
const COOK_TICKS: f64 = 60.0;

/// Getting food.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Trip {
    /// How much we want to have.
    points: f64,
    /// How far it may be.
    range: f64,
    /// Goes looking for some if there's none in sight.
    pub far: bool,
    /// Gets it ready too. Otherwise that waits until we're hungry or have a furnace going.
    cook: bool,
    /// Somebody told us to, so it isn't an errand on the side: it goes on till there's enough or no more to be found.
    asked: bool,
}

/// What decides about a trip.
#[derive(Clone, Copy, Debug)]
struct Need {
    hunger: f64,
    /// The points that are ready to eat, and those that aren't yet.
    ready: f64,
    raw: f64,
    /// Badly off for health.
    is_hurt: bool,
}

impl Need {
    /// What a bot in the middle of a job should do about food now. `is_long`: the job takes more than a moment.
    fn during_a_job(self, is_long: bool, may_top_up: bool) -> Option<Trip> {
        let is_hungry = self.hunger <= HUNGRY;
        // Hurt and with nothing to eat, we'd stay that way for good.
        let is_stuck_hurt = self.is_hurt && self.hunger < HEALS_FROM;
        if self.ready == 0.0 && (is_stuck_hurt || is_hungry && (self.raw > 0.0 || self.hunger <= 10.0)) {
            return Some(Trip { points: JOB, range: NEARBY, far: is_stuck_hurt || self.hunger <= SET_OUT, cook: true, asked: false });
        }
        let range = if self.is_low() && (is_hungry || is_long) { PASSING } else { HANDY };
        (may_top_up && self.ready + self.raw < JOB).then_some(Trip { points: JOB, range, far: false, cook: false, asked: false })
    }

    /// The same with nothing to do. `is_free`: it isn't following or guarding anyone either.
    fn with_nothing_to_do(self, is_free: bool) -> Option<Trip> {
        let far = is_free && self.is_low();
        let points = if is_free { FULL } else { JOB };
        (self.is_starving() || is_free && self.ready < IDLE_LOW).then_some(Trip { points, range: NEARBY, far, cook: true, asked: false })
    }

    fn is_low(self) -> bool {
        self.ready + self.raw < LOW
    }

    fn is_starving(self) -> bool {
        self.ready == 0.0 && self.hunger <= STARVING
    }
}

/// The next thing to go for.
enum Fare {
    /// One of a herd.
    Animal(Quarry),
    Plant(PlanStep),
}

fn points_in(kind: &str) -> f64 {
    GAME.iter().find(|g| g.0 == kind).map_or(0.0, |g| g.1)
}

/// Which animal to go for, and the ticks that each point of the herd it's in costs. We stay with the herd around `ours`
/// for as long as there's any of it left. After that it's the one that gives the most for the time it takes, and in it the
/// animal nearest to us.
fn choose_from_herds(animals: &[Quarry], ours: Option<Vec3>, points: f64) -> Option<(&Quarry, f64)> {
    let around = |at: Vec3, far: f64| {
        let herd = animals.iter().filter(move |q| flat(q.pos, at) <= far);
        let way = |q: &Quarry| q.away * WALK + if q.kind == "rabbit" { RABBIT } else { 0.0 };
        let first = herd.clone().min_by(|a, b| way(a).total_cmp(&way(b)))?;
        let (mut food, mut ticks) = (0.0, way(first));
        for each in herd.map(|q| points_in(q.kind)) {
            if food >= points {
                break;
            }
            food += each;
            ticks += CATCH_TICKS + COOK_TICKS * each / STEAK;
        }
        (food > 0.0).then(|| (first, ticks / food.min(points)))
    };
    if let Some(found) = ours.and_then(|at| around(at, SCATTERED)) {
        return Some(found);
    }
    animals.iter().filter_map(|q| around(q.pos, HERD)).min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Leaves out the last pair of each kind of animal, the ones farthest away. They're in order of distance.
pub(super) fn spare_pairs(list: &mut Vec<Quarry>) {
    let counts = |q: &Quarry| !q.shear && is_game(q.kind);
    let mut left: FxHashMap<&str, usize> = FxHashMap::default();
    list.iter().filter(|q| counts(q)).for_each(|q| *left.entry(q.kind).or_default() += 1);
    list.retain(|q| {
        let Some(n) = left.get_mut(q.kind).filter(|_| counts(q)) else { return true };
        *n -= 1;
        *n >= PAIR
    });
}

/// Whether something is one of these, by its own name or a group's. (A group doesn't fit itself.)
fn is_among(tokens: &[Token], name: &str) -> bool {
    tokens.iter().any(|t| *t == name || fits(t, name))
}

/// Seeing to food, until this is dropped.
struct Shopping<'a> {
    bot: &'a Bot,
    trouble: FxHashMap<Token, u32>,
}

impl Drop for Shopping<'_> {
    fn drop(&mut self) {
        let memory = &self.bot.work.gather;
        memory.shopping.set(None);
        memory.herd.set(None);
        memory.trouble.replace(std::mem::take(&mut self.trouble));
    }
}

impl Bot {
    fn is_ordered(&self, name: &str) -> bool {
        is_among(&self.work.gather.ordered.borrow(), name)
    }

    /// Whether food is what we've been told to get.
    fn is_getting_food(&self) -> bool {
        self.work.gather.ordered.borrow().iter().any(|t| food_points(t) > 0.0 || matches!(*t, "raw_meat" | "cooked_meat" | "chicken"))
    }

    /// What we could make a meal of, and how many meals.
    fn dishes(&self) -> impl Iterator<Item = (&'static Dish, i32)> {
        // The beef for eight ordered steaks is meat too, and not ours to cook on top of them.
        let ordered = self.work.gather.ordered.borrow().clone();
        let is_ours = move |d: &&Dish| ![d.raw, d.meal].iter().any(|n| is_among(&ordered, n) || ordered.iter().any(|t| fits(n, t)));
        DISHES.iter().filter(is_ours).map(|d| (d, (self.count(d.raw) - self.kept_feed(d.raw)).max(0) / d.takes)).filter(|d| d.1 > 0)
    }

    fn need(&self) -> Need {
        let raw = self.dishes().map(|(d, n)| d.points * f64::from(n)).sum();
        Need { hunger: self.hunger.get(), ready: self.bag.meals(), raw, is_hurt: self.health.get() <= HURT }
    }

    /// All we have to eat with us, raw or not, in hunger points.
    pub(super) fn food_in_bag(&self) -> f64 {
        let Need { ready, raw, .. } = self.need();
        ready + raw
    }

    pub(super) fn is_starving(&self) -> bool {
        self.need().is_starving()
    }

    /// What to cook as well, now that there's going to be a furnace.
    pub(super) fn raw_food(&self) -> Vec<(Token, i32)> {
        self.dishes().filter(|(d, _)| d.takes == 1).map(|(d, n)| (d.meal, self.count(d.meal) + n.min(BATCH * 2))).collect()
    }

    /// Our own chest or another one at home, if it's close and there may be something to eat in it.
    fn chest_with_food(&self) -> Option<Pos> {
        let is_close = |&p: &Pos| flat(middle(p), self.position.get()) < CHEST;
        let has_food = |c: &Chest| c.items.keys().any(|name| food_points(name) > 0.0);
        let home = self.home()?;
        let known = self.chests_at_home();
        let others = || known.iter().filter(|c| has_food(c)).map(Chest::pos).filter(is_close);
        // Our own may have some if it has, or if we haven't looked lately.
        let is_worth_a_look = known.iter().find(|c| c.covers(home)).is_none_or(|c| has_food(c) || c.seen + 1200 < now());
        Some(home).filter(is_close).filter(|_| is_worth_a_look).or_else(|| others().min_by_key(|&p| away(p, self.feet()) as i64))
    }

    /// Going for these kinds of animals.
    fn hunt_for(mobs: Vec<&'static str>, points: f64) -> PlanStep {
        PlanStep { token: "raw_meat", count: (points / 7.0).ceil() as i32, act: Act::Hunt { mobs } }
    }

    /// Every plant to get food from, as jobs to choose from.
    fn plants(&self, points: f64) -> Vec<(PlanStep, f64)> {
        let plant = |&(block, token, each): &(&'static str, Token, f64)| {
            (PlanStep { token, count: (points / each).ceil() as i32, act: Act::Gather { pick: 0, blocks: vec![block] } }, each)
        };
        let ways = PLANTS.iter().map(plant);
        ways.filter(|(job, _)| !self.is_ordered(job.token) && !self.work.gather.has_failed(job.token)).collect()
    }

    /// The animals we may take that are no farther than this, our own ones too.
    fn game(&self, range: f64) -> Vec<Quarry> {
        if self.is_ordered("raw_meat") || self.work.gather.has_failed("raw_meat") {
            return Vec::new();
        }
        let kinds = GAME.map(|g| g.0);
        let mut animals = self.prey(Some(&kinds), false);
        animals.extend(self.livestock(&kinds));
        animals.retain(|q| q.away <= range);
        animals
    }

    /// Whether there's more to take of the herd we're busy with.
    fn is_herd_left(&self) -> bool {
        self.work.gather.herd.get().is_some_and(|at| self.game(NEARBY).iter().any(|q| flat(q.pos, at) <= SCATTERED))
    }

    /// What gets us the most to eat for the time it takes, of what's no farther than this.
    fn next_food(&self, points: f64, range: f64) -> Option<Fare> {
        let animals = self.game(range);
        let ours = self.work.gather.herd.get();
        let herd = choose_from_herds(&animals, ours, points);
        if let Some((q, _)) = herd
            && ours.is_some_and(|at| flat(q.pos, at) <= SCATTERED)
        {
            return Some(Fare::Animal(q.clone()));
        }
        let worth = |(job, each): (PlanStep, f64)| {
            let (way, choice) = self.choose_for(&job)?;
            let Choice::Dig { vein, need, .. } = &choice else { return None };
            let n = (vein.len().min(*need) as f64).min((points / each).ceil());
            (vein[0].away <= range).then(|| (job, (way + HARVEST_TICKS * n) / (n * each).min(points)))
        };
        let plant = self.plants(points).into_iter().filter_map(worth).min_by(|a, b| a.1.total_cmp(&b.1));
        match (herd, plant) {
            (Some((_, cost)), Some((job, less))) if less < cost => Some(Fare::Plant(job)),
            (Some((q, _)), _) => Some(Fare::Animal(q.clone())),
            (None, plant) => plant.map(|p| Fare::Plant(p.0)),
        }
    }

    /// Goes for one of these.
    async fn go_for(self: &Rc<Self>, food: Fare) -> Outcome {
        let quarry = match food {
            Fare::Plant(job) => {
                self.work.gather.herd.set(None);
                return self.fetch(vec![job]).await;
            }
            Fare::Animal(quarry) => quarry,
        };
        let herd = &self.work.gather.herd;
        if herd.get().is_none_or(|at| flat(at, quarry.pos) > SCATTERED) {
            let n = self.game(f64::INFINITY).iter().filter(|q| flat(q.pos, quarry.pos) <= HERD).count();
            self.log(format!("Going for a herd of {n}, {:.0} blocks away", quarry.away));
        }
        herd.set(Some(quarry.pos));
        self.now(format!("Hunting a {}", spaced(quarry.kind)));
        self.hunt("raw_meat", quarry).await
    }

    /// Whether a trip would lead anywhere.
    fn is_worth_it(&self, trip: Trip) -> bool {
        if trip.range <= HANDY {
            let is_near = |q: &Quarry| q.away <= HANDY && is_game(q.kind);
            return self.prey(None, false).iter().any(is_near) && self.next_food(trip.points, trip.range).is_some();
        }
        trip.far
            || trip.cook && (self.dishes().next().is_some() || self.chest_with_food().is_some() || self.can_fish() || self.pen_to_visit().is_some())
            || self.next_food(trip.points, trip.range).is_some()
    }

    /// During a job: sees to food when we're hungry and have none ready, or when it's running low and there's some right
    /// here. Returns whether it did.
    pub(super) async fn feed(self: &Rc<Self>) -> bool {
        let next = &self.work.gather.next.feed;
        if next.get() > self.tick.get() || self.is_getting_food() || self.work.gather.shopping.get().is_some() {
            return false;
        }
        let before = self.need();
        let Some(mut trip) = before.during_a_job(self.job_seconds() > 120, self.life.settings.auto_food) else { return false };
        let waits = trip.range > PASSING && self.waits_for_food();
        if waits && before.raw > 0.0 {
            // Cooking what we have is quick.
            trip = Trip { points: before.raw, range: PASSING, far: false, ..trip };
        } else if waits || !self.is_worth_it(trip) {
            next.set(self.tick.get() + 100);
            return false;
        }
        // (Cooking can mean getting something first, which sees to food as well.)
        let _ = Box::pin(self.stock_up(trip)).await; // (it's in the log)
        let after = self.need();
        let has_more = after.ready + after.raw > before.ready + before.raw || after.ready > before.ready;
        let pause = match () {
            () if has_more && trip.range <= HANDY => 200,
            () if has_more => 2400,
            () if after.ready == 0.0 => 1200,
            () => 6000,
        };
        next.set(self.tick.get() + pause);
        true
    }

    /// Water close by, and a rod or the string for one.
    fn can_fish(&self) -> bool {
        (self.count("fishing_rod") > 0 || self.count("string") >= 2)
            && self.world.borrow().find(|k| k.name == "water", self.position.get(), 1).first().is_some_and(|w| w.1 < WATERSIDE)
    }

    /// Fishes until there's enough to eat, or it has taken too long.
    async fn fish_for_food(self: &Rc<Self>, points: f64, began: i64) -> Outcome {
        let is_enough = || {
            let Need { ready, raw, .. } = self.need();
            ready + raw >= points || self.tick.get() - began >= LONGEST
        };
        self.fish(&Tally::default(), &is_enough).await
    }

    /// `food`: gets whatever there is to eat, without being told what.
    pub(super) fn order_food(self: &Rc<Self>) {
        if self.world.borrow().dimension != 0 {
            return self.refuse("There's hardly anything to eat here. Take me back to the Overworld first.");
        }
        self.stand_down("starting a job");
        self.say("Gathering food: whatever I can get quickest.");
        self.start_task("gathering food", move |bot| async move {
            loop {
                // What's left from an earlier trip goes there first.
                if bot.need().ready < FULL || !bot.bring_to_builders().await {
                    bot.gather_food(bot.food_in_bag() + FULL).await?;
                }
                // Where others are building they eat it as fast as we bring it.
                if !bot.bring_to_builders().await {
                    return Ok(());
                }
            }
        });
    }

    /// Gets food until there's this much, or no more to be found, and says how it went.
    pub(super) async fn gather_food(self: &Rc<Self>, points: f64) -> Outcome {
        let had = self.need();
        let result = self.stock_up(Trip { points, range: NEARBY, far: true, cook: true, asked: true }).await;
        let Need { ready, raw, .. } = self.need();
        let steaks = (ready / STEAK).round();
        let have = format!("I have about {steaks} {} worth of food now", if steaks == 1.0 { "steak's" } else { "steaks'" });
        match result {
            _ if ready >= points => self.say(format!("{have}.")),
            // Whatever it is, it's of use. Some of it may have been raw before.
            Err(why) if ready + raw > had.ready + had.raw || ready > had.ready => self.say(format!("{have}. I stopped there: {why}.")),
            Err(why) => return Err(why),
            Ok(()) => self.say(format!("{have}. I found no more.")),
        }
        Ok(())
    }

    /// The same for the chests at home, without a word to anyone.
    pub(super) async fn gather_for_home(self: &Rc<Self>, points: f64) -> Outcome {
        let had = self.need();
        let nearby = Trip { points, range: NEARBY, far: false, cook: true, asked: true };
        let mut result = self.stock_up(nearby).await;
        // A long search is only for when there's nothing at all, and then a little will do.
        if self.need().ready <= had.ready {
            result = self.stock_up(Trip { points: points.min(had.ready + LOW), far: true, ..nearby }).await;
        }
        if self.need().ready > had.ready { Ok(()) } else { result }
    }

    /// Gets food until there's enough, and cooks it if that's part of it. An error says why it stopped short.
    async fn stock_up(self: &Rc<Self>, trip: Trip) -> Outcome {
        let result = self.lay_in(trip).await;
        self.leave_pen().await;
        result
    }

    async fn lay_in(self: &Rc<Self>, mut trip: Trip) -> Outcome {
        // With a home or iron gear still to get, a few meals will do: a bot once stood fishing for five minutes.
        if !trip.asked && self.has_no_time_yet() {
            trip.points = trip.points.min(FOR_NOW);
        }
        let began = self.tick.get();
        let memory = &self.work.gather;
        // An order can last into the night, so then we look after ourselves as in any other job.
        let _errand = (!trip.asked).then(|| memory.spare());
        let _shopping = Shopping { bot: self, trouble: memory.trouble.take() };
        memory.shopping.set(Some(trip));
        if !trip.asked {
            self.log("Seeing to some food first");
        }
        // Food that's in the chests already isn't gathered.
        let mut has_looked = trip.asked;
        let mut has_fished = false;
        // Why there's no more to be had, once we've walked about for it.
        let mut searched = Ok(());
        // What a search has found is worth going to, however far off it still is.
        let mut range = trip.range;
        while self.tick.get() - began < if trip.asked { LONGEST_ASKED } else { LONGEST } {
            let Need { ready, raw, .. } = self.need();
            let short = trip.points - ready - raw;
            let to_cook: i32 = self.dishes().map(|d| d.1).sum();
            // A few pieces will do when there's nothing at all.
            let is_batch = to_cook >= if ready == 0.0 && self.hunger.get() <= SET_OUT { 3 } else { BATCH };
            // A herd is easier to clear in one go than to find again after cooking.
            let is_batch = is_batch && (ready == 0.0 && self.hunger.get() <= SET_OUT || to_cook >= LOAD || !self.is_herd_left());
            if short > 0.0 && !(trip.cook && is_batch) {
                if let Some(chest) = self.chest_with_food().filter(|_| trip.cook && !has_looked) {
                    has_looked = true;
                    if let Err(why) = self.take_meals(chest, short).await {
                        self.log(format!("Nothing from the chest: {why}"));
                    }
                    continue;
                }
                let result = match self.next_food(short, range) {
                    Some(food) => self.go_for(food).await,
                    // Our own animals before a walk into the wild.
                    None if trip.cook && to_cook == 0 && self.pen_to_visit().is_some() => {
                        self.visit_pen().await;
                        continue;
                    }
                    // No other meal around, and water right here. When it's an order, a walk gets more than a rod does.
                    None if trip.cook && !has_fished && (!trip.asked || searched.is_err()) && self.can_fish() => {
                        has_fished = true;
                        self.fish_for_food(trip.points, if trip.asked { self.tick.get() } else { began }).await
                    }
                    // (On an order what's raw waits for a full load, or every chicken on the way would get a furnace of its own.)
                    None if trip.far && searched.is_ok() && (trip.asked && to_cook < WORTH_COOKING || to_cook == 0 && ready < LOW) => {
                        let mut jobs = vec![Self::hunt_for(GAME.map(|g| g.0).to_vec(), short)];
                        jobs.extend(self.plants(short).into_iter().map(|w| w.0));
                        range = f64::INFINITY;
                        // On our own there's more to do than fill the bag: once we've eaten, the rest can wait.
                        let is_full = || self.hunger.get() > HUNGRY && self.health.get() > HURT || self.hunger.get() >= HEALS_FROM;
                        let is_fed = || !trip.asked && self.life.on_its_own.get() && is_full();
                        let Some(result) = unless(is_fed, self.search(&jobs)).await else {
                            self.mover.stop();
                            return Ok(());
                        };
                        if trip.asked && result.is_err() {
                            searched = result;
                            continue;
                        }
                        result
                    }
                    None if to_cook == 0 || !trip.cook => return searched,
                    None => self.cook().await,
                };
                let Err(why) = result else { continue };
                self.log(format!("No luck with food: {why}"));
                // There may be other food than what we've just given up on, and on an order also farther off.
                let is_over = !matches!(why, GiveUp::OutOf { .. }) || to_cook == 0 && !trip.asked && self.next_food(short, range).is_none();
                if is_over && (to_cook == 0 || !trip.cook || self.cook().await.is_err()) {
                    return Err(why);
                }
            } else if to_cook == 0 || !trip.cook {
                return Ok(());
            } else if let Err(why) = self.cook().await {
                self.log(format!("I can't cook: {why}"));
                return Err(why);
            }
        }
        GiveUp::because("it was taking too long")
    }

    /// Makes meals of everything raw that we have.
    async fn cook(self: &Rc<Self>) -> Outcome {
        self.leave_pen().await;
        let meals: Vec<(Token, i32)> = self.dishes().map(|(d, n)| (d.meal, self.count(d.meal) + n)).collect();
        self.obtain_all(meals).await
    }

    /// With nothing to do, keeps the larder stocked. Called every tick that there's no job.
    pub fn look_after_needs(self: &Rc<Self>) {
        if self.leave_snow() || self.turn_in() || self.roost() || self.tend_trees() || self.keep_house() || self.declutter() {
            return;
        }
        // There are no farms or cows in the Nether, and looking for some there is a good way to die.
        if self.world.borrow().dimension != 0 {
            return;
        }
        let next = &self.work.gather.next.larder;
        let t = self.tick.get();
        if self.life.settings.auto_food && self.look_after_pens() {
            return;
        }
        if !self.life.settings.auto_food || t < next.get() {
            return;
        }
        next.set(t + 200);
        let is_free = self.is_free();
        let before = self.need();
        let Some(mut trip) = before.with_nothing_to_do(is_free) else { return };
        let can_wait = !before.is_starving() && self.is_night();
        // With a bot at home that looks after the food, the rest eat what it brings in.
        trip.far &= !(self.has_cook() && self.has_meals_at_home());
        // On our own, tools and a home come before a long walk, as long as we aren't hungry.
        trip.far &= !(self.life.on_its_own.get() && before.hunger > HUNGRY);
        // Animals are hard to find in the dark, and archers aren't.
        trip.far &= !can_wait && t >= self.work.gather.next.wander.get();
        if can_wait && self.is_poorly_equipped() || !self.is_worth_it(trip) {
            return;
        }
        next.set(t + 6000); // not again for five minutes, if something stops us
        let from = self.feet();
        self.start_job("stocking up on food", true, move |bot| async move {
            let _ = bot.stock_up(trip).await; // (it's in the log)
            // Having found nothing, we don't walk off again soon. But what comes by meanwhile isn't let go.
            let has_more = bot.need().ready > before.ready;
            let next = &bot.work.gather.next;
            next.larder.set(bot.tick.get() + if has_more { 2400 } else { 600 });
            if !has_more {
                next.wander.set(bot.tick.get() + 12000);
            }
            // Back to where we were left.
            if is_free && apart(bot.feet(), from) > 16.0 {
                bot.travel(Goal::near(from, 4.0, 4), 4).await;
            }
            Ok(())
        });
    }
}

/// What a cook can make a meal of.
pub(super) fn raw_kinds() -> impl Iterator<Item = Token> {
    DISHES.iter().map(|d| d.raw)
}

/// What the food in a chest is worth, cooked or raw.
pub(super) fn meals_in(chest: &Chest) -> f64 {
    chest.items.iter().map(|(name, pile)| food_points(name) * f64::from(pile.count)).sum()
}

/// What a kind of thing in the bag is worth without any work.
pub(super) fn meal_points(name: &str) -> f64 {
    if is_raw(name) { 0.0 } else { food_points(name) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    fn need(hunger: f64, ready: f64, raw: f64) -> Need {
        Need { hunger, ready, raw, is_hurt: false }
    }

    #[test]
    fn sees_to_food_before_it_is_urgent() {
        let job = |n: Need| n.during_a_job(true, true);
        assert_eq!(job(need(20.0, 80.0, 0.0)), None, "there's plenty");
        assert_eq!(job(need(20.0, 0.0, 80.0)), None, "enough to cook, and no hunger yet");
        let passing = job(need(20.0, 10.0, 0.0)).unwrap();
        assert!(!passing.far && !passing.cook && passing.range == PASSING, "only what's right here");
        assert!(job(need(13.0, 0.0, 14.0)).unwrap().cook, "hungry, with raw meat in the bag");
        assert!(job(need(8.0, 0.0, 0.0)).unwrap().far, "while it can still run");
        assert!(!job(need(10.0, 0.0, 0.0)).unwrap().far);
        assert_eq!(need(20.0, 0.0, 0.0).during_a_job(false, true).unwrap().range, HANDY, "a short job on a full stomach");
        assert_eq!(job(need(20.0, 40.0, 20.0)).unwrap().range, HANDY, "not low, but there's room for more");
        assert_eq!(need(13.0, 0.0, 0.0).during_a_job(true, false), None, "told not to stock up");
        assert!(need(9.0, 0.0, 0.0).during_a_job(true, false).is_some(), "but not to starve either");
        let hurt = |hunger| Need { is_hurt: true, ..need(hunger, 0.0, 0.0) }.during_a_job(true, false);
        assert!(hurt(16.0).unwrap().far, "it won't heal on that");
        assert_eq!(hurt(19.0), None, "but it will on this");
    }

    #[test]
    fn idle_bots_keep_the_larder_full() {
        let free = |n: Need| n.with_nothing_to_do(true);
        assert_eq!(free(need(20.0, 64.0, 0.0)), None);
        assert_eq!(free(need(20.0, 10.0, 0.0)).unwrap().points, FULL);
        assert!(free(need(20.0, 10.0, 8.0)).unwrap().far && !free(need(20.0, 10.0, 16.0)).unwrap().far, "goes looking before it's all gone");
        assert_eq!(need(7.0, 0.0, 0.0).with_nothing_to_do(false), None, "stays with whoever it guards");
        assert!(!need(6.0, 0.0, 0.0).with_nothing_to_do(false).unwrap().far);
    }

    #[test]
    fn meat_that_was_ordered_is_not_counted_twice() {
        assert!(is_among(&["cooked_meat"], "cooked_meat") && is_among(&["cooked_meat"], "cooked_beef"));
        assert!(!is_among(&["cooked_meat"], "baked_potato") && !is_among(&[], "cooked_meat"));
    }

    #[test]
    fn a_herd_is_cleared_before_going_to_the_next() {
        let cow = |id, x: f64, away| Quarry { id, kind: "cow", pos: vec3(x, 0.0, 0.0), shear: false, away, penned: false };
        let animals = [cow(1, -8.0, 8.0), cow(2, 20.0, 20.0), cow(3, 22.0, 22.0), cow(4, 24.0, 24.0), cow(5, 26.0, 26.0)];
        let choose = |ours, points| choose_from_herds(&animals, ours, points).map(|c| c.0.id);
        assert_eq!(choose(None, 160.0), Some(2), "four together are worth the walk");
        assert_eq!(choose(None, 8.0), Some(1), "one is enough");
        assert_eq!(choose(Some(vec3(30.0, 0.0, 0.0)), 8.0), Some(2), "stays with the one it's busy with");
        assert_eq!(choose(Some(vec3(90.0, 0.0, 0.0)), 160.0), Some(2), "nothing left there");
        assert_eq!(choose_from_herds(&[], None, 160.0).map(|c| c.0.id), None);
    }

    #[test]
    fn a_pair_of_each_kind_is_left() {
        let animal = |id, kind, away, shear| Quarry { id, kind, pos: vec3(0.0, 0.0, 0.0), shear, away, penned: false };
        let mut list = vec![
            animal(1, "cow", 1.0, false),
            animal(2, "pig", 2.0, false),
            animal(3, "cow", 3.0, false),
            animal(4, "sheep", 4.0, true),
            animal(5, "cow", 5.0, false),
            animal(6, "zombie", 6.0, false),
        ];
        spare_pairs(&mut list);
        assert_eq!(list.iter().map(|q| q.id).collect::<Vec<_>>(), [1, 4, 6]);
    }
}
