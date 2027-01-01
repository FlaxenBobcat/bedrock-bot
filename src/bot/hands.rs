//! What the bot does with its hands: digging, holding, placing and opening things.

use std::cell::Cell;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::Bot;
use super::bag::{EFFICIENCY, Slot, enchantment, is_put_by, open_place, spaced, wear};
use super::craft::stack_size;
use super::planner::{Token, fits, is_log, is_planks, tool_level};
use super::script::{Step, turn, until, wait};
use super::senses::effect;
use super::walk::{distance, middle};
use super::work::{GiveUp, Outcome};
use crate::game::data::{Block, data};
use crate::game::kind::{Kind, is_filler};
use crate::game::physics::EYE;
use crate::game::view::View;
use crate::path::router::{DigTicks, Goal, Options, can_dig};
use crate::proto::send::{self, BlockAction, Change, UseOn, action};
use crate::proto::{Pos, Vec3, pos, vec3};

/// How far we can reach, from the eyes to the middle of a block.
pub const REACH: f64 = 4.5;
/// The slot of the hotbar for blocks to place.
pub const PLACE_SLOT: usize = 5;
/// The ticks things lie about before they're gone: five minutes.
pub const GONE_AFTER: i64 = 6000;

/// A smaller pile isn't worth the time it takes to throw it out.
const WORTH_SHEDDING: u16 = 8;
/// Ticks between two looks for a pile to throw out before we dig.
const SHED_PAUSE: i64 = 100;
/// With mobs this near we don't stop for it.
const SHED_ROOM: f64 = 8.0;

/// Whether all that a block leaves still goes into the bag. An empty name is a free slot.
fn has_room_for(slots: &[(&str, u16)], drops: &[String]) -> bool {
    let takes = |drop: &String| slots.iter().any(|&(name, count)| name.is_empty() || name == drop && count < stack_size(name));
    drops.iter().all(takes)
}

/// The other tools have their own.
fn tool_slot(name: &str) -> usize {
    if name.ends_with("_pickaxe") {
        2
    } else if name.ends_with("_axe") {
        3
    } else {
        4
    }
}

/// Blocks that a click opens or uses.
pub(super) fn opens(name: &str) -> bool {
    name_is!(
        name,
        r"crafting_table|furnace|smoker|chest|barrel|door|gate|anvil|_table$|hopper|dispenser|dropper|bed$|lever|button|brewing_stand|stonecutter|loom|shulker"
    )
}

fn is_wood(name: &str) -> bool {
    is_planks(name) || is_log(name)
}

fn is_plain_filler(name: &str) -> bool {
    is_filler(name) && !matches!(name, "cobblestone" | "cobbled_deepslate" | "blackstone")
}

/// Blocks held back from building, until this is dropped.
pub struct Kept<'a>(&'a Cell<u32>);

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        self.0.set(0);
    }
}

pub fn is_axe(name: &str) -> bool {
    name.ends_with("_axe")
}

fn is_digging_tool(name: &str) -> bool {
    name.ends_with("_pickaxe") || name.ends_with("_axe") || name.ends_with("_shovel") || name.ends_with("_sword")
}

/// A sword is for cobwebs: elsewhere it would only wear out.
fn suits(tool: Tool, block: &Block) -> bool {
    block.name == "web" || !tool.name.ends_with("_sword")
}

/// What we dig with. The default is a bare hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tool {
    name: &'static str,
    /// The level of its Efficiency enchantment.
    efficiency: i32,
}

/// Ticks to break a block with a tool. The pace is 1 unless a potion or beacon changes it. None: it can't be done.
fn dig_ticks(block: &Block, tool: Tool, pace: f64) -> Option<f64> {
    let hardness = block.hardness.filter(|&h| h >= 0.0)?;
    let harvests = block.tools.as_ref().is_none_or(|tools| tools.iter().any(|t| t == tool.name));
    let speed = match data().speed(block, tool.name) {
        speed if speed > 1.0 && tool.efficiency > 0 => speed + f64::from(tool.efficiency.pow(2) + 1),
        speed => speed,
    };
    Some((hardness * if harvests { 30.0 } else { 100.0 } / (speed * pace)).ceil().max(1.0))
}

/// Which side of a block a point is on: 0 bottom, 1 top, 2 -z, 3 +z, 4 -x, 5 +x.
pub fn side_facing(block: Pos, from: Vec3) -> u8 {
    let c = middle(block);
    let (x, y, z) = (from.x - c.x, from.y - c.y, from.z - c.z);
    if x.abs() >= y.abs() && x.abs() >= z.abs() {
        if x > 0.0 { 5 } else { 4 }
    } else if y.abs() >= z.abs() {
        u8::from(y > 0.0)
    } else if z > 0.0 {
        3
    } else {
        2
    }
}

/// The cell that a side of a block looks out on.
pub fn beyond(p: Pos, side: u8) -> Pos {
    match side {
        0 => pos(p.x, p.y - 1, p.z),
        1 => pos(p.x, p.y + 1, p.z),
        2 => pos(p.x, p.y, p.z - 1),
        3 => pos(p.x, p.y, p.z + 1),
        4 => pos(p.x - 1, p.y, p.z),
        _ => pos(p.x + 1, p.y, p.z),
    }
}

/// What nobody misses.
pub(super) fn is_junk(name: &str) -> bool {
    name_is!(
        name,
        r"^(dirt|gravel|diorite|andesite|granite|tuff|sandstone|red_sandstone|calcite|netherrack|leaf_litter|\w+_sapling|\w+_terracotta|hardened_clay|rotten_flesh|flint|poisonous_potato|snowball|clay_ball|\w+_leaves|azalea)$"
    )
}

impl Bot {
    pub fn kind(&self, p: Pos) -> Option<&'static Kind> {
        self.world.borrow().at(p)
    }

    /// Empty where the map isn't known.
    pub fn block_name(&self, p: Pos) -> &'static str {
        self.kind(p).map_or("", |k| k.name)
    }

    pub fn is_solid(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| k.bulk)
    }

    /// Whether a click on this block opens or uses it. Nothing can be put on it then, unless we sneak.
    pub fn opens_at(&self, p: Pos) -> bool {
        opens(self.block_name(p))
    }

    pub fn is_water(&self, p: Pos) -> bool {
        self.kind(p).is_some_and(|k| k.water)
    }

    pub fn distance_to(&self, p: Pos) -> f64 {
        super::walk::distance(self.position.get(), middle(p))
    }

    /// How many we have of an item, or of anything in a group.
    pub fn count(&self, token: &str) -> i32 {
        self.bag.count(|n| fits(token, n)) as i32
    }

    pub fn slot_of(&self, token: &str) -> Option<usize> {
        self.bag.find(|n| fits(token, n))
    }

    // ---- Digging ----

    /// The tools and all else in the bag that we may use up: not what's put by for a repair.
    fn in_use(&self) -> Vec<(&'static str, crate::proto::packets::Item)> {
        let items = self.bag.items();
        items.iter().map(|i| (self.bag.name_of(i), i)).filter(|(name, i)| !is_put_by(name, i)).map(|(name, i)| (name, i.clone())).collect()
    }

    /// The level of our best pickaxe. 0: we have none.
    pub fn pick_level(&self) -> u8 {
        self.in_use().into_iter().map(|t| tool_level(t.0, "pickaxe")).max().unwrap_or(0)
    }

    /// Uses left in our tools of a kind, of at least this level.
    pub fn uses_left(&self, kind: &str, level: u8) -> i32 {
        let is_one = |name: &str| tool_level(name, kind) >= level.max(1);
        let worn = self.in_use().into_iter().filter(|t| is_one(t.0)).map(|(name, item)| wear(name, &item));
        worn.map(|(uses, damage)| uses - damage).sum()
    }

    /// The slot of the quickest tool for a block, and the ticks it takes. No slot: a bare hand is as good.
    pub fn best_tool(&self, block: &Block) -> Option<(Option<usize>, f64)> {
        let pace = self.digging_pace();
        let mut best = (None, dig_ticks(block, Tool::default(), pace)?);
        for (slot, tool) in self.digging_tools().into_iter().filter(|t| suits(t.1, block)) {
            if let Some(ticks) = dig_ticks(block, tool, pace)
                && ticks < best.1
            {
                best = (Some(slot), ticks);
            }
        }
        Some(best)
    }

    /// How long digging a block would take with a tool that we may not have.
    pub fn ticks_with(&self, block: &Block, name: Token) -> f64 {
        dig_ticks(block, Tool { name, efficiency: 0 }, self.digging_pace()).unwrap_or(f64::INFINITY)
    }

    /// How long digging each kind of block takes, with the tools we have now.
    pub fn dig_table(&self) -> DigTicks {
        let tools: FxHashSet<Tool> = self.digging_tools().into_iter().map(|t| t.1).chain([Tool::default()]).collect();
        let pace = self.digging_pace();
        Rc::new(move |k| tools.iter().filter(|&&t| suits(t, k.block)).filter_map(|&t| dig_ticks(k.block, t, pace)).fold(f64::INFINITY, f64::min))
    }

    /// Our tools for digging, and their slots.
    fn digging_tools(&self) -> Vec<(usize, Tool)> {
        let as_tool = |(slot, item)| {
            let name = self.bag.name_of(item);
            (is_digging_tool(name) && !is_put_by(name, item)).then(|| (slot, Tool { name, efficiency: enchantment(item, EFFICIENCY) }))
        };
        self.bag.items().iter().enumerate().filter_map(as_tool).collect()
    }

    /// How much quicker or slower than usual we dig: a beacon or potion, or an elder guardian's curse.
    fn digging_pace(&self) -> f64 {
        (1.0 + 0.2 * f64::from(self.own_effect(effect::HASTE))) * 0.3f64.powi(self.own_effect(effect::MINING_FATIGUE))
    }

    /// Whether we'd dig here on a job.
    pub fn may_dig(&self, p: Pos) -> bool {
        let options = Options { keep: self.kept(), opens: self.work.opens.borrow().clone(), stairs: self.shared_stairs(), ..Default::default() };
        can_dig(&self.world.borrow(), &self.life.own.borrow(), &options, &self.dig_table(), p)
    }

    /// The same for whoever is under water already: then it doesn't matter if more of it comes in.
    pub(super) fn may_dig_in_water(&self, p: Pos) -> bool {
        let options = Options { keep: self.kept(), opens: self.work.opens.borrow().clone(), stairs: self.shared_stairs(), flood: true, ..Default::default() };
        can_dig(&self.world.borrow(), &self.life.own.borrow(), &options, &self.dig_table(), p)
    }

    /// Where we see a block from here, or what's in front of it.
    pub fn view(&self, p: Pos) -> Result<View, Vec<Pos>> {
        self.world.borrow().view(self.position.get(), p)
    }

    /// Steps to where a block is within reach and in view, unless it is already.
    pub async fn get_in_view(self: &Rc<Self>, p: Pos) -> bool {
        if self.distance_to(p) <= REACH && self.view(p).is_ok() {
            return true;
        }
        self.pop_over(self.in_view(p), 1).await && self.view(p).is_ok()
    }

    /// The same, but without digging or building anything on the way.
    pub async fn stroll_into_view(self: &Rc<Self>, p: Pos) -> bool {
        self.distance_to(p) <= REACH && self.view(p).is_ok() || self.stroll(self.in_view(p)).await && self.view(p).is_ok()
    }

    /// Anywhere that a block is within reach and in view from.
    pub(super) fn in_view(self: &Rc<Self>, p: Pos) -> Goal {
        let bot = self.clone();
        let sees = move |f: Pos| {
            let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
            distance(eyes, middle(p)) <= REACH - 0.4 && bot.world.borrow().view(eyes, p).is_ok()
        };
        Goal::around(p, sees)
    }

    /// Breaks a block. Nobody can hit one through another, so what's in front of it goes first, if we may dig that.
    /// Returns whether it's gone.
    pub async fn dig(&self, p: Pos) -> bool {
        const MOST_BEFORE: u32 = 4;
        self.shed_for(p).await;
        for _ in 0..MOST_BEFORE {
            if self.kind(p).is_some_and(|k| k.name == "air") {
                return true;
            }
            let Err(before) = self.view(p) else { return self.dig_one(p).await };
            let Some(&first) = before.iter().find(|&&b| self.may_dig(b)) else { return false };
            if !self.dig_one(first).await {
                return false;
            }
        }
        self.view(p).is_ok() && self.dig_one(p).await
    }

    /// Breaks one block that's in view, whatever it is.
    pub(super) async fn dig_one(&self, p: Pos) -> bool {
        let Some(kind) = self.kind(p).filter(|k| k.name != "air") else { return true };
        let is_gone = || self.kind(p).is_none_or(|k| k.name != kind.name);
        for attempt in 0..4 {
            if is_gone() {
                return true;
            }
            if self.distance_to(p) > REACH + 1.2 {
                return false;
            }
            let Some((tool, mut ticks)) = self.best_tool(kind.block) else { return false };
            if let Some(slot) = tool
                && !self.hold(slot, tool_slot(self.bag.name_in(Slot::Bag(slot)))).await
            {
                continue; // (it may have been used up, or taken from us)
            }
            let me = self.position.get();
            let eyes = pos(me.x.floor() as i32, me.y.floor() as i32, me.z.floor() as i32);
            let is_under = self.is_water(self.head());
            // In water we hold on to the bottom, if it's close: afloat it takes five times as long.
            let depth = if is_under { 3 } else { 2 };
            let dive = self.in_water() && (2..=depth).any(|d| self.is_solid(pos(eyes.x, eyes.y - d, eyes.z)));
            // On a ladder or a vine we stay where we are. In scaffolding sneaking would take us down.
            let hangs = !self.on_ground() && self.kind(self.feet()).is_some_and(|k| k.climb && !k.frame);
            for _ in 0..if hangs {
                0
            } else if dive {
                30
            } else {
                15
            } {
                if self.on_ground() {
                    break;
                }
                turn(Step { dive, ..Default::default() }).await;
            }
            let me = self.position.get();
            if is_under {
                ticks *= 5.0;
            }
            if !self.on_ground() {
                ticks *= 5.0;
            }
            // The server counts a little differently now and then, and a slow one takes a good deal longer.
            ticks += f64::from(attempt) * (ticks / 2.0).max(4.0);
            let View { side, at } = self.view(p).unwrap_or(View { side: side_facing(p, me), at: middle(p) });
            let look = self.face(at);
            let still = Step { dive, sneak: hangs, gently: true, ..Step::look(look) };
            let acts =
                |all: &[i32]| Step { actions: all.iter().map(|&action| BlockAction { action, at: p, face: side.into() }).collect(), ..still.clone() };
            let act = |action| acts(&[action]);
            let server_times = self.server_times_digging.get();
            // Someone may have replaced our target while we changed tools or got our footing.
            if is_gone() {
                return true;
            }
            self.work.digging.set(Some((p, side.into())));
            let is_wall = self.work.breaks.borrow().is_some() && self.is_to_stay(p);
            turn(act(action::START_BREAK)).await;
            for _ in 1..ticks as u32 {
                if is_gone() {
                    break;
                }
                turn(if server_times { act(action::CONTINUE_BREAK) } else { still.clone() }).await;
            }
            self.work.digging.set(None);
            if is_gone() {
                turn(act(action::ABORT_BREAK)).await;
            } else if server_times {
                // And lets go of it: or else the server goes on digging in the same place, and breaks what we put there next.
                turn(acts(&[action::PREDICT_BREAK, action::ABORT_BREAK])).await;
                if !is_gone() {
                    self.world.borrow_mut().dig(p, self.tick.get());
                }
            } else {
                // Predict before the turn, or we could wipe out gravel that has just fallen in.
                let block = self.world.borrow().network_id(p);
                self.use_held(UseOn::Break { at: p, face: side, block });
                self.world.borrow_mut().dig(p, self.tick.get());
                turn(act(action::STOP_BREAK)).await;
            }
            self.work.watch.changed(p, kind.name, self.tick.get());
            self.building_world().note_dug(p, &self.life.settings.username);
            if is_wall {
                self.building_world().note_broken(p);
            }
            self.work.gather.note_progress();
            for _ in 0..attempt * 8 {
                turn(still.clone()).await;
            }
        }
        is_gone()
    }

    /// Lets go of a block that we were digging when something came between: the server would go on with it.
    pub(super) async fn let_go(&self) {
        if let Some((at, face)) = self.work.digging.take() {
            turn(Step { actions: vec![BlockAction { action: action::ABORT_BREAK, at, face }], ..Step::default() }).await;
        }
    }

    // ---- Holding ----

    /// Puts an item in the hand, moving it into a slot of the hotbar first if need be. Our record can be out of date,
    /// so it checks, and asks the server again if it was.
    pub async fn hold(&self, slot: usize, hotbar: usize) -> bool {
        let name = self.bag.name_in(Slot::Bag(slot));
        let mut at = Some(slot);
        for _ in 0..4 {
            if let Some(slot) = at {
                if slot < 9 {
                    if self.bag.held.get() != slot {
                        self.hold_slot(slot);
                        turn(Step::default()).await;
                    }
                    return true;
                }
                // With the inventory open, as a player would: moves are often refused otherwise.
                self.open_bag().await;
                let (item, there) = (self.bag.item(Slot::Bag(slot)), self.bag.item(Slot::Bag(hotbar)));
                let (from, to) = (open_place(&self.bag, slot), open_place(&self.bag, hotbar));
                let change = if there.is_empty() { Change::Put { count: item.count as u8, from, to } } else { Change::Swap { from, to } };
                if self.ask(vec![change], format!("{name} to the hotbar"), Some(item.clone())).await {
                    // The answer gives counts and ids. We know which item went where.
                    let id = |s| self.bag.item(Slot::Bag(s)).stack_id;
                    let (new, old) = (id(hotbar), id(slot));
                    self.bag.put_in_slot(hotbar, crate::proto::packets::Item { stack_id: new, ..item });
                    self.bag.put_in_slot(slot, if there.is_empty() { there } else { crate::proto::packets::Item { stack_id: old, ..there } });
                }
                self.close_screen();
            }
            if self.bag.name_in(Slot::Bag(hotbar)) == name {
                at = Some(hotbar);
                continue;
            }
            self.refresh_bag();
            wait(22).await;
            at = self.bag.has(name);
        }
        false
    }

    /// How many blocks we have to build with.
    pub fn filler_count(&self) -> u32 {
        self.bag.count(is_filler)
    }

    /// Blocks to build with on the way somewhere, leaving what's about to be crafted from.
    pub fn spare_filler(&self) -> u32 {
        self.filler_count().saturating_sub(self.work.keep.get())
    }

    /// Holds so many blocks back from building, until the result is dropped.
    pub fn keep_blocks(&self, count: u32) -> Kept<'_> {
        self.work.keep.set(count);
        Kept(&self.work.keep)
    }

    pub async fn hold_ladder(&self) -> bool {
        self.hold_block(|n| n == "ladder").await
    }

    pub async fn hold_scaffolding(&self) -> bool {
        self.hold_block(|n| n == "scaffolding").await
    }

    pub async fn hold_filler(&self) -> bool {
        // Rock is what gets crafted from, so with some held back anything else goes first.
        if self.work.keep.get() > 0 && self.bag.find(is_plain_filler).is_some() {
            return self.hold_block(is_plain_filler).await;
        }
        self.hold_block(is_filler).await
    }

    /// The same when it's a matter of life and death: wood will do as well, if there's nothing cheaper.
    pub fn wall_count(&self) -> u32 {
        self.bag.count(|n| is_filler(n) || is_wood(n))
    }

    pub async fn hold_wall(&self) -> bool {
        self.hold_block(if self.filler_count() > 0 { is_filler } else { is_wood }).await
    }

    async fn hold_block(&self, will_do: fn(&str) -> bool) -> bool {
        // Dirt first: the rest may be wanted for something.
        let dirt = self.bag.has("dirt").filter(|_| will_do("dirt") && self.bag.held_name() != "dirt");
        if dirt.is_none() && will_do(self.bag.held_name()) {
            return true;
        }
        match dirt.or_else(|| self.bag.find(will_do)) {
            Some(slot) => self.hold(slot, PLACE_SLOT).await,
            None => false,
        }
    }

    // ---- Clicking ----

    pub fn use_held(&self, on: UseOn) {
        self.send(send::use_item(on, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
    }

    fn click_at(&self, at: Pos, face: u8, click: Vec3) {
        let block = self.world.borrow().network_id(at);
        self.use_held(UseOn::Block { at, face, click, block });
    }

    /// Clicks on a side of a block with what's in the hand.
    pub fn click(&self, at: Pos, face: u8) {
        self.click_at(at, face, vec3(0.5, if face == 1 { 1.0 } else { 0.5 }, 0.5));
    }

    /// Clicks on a side of a block to put another one there.
    pub fn click_beside(&self, at: Pos, side: u8) {
        let along = |low, high| {
            if side == low {
                0.0
            } else if side == high {
                1.0
            } else {
                0.5
            }
        };
        self.click_at(at, side, vec3(along(4, 5), if side == 1 { 1.0 } else { 0.5 }, along(2, 3)));
    }

    /// Clicks on a door, from the side we're on.
    pub fn click_open(&self, door: Pos) {
        let (me, c) = (self.position.get(), middle(door));
        let (dx, dz) = (me.x - c.x, me.z - c.z);
        let side = if dx.abs() > dz.abs() {
            if dx > 0.0 { 5 } else { 4 }
        } else if dz > 0.0 {
            3
        } else {
            2
        };
        self.click_at(door, side, vec3(0.5, 0.5, 0.5));
    }

    /// Looks at a block and opens it.
    pub async fn open(self: &Rc<Self>, p: Pos, screen: i32) -> Outcome {
        for _ in 0..3 {
            self.close_screen();
            if !self.get_in_view(p).await {
                break;
            }
            let Ok(view) = self.view(p) else { continue };
            turn(Step::look(self.face(view.at))).await;
            self.click(p, view.side);
            if until(20, || self.bag.screen.get().is_some_and(|s| s.kind == screen)).await {
                return Ok(());
            }
        }
        GiveUp::because(format!("the {} wouldn't open. Clear the space above it", spaced(self.block_name(p))))
    }

    // ---- Placing ----

    /// Puts a block down next to us. Returns where. In a tunnel there's no room, so it then cuts a niche in the wall.
    pub async fn place(self: &Rc<Self>, name: Token) -> Outcome<Pos> {
        const SIDES: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];
        if self.slot_of(name).is_none() {
            return GiveUp::because(format!("I have no {} to place. Give me one", spaced(name)));
        }
        self.leave_chests().await;
        for round in 0..3 {
            for cut in [false, true] {
                for (dx, dz) in &SIDES[..if cut { 4 } else { 8 }] {
                    for dy in [0, 1, -1] {
                        let f = self.feet();
                        let p = pos(f.x + dx, f.y + dy, f.z + dz);
                        if self.is_among_chests(p) {
                            continue;
                        }
                        if let Some(at) = self.place_at(p, name, cut, round == 2).await? {
                            return Ok(at);
                        }
                    }
                }
            }
            self.close_screen();
            self.refresh_bag();
            wait(20).await;
            // Somewhere else may do: a few steps off, digging if need be.
            if round < 2 {
                self.step_aside().await;
            }
        }
        GiveUp::because(format!("I couldn't find a spot for the {}. Take me to open ground", spaced(name)))
    }

    /// `cut`: dig away what's there first, rather than using an empty spot. `wet`: one under water will do.
    pub(super) async fn place_at(&self, p: Pos, name: Token, cut: bool, wet: bool) -> Outcome<Option<Pos>> {
        let below = pos(p.x, p.y - 1, p.z);
        let Some(here) = self.kind(p).filter(|k| (wet || !k.water) && !k.danger) else { return Ok(None) };
        // Clicking on some blocks would open them, not build on them.
        if !self.is_solid(below) || self.opens_at(below) || here.bulk != cut || self.view(p).is_err() {
            return Ok(None);
        }
        if cut {
            if opens(here.name) || !self.may_dig(p) || !self.dig(p).await {
                return Ok(None);
            }
            wait(2).await;
        }
        let held = match self.slot_of(name) {
            Some(slot) => self.hold(slot, PLACE_SLOT).await,
            None => false,
        };
        if !held {
            return GiveUp::because(format!("I couldn't get the {} into my hand. Ask me again", spaced(name)));
        }
        turn(Step::look(self.face(vec3(f64::from(p.x) + 0.5, p.y.into(), f64::from(p.z) + 0.5)))).await;
        self.work.watch.changed(p, self.block_name(p), self.tick.get());
        self.click(below, 1);
        if until(12, || self.block_name(p) == name).await {
            self.refresh_bag(); // the stack we placed from has changed
            return Ok(Some(p));
        }
        Ok(None)
    }

    /// Puts a block at a place by clicking on a solid neighbour.
    pub async fn place_against(&self, p: Pos, name: Token) -> bool {
        let Some(slot) = self.slot_of(name) else { return false };
        if self.view(p).is_err() || !self.hold(slot, PLACE_SLOT).await {
            return false;
        }
        for side in [4, 5, 2, 3, 1, 0] {
            // The neighbour that has us on this side of it.
            let n = beyond(p, side ^ 1);
            if !self.is_solid(n) || self.opens_at(n) {
                continue;
            }
            let (a, b) = (middle(n), middle(p));
            turn(Step::look(self.face(vec3(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y), f64::midpoint(a.z, b.z))))).await;
            self.work.watch.changed(p, self.block_name(p), self.tick.get());
            self.click(n, side);
            if until(10, || self.is_solid(p)).await {
                self.refresh_bag();
                return true;
            }
        }
        false
    }

    /// A block of a kind within reach.
    pub fn block_in_reach(&self, name: &str) -> Option<Pos> {
        let near = self.world.borrow().find(|k| k.name == name, self.position.get(), 4);
        near.into_iter().map(|f| f.0).find(|&p| self.distance_to(p) <= REACH)
    }

    // ---- Throwing away ----

    /// Drops some of what's in a slot.
    pub async fn drop_from(&self, slot: usize, count: u16, what: String) -> bool {
        self.open_bag().await;
        let from = open_place(&self.bag, slot);
        self.ask(vec![Change::Drop { count: count as u8, from }], what, None).await
    }

    /// Makes room by throwing away the biggest pile of something common. Never what we're after, nor anything that took
    /// work to get.
    pub async fn drop_junk(&self, wanted: &[Token]) -> Outcome {
        let Some(slot) = self.junk_slot(wanted) else {
            return if self.bag.free_slots() > 0 { Ok(()) } else { Err(GiveUp::Full) };
        };
        let count = self.bag.items()[slot].count;
        self.throw_away(slot, count, self.bag.name_in(Slot::Bag(slot))).await;
        Ok(())
    }

    /// The slot with what we can best do without.
    pub(super) fn junk_slot(&self, wanted: &[Token]) -> Option<usize> {
        let names = self.bag.slot_names();
        let is_wanted = |n: &str| wanted.iter().any(|w| fits(w, n));
        // What we build with stays, but not more of it than that takes.
        let is_needed = |slot: usize| {
            let left = self.count(names[slot]) - i32::from(self.bag.items()[slot].count);
            self.work.needed.borrow().iter().any(|&(item, n)| item == names[slot] && left < n)
        };
        let biggest = |is_junk: fn(&str) -> bool| {
            let mut counts: FxHashMap<usize, u16> = FxHashMap::default();
            let items = self.bag.items();
            for (slot, name) in names.iter().enumerate() {
                if !name.is_empty() && is_junk(name) && !is_wanted(name) && !is_needed(slot) {
                    counts.insert(slot, items[slot].count);
                }
            }
            counts.into_iter().max_by_key(|&(slot, count)| (count, std::cmp::Reverse(slot))).map(|c| c.0)
        };
        let lesser = |n: &str| name_is!(n, r"^(sand|red_sand|cobbled_deepslate|wheat_seeds|beetroot_seeds|spider_eye|dandelion|poppy)$");
        // Gear that we have better of.
        let worse = || self.worse_gear().into_iter().find(|&s| !is_wanted(names[s]) && !is_needed(s) && !self.owed.holds(names[s]));
        // Stone is useful, but one stack is plenty.
        let second_stone = || {
            if is_wanted("cobblestone") { None } else { (0..names.len()).filter(|&i| matches!(names[i], "cobblestone" | "cobbled_deepslate")).skip(1).find(|&i| !is_needed(i)) }
        };
        biggest(is_junk).or_else(worse).or_else(|| biggest(lesser)).or_else(second_stone)
    }

    /// Out on the way with a full bag, each block we dig would stay lying by itself, and hundreds of those slow the
    /// server down. One pile thrown out makes room for the next 64. At a building, what we dig goes into the chests.
    async fn shed_for(&self, p: Pos) {
        let tick = self.tick.get();
        if !self.is_working() || !self.life.settings.survival || tick < self.work.shed_next.get() || !self.on_ground() || self.in_water() {
            return;
        }
        let Some(kind) = self.kind(p).filter(|k| k.natural) else { return };
        let is_full = {
            let items = self.bag.items();
            let slots: Vec<(&str, u16)> = items.iter().map(|i| (self.bag.name_of(i), i.count)).collect();
            !has_room_for(&slots, &kind.block.drops)
        };
        if !is_full || self.is_in_building(p) || !self.crowd(SHED_ROOM).is_empty() {
            return;
        }
        self.work.shed_next.set(tick + SHED_PAUSE);
        let after = self.work.after.borrow().clone();
        let Some(slot) = self.junk_slot(&after) else { return };
        let (name, count) = (self.bag.name_in(Slot::Bag(slot)), self.bag.item(Slot::Bag(slot)).count);
        // Worn-out or outclassed gear goes too, as it takes up a whole slot.
        if count >= WORTH_SHEDDING || stack_size(name) == 1 {
            self.throw_away(slot, count, name).await;
        }
    }

    /// Throws something out of the bag where there's the most room, and leaves it lying: with a full bag we'd otherwise
    /// pick it straight up again.
    pub(super) async fn throw_away(&self, slot: usize, count: u16, name: &str) {
        self.throw_all(&[(slot, count)]).await;
        wait(8).await;
        self.leave_lying(&[name]);
    }

    /// Throws these out of these slots to where there's most room, without waiting for them to land.
    pub(super) async fn throw_all(&self, things: &[(usize, u16)]) {
        let f = self.feet();
        let ways = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
        let (dx, dz) = {
            let world = self.world.borrow();
            let is_free = |x: i32, z: i32| world.passable(x, f.y, z) && world.passable(x, f.y + 1, z);
            let room = |&(dx, dz): &(i32, i32)| (1..=5).take_while(|i| is_free(f.x + dx * i, f.z + dz * i)).count();
            ways.into_iter().max_by_key(room).expect("there are eight")
        };
        let eyes = self.position.get();
        let away = self.face(vec3(eyes.x + f64::from(dx) * 4.0, eyes.y, eyes.z + f64::from(dz) * 4.0));
        for _ in 0..3 {
            turn(Step::look(away)).await;
        }
        for &(slot, count) in things {
            self.drop_from(slot, count, format!("dropped {}", self.bag.name_in(Slot::Bag(slot)))).await;
        }
        self.close_screen();
    }

    /// We don't pick these up again where they lie about us now.
    pub(super) fn leave_lying(&self, names: &[&str]) {
        let t = self.tick.get();
        let entities = self.entities.borrow();
        let mine = entities.iter().filter(|(_, e)| e.item.as_ref().is_some_and(|i| names.contains(&self.bag.name_of(i))));
        let close = mine.filter(|(_, e)| distance(e.pos, self.position.get()) < 8.0).map(|(&id, _)| (id, t + GONE_AFTER));
        self.work.lost.borrow_mut().extend(close);
    }

    /// Keeps a couple of slots free: into the chests by the site where we build, or else by throwing away rubbish we have
    /// no use for.
    pub async fn make_room(self: &Rc<Self>, wanted: &[Token]) -> Outcome {
        *self.work.after.borrow_mut() = wanted.to_vec();
        if self.bag.free_slots() < 2 {
            self.store_at_site(wanted).await;
        }
        for _ in 0..4 {
            if self.bag.free_slots() >= 2 {
                break;
            }
            self.drop_junk(wanted).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_bag_still_takes_what_tops_up_a_pile() {
        let drops = |name: &str| data().block(name).unwrap().drops.clone();
        let full = [("cobblestone", 64), ("dirt", 40), ("diamond_pickaxe", 1)];
        assert!(!has_room_for(&full, &drops("stone")), "the only pile of it is full");
        assert!(has_room_for(&full, &drops("dirt")), "there's room on the pile");
        assert!(!has_room_for(&full, &drops("andesite")), "there's none of it yet");
        assert!(has_room_for(&[("cobblestone", 64), ("", 0)], &drops("andesite")), "a free slot");
        assert!(has_room_for(&full, &[]), "it leaves nothing");
    }

    #[test]
    fn enchantments_and_haste_speed_up_digging() {
        let stone = data().block("stone").unwrap();
        let ticks = |name, efficiency, pace| dig_ticks(stone, Tool { name, efficiency }, pace);
        assert_eq!(ticks("diamond_pickaxe", 0, 1.0), Some(6.0));
        assert_eq!(ticks("diamond_pickaxe", 5, 1.0), Some(2.0));
        assert_eq!(ticks("diamond_pickaxe", 0, 1.4), Some(5.0));
        assert_eq!(ticks("diamond_shovel", 5, 1.0), Some(150.0), "no better than a hand");
    }
}
