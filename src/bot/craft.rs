//! Crafting, smelting and making whole sets of gear.

use std::rc::Rc;

use super::Bot;
use super::bag::{BAG_SIZE, BLAST_INGREDIENT, SMOKER_INGREDIENT, Slot, open_place, spaced};
use super::gather::Parts;
use super::hands::{REACH, is_axe};
use super::planner::{
    Act, Blocked, Test, Token, Way, filled, fits, furnaces_for, is_coal, is_for_blast, is_for_smoker, is_log, is_planks, smokers_for, token_of, tool_level,
};
use super::script::{Step, turn, until, wait};
use super::stores::away;
use super::travel::apart;
use super::work::{GiveUp, Outcome};
use crate::game::data::data;
use crate::game::kind::is_filler;
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::packets::{Item, Recipe, screen};
use crate::proto::send::{Change, Place, container};
use crate::proto::{Pos, pos};

/// How far off a smoker is still worth the walk, and how far off home is to use the one there.
const SMOKER_WALK: f64 = 24.0;
const SMOKER_AT_HOME: f64 = 48.0;
/// How far a furnace is, and one that's shared by those who build at a site: there it's by the chests, up to so far off.
const FURNACE_WALK: f64 = 12.0;
const SITE_WALK: f64 = 48.0;
const BY_THE_CHESTS: f64 = 64.0;
/// What a request calls the place where a player holds something with the mouse.
const CURSOR: u8 = 59;

/// What to cook or smelt in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Oven {
    Furnace,
    Smoker,
    /// Only those that stand there already, as one takes smooth stone and iron.
    Blast,
}

impl Oven {
    fn name(self) -> Token {
        match self {
            Oven::Furnace => "furnace",
            Oven::Smoker => "smoker",
            Oven::Blast => "blast_furnace",
        }
    }

    /// Ticks for one item.
    fn ticks(self) -> i64 {
        match self {
            Oven::Furnace => 200,
            Oven::Smoker | Oven::Blast => 100,
        }
    }

    fn screen(self) -> i32 {
        match self {
            Oven::Furnace => screen::FURNACE,
            Oven::Smoker => screen::SMOKER,
            Oven::Blast => screen::BLAST_FURNACE,
        }
    }

    fn ingredient(self) -> u8 {
        match self {
            Oven::Furnace => container::FURNACE_INGREDIENT,
            Oven::Smoker => SMOKER_INGREDIENT,
            Oven::Blast => BLAST_INGREDIENT,
        }
    }

    fn takes(self, name: &str) -> bool {
        match self {
            Oven::Furnace => true,
            Oven::Smoker => is_for_smoker(name),
            Oven::Blast => is_for_blast(name),
        }
    }
}

/// "a smoker and 2 furnaces".
fn worded(smokers: usize, blasts: usize, furnaces: usize) -> String {
    let some = |n: usize, name: &str| match n {
        0 => None,
        1 => Some(format!("a {name}")),
        _ => Some(format!("{n} {name}s")),
    };
    [some(smokers, "smoker"), some(blasts, "blast furnace"), some(furnaces, "furnace")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

pub fn stack_size(name: &str) -> u16 {
    data().item(name).map(|i| i.stack).or_else(|| data().block(name).map(|b| b.stack)).unwrap_or(64)
}

/// How many blocks that we'd also build with go into a recipe made so many times, given what we carry.
fn blocks_in(ingredients: &[(Token, i32)], times: i32, carried: &[&str]) -> u32 {
    let is_block = |token: Token| carried.iter().any(|n| is_filler(n) && fits(token, n));
    let each: i32 = ingredients.iter().filter(|i| is_block(i.0)).map(|i| i.1).sum();
    u32::try_from(each * times).unwrap_or(0)
}

/// What goes into one furnace, smoker or blast furnace.
struct Load {
    kind: &'static str,
    count: i32,
}

/// The same, once it's burning.
struct Running {
    at: Pos,
    oven: Oven,
    load: Load,
    ready: i64,
    /// We've put it down ourselves just now.
    is_ours: bool,
}

/// Shares out what there is of each kind among so many smokers, blast furnaces and furnaces, so that the last one is done as
/// early as can be. A smoker does two shares in the time a furnace does one, and takes only food. So does a blast furnace,
/// with ore.
fn share_out(kinds: &[Load], smokers: usize, blasts: usize, furnaces: usize) -> Vec<(Oven, Load)> {
    let mut given = vec![(0, 0); kinds.len()];
    let shares = |g: (i32, i32)| 2 * g.0 + g.1;
    let ovens = [(Oven::Smoker, smokers), (Oven::Blast, blasts), (Oven::Furnace, furnaces)];
    for oven in ovens.into_iter().flat_map(|(oven, n)| std::iter::repeat_n(oven, n)) {
        let will_do = |i: &usize| oven.takes(kinds[*i].kind) && kinds[*i].count > shares(given[*i]);
        let slowest = (0..kinds.len()).filter(will_do).max_by_key(|&i| match shares(given[i]) {
            0 => (true, kinds[i].count),
            n => (false, (kinds[i].count + n - 1) / n),
        });
        match (slowest, oven) {
            (Some(i), Oven::Furnace) => given[i].1 += 1,
            (Some(i), _) => given[i].0 += 1,
            (None, _) => {}
        }
    }
    let mut loads = Vec::new();
    for (load, &g) in kinds.iter().zip(&given) {
        let n = shares(g);
        let share = |i: i32| (load.count - i + n - 1) / n;
        let most = i32::from(stack_size(load.kind));
        let of = |count: i32| Load { kind: load.kind, count: count.min(most) };
        // Nothing goes in both.
        let quick = if Oven::Smoker.takes(load.kind) { Oven::Smoker } else { Oven::Blast };
        loads.extend((0..g.0).map(|i| (quick, of(share(2 * i) + share(2 * i + 1)))));
        loads.extend((2 * g.0..n).map(|i| (Oven::Furnace, of(share(i)))));
    }
    loads.sort_by_key(|(oven, l)| -i64::from(l.count) * oven.ticks());
    loads
}

struct Fuel {
    name: &'static str,
    /// How many items one of it smelts.
    each: f64,
    count: i32,
}

impl Bot {
    // ---- Crafting ----

    /// A step of a plan: `count` of something, the way the planner chose.
    pub async fn craft_step(self: &Rc<Self>, token: Token, count: i32, way: &Way) -> Outcome {
        self.now(format!("Making {}", spaced(token)));
        let mut times = (count + way.count - 1) / way.count;
        if way.recipe.is_some() {
            return self.craft(way, times).await;
        }
        // Planks of any kind: use up whichever logs we have the most of.
        let mut is_any = false;
        while times > 0 {
            let most = self.belongings().into_iter().filter(|b| is_log(b.0)).max_by_key(|b| b.1);
            let planks = most.and_then(|(log, have)| Some((self.planner()?.planks_from(log)?.clone(), have)));
            let Some((planks, have)) = planks else {
                // What we have by now is worth a new plan.
                return if is_any { Ok(()) } else { GiveUp::because("I have no logs for planks. Give me some, or say get wood") };
            };
            is_any = true;
            let n = times.min(have);
            self.craft(&planks, n).await?;
            times -= n;
        }
        Ok(())
    }

    /// Crafts something so many times, from ingredients that we hold.
    pub(super) async fn craft(self: &Rc<Self>, way: &Way, mut times: i32) -> Outcome {
        let Some(recipe) = &way.recipe else {
            return GiveUp::because(format!("I have no recipe for {}. Give me one if you need it", spaced(way.token)));
        };
        if self.bag.free_slots() == 0 {
            let needs: Vec<Token> = way.needs.iter().map(|n| n.0).collect();
            if !self.store_at_site(&needs).await {
                self.drop_junk(&needs).await?;
            }
        }
        if way.size <= 2 {
            self.open_bag().await;
        } else {
            // The way to the table mustn't use up what's to be made there.
            let ingredients: Vec<(Token, i32)> = filled(recipe).filter_map(|i| Some((token_of(&i.want)?, i.count))).collect();
            let carried: Vec<&str> = self.belongings().iter().map(|b| b.0).collect();
            let _kept = self.keep_blocks(blocks_in(&ingredients, times, &carried));
            let table = self.bring_up("crafting_table").await?;
            if let Err(why) = self.open(table, screen::WORKBENCH).await {
                // The next try takes another one.
                self.skip(table, 2400);
                return Err(why);
            }
        }
        let (mut has_failed, mut has_made) = (false, false);
        while times > 0 {
            let made = self.craft_batch(recipe, times).await;
            if made == 0 && !std::mem::replace(&mut has_failed, true) {
                wait(10).await; // something picked up that very moment makes the server refuse
                continue;
            }
            if made == 0 && has_made {
                break; // what's missing for the rest takes a new plan
            }
            if made == 0 {
                self.close_screen();
                return GiveUp::because(format!("crafting {} didn't work. Ask me again", spaced(way.token)));
            }
            has_made = true;
            times -= made;
        }
        self.close_screen();
        turn(Step::default()).await;
        Ok(())
    }

    /// Makes as much as goes in one stack, with the right screen open. Returns how many times it has crafted.
    async fn craft_batch(&self, recipe: &Recipe, times: i32) -> i32 {
        let out = &recipe.output[0];
        let each = i32::from(out.count);
        let made = Item { id: out.id, count: out.count, meta: out.meta, block: out.block as u32, ..Default::default() };
        let name = self.bag.name_of(&made);
        let most = i32::from(stack_size(name));
        let largest = times.min((most / each).max(1));
        let Some((batch, squares)) = (1..=largest).rev().find_map(|batch| Some((batch, self.fill_squares(recipe, batch)?))) else { return 0 };
        let total = each * batch;
        let to = {
            let items = self.bag.items();
            let same = |(slot, i): (usize, &Item)| i.id == out.id && i32::from(i.count) + total <= most && squares.taken[slot] == 0;
            items.iter().enumerate().position(same).or_else(|| items.iter().position(Item::is_empty))
        };
        // With things lying about us, a slot we've made free is full again in no time. So we swap it for something we can
        // do without, in one go.
        let wanted = kept_for(recipe, name);
        let Some((to, is_free)) = to.map(|slot| (slot, true)).or_else(|| Some((self.junk_slot(&wanted)?, false))) else { return 0 };
        let mut changes = vec![Change::Craft { recipe: recipe.network_id, times: batch as u8, squares: squares.items }];
        changes.extend(
            squares
                .taken
                .iter()
                .enumerate()
                .filter(|t| *t.1 > 0)
                .map(|(slot, &n)| Change::Consume { count: n as u8, from: open_place(&self.bag, slot) }),
        );
        let from = Place { kind: container::CREATED, slot: 50, stack_id: self.bag.next_id() };
        // With more than one thing made, the server wants to hear which one we take, the first included.
        if recipe.output.len() > 1 {
            changes.push(Change::Result { which: 0 });
        }
        let hand = |stack_id: i32| Place { kind: CURSOR, slot: 0, stack_id };
        changes.push(Change::Put { count: total as u8, from, to: if is_free { open_place(&self.bag, to) } else { hand(0) } });
        // What the recipe leaves over, such as the buckets the milk for a cake came in, each to an empty slot.
        let mut empty = (0..BAG_SIZE).filter(|&slot| slot != to && self.bag.items()[slot].is_empty());
        for (which, left) in recipe.output.iter().enumerate().skip(1) {
            let Some(to) = empty.next() else { return 0 };
            changes.push(Change::Result { which: which as u8 });
            let from = Place { kind: container::CREATED, slot: 50, stack_id: self.bag.next_id() };
            changes.push(Change::Put { count: (i32::from(left.count) * batch) as u8, from, to: open_place(&self.bag, to) });
        }
        let what = if total > 1 { format!("crafted {name} x{total}") } else { format!("crafted {name}") };
        let is_made = self.ask(changes, what, Some(made.clone())).await;
        if is_made && !is_free {
            let junk = open_place(&self.bag, to);
            let (count, name) = (self.bag.items()[to].count as u8, self.bag.name_in(Slot::Bag(to)));
            if self.ask(vec![Change::Swap { from: hand(from.stack_id), to: junk }], format!("put it in place of {name}"), None).await {
                // The answer says how many are there now, but not of what.
                let there = self.bag.items()[to].clone();
                self.bag.set(Slot::Bag(to), Item { stack_id: there.stack_id, count: there.count, ..made });
            }
            self.ask(vec![Change::Drop { count, from: hand(junk.stack_id) }], format!("dropped {name}"), None).await;
        }
        if is_made && (recipe.output.len() > 1 || !is_free) {
            self.refresh_bag(); // the answer doesn't say which slot holds what
        }
        if is_made { batch } else { 0 }
    }

    /// Where a recipe takes "any planks", the server wants to know which, for each square. Fills the squares from
    /// whatever we have the most of.
    fn fill_squares(&self, recipe: &Recipe, batch: i32) -> Option<Squares> {
        let names = self.bag.slot_names();
        let mut left: [i32; BAG_SIZE] = std::array::from_fn(|i| self.bag.items()[i].count.into());
        let mut squares = Squares { taken: [0; BAG_SIZE], items: Vec::new() };
        for ingredient in filled(recipe) {
            let token = token_of(&ingredient.want)?;
            let mut totals: Vec<(&'static str, i32)> = Vec::new();
            for (slot, &name) in names.iter().enumerate().filter(|(slot, name)| left[*slot] > 0 && !name.is_empty() && fits(token, name)) {
                match totals.iter_mut().find(|t| t.0 == name) {
                    Some(t) => t.1 += left[slot],
                    None => totals.push((name, left[slot])),
                }
            }
            let mut want = ingredient.count * batch;
            let kind = totals.into_iter().rev().max_by_key(|t| t.1).filter(|t| t.1 >= want)?.0;
            squares.items.push((format!("minecraft:{kind}"), ingredient.count as u16));
            for slot in (0..BAG_SIZE).filter(|&s| names[s] == kind) {
                let n = want.min(left[slot]);
                left[slot] -= n;
                want -= n;
                squares.taken[slot] += n;
            }
        }
        Some(squares)
    }

    /// Finds a block that we use, or puts down our own if there isn't one in reach. It's left standing until we move on.
    async fn bring_up(self: &Rc<Self>, name: Token) -> Outcome<Pos> {
        if let Some(p) = self.block_in_reach(name).filter(|&p| self.view(p).is_ok()) {
            return Ok(p);
        }
        if let Some((t, away)) = self.near_table()
            && (self.count(name) == 0 || away < 6.0 || self.is_by_the_chests(t))
        {
            // Not only beside it: that may be on the other side of a wall.
            if self.travel(self.in_view(t), 2).await {
                return Ok(t);
            }
            self.skip(t, 2400);
        }
        if self.count(name) == 0 {
            return GiveUp::because(format!("I have no {}. Give me one", spaced(name)));
        }
        let p = self.place(name).await?;
        self.work.table.set(Some(p));
        Ok(p)
    }

    // ---- Smelting ----

    /// Smelts things in as many furnaces as make the quickest job of it, of those we have. Food goes in a smoker first.
    pub async fn smelt(self: &Rc<Self>, inputs: &[(Token, i32)]) -> Outcome {
        let mut loads: Vec<Load> = Vec::new();
        for &(input, count) in inputs {
            let mut kinds: Vec<(&'static str, i32)> = self.belongings().into_iter().filter(|b| fits(input, b.0)).collect();
            kinds.sort_by_key(|k| -k.1);
            let mut left = count;
            for (kind, have) in kinds {
                let count = have.min(left);
                if count > 0 {
                    loads.push(Load { kind, count });
                    left -= count;
                }
            }
        }
        let names = inputs.iter().map(|i| spaced(i.0)).collect::<Vec<_>>().join(" and ");
        if loads.is_empty() {
            return GiveUp::because(format!("I have no {names} to smelt. Give me some"));
        }
        let (mut furnaces, mut smokers, mut blasts) = (self.near_furnaces(), self.near_smokers(), self.near_blasts());
        let total: i32 = loads.iter().map(|l| l.count).sum();
        let food: i32 = loads.iter().filter(|l| is_for_smoker(l.kind)).map(|l| l.count).sum();
        let to_smoke = smokers_for(food, self.count("smoker") + smokers.len() as i32);
        let ore: i32 = loads.iter().filter(|l| is_for_blast(l.kind)).map(|l| l.count).sum();
        let to_blast = smokers_for(ore, blasts.len() as i32);
        let have = self.count("furnace") + furnaces.len() as i32;
        if have + to_smoke + to_blast == 0 {
            return GiveUp::because("I have no furnace. Give me one, or 8 cobblestone");
        }
        let quick = if to_smoke > 0 { food } else { 0 } + if to_blast > 0 { ore } else { 0 };
        let is_quick = |l: &&Load| to_smoke > 0 && is_for_smoker(l.kind) || to_blast > 0 && is_for_blast(l.kind);
        let others = loads.len() - loads.iter().filter(is_quick).count();
        let to_burn = have.min(furnaces_for(quick, total - quick, to_smoke + to_blast).max(others as i32));
        let loads = share_out(&loads, to_smoke as usize, to_blast as usize, to_burn as usize);
        let used = |oven| loads.iter().filter(|l| l.0 == oven).count();
        let verb = if food == total { "Cooking" } else { "Smelting" };
        self.now(format!("{verb} {total} {names} in {}", worded(used(Oven::Smoker), used(Oven::Blast), used(Oven::Furnace))));
        let mut running: Vec<Running> = Vec::new();
        let mut trouble = Ok(());
        for (oven, mut load) in loads {
            let Some(fuel) = self.fuel_for(load.kind, load.count) else {
                if running.is_empty() {
                    return GiveUp::because("I have nothing to burn. Give me coal or wood");
                }
                break;
            };
            load.count = load.count.min((f64::from(fuel.count) * fuel.each) as i32);
            let standing = match oven {
                Oven::Furnace => &mut furnaces,
                Oven::Smoker => &mut smokers,
                Oven::Blast => &mut blasts,
            };
            let used = self.open_empty(oven, standing).await;
            let at = match used {
                Some(p) => p,
                // The others may still do, and what's left over is for the next round.
                None if self.count(oven.name()) == 0 && !running.is_empty() => continue,
                None if self.count(oven.name()) == 0 && oven != Oven::Furnace => {
                    trouble = GiveUp::because(format!("the {} is in use", spaced(oven.name())));
                    continue;
                }
                None => {
                    let p = self.place(oven.name()).await?;
                    self.life.own.borrow_mut().insert(p);
                    self.open(p, oven.screen()).await?;
                    p
                }
            };
            self.put_in_furnace(load.kind, load.count, oven.ingredient(), 0).await?;
            self.put_in_furnace(fuel.name, fuel.count, container::FURNACE_FUEL, 1).await?;
            self.close_screen();
            turn(Step::default()).await;
            let ready = self.tick.get() + i64::from(load.count) * oven.ticks() + 4;
            running.push(Running { at, oven, load, ready, is_ours: used.is_none() });
        }
        if !running.is_empty() {
            trouble = Ok(());
        }
        for Running { at: p, oven, load, ready, is_ours } in running {
            if !self.block_name(p).contains(oven.name()) {
                continue;
            }
            let patient = self.work.watch.patiently();
            until((i64::from(load.count) * oven.ticks()) as u32 + 100, || self.tick.get() >= ready).await;
            drop(patient);
            // Within reach isn't enough: the other furnaces, or what we built on the way, may hide this one.
            if self.distance_to(p) > REACH || self.view(p).is_err() {
                let goal = Goal::around(p, move |f| apart(f, p).hypot(f64::from(f.y + 1 - p.y)) <= 2.5);
                self.travel(goal, 2).await;
            }
            // One that can't be got at mustn't lose us what's in the others.
            let emptied = self.empty_furnace(p, oven, load.count).await;
            // By hand it takes a quarter of a minute and breaks for good. Left standing we may use it again.
            // One of ours that won't open gets broken all the same, as it then drops what it holds.
            if is_ours && (self.pick_level() > 0 || emptied.is_err()) && self.dig(p).await && emptied.is_err() {
                wait(6).await;
                self.collect(&|_| true, 5.0).await;
            }
            trouble = trouble.and(emptied);
        }
        wait(4).await;
        self.collect(&|n| matches!(n, "furnace" | "smoker"), 7.0).await;
        self.refresh_bag();
        trouble
    }

    /// Furnaces close enough to walk to, that aren't burning. Nearest first.
    pub fn near_furnaces(&self) -> Vec<Pos> {
        self.near_ovens("furnace", FURNACE_WALK)
    }

    /// The same for blast furnaces.
    pub fn near_blasts(&self) -> Vec<Pos> {
        self.near_ovens("blast_furnace", FURNACE_WALK)
    }

    fn near_ovens(&self, name: &str, walk: f64) -> Vec<Pos> {
        const MOST: usize = 24;
        let near = self.world.borrow().find(|k| k.name == name, self.position.get(), MOST);
        let will_do = |p: Pos, away: f64| (away <= walk || away <= SITE_WALK && self.is_by_the_chests(p)) && self.may_go(p);
        near.into_iter().filter(|&(p, away)| will_do(p, away)).map(|f| f.0).collect()
    }

    /// Whether something stands by the chests of a site, where all who build there may use it.
    pub(super) fn is_by_the_chests(&self, p: Pos) -> bool {
        self.yard_near().is_some_and(|yard| away(yard.pos(), p) <= BY_THE_CHESTS)
    }

    /// Smokers that aren't burning: close by, or at home when that isn't far. Nearest first.
    pub fn near_smokers(&self) -> Vec<Pos> {
        let near = self.world.borrow().find(|k| k.name == "smoker", self.position.get(), 12);
        let is_at_home = |p: Pos| self.home().is_some_and(|home| apart(p, home) <= 12.0);
        let is_close = |p: Pos, away: f64| away <= SMOKER_WALK || away <= SMOKER_AT_HOME && (is_at_home(p) || self.is_by_the_chests(p));
        near.into_iter().filter(|&(p, away)| is_close(p, away) && self.may_go(p)).map(|f| f.0).collect()
    }

    /// Opens the next of these that has nothing in it.
    async fn open_empty(self: &Rc<Self>, oven: Oven, standing: &mut Vec<Pos>) -> Option<Pos> {
        while !standing.is_empty() {
            let p = standing.remove(0);
            let is_there = self.distance_to(p) <= REACH || self.travel(Goal::beside(p), 1).await;
            if is_there && self.open(p, oven.screen()).await.is_ok() {
                until(10, || !self.bag.container().is_empty()).await;
                if self.bag.container().iter().all(Item::is_empty) {
                    return Some(p);
                }
                self.close_screen();
            }
            self.skip(p, 2400);
        }
        None
    }

    /// What to burn for so many items: enough of one kind.
    fn fuel_for(&self, load: &str, count: i32) -> Option<Fuel> {
        let have = self.belongings();
        let is_for_charcoal = is_log(load);
        let kinds: [(Test, f64); 4] = [(is_coal, 8.0), (is_planks, 1.5), (is_log, 1.5), (|n| n == "stick", 0.5)];
        for (test, each) in kinds {
            // Coal burnt to make charcoal gets us nowhere, and the logs are what goes in.
            let will_do = |name: &str| test(name) && !(is_for_charcoal && (is_coal(name) || is_log(name)));
            let Some(&(name, n)) = have.iter().filter(|b| will_do(b.0)).max_by_key(|b| b.1) else { continue };
            let enough = (f64::from(count) / each).ceil() as i32;
            // A little coal is better kept than used up on part of a load.
            if f64::from(n) * each >= 1.0 && (n >= enough || each < 8.0) {
                return Some(Fuel { name, each, count: n.min(enough) });
            }
        }
        None
    }

    async fn put_in_furnace(&self, name: &'static str, mut count: i32, kind: u8, slot: u8) -> Outcome {
        while count > 0 {
            let Some(from) = self.bag.has(name) else { return Ok(()) };
            let item = self.bag.item(Slot::Bag(from));
            let n = count.min(item.count.into());
            let stack_id = self.bag.container().get(usize::from(slot)).and_then(|i| i.stack_id).unwrap_or(0);
            let change = Change::Put { count: n as u8, from: open_place(&self.bag, from), to: Place { kind, slot, stack_id } };
            if !self.ask(vec![change], format!("{n} {name} into the furnace"), Some(item)).await {
                return GiveUp::because("the furnace would not take it. Ask me again");
            }
            count -= n;
        }
        Ok(())
    }

    /// Takes what a furnace has made.
    async fn empty_furnace(self: &Rc<Self>, p: Pos, oven: Oven, count: i32) -> Outcome {
        let mut got = 0;
        let made = || self.bag.container().get(2).cloned().unwrap_or_default();
        for round in 0..6 {
            if got >= count {
                break;
            }
            self.open(p, oven.screen()).await?;
            until(if round > 0 { 40 } else { 60 }, || i32::from(made().count) >= count - got).await;
            let item = made();
            if !item.is_empty() {
                let Some(to) = self.room_for(&item, item.count) else {
                    self.drop_junk(&[]).await?;
                    continue;
                };
                let from = Place { kind: container::FURNACE_OUTPUT, slot: 2, stack_id: item.stack_id.unwrap_or(0) };
                let change = Change::Put { count: item.count as u8, from, to: open_place(&self.bag, to) };
                if self.ask(vec![change], format!("took {} {}", item.count, self.bag.name_of(&item)), None).await {
                    got += i32::from(item.count);
                }
            }
            self.close_screen();
            turn(Step::default()).await;
        }
        Ok(())
    }

    /// A slot that takes so many more of an item: a pile of the same, or an empty one.
    pub fn room_for(&self, item: &Item, count: u16) -> Option<usize> {
        let most = stack_size(self.bag.name_of(item));
        let is_same = |i: &Item| i.id == item.id && i.meta == item.meta && i.count + count <= most;
        let items = self.bag.items();
        items.iter().position(is_same).or_else(|| items.iter().position(Item::is_empty))
    }

    // ---- Gear ----

    /// Tools, sword and armour of a material, skipping what we already have.
    pub async fn gear(self: &Rc<Self>, tier: &str) -> Outcome {
        // What's in the chests at home needn't be made or mined.
        let mut todo = self.gear_missing("iron", tier);
        if tier == "diamond" {
            todo.extend(self.gear_missing("diamond", tier));
        }
        self.fetch_parts(&todo, Parts::Gear).await;
        self.dress().await;
        // A sword and stone tools first: the rest is no use if a zombie gets us.
        let basics = self.gear_basics(tier);
        if !basics.is_empty() {
            self.obtain_all(basics.into_iter().map(|t| (t, 1)).collect()).await?;
        }
        self.gear_of("iron", tier).await?;
        if tier == "diamond" {
            self.gear_of("diamond", tier).await?;
        }
        self.make_bow().await;
        self.ready_weapon();
        until(60, || !self.bag.is_waiting()).await;
        self.ready_shield();
        until(60, || !self.bag.is_waiting()).await;
        Ok(())
    }

    /// A bow and arrows, if we've come by string and feathers on the way. Going out to look for spiders takes too long.
    async fn make_bow(self: &Rc<Self>) {
        if self.count("bow") == 0 && self.count("string") >= 3 {
            self.try_for("bow", 1).await;
        }
        let arrows = 4 * self.count("feather").min(8);
        if self.count("bow") > 0 && self.count("arrow") < 16 && arrows > 0 {
            self.try_for("arrow", self.count("arrow") + arrows).await;
        }
    }

    /// The pieces of a material that we have yet to make.
    pub(super) fn gear_missing(&self, material: &str, tier: &str) -> Vec<(Token, i32)> {
        // No iron pickaxe needed if the diamonds for a better one are in hand.
        let is_passed_over = |kind: &str| material == "iron" && kind == "pickaxe" && tier == "diamond" && self.count("diamond") >= 3;
        // An iron axe or shovel on the way to diamond ones would only cost iron.
        let is_stopgap = |kind: &str| material == "iron" && tier == "diamond" && matches!(kind, "axe" | "shovel");
        let kinds = ["pickaxe", "sword", "chestplate", "leggings", "helmet", "boots", "axe", "shovel"];
        let missing = kinds.into_iter().filter(|k| !self.has_at_least(material, k) && !is_passed_over(k) && !is_stopgap(k));
        let mut todo: Vec<(Token, i32)> = missing.map(|k| (super::bag::lasting(&format!("{material}_{k}")), 1)).collect();
        if !self.bag.has_shield() && self.count("shield") == 0 {
            todo.push(("shield", 1));
        }
        todo
    }

    /// What to make before the gear, to go and get its materials with.
    fn gear_basics(&self, tier: &str) -> Vec<Token> {
        let mut todo = self.gear_missing("iron", tier);
        if tier == "diamond" {
            todo.extend(self.gear_missing("diamond", tier));
        }
        // When no plan can be made, there's something we have to go and find.
        let plan = self.plan_for(&todo, &Blocked::default()).ok();
        let at_once = |token: Token| {
            let made = self.plan_for(&[(token, self.count(token) + 1)], &Blocked::default());
            made.is_ok_and(|p| p.iter().all(|s| matches!(s.act, Act::Craft(_))))
        };
        basics(&Outfit {
            pick: self.pick_level(),
            has_sword: self.bag.find(|n| tool_level(n, "sword") >= 2).is_some(),
            has_axe: self.bag.find(is_axe).is_some(),
            goes_out: plan.as_ref().is_none_or(|p| p.iter().any(|s| matches!(s.act, Act::Gather { .. } | Act::Hunt { .. }))),
            fells_wood: plan.as_ref().is_none_or(|p| p.iter().any(|s| matches!(s.act, Act::Gather { .. }) && (s.token == "log" || is_log(s.token)))),
            sword_at_once: at_once("iron_sword"),
            pickaxe_at_once: at_once("iron_pickaxe"),
        })
    }

    async fn gear_of(self: &Rc<Self>, material: &str, tier: &str) -> Outcome {
        let todo = self.gear_missing(material, tier);
        if todo.is_empty() {
            return Ok(());
        }
        // Everything in one go, so it's one trip for the ore.
        self.work.gather.dressing.set(true);
        self.obtain_all(todo).await?;
        self.dress().await;
        Ok(())
    }

    /// Puts on the best armour we have.
    pub async fn dress(&self) {
        for _ in 0..4 {
            if !self.wear_best() {
                break;
            }
            until(60, || !self.bag.is_waiting()).await;
        }
    }
}

/// What we have for a trip, and what the gear job asks of us.
#[derive(Clone, Copy)]
struct Outfit {
    pick: u8,
    has_sword: bool,
    has_axe: bool,
    /// Something of it is still to be mined, felled or hunted.
    goes_out: bool,
    fells_wood: bool,
    /// The job's own sword or pickaxe can be crafted from what's in the bag right now.
    sword_at_once: bool,
    pickaxe_at_once: bool,
}

/// Tools and a weapon to set out with. With everything in the bag there's nowhere to go, so nothing is needed: going for
/// stone for a stone sword would only hold up the iron one. And a tool that the job makes itself is made instead.
fn basics(o: &Outfit) -> Vec<Token> {
    let mut all = Vec::new();
    if !o.goes_out {
        return all;
    }
    if o.pick < 2 {
        all.push(if o.pickaxe_at_once { "iron_pickaxe" } else { "stone_pickaxe" });
    }
    if !o.has_sword {
        all.push(if o.sword_at_once { "iron_sword" } else { "stone_sword" });
    }
    if o.fells_wood && !o.has_axe {
        all.push("stone_axe");
    }
    all
}

/// What goes into a recipe, and how many of it comes from each slot.
struct Squares {
    taken: [i32; BAG_SIZE],
    items: Vec<(String, u16)>,
}

impl Goal {
    /// Somewhere to open or use a block from, but not on it.
    pub fn beside(p: Pos) -> Goal {
        Goal::around(p, move |f| apart(f, p).hypot(f64::from(f.y - p.y) + EYE - 0.5) <= 3.2 && f != pos(p.x, f.y, p.z))
    }
}

/// What stays in a full bag while we make something: what goes into it, and what we've made of it already. Or a second stone
/// shovel would take the place of the first, which counts for nothing next to one of diamond.
fn kept_for(recipe: &Recipe, made: Token) -> Vec<Token> {
    filled(recipe).filter_map(|i| token_of(&i.want)).chain([made]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::packets::{Ingredient, Want};

    #[test]
    fn what_we_have_just_made_stays_in_a_full_bag() {
        let square = |name: &str| Ingredient { want: Want::Item(name.into()), meta: 0, count: 1 };
        let recipe = Recipe {
            id: "stone_shovel".into(),
            shape: Some((1, 3)),
            input: vec![square("minecraft:cobblestone"), square("minecraft:stick"), square("minecraft:stick")],
            output: Vec::new(),
            block: "crafting_table".into(),
            priority: 0,
            network_id: 0,
        };
        let kept = kept_for(&recipe, "stone_shovel");
        assert!(kept.contains(&"stone_shovel"), "or the next one takes its place");
        assert!(kept.contains(&"stick") && kept.contains(&"cobblestone"));
    }

    #[test]
    fn nothing_is_made_that_the_gear_has_no_use_for() {
        let empty =
            Outfit { pick: 0, has_sword: false, has_axe: false, goes_out: true, fells_wood: true, sword_at_once: false, pickaxe_at_once: false };
        assert_eq!(basics(&empty), ["stone_pickaxe", "stone_sword", "stone_axe"]);
        assert!(basics(&Outfit { goes_out: false, ..empty }).is_empty(), "the ingots and the sticks are in the bag");
        let stocked = Outfit { pick: 2, fells_wood: false, sword_at_once: true, ..empty };
        assert_eq!(basics(&stocked), ["iron_sword"], "the job's own sword rather than one of stone");
        assert!(basics(&Outfit { pickaxe_at_once: true, has_sword: true, ..stocked }).is_empty());
        assert_eq!(basics(&Outfit { pick: 1, pickaxe_at_once: true, has_sword: true, ..stocked }), ["iron_pickaxe"]);
    }

    #[test]
    fn the_rock_for_a_tool_is_not_built_with_on_the_way() {
        let carried = ["cobblestone", "dirt", "stick", "oak_planks"];
        assert_eq!(blocks_in(&[("rock", 3), ("stick", 2)], 1, &carried), 3);
        assert_eq!(blocks_in(&[("cobblestone", 8)], 7, &carried), 56);
        assert_eq!(blocks_in(&[("planks", 6), ("iron_ingot", 1)], 1, &carried), 0, "planks aren't built with");
    }

    fn shares(kinds: &[(&'static str, i32)], smokers: usize, blasts: usize, furnaces: usize) -> Vec<(Oven, &'static str, i32)> {
        let kinds: Vec<Load> = kinds.iter().map(|&(kind, count)| Load { kind, count }).collect();
        share_out(&kinds, smokers, blasts, furnaces).iter().map(|(oven, l)| (*oven, l.kind, l.count)).collect()
    }

    #[test]
    fn furnaces_share_the_work_evenly() {
        const F: Oven = Oven::Furnace;
        assert_eq!(shares(&[("raw_iron", 29)], 0, 0, 6).iter().map(|l| l.2).collect::<Vec<_>>(), [5, 5, 5, 5, 5, 4]);
        assert_eq!(shares(&[("beef", 6), ("chicken", 2)], 0, 0, 3), [(F, "beef", 3), (F, "beef", 3), (F, "chicken", 2)]);
        assert_eq!(shares(&[("raw_iron", 2)], 0, 0, 4), [(F, "raw_iron", 1), (F, "raw_iron", 1)]);
    }

    #[test]
    fn a_smoker_takes_twice_the_food_and_no_ore() {
        use Oven::{Furnace, Smoker};
        assert_eq!(shares(&[("beef", 32)], 1, 0, 2), [(Smoker, "beef", 16), (Furnace, "beef", 8), (Furnace, "beef", 8)]);
        assert_eq!(shares(&[("raw_iron", 14), ("beef", 8)], 1, 0, 2), [(Furnace, "raw_iron", 7), (Furnace, "raw_iron", 7), (Smoker, "beef", 8)]);
        assert_eq!(shares(&[("raw_iron", 14)], 1, 0, 0), []);
        assert_eq!(shares(&[("chicken", 2), ("beef", 6)], 1, 0, 0), [(Smoker, "beef", 6)], "one kind at a time");
        assert_eq!(shares(&[("beef", 100)], 1, 0, 0), [(Smoker, "beef", 64)], "no more than fits");
    }

    #[test]
    fn a_blast_furnace_takes_twice_the_ore_and_nothing_else() {
        use Oven::{Blast, Furnace, Smoker};
        assert_eq!(shares(&[("raw_iron", 32)], 0, 1, 2), [(Blast, "raw_iron", 16), (Furnace, "raw_iron", 8), (Furnace, "raw_iron", 8)]);
        assert_eq!(shares(&[("raw_iron", 14), ("beef", 8)], 1, 1, 0), [(Blast, "raw_iron", 14), (Smoker, "beef", 8)]);
        assert_eq!(shares(&[("sand", 14)], 1, 1, 0), []);
    }

    #[test]
    fn it_says_what_it_cooks_in() {
        assert_eq!((worded(1, 0, 0), worded(1, 0, 2), worded(0, 0, 1)), ("a smoker".into(), "a smoker and 2 furnaces".into(), "a furnace".into()));
        assert_eq!(worded(0, 2, 1), "2 blast furnaces and a furnace");
    }
}
