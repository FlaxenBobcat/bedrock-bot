//! Taming: wolves, cats and parrots with their food, and horses and the like by getting on until they put up with it.
//!
//! Whatever we tame is ours, and there's no handing it on: a wolf, a cat or a parrot goes with us or sits where we tell it
//! to. A tame horse carries anyone.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::{Slot, WEAPON_SLOT, spaced};
use super::entities::detail;
use super::gather::block_of;
use super::hands::PLACE_SLOT;
use super::planner::Token;
use super::script::{Step, turn, until};
use super::stores::now;
use super::walk::{WALK_SPEED, distance, flat};
use super::work::{GiveUp, Outcome};
use crate::path::router::Goal;
use crate::proto::packets::{Metadata, link, meta, meta::flag};
use crate::proto::send::{self, Touch};
use crate::proto::{Vec3, pos, vec3};

/// Bits of an animal's flags.
const SITTING: i64 = 1 << 24;
const ANGRY: i64 = 1 << 25;

/// How a kind of animal is won over.
#[derive(Debug, PartialEq)]
enum Way {
    /// With any of these, what we'd rather get first. One in three does it.
    Food(&'static [Token]),
    /// By getting on again and again.
    Riding,
}

const TAMEABLE: [(&str, Way); 7] = [
    ("wolf", Way::Food(&["bone"])),
    ("cat", Way::Food(&["cod", "salmon"])),
    ("parrot", Way::Food(&["wheat_seeds", "beetroot_seeds", "melon_seeds", "pumpkin_seeds"])),
    ("horse", Way::Riding),
    ("donkey", Way::Riding),
    ("mule", Way::Riding),
    ("llama", Way::Riding),
];

/// How many we tame for one order at most.
pub const MOST: usize = 10;
/// So much food we get at a time, and how often we go for more.
const FOOD: i32 = 4;
const SHOPPING: u32 = 6;
/// From so close we give an animal its food or get on, as `reach_to` measures.
const NEAR: f64 = 2.5;
/// A cat runs from whoever comes close, but not from someone who holds out a fish and stands still. It smells that from
/// 16 blocks off.
const CALLING: f64 = 8.0;
const CAT_PATIENCE: u32 = 200;
/// How often a horse may throw us. It takes about seven goes, and twenty at the very most.
const FALLS: u32 = 25;
/// Ticks on its back before it has made up its mind.
const RIDE: u32 = 400;
/// How far from home a walk to the chests is worth it.
const FROM_HOME: f64 = 100.0;
/// Ticks we leave alone an animal that we couldn't get to.
const SKIPPED: i64 = 2400;
/// Our eyes above the feet of what we sit on, about.
const SEAT: f64 = 2.3;

fn way_of(kind: &str) -> Option<&'static Way> {
    TAMEABLE.iter().find(|t| t.0 == kind).map(|t| &t.1)
}

/// "dogs": wolf. None for what can't be tamed.
pub fn tameable_named(word: &str) -> Option<&'static str> {
    let word = word.to_lowercase();
    let one = match word.as_str() {
        "wolves" | "dog" | "dogs" | "puppy" | "puppies" => "wolf",
        "kitten" | "kittens" | "kitty" => "cat",
        "pony" | "ponies" => "horse",
        other => other.strip_suffix('s').unwrap_or(other),
    };
    TAMEABLE.iter().map(|t| t.0).find(|&kind| kind == one)
}

fn many(kind: &str) -> String {
    if kind == "wolf" { "wolves".into() } else { format!("{kind}s") }
}

/// "a wolf", "3 wolves".
fn counted(n: usize, kind: &str) -> String {
    if n == 1 { format!("a {kind}") } else { format!("{n} {}", many(kind)) }
}

/// What the server has told of an animal that's tame, or may be.
#[derive(Clone, Copy, Debug, Default)]
struct Temper {
    is_tame: bool,
    is_sitting: bool,
    is_angry: bool,
    owner: Option<i64>,
}

/// What taming remembers.
#[derive(Default)]
pub struct Memory {
    /// By the animals' unique ids.
    tempers: RefCell<FxHashMap<i64, Temper>>,
    /// The unique id of what we sit on.
    mount: Cell<Option<i64>>,
    /// The unique ids of the parrots on our shoulders.
    perched: RefCell<Vec<i64>>,
}

impl Memory {
    pub(super) fn note(&self, animal: i64, metadata: &Metadata) {
        let (flags, owner) = (detail(metadata, meta::FLAGS), detail(metadata, meta::OWNER));
        if flags.is_none() && owner.is_none() {
            return;
        }
        let mut tempers = self.tempers.borrow_mut();
        let temper = tempers.entry(animal).or_default();
        if let Some(flags) = flags {
            temper.is_tame = flags & flag::TAMED != 0;
            temper.is_sitting = flags & SITTING != 0;
            temper.is_angry = flags & ANGRY != 0;
        }
        if let Some(owner) = owner {
            temper.owner = Some(owner);
        }
    }

    /// Someone got on something, or off it.
    pub(super) fn note_link(&self, me: i64, ridden: i64, rider: i64, kind: u8) {
        if rider == me {
            self.mount.set((kind != link::OFF).then_some(ridden));
        }
        if ridden == me {
            let mut perched = self.perched.borrow_mut();
            perched.retain(|&p| p != rider);
            if kind != link::OFF {
                perched.push(rider);
            }
        }
    }

    pub(super) fn note_gone(&self, animal: i64) {
        if self.mount.get() == Some(animal) {
            self.mount.set(None);
        }
        self.perched.borrow_mut().retain(|&p| p != animal);
    }

    fn is_perched(&self, animal: i64) -> bool {
        self.perched.borrow().contains(&animal)
    }

    fn temper(&self, animal: i64) -> Temper {
        self.tempers.borrow().get(&animal).copied().unwrap_or_default()
    }

    pub fn is_tame(&self, animal: i64) -> bool {
        self.temper(animal).is_tame
    }
}

/// Gets us off what we've got on, however the job ends.
struct Seat<'a>(&'a Bot, u64);

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        if self.0.work.pets.mount.get().is_some() {
            self.0.send(send::get_off(self.1));
        }
    }
}

/// An animal, for now.
#[derive(Clone, Copy, Debug)]
struct Animal {
    id: u64,
    unique: i64,
    pos: Vec3,
}

impl Bot {
    // ---- Which animals there are ----

    /// The animals in view of a kind that are nobody's, the nearest first.
    fn strays(&self, kind: &str) -> Vec<Animal> {
        let (t, me) = (self.tick.get(), self.position.get());
        let is_ridden = way_of(kind) == Some(&Way::Riding);
        let (entities, owned, young) = (self.entities.borrow(), self.work.owned.borrow(), self.work.young.borrow());
        let is_free = |id: u64, unique: i64, at: Vec3| {
            !owned.contains(&id)
                && !self.work.pets.is_tame(unique)
                && !(is_ridden && young.contains(&unique))
                && !self.work.gather.is_skipped_mob(id, t)
                && !self.is_forbidden(at.x, at.z)
        };
        let all = entities.iter().filter(|(id, e)| e.kind == kind && is_free(**id, e.unique, e.pos));
        let mut strays: Vec<Animal> = all.map(|(&id, e)| Animal { id, unique: e.unique, pos: e.pos }).collect();
        strays.sort_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me)));
        strays
    }

    /// The pets of ours in view, the nearest first.
    fn own_pets(&self) -> Vec<Animal> {
        let (me, ours) = (self.position.get(), self.unique.get());
        let is_ours = |unique: i64| Some(self.work.pets.temper(unique)).is_some_and(|t| t.is_tame && t.owner == Some(ours));
        let is_pet = |kind: &str| matches!(way_of(kind), Some(Way::Food(_)));
        let entities = self.entities.borrow();
        let mut pets: Vec<Animal> = entities
            .iter()
            .filter(|(_, e)| is_pet(e.kind) && is_ours(e.unique))
            .map(|(&id, e)| Animal { id, unique: e.unique, pos: e.pos })
            .collect();
        pets.sort_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me)));
        pets
    }

    fn whereabouts(&self, id: u64) -> Option<Vec3> {
        self.entities.borrow().get(&id).map(|e| e.pos)
    }

    // ---- Orders ----

    /// `tame [animal] [count]`. Without an animal it's whatever is nearest.
    pub(super) fn order_tame(self: &Rc<Self>, args: &[&str]) {
        let usage = || self.usage("tame <wolf|cat|parrot|horse|donkey|mule|llama> [how many]");
        let (kind, count) = match args {
            [] => {
                let me = self.position.get();
                let nearest = TAMEABLE.iter().filter_map(|t| self.strays(t.0).first().map(|a| (t.0, distance(a.pos, me))));
                match nearest.min_by(|a, b| a.1.total_cmp(&b.1)) {
                    Some((kind, _)) => (kind, 1),
                    None => return self.refuse("I see no animal here that I can tame. Say which one to look for, such as \"tame a wolf\"."),
                }
            }
            [kind, rest @ ..] => {
                let count = match rest {
                    [] => Some(1),
                    [n] => n.parse().ok().filter(|n| (1..=MOST).contains(n)),
                    _ => None,
                };
                let (Some(kind), Some(count)) = (tameable_named(kind), count) else { return usage() };
                (kind, count)
            }
        };
        self.stand_down("starting a job");
        self.say(format!("I'll tame {}.", counted(count, kind)));
        // Kept if the job has to begin again, as after dying.
        let done = Rc::new(Cell::new(0));
        self.start_job(format!("taming {}", counted(count, kind)), true, move |bot| {
            let done = done.clone();
            async move {
                let result = bot.tame(kind, count, &done).await;
                bot.leave_pen().await;
                if done.get() == 0 {
                    return result;
                }
                let short = match result {
                    Err(why) => format!(" No more than that: {why}."),
                    Ok(()) => String::new(),
                };
                bot.say(format!("I tamed {}. {}{short}", counted(done.get(), kind), bot.about_tamed(kind, done.get())));
                Ok(())
            }
        });
    }

    fn about_tamed(&self, kind: &str, n: usize) -> String {
        let f = self.feet();
        let (they, belong) = if n == 1 { ("It", "belongs") } else { ("They", "belong") };
        match way_of(kind) {
            Some(Way::Riding) if kind == "llama" => format!("{} near {}, {}, {}.", if n == 1 { "It's" } else { "They're" }, f.x, f.y, f.z),
            Some(Way::Riding) => {
                format!("{} near {}, {}, {}. Anyone can ride, with a saddle.", if n == 1 { "It's" } else { "They're" }, f.x, f.y, f.z)
            }
            _ => format!("{they} {belong} to me and will come along. Say \"pets stay\" to leave {} somewhere.", if n == 1 { "it" } else { "them" }),
        }
    }

    /// `pets stay` and `pets follow`: has our pets around here sit down, or come along again.
    pub(super) fn order_pets(self: &Rc<Self>, args: &[&str]) {
        let sit = match args {
            ["stay" | "sit"] => true,
            ["follow" | "come"] => false,
            _ => return self.usage("pets stay|follow"),
        };
        if self.own_pets().is_empty() {
            return self.refuse("I see no pets of mine here.");
        }
        self.stand_down("starting a job");
        self.start_job("seeing to my pets", true, move |bot| async move {
            let pets = bot.own_pets();
            let mut done = 0;
            for pet in &pets {
                done += usize::from(bot.seat_pet(pet, sit).await);
            }
            let is_stuck = sit && pets.iter().any(|p| bot.work.pets.is_perched(p.unique));
            let stuck = "there's a parrot on my shoulder, and it only gets off when I hop down from two blocks up. Give me two dirt";
            if done == 0 {
                return GiveUp::because(if is_stuck { stuck } else { "I couldn't get to my pets" });
            }
            let left = pets.len() - done;
            let rest = match left {
                0 => String::new(),
                _ if is_stuck => format!(" But {stuck}."),
                _ => format!(" I couldn't get to {left} more."),
            };
            let what = if sit { "will stay here" } else { "will come along" };
            bot.say(format!("{done} of my pets {what}.{rest}"));
            Ok(())
        });
    }

    // ---- Taming ----

    async fn tame(self: &Rc<Self>, kind: &'static str, count: usize, done: &Cell<usize>) -> Outcome {
        let way = way_of(kind).expect("only what's in the list is ordered");
        let mut shopping = 0;
        let mut misses = 0;
        while done.get() < count {
            if let Way::Food(foods) = way
                && self.bait(foods).is_none()
            {
                shopping += 1;
                if shopping > SHOPPING {
                    return GiveUp::because(format!("I've used up a lot of {} and none would have me", spaced(foods[0])));
                }
                self.get_bait(foods).await?;
            }
            let Some(animal) = self.strays(kind).first().copied() else {
                let is_found = || !self.strays(kind).is_empty();
                if !self.roam(&many(kind), &[], is_found).await? && !is_found() {
                    return GiveUp::because(format!("I looked around and found no {} to tame. Take me where there are some", many(kind)));
                }
                continue;
            };
            self.now(format!("Taming a {kind}"));
            self.work.watch.aim_at_mob(animal.id);
            // It may stand in somebody's pen or house.
            let is_home = self.is_built_around(block_of(animal.pos), 6, -3..=4);
            let is_tamed = {
                let _gently = is_home.then(|| self.work.pens.gently());
                match way {
                    Way::Food(foods) => self.feed_till_tame(&animal, kind, foods).await,
                    Way::Riding => self.ride_till_tame(&animal).await,
                }
            };
            match is_tamed {
                Some(true) => {
                    done.set(done.get() + 1);
                    self.work.gather.note_progress();
                    if matches!(way, Way::Food(_)) {
                        self.seat_pet(&animal, false).await;
                    }
                }
                // Out of food.
                Some(false) => {}
                None => {
                    self.work.gather.skip_mob(animal.id, self.tick.get() + SKIPPED);
                    misses += 1;
                    if misses > 6 {
                        return GiveUp::because(format!("I can't get to the {} here", many(kind)));
                    }
                }
            }
        }
        Ok(())
    }

    /// The slot with something this animal likes.
    fn bait(&self, foods: &[Token]) -> Option<usize> {
        foods.iter().find_map(|f| self.slot_of(f))
    }

    /// Out of the chests at home if they have some and aren't far, or else by getting it.
    async fn get_bait(self: &Rc<Self>, foods: &'static [Token]) -> Outcome {
        self.leave_pen().await;
        if self.home().is_some_and(|h| self.distance_to(h) < FROM_HOME) {
            if self.chests_at_home().is_empty() && self.go_to_chests().await.is_ok() {
                self.look_in_chests(now().saturating_sub(60)).await;
            }
            if let Some(food) = foods.iter().copied().find(|f| self.in_stock(f) > 0)
                && self.go_to_chests().await.is_ok()
                && self.take_from_stock(food, FOOD * 2).await > 0
            {
                return Ok(());
            }
        }
        self.obtain(foods[0], FOOD).await
    }

    /// Goes up to an animal. Returns whether we can touch it now.
    async fn go_up_to(self: &Rc<Self>, id: u64) -> bool {
        for _ in 0..12 {
            let Some(at) = self.whereabouts(id) else { return false };
            if self.reach_to(at) <= NEAR && self.can_see(at) {
                return true;
            }
            self.travel(Goal::near(block_of(at), 2.0, 2), 1).await;
            turn(Step::default()).await;
        }
        false
    }

    /// Has a cat come to us. Returns whether we can touch it.
    async fn call_cat(self: &Rc<Self>, id: u64) -> bool {
        for _ in 0..6 {
            let Some(at) = self.whereabouts(id) else { return false };
            if flat(at, self.position.get()) > CALLING {
                self.travel(Goal::near(block_of(at), CALLING - 1.0, 4), 1).await;
            }
            let _patient = self.work.watch.patiently();
            for _ in 0..CAT_PATIENCE {
                let Some(at) = self.whereabouts(id) else { return false };
                if self.reach_to(at) <= NEAR && self.can_see(at) {
                    return true;
                }
                if flat(at, self.position.get()) > CALLING * 2.0 {
                    break;
                }
                turn(Step::default()).await;
            }
        }
        false
    }

    /// Touches an animal with what's in the hand, looking at it.
    async fn touch(&self, id: u64) {
        let Some(at) = self.whereabouts(id) else { return };
        turn(Step::look(self.face(vec3(at.x, at.y + 0.6, at.z)))).await;
        self.send(send::use_on_entity(id, Touch::Interact, self.bag.held.get(), &self.bag.held_item(), self.position.get()));
    }

    /// Gives an animal its food until it's ours. Some(false): we've run out. None: it's no use with this one.
    async fn feed_till_tame(self: &Rc<Self>, animal: &Animal, kind: &str, foods: &[Token]) -> Option<bool> {
        let id = animal.id;
        let had = || foods.iter().map(|f| self.count(f)).sum::<i32>();
        let mut refused = 0;
        while refused < 3 {
            let Some(slot) = self.bait(foods) else { return Some(false) };
            // Held out all the way, as that's what draws them.
            if !self.hold(slot, PLACE_SLOT).await {
                return None;
            }
            let is_there = if kind == "cat" { self.call_cat(id).await } else { self.go_up_to(id).await };
            if !is_there || self.work.pets.temper(animal.unique).is_angry {
                return None;
            }
            // Something else came to hand on the way.
            if !foods.contains(&self.bag.held_name()) {
                refused += 1;
                continue;
            }
            let before = had();
            self.touch(id).await;
            let is_eaten = until(15, || self.work.pets.is_tame(animal.unique) || had() < before).await;
            // Whether that did it shows a moment later.
            if is_eaten && until(10, || self.work.pets.is_tame(animal.unique)).await {
                return Some(true);
            }
            if is_eaten {
                refused = 0;
                self.work.gather.note_progress();
            } else {
                refused += 1;
            }
        }
        None
    }

    /// Nothing in the hand that an animal would eat or wear.
    fn empty_hand(&self) {
        let is_empty = |&s: &usize| self.bag.name_in(Slot::Bag(s)).is_empty();
        self.hold_slot((0..9).find(is_empty).unwrap_or(WEAPON_SLOT));
    }

    /// Gets on again whenever it throws us, until it doesn't any more. None: it's no use with this one.
    async fn ride_till_tame(self: &Rc<Self>, animal: &Animal) -> Option<bool> {
        let (id, pets) = (animal.id, &self.work.pets);
        let is_tame = || pets.is_tame(animal.unique);
        let mut refused = 0;
        for _ in 0..FALLS {
            if !self.go_up_to(id).await {
                return None;
            }
            self.empty_hand();
            turn(Step::default()).await;
            let seat = Seat(self, id);
            self.touch(id).await;
            if !until(20, || pets.mount.get().is_some()).await {
                refused += 1;
                if refused > 3 {
                    return None;
                }
                continue;
            }
            refused = 0;
            let _patient = self.work.watch.patiently();
            for _ in 0..RIDE {
                if is_tame() || pets.mount.get().is_none() {
                    break;
                }
                // It carries us about.
                if let Some(at) = self.whereabouts(id) {
                    self.put_at(vec3(at.x, at.y + SEAT, at.z));
                    self.body.borrow_mut().vel = Vec3::default();
                }
                turn(Step::default()).await;
            }
            // Off by ourselves, if it hasn't seen to that.
            drop(seat);
            until(20, || pets.mount.get().is_none()).await;
            until(20, || self.on_ground()).await;
            if until(5, is_tame).await {
                return Some(true);
            }
            self.work.gather.note_progress();
        }
        None
    }

    /// A parrot on our shoulder can't be told anything, and it only gets off when we fall: one block and a jump isn't
    /// enough, two blocks are. Goes up on two of our own and steps down. Returns whether it's off.
    async fn shake_off(self: &Rc<Self>, pet: &Animal) -> bool {
        const HIGH: usize = 2;
        let is_off = || !self.work.pets.is_perched(pet.unique);
        for tries in 0..3 {
            if is_off() {
                return true;
            }
            self.now("Getting the parrot off my shoulder");
            if (self.filler_count() as usize) < HIGH {
                // No holes in anybody's garden.
                let is_home = self.is_built_around(self.feet(), 6, -3..=4);
                if is_home || self.obtain("dirt", HIGH as i32).await.is_err() {
                    return false;
                }
            }
            let from = self.feet();
            let is_free = |x: i32, z: i32| {
                let world = self.world.borrow();
                world.stand(x, from.y, z) && (1..=4).all(|up| world.passable(x, from.y + up, z))
            };
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(dx, dz)| (from.x + dx, from.z + dz));
            let to = beside.into_iter().find(|&(x, z)| is_free(x, z));
            let (Some((x, z)), true) = (to, is_free(from.x, from.z)) else {
                // Too narrow here.
                self.step_aside().await;
                continue;
            };
            if !self.pillar_up(HIGH) {
                return false;
            }
            until(80, || !self.moves.is_going()).await;
            let is_up = self.feet().y > from.y;
            for i in 0..40 {
                if i > 5 && self.on_ground() && self.feet().y <= from.y {
                    break;
                }
                turn(self.head_for(f64::from(x) + 0.5, f64::from(z) + 0.5, tries > 0 && i == 0, WALK_SPEED)).await;
            }
            until(10, is_off).await;
            for up in (0..HIGH as i32).rev().filter(|_| is_up) {
                let p = pos(from.x, from.y + up, from.z);
                if self.is_solid(p) {
                    self.dig(p).await;
                }
            }
        }
        is_off()
    }

    /// Has a pet of ours sit down or get up. Returns whether it does.
    async fn seat_pet(self: &Rc<Self>, pet: &Animal, sit: bool) -> bool {
        let is_so = || self.work.pets.temper(pet.unique).is_sitting == sit;
        for _ in 0..5 {
            if is_so() {
                return true;
            }
            if !self.go_up_to(pet.id).await {
                return false;
            }
            if !self.shake_off(pet).await || !self.go_up_to(pet.id).await {
                return false;
            }
            self.empty_hand();
            self.touch(pet.id).await;
            until(15, is_so).await;
        }
        is_so()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::packets::MetaValue;

    #[test]
    fn pets_go_by_many_names() {
        let named = ["dog", "Wolves", "cats", "ponies", "Llama", "cow"].map(tameable_named);
        assert_eq!(named, [Some("wolf"), Some("wolf"), Some("cat"), Some("horse"), Some("llama"), None]);
        assert_eq!((counted(1, "wolf"), counted(3, "wolf"), counted(2, "cat")), ("a wolf".into(), "3 wolves".into(), "2 cats".into()));
    }

    #[test]
    fn remembers_who_is_tame_and_whose() {
        let memory = Memory::default();
        memory.note(5, &vec![(meta::FLAGS, MetaValue::Int(flag::TAMED | SITTING)), (meta::OWNER, MetaValue::Int(7))]);
        memory.note(5, &vec![(meta::NAMETAG, MetaValue::Text("Rex".into()))]);
        let temper = memory.temper(5);
        assert!(temper.is_tame && temper.is_sitting && temper.owner == Some(7), "a message about something else changes nothing");
        memory.note(5, &vec![(meta::FLAGS, MetaValue::Int(flag::TAMED))]);
        assert!(memory.is_tame(5) && !memory.temper(5).is_sitting && memory.temper(5).owner == Some(7));
        assert!(!memory.is_tame(6));
    }

    #[test]
    fn knows_what_it_sits_on() {
        let memory = Memory::default();
        memory.note_link(1, 5, 2, 1);
        assert_eq!(memory.mount.get(), None, "that was someone else");
        memory.note_link(1, 5, 1, 1);
        assert_eq!(memory.mount.get(), Some(5));
        memory.note_gone(6);
        assert_eq!(memory.mount.get(), Some(5));
        memory.note_link(1, 5, 1, link::OFF);
        assert_eq!(memory.mount.get(), None);
    }

    #[test]
    fn knows_which_parrots_are_on_its_shoulders() {
        let memory = Memory::default();
        memory.note_link(1, 1, 5, 1);
        memory.note_link(1, 1, 6, 2);
        memory.note_link(1, 2, 7, 1);
        assert!(memory.is_perched(5) && memory.is_perched(6) && !memory.is_perched(7));
        assert_eq!(memory.mount.get(), None, "it sits on us, not we on it");
        memory.note_link(1, 1, 5, link::OFF);
        memory.note_gone(6);
        assert!(!memory.is_perched(5) && !memory.is_perched(6));
    }
}
