//! A bot in the game: what it knows, and what it does in each tick.
//!
//! Everything about one bot happens on one thread. Methods take `&self` and what changes is in cells, so that jobs, which
//! are scripts that pause halfway, can hold on to the bot. Nothing keeps a cell borrowed across such a pause.

mod aid;
pub mod area;
mod alongside;
mod backoff;
pub mod bag;
mod beds;
mod blasts;
mod boss;
pub mod brew;
mod buckets;
pub mod build;
pub mod buildings;
mod carts;
pub mod chests;
mod chores;
mod claims;
pub mod converse;
mod cook;
pub mod course;
pub mod craft;
mod declutter;
mod dragon;
pub mod duel;
mod enchant;
pub mod entities;
mod escape;
mod fight;
pub mod fish;
mod food;
mod fresh;
pub mod gather;
mod gaze;
pub mod goals;
mod greet;
pub mod handover;
pub mod hands;
mod harvest;
pub mod helping;
pub mod household;
mod housekeeping;
pub mod life;
mod light;
pub mod lighting;
mod mace;
mod mine;
mod mobs;
pub mod mover;
pub mod moves;
pub mod needs;
mod nether;
pub mod orders;
mod outnumbered;
mod pantry;
mod pearls;
mod pens;
pub mod places;
pub mod planner;
mod potions;
mod raid;
mod repair;
pub mod report;
mod retreat;
pub mod returning;
mod ride;
pub mod run;
pub mod script;
mod seek;
pub mod senses;
pub mod sentry;
mod sharing;
mod stock;
pub mod stores;
pub mod survey;
pub mod survive;
pub mod tactics;
pub mod talk;
mod tame;
pub mod trade;
pub mod travel;
mod trees;
mod upgrade;
pub mod walk;
mod walls;
mod warn;
mod watch;
pub mod work;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use bag::{Bag, Screen};
use course::Course;
use entities::{Entities, Player};
use handover::Pickups;
use helping::Offers;
use life::{Life, Unfinished};
use mover::Mover;
use moves::Moves;
use planner::Planner;
use returning::Owed;
use script::{Look, Step};
use senses::Senses;
use survey::Survey;
use survive::Survival;
use walk::feet_of;
use work::Work;

use crate::game::physics::{Body, EYE, Effort, Push};
use crate::game::world::World;
use crate::proto::packets::{Event, StartGame, entity_event, text_kind};
use crate::proto::send::{self, Input, action, button};
use crate::proto::{Outbox, Pos, Vec3, Writer, pos, vec3};

/// Said by a bot that's handing something over, so that the others make room.
pub const STAND_BACK: &str = "Stand back, I am";

/// The buttons for going up and down in scaffolding.
const ASCEND_BLOCK: u32 = 21;
const DESCEND_BLOCK: u32 = 22;
/// Ticks without a word from the server before we ask for one, and before we take it that it has dropped us.
const ODDLY_QUIET: i64 = 200;
const DROPPED: i64 = 1200;
/// How many ticks of our own movement to remember, to do them over when the server corrects one of them.
const REMEMBERED: usize = 60;
/// Ticks before each step of respawning is tried again.
const RESPAWN_PATIENCE: i64 = 60;
/// Ticks to let the map load before going on with what was interrupted.
const SETTLE_IN: i64 = 60;

/// Coming back to life goes like this: we say we're ready, the server says where, and we ask for it.
#[derive(Clone, Copy, PartialEq)]
enum Respawn {
    SayReady,
    Ask,
}

/// What we did in a tick, so that it can be done over.
struct Moved {
    tick: i64,
    push: Option<Push>,
    how: Effort,
}

pub struct Bot {
    pub life: Rc<Life>,
    /// Packets that go out at the end of the tick.
    pub out: RefCell<Outbox>,
    /// The id the server knows us by.
    pub me: Cell<u64>,
    /// The id that stays the same. Mobs name whom they are after by it.
    unique: Cell<i64>,
    /// We're in the game: the server is done sending us in.
    pub is_here: Cell<bool>,
    pub tick: Cell<i64>,
    /// Where our eyes are.
    pub position: Cell<Vec3>,
    pub body: RefCell<Body>,
    pub look: Cell<Look>,
    gaze: gaze::Gaze,
    pub world: RefCell<World>,
    pub bag: Bag,
    planner: RefCell<Option<Arc<Planner>>>,
    pub work: Work,
    pub course: Course,
    pub mover: Rc<Mover>,
    pub moves: Moves,
    pub senses: Senses,
    pub survival: Survival,
    survey: Survey,
    sleep: beds::Sleep,
    line: fish::Line,
    rides: ride::Rides,
    pub entities: RefCell<Entities>,
    pub players: RefCell<Vec<Player>>,
    /// Everyone online: unique ids and names.
    pub roster: RefCell<Vec<(i64, String)>>,
    pub health: Cell<f64>,
    pub hunger: Cell<f64>,
    /// Extra hearts from golden apples.
    pub absorption: Cell<f64>,
    pub is_dead: Cell<bool>,
    respawn: Cell<Option<(Respawn, i64)>>,
    /// Fights with crits and footwork.
    pub is_skilled: Cell<bool>,
    pub server_times_digging: Cell<bool>,
    /// Don't pick things up before this tick: we've just given some away.
    pub leave_items: Cell<i64>,
    pickups: Pickups,
    pub owed: Owed,
    offers: Offers,
    warnings: warn::Warnings,
    moved: RefCell<VecDeque<Moved>>,
    corrections: Cell<u32>,
    /// Where the server last put us, when, and how often in a row that was the same place.
    held_up: Cell<(Vec3, i64, u32)>,
    /// We've said goodbye, to join again.
    is_rejoining: Cell<bool>,
    /// The tick we last heard from the server in.
    heard: Cell<i64>,
    was_sprinting: Cell<bool>,
    was_sneaking: Cell<bool>,
    resume_at: Cell<Option<i64>>,
    /// The order we're just being given, by number.
    ordering: Cell<Option<u64>>,
}

impl Bot {
    pub fn new(life: Rc<Life>) -> Rc<Bot> {
        Rc::new(Bot {
            life,
            out: RefCell::default(),
            me: Cell::default(),
            unique: Cell::default(),
            is_here: Cell::default(),
            tick: Cell::default(),
            position: Cell::default(),
            body: RefCell::default(),
            look: Cell::default(),
            gaze: gaze::Gaze::default(),
            world: RefCell::default(),
            bag: Bag::new(),
            planner: RefCell::default(),
            work: Work::default(),
            course: Course::default(),
            mover: Rc::default(),
            moves: Moves::default(),
            senses: Senses::default(),
            survival: Survival::default(),
            survey: Survey::default(),
            sleep: beds::Sleep::default(),
            line: fish::Line::default(),
            rides: ride::Rides::default(),
            entities: RefCell::default(),
            players: RefCell::default(),
            roster: RefCell::default(),
            health: Cell::new(20.0),
            hunger: Cell::new(20.0),
            absorption: Cell::default(),
            is_dead: Cell::default(),
            respawn: Cell::default(),
            is_skilled: Cell::new(true),
            server_times_digging: Cell::new(true),
            leave_items: Cell::default(),
            pickups: Pickups::default(),
            owed: Owed::default(),
            offers: Offers::default(),
            warnings: warn::Warnings::default(),
            moved: RefCell::default(),
            corrections: Cell::default(),
            held_up: Cell::default(),
            is_rejoining: Cell::default(),
            heard: Cell::default(),
            was_sprinting: Cell::default(),
            was_sneaking: Cell::default(),
            resume_at: Cell::default(),
            ordering: Cell::default(),
        })
    }

    // ---- Saying things ----

    pub fn send(&self, packet: Writer) {
        self.out.borrow_mut().push(packet);
    }

    pub fn log(&self, text: impl Into<String>) {
        self.life.log(text);
    }

    /// Answers whoever gave the last order: in the game's chat, or on the page it came from.
    pub fn say(&self, message: impl Into<String>) {
        let message = message.into();
        if self.life.quiet.get() {
            self.log(message.clone());
        } else {
            self.announce(message.clone());
        }
        self.life.last_reply.replace(message);
    }

    /// In the game's chat, wherever the order came from.
    pub fn announce(&self, message: impl Into<String>) {
        let message = message.into();
        self.log(format!("[says] {message}"));
        self.send(send::chat(&self.life.player(), &message));
    }

    // ---- How we stand ----

    pub fn on_ground(&self) -> bool {
        self.body.borrow().on_ground
    }

    pub fn velocity(&self) -> Vec3 {
        self.body.borrow().vel
    }

    /// Coming down.
    pub fn is_falling(&self) -> bool {
        self.velocity().y < 0.0
    }

    /// Whether our legs or chest are in water. Then we hold jump to stay up, as a player would.
    pub fn in_water(&self) -> bool {
        if self.is_riding() {
            return false;
        }
        let p = self.position.get();
        let at = |up: f64| self.is_water(pos(p.x.floor() as i32, (p.y - EYE + up).floor() as i32, p.z.floor() as i32));
        at(0.1) || at(1.0)
    }

    /// Not too hungry to run.
    pub fn is_fresh(&self) -> bool {
        self.hunger.get() > 6.0
    }

    /// The block our feet are in. In the air that's the ground below us, if it's close.
    pub fn feet(&self) -> Pos {
        let f = feet_of(self.position.get());
        if self.on_ground() || self.in_water() {
            return f;
        }
        (0..=2).map(|down| pos(f.x, f.y - down, f.z)).find(|p| self.is_solid(pos(p.x, p.y - 1, p.z))).unwrap_or(f)
    }

    /// Partway through a jump over a gap: past the edge, not landed. Turning away now would drop us in it.
    pub fn is_mid_jump(&self) -> bool {
        self.mover.is_jumping(self.tick.get()) || self.moves.is_jumping(self.tick.get())
    }

    /// Thinks about a route for a moment, if there is one to think about.
    pub fn ponder(&self) -> bool {
        self.moves.ponder(self) || self.mover.ponder(self)
    }

    pub fn planner(&self) -> Option<Arc<Planner>> {
        self.planner.borrow().clone()
    }

    // ---- What the server tells us ----

    pub fn on(self: &Rc<Self>, event: Event) {
        self.heard.set(self.tick.get());
        self.track(&event);
        // Before `feel`, which forgets whoever has died.
        self.watch_boss(&event);
        self.feel(&event);
        self.watch_line(&event);
        self.watch_rides(&event);
        self.watch_raid(&event);
        self.watch_players(&event);
        self.watch_digging(&event);
        match event {
            Event::StartGame(start) => self.on_start(&start),
            Event::EntityEvent { id, event: entity_event::DEATH, .. } => self.on_death_of(id),
            Event::EntityEvent { id, event: entity_event::RESPAWN, .. } => self.owed.came_back(id, self.tick.get()),
            Event::ItemRegistry(items) => self.bag.learn_names(&items),
            Event::Crafting { recipes, repair } => {
                self.work.repairs.recipe.set(repair);
                self.planner.replace(Some(Planner::shared(&recipes, self.bag.names())));
            }
            Event::Time(time) => self.work.time.set(Some((time, self.tick.get()))),
            Event::Clocks(clocks) => self.on_clocks(&clocks),
            Event::LevelChunk { x, z, dimension, count, highest, payload, .. } if dimension == self.world.borrow().dimension => {
                let read = self.world.borrow_mut().on_chunk(x, z, count, highest, payload, self.tick.get(), &mut self.out.borrow_mut());
                if let Err(e) = read {
                    self.log(format!("Chunk {x}, {z}: {e}"));
                }
                self.note_chunk(x, z);
            }
            Event::Subchunks { dimension, entries, .. } if dimension == self.world.borrow().dimension => {
                let read = self.world.borrow_mut().on_sections(&entries);
                match read {
                    Ok(mistakes) => {
                        if let Some(m) = mistakes.first() {
                            let more = mistakes.len() - 1;
                            self.log(format!("My map was wrong: {} at {},{},{}, not {} (and {more} more)", m.is, m.at.x, m.at.y, m.at.z, m.was));
                        }
                    }
                    Err(e) => self.log(format!("Chunk sections: {e}")),
                }
                entries.iter().for_each(|e| self.note_chunk(e.at.x, e.at.z));
            }
            Event::UpdateBlock { at, block, layer: 0 } => {
                self.world.borrow_mut().on_block(at, block);
                self.note_chunk(at.x >> 4, at.z >> 4);
            }
            Event::UpdateBlocks(changes) => {
                let mut world = self.world.borrow_mut();
                changes.iter().for_each(|&(at, block)| {
                    world.on_block(at, block);
                    self.note_chunk(at.x >> 4, at.z >> 4);
                });
            }
            Event::InventoryContent { window, items } => self.bag.on_content(window, items),
            Event::InventorySlot { window, slot, item } => self.bag.on_slot(window, slot as usize, item),
            Event::InventoryChanged => self.refresh_bag(),
            Event::Hotbar { slot, select: true } => self.on_held(slot as usize),
            Event::ContainerOpen { window, kind, .. } => self.on_screen(Screen { window, kind }),
            Event::Trades { window, level, who, title, offers } => self.on_trades(window, level, who, &title, &offers),
            Event::ContainerClose { .. } => self.bag.screen.set(None),
            Event::ContainerData { property, value } => self.bag.on_dial(property, value),
            Event::Offers(offers) => self.bag.on_offers(offers),
            Event::Responses(all) => all.iter().for_each(|r| self.on_response(r)),
            Event::MovePlayer { id, position, .. } if id == self.me.get() => self.put_at(position),
            Event::Corrected { vehicle: false, position, delta, on_ground, tick } => self.on_correction(position, delta, on_ground, tick as i64),
            // Knocked back, by a hit or an explosion.
            Event::SetEntityMotion { id, velocity } if id == self.me.get() => self.body.borrow_mut().vel = velocity,
            Event::Respawn { position, state, id } => self.on_respawn(position, state, id),
            Event::Health(health) => {
                self.set_health(health.into());
                self.on_health(health);
            }
            Event::DeathInfo { cause } => {
                self.work.cause.replace(cause.clone());
                self.die();
                if cause.contains("drown") {
                    self.leave_flooded_ore();
                }
                self.log(format!("Died ({}).", if cause.is_empty() { "unknown cause" } else { &cause }));
            }
            Event::ChangeDimension { dimension, position, loading_screen, .. } => self.on_dimension(dimension, position, loading_screen),
            Event::Text { kind: text_kind::CHAT | text_kind::WHISPER, source, message } => self.on_chat(&entities::plain_name(&source), &message),
            _ => {}
        }
    }

    fn on_start(&self, start: &StartGame) {
        self.me.set(start.runtime_id);
        self.unique.set(start.unique_id);
        self.tick.set(start.tick);
        self.position.set(start.position);
        self.world.replace(World::new(start.dimension, start.hashed_blocks));
        // We can rejoin in a different dimension. Recheck saved scaffolding when a build resumes.
        self.life.own.borrow_mut().clear();
        self.server_times_digging.set(start.server_times_digging);
        if start.day_stops_at > 0 {
            self.work.time.set(Some((start.day_stops_at, start.tick)));
        }
        let (name, p) = (if start.world_name.is_empty() { &start.level_id } else { &start.world_name }, start.position);
        self.log(format!("Joined world \"{name}\" at {:.1}, {:.1}, {:.1}", p.x, p.y, p.z));
    }

    /// The server is done sending us in.
    pub fn on_spawned(&self) {
        self.is_here.set(true);
        self.life.walls.reset_clock();
        // Until it hears that our loading screen is gone, the server takes us as still loading: we can't be hit, and mobs
        // ignore us.
        self.send(send::loading_screen(1, None));
        self.send(send::loading_screen(2, None));
        self.log("Spawned. The bot should now be visible in game.");
        if self.life.unfinished.borrow().is_some() {
            self.resume_at.set(Some(self.tick.get() + SETTLE_IN));
        }
    }

    /// With nothing to hear for a while, asks the server for something that it always answers: a piece of the map.
    fn mind_silence(&self) {
        let quiet = self.tick.get() - self.heard.get();
        if quiet >= ODDLY_QUIET && quiet % ODDLY_QUIET == 0 {
            let p = self.feet();
            let request = send::subchunk_request(self.world.borrow().dimension, pos(p.x >> 4, 0, p.z >> 4), [p.y >> 4].into_iter());
            self.send(request);
        }
    }

    /// Whether the server has dropped us without a word. The connection can outlast that.
    pub fn is_dropped(&self) -> bool {
        self.tick.get() - self.heard.get() >= DROPPED
    }

    fn put_at(&self, position: Vec3) {
        self.position.set(position);
        self.moved.borrow_mut().clear();
    }

    /// The server found us somewhere else than we thought in one of the last ticks. Takes its word for that one and does
    /// the ticks since then over, as we've already told it what we did in them.
    fn on_correction(&self, position: Vec3, delta: Vec3, on_ground: bool, tick: i64) {
        let mut p = position;
        {
            let (world, mut body, mut moved) = (self.world.borrow(), self.body.borrow_mut(), self.moved.borrow_mut());
            *body = Body { vel: delta, on_ground };
            moved.retain(|m| m.tick > tick);
            for m in moved.iter() {
                p = body.step(&*world, p, m.push, m.how);
            }
        }
        self.position.set(p);
        // Again and again in the same place: there's something that isn't on our map.
        let (at, last, times) = self.held_up.get();
        let is_same = walk::distance(at, position) < 0.8 && tick - last < 40;
        self.held_up.set((position, tick, if is_same { times + 1 } else { 0 }));
        if is_same && times % 4 == 3 {
            self.doubt_map(self.feet());
        }
        // A few while walking are normal. A sample of them helps to spot trouble.
        self.corrections.set(self.corrections.get() + 1);
        if self.corrections.get() % 20 == 1 {
            self.log(format!("Server corrected position to {:.1}, {:.1}, {:.1} ({} so far)", p.x, p.y, p.z, self.corrections.get()));
        }
    }

    /// We don't get on here, which may be because our map is wrong.
    pub(crate) fn doubt_map(&self, at: Pos) {
        self.world.borrow_mut().doubt(at, self.tick.get(), &mut self.out.borrow_mut());
    }

    fn on_chat(self: &Rc<Self>, sender: &str, message: &str) {
        if *sender == *self.life.player() {
            return;
        }
        self.log(format!("<{sender}> {message}"));
        if message.starts_with(STAND_BACK) {
            self.make_way();
        }
        self.hear_rival(sender, message);
        self.hear_warning(sender, message);
        self.hear_of_duel(sender, message);
        self.hear(sender, message, false);
    }

    /// The server ignores where we walk in another dimension until we say that our loading screen is done and we've
    /// arrived.
    fn on_dimension(&self, dimension: i32, position: Vec3, screen: Option<u32>) {
        self.world.borrow_mut().enter(dimension);
        self.survey.forget();
        self.survival.drop_errand();
        self.mover.stop();
        // These are places in the world we've left.
        self.life.own.borrow_mut().clear();
        self.work.steps.borrow_mut().clear();
        self.work.loose.replace((i64::MIN, Rc::default()));
        self.work.gather.shaft.set(None);
        self.work.table.set(None);
        self.work.skip.borrow_mut().clear();
        self.work.backoff.forget();
        self.entities.borrow_mut().clear();
        self.players.borrow_mut().iter_mut().for_each(|p| p.gone = true);
        // After a death the respawn messages give our place, and the server kicks a player who shows a loading screen.
        if !self.is_dead.get() {
            self.stop_walking("in another dimension now");
            self.moves.stop();
            self.put_at(vec3(position.x, position.y + EYE, position.z));
            self.send(send::loading_screen(1, screen));
            self.send(send::loading_screen(2, screen));
        }
        self.send(send::player_action(self.me.get(), action::DIMENSION_CHANGE_ACK, 0));
    }

    // ---- Dying and coming back ----

    fn die(self: &Rc<Self>) {
        if self.is_dead.replace(true) {
            return;
        }
        self.lose_duel();
        self.died_on_the_way();
        self.mover.stop();
        self.moves.stop();
        self.forget_fight();
        self.restart_job(self.position.get());
        if self.life.settings.auto_respawn {
            self.respawn.set(Some((Respawn::SayReady, self.tick.get() + 20)));
        }
    }

    fn on_health(self: &Rc<Self>, health: i32) {
        if health <= 0 {
            return self.die();
        }
        if self.is_dead.replace(false) {
            self.respawn.set(None);
            let p = self.position.get();
            self.log(format!("Respawned at {:.1}, {:.1}, {:.1}", p.x, p.y, p.z));
            // Back on duty. A job that was running goes on by itself.
            if !self.is_working() {
                self.take_up_guard();
            }
        }
    }

    fn on_respawn(&self, position: Vec3, state: u8, id: u64) {
        const READY: u8 = 1;
        if self.is_dead.get() {
            self.log(format!("Server respawn message: state {state} at {:.1}, {:.1}, {:.1}", position.x, position.y, position.z));
            if state == READY && self.life.settings.auto_respawn {
                self.put_at(position);
                self.respawn.set(Some((Respawn::Ask, self.tick.get())));
                return;
            }
        }
        if id == self.me.get() || id == 0 {
            self.put_at(position);
        }
    }

    /// Input goes on while we're dead: the server only moves a player along when its input arrives.
    fn mind_respawn(&self) {
        const CLIENT_READY: u8 = 2;
        let Some((step, at)) = self.respawn.get().filter(|r| r.1 <= self.tick.get()) else { return };
        self.send(match step {
            Respawn::SayReady => send::respawn(self.position.get(), CLIENT_READY, self.me.get()),
            Respawn::Ask => send::player_action(self.me.get(), action::RESPAWN, -1),
        });
        self.respawn.set(Some((step, at + RESPAWN_PATIENCE)));
    }

    // ---- Each tick ----

    pub fn run_tick(self: &Rc<Self>) {
        self.tick.set(self.tick.get() + 1);
        self.mind_silence();
        self.world.borrow_mut().check(self.tick.get(), &mut self.out.borrow_mut());
        self.mind_bag();
        self.note_bag();
        self.mind_respawn();
        self.resume();
        self.mind_agenda();
        self.survey_land();
        self.offer_help();
        self.note_belongings();
        self.warn_players();
        self.work_alongside();
        self.note_company();
        let (step, urgent) = self.choose_step();
        let mut step = step.unwrap_or_default();
        let drive = self.ride_along(&step);
        // Look at what we're dealing with, or the way we're going.
        match drive.and_then(|d| d.look) {
            Some(ahead) => self.look.set(self.bashful(ahead)),
            None => self.turn_head(&mut step, urgent),
        }
        let floating = !self.is_dead.get() && !step.dive && self.in_water();
        // Staying alive goes before a safe step.
        let strength = if urgent { 1.0 } else { self.strength() };
        let slow = step.slow * self.pace() * strength;
        let how = Effort { jump: step.jump, sprint: step.sprint, floating, diving: step.dive, holding: step.sneak, flat: self.is_flat(), slow };
        if !self.is_dead.get() && drive.is_none() {
            let p = self.body.borrow_mut().step(&*self.world.borrow(), self.position.get(), step.push, how);
            self.position.set(p);
            let mut moved = self.moved.borrow_mut();
            if moved.len() == REMEMBERED {
                moved.pop_front();
            }
            moved.push_back(Moved { tick: self.tick.get(), push: step.push, how });
        }
        self.send_input(&step, strength, floating, drive);
    }

    /// Staying alive comes first, then whatever we were told to do. But nothing interrupts a jump over a gap, or a move
    /// that was ordered. Also returns whether it's about staying alive.
    fn choose_step(self: &Rc<Self>) -> (Option<Step>, bool) {
        if !self.is_mid_jump() && !self.moves.is_ordered() && !self.is_carried() {
            let step = self.survive_step();
            if step.is_some() {
                return (step, true);
            }
        }
        if self.is_dead.get() {
            return (None, false);
        }
        (self.routine_step(), false)
    }

    fn routine_step(self: &Rc<Self>) -> Option<Step> {
        if let Some(step) = self.detour_step() {
            return Some(step);
        }
        if let Some(step) = self.move_step().or_else(|| self.work_step()) {
            return Some(step);
        }
        let step = if self.course.following().is_some() { self.follow_step() } else { self.walk_step() };
        if step.is_none() && !self.mover.is_going() { self.mind_manners() } else { step }
    }

    /// Tells the server what we do this tick. Newer servers work out movement themselves, and a player that sends none of
    /// this is never moved at all, so it goes out every tick, also while we stand still. `strength`: how far we push the stick.
    fn send_input(&self, step: &Step, strength: f64, floating: bool, drive: Option<ride::Drive>) {
        let Look { yaw, pitch } = self.look.get();
        // Which way we push, relative to where we look: left and forward.
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (x, z) = step.push.unwrap_or_default();
        let speed = x.hypot(z);
        let push = if speed > 1e-6 { ((x * cos + z * sin) / speed, (z * cos - x * sin) / speed) } else { (0.0, 0.0) };
        // On something we ride, what we push is that. The server moves it, and us with it.
        let push = drive.map_or(push, |d| (d.left, d.forward));
        let sprint = step.sprint && step.push.is_some() && drive.is_none();
        let sneak = (step.sneak || step.dive) && drive.is_none();
        let up = (step.jump || floating) && drive.is_none();
        let (was_sprinting, was_sneaking) = (self.was_sprinting.replace(sprint), self.was_sneaking.replace(sneak));
        let held = [
            (button::UP, push.1 > 0.3),
            (button::DOWN, push.1 < -0.3),
            (button::LEFT, push.0 > 0.3),
            (button::RIGHT, push.0 < -0.3),
            (button::START_USING_ITEM, step.using),
            (button::BLOCK_ACTION, !step.actions.is_empty()),
            (button::JUMP_DOWN, up),
            (button::JUMPING, up),
            (button::START_JUMPING, step.jump && drive.is_none()),
            (button::WANT_UP, up),
            (button::SPRINT_DOWN, sprint),
            (button::SPRINTING, sprint),
            (button::START_SPRINTING, sprint && !was_sprinting),
            (button::STOP_SPRINTING, !sprint && was_sprinting),
            (button::WANT_DOWN, step.dive),
            (button::SNEAK_DOWN, sneak),
            (button::SNEAKING, sneak),
            (button::START_SNEAKING, sneak && !was_sneaking),
            (button::STOP_SNEAKING, !sneak && was_sneaking),
            (ASCEND_BLOCK, step.jump && self.is_at_frame()),
            (DESCEND_BLOCK, step.sneak && self.is_at_frame()),
            (button::STOP_SWIMMING, self.survival.escapes.is_swimming.get()),
        ];
        let buttons = held.iter().filter(|b| b.1).fold(0u128, |all, b| all | 1 << b.0);
        let (position, delta) = (self.position.get(), self.velocity());
        let push = if drive.is_none() { (push.0 * strength, push.1 * strength) } else { push };
        self.send(send::input(Input { pitch, yaw, position, push, buttons, tick: self.tick.get() as u64, delta, actions: &step.actions }));
    }

    /// Whether we're in scaffolding or on top of it.
    pub(super) fn is_at_frame(&self) -> bool {
        let p = self.position.get();
        let feet = p.y - EYE;
        [0.0, -0.1].into_iter().any(|up| self.kind(pos(p.x.floor() as i32, (feet + up).floor() as i32, p.z.floor() as i32)).is_some_and(|k| k.frame))
    }

    // ---- Lost connections ----

    /// Leaves behind what to go on with in the next connection, and lets go of everything that holds on to the bot.
    pub fn end(&self) {
        let (plans, job) = (self.course.plans(), self.take_job());
        if job.is_some() || !(self.course.is_idle() && plans.ward.is_none()) {
            self.life.unfinished.replace(Some(Unfinished { job, plans }));
        }
        self.mover.stop();
        self.moves.stop();
        self.survival.escapes.stop();
    }

    fn resume(self: &Rc<Self>) {
        if self.is_dead.get() || self.resume_at.get().is_none_or(|at| at > self.tick.get()) {
            return;
        }
        self.resume_at.set(None);
        let Some(Unfinished { job, plans }) = self.life.unfinished.take() else { return };
        self.log("Going on with what I was doing before the connection was lost");
        self.pick_up(plans, job.is_none());
        if let Some(job) = job {
            self.start_again(job);
        }
    }
}
