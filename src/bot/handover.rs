//! Handing things to a player: what of ours goes, throwing it, seeing that they picked it up, and fetching it back when
//! they didn't.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::rc::Rc;

use super::Bot;
use super::bag::{BAG_SIZE, Slot, armour_of, spaced, weapon_score};
use super::planner::{fits, tool_level};
use super::script::{Step, turn, until, wait, within};
use super::travel::picks_up;
use super::walk::{distance, feet_of, flat};
use super::work::{GiveUp, Outcome};
use crate::game::physics::EYE;
use crate::path::router::Goal;
use crate::proto::packets::Item;
use crate::proto::{Pos, Vec3, pos, vec3};

/// Ticks a thrown thing may lie there before we count it as not picked up. It can't be picked up right away.
const WATCH: u32 = 100;
/// How far off to stand. A thrown thing comes down about 2.6 blocks ahead whichever way we look (measured), further if
/// the ground there is lower. So the distance is all the aim there is.
const FIRST: RangeInclusive<f64> = 2.1..=3.1;
/// And for the second try, in case they're a little nearer than we thought.
const CLOSER: RangeInclusive<f64> = 1.7..=2.4;
/// Getting to them may take so long, in ticks. After as long again we don't start over.
const TIME_LIMIT: u32 = 6000;

/// Things that come in several materials, or go by a shorter name. "Your sword" is whichever one we have.
const KINDS: [&str; 12] = ["sword", "pickaxe", "axe", "shovel", "hoe", "helmet", "chestplate", "leggings", "boots", "bow", "shield", "totem"];

/// How an order writes "whichever one we have": "any_sword".
const ANY: &str = "any_";

/// What to hand over.
#[derive(Clone, Debug, PartialEq)]
pub enum Wanted {
    /// Armour and tools we have better ones of.
    Spare,
    /// Everything but one weapon.
    All,
    /// So many of a kind, of whatever material.
    Kind(&'static str, i32),
    /// So many of an item or a group.
    Token(String, i32),
    /// Several things by name, such as what we picked up for someone.
    Listed(Vec<(&'static str, i32)>),
}

impl Wanted {
    /// What the word of a give order asks for.
    pub fn read(word: &str, count: i32) -> Wanted {
        match word {
            "gear" => Wanted::Spare,
            "all" => Wanted::All,
            _ => kind_in(word).map_or_else(|| Wanted::Token(word.into(), count), |kind| Wanted::Kind(kind, count)),
        }
    }

    /// How it's said, as in "giving my sword to Alex".
    pub fn told(&self) -> String {
        match self {
            Wanted::Spare => "my spare gear".into(),
            Wanted::All => "my things".into(),
            Wanted::Kind(kind, _) => format!("my {kind}"),
            Wanted::Token(what, _) => spaced(what),
            Wanted::Listed(_) => "your things".into(),
        }
    }
}

/// Who has picked up what lately.
#[derive(Default)]
pub struct Pickups(RefCell<VecDeque<(u64, u64)>>);

impl Pickups {
    const REMEMBERED: usize = 64;

    pub fn note(&self, item: u64, by: u64) {
        let mut all = self.0.borrow_mut();
        if all.len() == Self::REMEMBERED {
            all.pop_front();
        }
        all.push_back((item, by));
    }

    pub fn of(&self, item: u64) -> Option<u64> {
        self.0.borrow().iter().rev().find(|p| p.0 == item).map(|p| p.1)
    }
}

/// What became of something we threw.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Theirs,
    /// We picked it up again ourselves.
    Ours,
    /// Someone else got it.
    Another,
    Lying,
    /// It went without anyone picking it up: into lava, or into a pile with another one.
    Gone,
}

fn fate(taker: Option<u64>, is_lying: bool, them: Option<u64>, me: u64) -> Fate {
    match taker {
        Some(by) if Some(by) == them => Fate::Theirs,
        Some(by) if by == me => Fate::Ours,
        Some(_) => Fate::Another,
        None if is_lying => Fate::Lying,
        None => Fate::Gone,
    }
}

/// So many from one slot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Parcel {
    slot: usize,
    count: u16,
}

/// Something on its way to them.
struct Thrown {
    /// The item entity it became, if we saw that.
    id: Option<u64>,
    item: Item,
    name: &'static str,
    count: u16,
}

fn told(things: &[Thrown]) -> String {
    listed(things.iter().map(|t| (t.name, t.count)))
}

/// "16 oak log, 2 bread", adding up what's the same.
pub(super) fn listed<'a>(things: impl Iterator<Item = (&'a str, u16)>) -> String {
    let mut all: Vec<(&str, u32)> = Vec::new();
    for (name, count) in things {
        match all.iter_mut().find(|a| a.0 == name) {
            Some(same) => same.1 += u32::from(count),
            None => all.push((name, count.into())),
        }
    }
    let one = |&(name, n): &(&str, u32)| if n > 1 { format!("{n} {}", spaced(name)) } else { spaced(name) };
    all.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// How a hand over went. Empty lists are left out of what's said.
#[derive(Default)]
struct Outcomes {
    theirs: String,
    /// Back in our bag.
    kept: String,
    others: String,
    /// What we couldn't get back, and where it is.
    lying: Option<(String, Pos)>,
    /// It was right where they could pick it up, and they didn't: then their bag is likely full.
    was_at_their_feet: bool,
}

fn report(o: &Outcomes) -> String {
    let mut said = Vec::new();
    if !o.theirs.is_empty() {
        said.push(format!("Here you go: {}.", o.theirs));
    }
    if !o.kept.is_empty() {
        let why = if o.was_at_their_feet { " Is your bag full?" } else { "" };
        said.push(format!("You didn't pick up {}, so I've kept it.{why}", o.kept));
    }
    if !o.others.is_empty() {
        said.push(format!("Someone else picked up {}.", o.others));
    }
    if let Some((what, at)) = &o.lying {
        said.push(format!("I couldn't get back {what}: it's at {}, {}, {}.", at.x, at.y, at.z));
    }
    if said.is_empty() { "I couldn't throw it to you. Come closer and ask again.".into() } else { said.join(" ") }
}

/// Items lying together become one pile, and the others just vanish. Each of those went where the pile went.
fn follow_the_piles(theirs: &mut Vec<Thrown>, others: &mut Vec<Thrown>, missed: &mut Vec<Thrown>, gone: Vec<Thrown>) {
    for t in gone {
        let is_same = |o: &Thrown| o.item.id == t.item.id && o.item.meta == t.item.meta;
        for list in [&mut *missed, &mut *theirs, &mut *others] {
            if list.iter().any(is_same) {
                list.push(t);
                break;
            }
        }
    }
}

/// The kind a word is for.
pub fn kind_of(word: &str) -> Option<&'static str> {
    let word = match word {
        "pick" | "picks" => "pickaxe",
        "swords" => "sword",
        "pickaxes" => "pickaxe",
        "axes" => "axe",
        "shovels" | "spade" => "shovel",
        "totem_of_undying" => "totem",
        other => other,
    };
    KINDS.iter().find(|k| **k == word).copied()
}

pub fn any_of(kind: &str) -> String {
    format!("{ANY}{kind}")
}

/// The kind an order asks for, if it doesn't name one thing.
pub fn kind_in(token: &str) -> Option<&'static str> {
    token.strip_prefix(ANY).and_then(kind_of)
}

/// Whether an item is one of a kind, of whatever material.
pub fn is_of(kind: &str, name: &str) -> bool {
    match kind {
        "totem" => name == "totem_of_undying",
        _ => name == kind || name.rsplit_once('_').is_some_and(|(_, last)| last == kind),
    }
}

/// The slots to empty when everything is asked for: all but one weapon to defend ourselves with. What we wear isn't in
/// these.
pub fn all_but_a_weapon(names: &[&str]) -> Vec<usize> {
    let used = || (0..names.len()).filter(|&i| !names[i].is_empty());
    let melee = used().filter(|&i| weapon_score(names[i]) > 0.0).max_by(|&a, &b| weapon_score(names[a]).total_cmp(&weapon_score(names[b])));
    let kept = melee.or_else(|| used().find(|&i| matches!(names[i], "bow" | "crossbow")));
    used().filter(|&i| Some(i) != kept).collect()
}

impl Bot {
    /// Throws things to a player, sees that they got them, and tries once more from closer if not. Returns what they got.
    pub async fn give(self: &Rc<Self>, wanted: Wanted, to: &str) -> Outcome<Vec<(&'static str, i32)>> {
        self.hand_over(wanted, to, true).await
    }

    /// The same for another bot. What came of it is for our log only.
    pub(super) async fn hand_to_bot(self: &Rc<Self>, wanted: Wanted, to: &str) -> Outcome<Vec<(&'static str, i32)>> {
        self.hand_over(wanted, to, false).await
    }

    async fn hand_over(self: &Rc<Self>, wanted: Wanted, to: &str, aloud: bool) -> Outcome<Vec<(&'static str, i32)>> {
        let tell = |text: String| if aloud { self.say(text) } else { self.log(text) };
        // Said at once if we haven't got it, before walking anywhere.
        self.pack(&wanted).await?;
        let whereabouts = || self.find_player(to).map(|p| p.pos);
        if whereabouts().is_none() {
            tell("I can't find you. Come where I can see you.".into());
            return Err(GiveUp::Told);
        }
        let deadline = self.tick.get() + i64::from(TIME_LIMIT);
        if !self.approach(&whereabouts, FIRST).await {
            tell("I couldn't get to you. Come closer and ask again.".into());
            return Err(GiveUp::Told);
        }
        // Other bots hear this and make room, or they'd catch it instead.
        let what = if aloud { wanted.told() } else { "some things".into() };
        self.announce(format!("{} handing {to} {what}", super::STAND_BACK));
        wait(50).await;
        // Only now: on the way, things may have changed places in the bag.
        let parcels = self.pack(&wanted).await?;
        let them = self.find_player(to).and_then(|p| p.id);
        let mut thrown = self.throw_to(&parcels, &whereabouts).await;
        self.watch(&thrown).await;
        let (mut theirs, mut others, missed) = self.sort_out(&mut thrown, them);
        let mut kept = Vec::new();
        let mut lying = None;
        let mut was_at_their_feet = false;
        if !missed.is_empty() {
            was_at_their_feet = self.is_at_their_feet(&missed, whereabouts());
            self.log(format!("They didn't pick up {}", told(&missed)));
            let (back, left) = self.fetch_back(missed).await;
            lying = left;
            if self.tick.get() < deadline && !back.is_empty() && self.approach(&whereabouts, CLOSER).await {
                let mut again = self.throw_to(&self.parcels_of(&back), &whereabouts).await;
                self.watch(&again).await;
                let (more, taken, missed) = self.sort_out(&mut again, them);
                theirs.extend(more);
                others.extend(taken);
                was_at_their_feet |= self.is_at_their_feet(&missed, whereabouts());
                let (back, left) = self.fetch_back(missed).await;
                kept = back;
                lying = left.or(lying);
            } else {
                kept = back;
            }
        }
        self.close_screen();
        let lying = lying.map(|(t, at)| (told(&[t]), at));
        tell(report(&Outcomes { theirs: told(&theirs), kept: told(&kept), others: told(&others), lying, was_at_their_feet }));
        if theirs.is_empty() {
            return Err(GiveUp::Told);
        }
        self.stand_back(&whereabouts, 160).await;
        Ok(theirs.iter().map(|t| (t.name, i32::from(t.count))).collect())
    }

    fn is_at_their_feet(&self, things: &[Thrown], them: Option<Vec3>) -> bool {
        let Some(at) = them else { return false };
        let feet = vec3(at.x, at.y - EYE, at.z);
        let entities = self.entities.borrow();
        things.iter().any(|t| t.id.and_then(|id| entities.get(&id)).is_some_and(|e| picks_up(feet, e.pos)))
    }

    /// Gets to a good spot to throw from: on their level, on dry ground and in view of them, if there is one, and without
    /// digging up the place. Returns whether we're near enough to try.
    async fn approach(self: &Rc<Self>, whereabouts: &dyn Fn() -> Option<Vec3>, range: RangeInclusive<f64>) -> bool {
        if within(TIME_LIMIT, self.catch_up(whereabouts)).await.is_none() {
            self.mover.stop();
        }
        let Some(at) = whereabouts().filter(|&at| distance(at, self.position.get()) <= 12.0) else { return false };
        let (p, their_feet) = (feet_of(at), vec3(at.x, at.y - EYE, at.z));
        for (level, may_dig) in [(0, false), (1, false), (1, true)] {
            let (bot, range) = (self.clone(), range.clone());
            let is_good = move |f: Pos| {
                let eyes = vec3(f64::from(f.x) + 0.5, f64::from(f.y) + EYE, f64::from(f.z) + 0.5);
                range.contains(&flat(eyes, their_feet)) && (f.y - p.y).abs() <= level && !bot.is_water(f) && bot.can_see_from(eyes, their_feet)
            };
            let spot = Goal::around(p, is_good);
            let got_there = if may_dig { self.pop_over(spot, 1).await } else { self.stroll(spot).await };
            if got_there {
                return true;
            }
        }
        // In water, or behind something: as near as we can.
        self.travel(Goal::near(p, *range.end(), 1), 1).await;
        whereabouts().is_some_and(|at| distance(at, self.position.get()) <= 5.0)
    }

    /// The slots to throw from. What we wear only goes when that very thing is asked for.
    async fn pack(&self, wanted: &Wanted) -> Outcome<Vec<Parcel>> {
        let names = self.bag.slot_names();
        let whole = |slot: usize| Parcel { slot, count: self.bag.item(Slot::Bag(slot)).count };
        let up_to = |slots: Vec<usize>, count: i32| {
            let mut left = count;
            let mut parcels = Vec::new();
            for slot in slots {
                let n = left.clamp(0, self.bag.item(Slot::Bag(slot)).count.into()) as u16;
                left -= i32::from(n);
                parcels.extend((n > 0).then_some(Parcel { slot, count: n }));
            }
            parcels
        };
        let parcels = match wanted {
            Wanted::Spare => self.spare_gear().into_iter().map(whole).collect(),
            Wanted::All => all_but_a_weapon(&names).into_iter().map(whole).collect(),
            Wanted::Kind(kind, count) => {
                let mut slots: Vec<usize> = (0..BAG_SIZE).filter(|&s| is_of(kind, names[s])).collect();
                // The best one first.
                let worth = |s: usize| f64::from(tool_level(names[s], kind)) + armour_of(names[s]).map_or(0.0, |a| a.1);
                slots.sort_by(|&a, &b| worth(b).total_cmp(&worth(a)));
                if slots.is_empty() {
                    slots.extend(self.unwear(|name| is_of(kind, name)).await);
                }
                up_to(slots, *count)
            }
            Wanted::Token(what, count) => {
                let token = if self.count(what) > 0 { what.as_str() } else { self.planner().and_then(|p| p.token_for(what)).unwrap_or(what) };
                let mut slots: Vec<usize> = (0..BAG_SIZE).filter(|&s| !names[s].is_empty() && fits(token, names[s])).collect();
                if slots.is_empty() {
                    slots.extend(self.unwear(|name| fits(token, name)).await);
                }
                up_to(slots, *count)
            }
            Wanted::Listed(list) => {
                list.iter().flat_map(|&(name, count)| up_to((0..BAG_SIZE).filter(|&s| names[s] == name).collect(), count)).collect()
            }
        };
        if !parcels.is_empty() {
            return Ok(parcels);
        }
        self.say(match wanted {
            Wanted::Spare => "I have no spare gear. Say gear up and I'll make some.".into(),
            Wanted::All => "I have nothing to give you.".into(),
            Wanted::Kind(kind, _) => format!("I have no {kind}."),
            Wanted::Token(what, _) => format!("I have no {0}. Say get {0} first.", spaced(what)),
            Wanted::Listed(_) => "I haven't got your things any more.".into(),
        });
        Err(GiveUp::Told)
    }

    /// Takes something we wear into the bag, so that it can be thrown. Gives the slot it's in then.
    pub(super) async fn unwear(&self, is_it: impl Fn(&'static str) -> bool) -> Option<usize> {
        let worn = (0..4).map(Slot::Armour).chain([Slot::Offhand]).find(|&s| !self.bag.name_in(s).is_empty() && is_it(self.bag.name_in(s)))?;
        let (free, name) = (self.bag.free_slot()?, self.bag.name_in(worn));
        if !self.move_item(worn, Slot::Bag(free), format!("took off {name}")) {
            return None;
        }
        until(80, || !self.bag.is_waiting()).await;
        (self.bag.name_in(Slot::Bag(free)) == name).then_some(free)
    }

    /// Slots holding gear we don't need: any armour in the bag, and swords and pickaxes (iron or better) that aren't
    /// our best.
    fn spare_gear(&self) -> Vec<usize> {
        let names = self.bag.slot_names();
        let mut slots = Vec::new();
        for kind in ["sword", "pickaxe"] {
            let mut all: Vec<(u8, usize)> = names.iter().enumerate().map(|(i, n)| (tool_level(n, kind), i)).filter(|l| l.0 > 0).collect();
            all.sort_by_key(|&(level, slot)| (std::cmp::Reverse(level), slot));
            slots.extend(all.iter().skip(1).filter(|l| l.0 >= 3).map(|l| l.1));
        }
        slots.extend((0..names.len()).filter(|&i| armour_of(names[i]).is_some()));
        slots
    }

    /// Throws each parcel, facing them.
    async fn throw_to(&self, parcels: &[Parcel], whereabouts: &dyn Fn() -> Option<Vec3>) -> Vec<Thrown> {
        let mut thrown: Vec<Thrown> = Vec::new();
        if let Some(at) = whereabouts() {
            let us = self.position.get();
            self.log(format!("Throwing: they're {:.1} away and {:+.1} up", flat(us, at), at.y - us.y));
        }
        for &Parcel { slot, count } in parcels {
            let item = self.bag.item(Slot::Bag(slot));
            let Some(at) = whereabouts().filter(|_| !item.is_empty()) else { continue };
            let name = self.bag.name_of(&item);
            // Face them for a moment first: things fly the way we look.
            for _ in 0..4 {
                turn(Step::look(self.face(at))).await;
            }
            self.leave_items.set(self.tick.get() + 400);
            let began = self.tick.get();
            if !self.drop_from(slot, count, format!("gave {name}")).await {
                continue;
            }
            let id = Cell::new(None);
            until(16, || {
                id.set(self.new_drop(item.id, began, &thrown));
                id.get().is_some()
            })
            .await;
            thrown.push(Thrown { id: id.get(), item, name, count });
        }
        thrown
    }

    /// The item entity that has just come of what we threw.
    fn new_drop(&self, item: i32, since: i64, already: &[Thrown]) -> Option<u64> {
        let me = self.position.get();
        let entities = self.entities.borrow();
        let is_it = |id: u64, e: &super::entities::Entity| {
            e.born >= since && e.item.as_ref().is_some_and(|i| i.id == item) && distance(e.pos, me) < 4.0 && already.iter().all(|t| t.id != Some(id))
        };
        entities.iter().find(|(id, e)| is_it(**id, e)).map(|(&id, _)| id)
    }

    /// Waits for what we threw to be picked up.
    async fn watch(&self, thrown: &[Thrown]) {
        until(WATCH, || thrown.iter().all(|t| t.id.is_none_or(|id| !self.entities.borrow().contains_key(&id)))).await;
    }

    /// What they got, what someone else got, and what they didn't get.
    fn sort_out(&self, thrown: &mut Vec<Thrown>, them: Option<u64>) -> (Vec<Thrown>, Vec<Thrown>, Vec<Thrown>) {
        let (mut theirs, mut others, mut missed, mut gone) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for t in thrown.drain(..) {
            let is_lying = t.id.is_some_and(|id| self.entities.borrow().contains_key(&id));
            match fate(t.id.and_then(|id| self.pickups.of(id)), is_lying, them, self.me.get()) {
                Fate::Theirs => theirs.push(t),
                Fate::Another => others.push(t),
                Fate::Ours | Fate::Lying => missed.push(t),
                Fate::Gone => gone.push(t),
            }
        }
        follow_the_piles(&mut theirs, &mut others, &mut missed, gone);
        (theirs, others, missed)
    }

    /// Picks up again what they didn't. Gives what's back in the bag, and one of what's still lying there.
    async fn fetch_back(self: &Rc<Self>, missed: Vec<Thrown>) -> (Vec<Thrown>, Option<(Thrown, Pos)>) {
        let ids: Vec<u64> = missed.iter().filter_map(|t| t.id).collect();
        self.leave_items.set(self.tick.get());
        self.collect_where(&|id, _| ids.contains(&id), 14.0).await;
        let (mut back, mut lying) = (Vec::new(), None);
        for t in missed {
            let at = t.id.and_then(|id| self.entities.borrow().get(&id).map(|e| e.pos));
            match at {
                Some(at) => lying = Some((t, pos(at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32))),
                None => back.push(t),
            }
        }
        (back, lying)
    }

    /// Where in the bag these are now.
    fn parcels_of(&self, things: &[Thrown]) -> Vec<Parcel> {
        let mut parcels: Vec<Parcel> = Vec::new();
        for t in things {
            let mut left = t.count;
            for slot in 0..BAG_SIZE {
                let there = self.bag.item(Slot::Bag(slot));
                if there.id != t.item.id || there.meta != t.item.meta || there.extra != t.item.extra {
                    continue;
                }
                let found = parcels.iter().position(|p| p.slot == slot);
                let taken = found.map_or(0, |i| parcels[i].count);
                let count = left.min(there.count.saturating_sub(taken));
                left -= count;
                match found {
                    Some(i) => parcels[i].count += count,
                    None if count > 0 => parcels.push(Parcel { slot, count }),
                    None => {}
                }
            }
        }
        parcels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_any_material() {
        assert_eq!(kind_in("any_sword"), Some("sword"));
        assert_eq!(kind_in("any_picks"), Some("pickaxe"));
        assert_eq!(kind_in("stone_sword"), None);
        assert!(is_of("sword", "iron_sword") && is_of("bow", "bow") && is_of("totem", "totem_of_undying"));
        assert!(!is_of("axe", "iron_pickaxe") && !is_of("bow", "crossbow"));
    }

    #[test]
    fn who_got_it_is_told_from_who_took_it() {
        assert_eq!(fate(Some(7), false, Some(7), 1), Fate::Theirs);
        assert_eq!(fate(Some(1), false, Some(7), 1), Fate::Ours);
        assert_eq!(fate(Some(9), false, Some(7), 1), Fate::Another);
        assert_eq!(fate(None, true, Some(7), 1), Fate::Lying);
        assert_eq!(fate(None, false, Some(7), 1), Fate::Gone);
        let pickups = Pickups::default();
        (0..Pickups::REMEMBERED as u64 + 3).for_each(|i| pickups.note(i, i + 100));
        assert_eq!((pickups.of(1), pickups.of(5)), (None, Some(105)), "only the latest are remembered");
    }

    #[test]
    fn a_hand_over_is_told_in_a_sentence_or_two() {
        assert_eq!(listed([("oak_log", 16), ("bread", 1), ("oak_log", 4)].into_iter()), "20 oak log, bread");
        let said = |o: Outcomes| report(&o);
        assert_eq!(said(Outcomes { theirs: "bread".into(), ..Default::default() }), "Here you go: bread.");
        let kept = |was_at_their_feet| said(Outcomes { kept: "16 oak log".into(), was_at_their_feet, ..Default::default() });
        assert_eq!(kept(false), "You didn't pick up 16 oak log, so I've kept it.");
        assert_eq!(kept(true), "You didn't pick up 16 oak log, so I've kept it. Is your bag full?");
        let lying = Some(("2 bread".into(), pos(1, 64, -3)));
        assert_eq!(said(Outcomes { lying, ..Default::default() }), "I couldn't get back 2 bread: it's at 1, 64, -3.");
        assert_eq!(said(Outcomes::default()), "I couldn't throw it to you. Come closer and ask again.");
    }

    #[test]
    fn a_give_order_says_what_is_wanted() {
        assert_eq!(Wanted::read("gear", 1), Wanted::Spare);
        assert_eq!(Wanted::read("all", 1), Wanted::All);
        assert_eq!(Wanted::read("any_sword", 1), Wanted::Kind("sword", 1));
        assert_eq!(Wanted::read("oak_log", 16), Wanted::Token("oak_log".into(), 16));
        assert_eq!(Wanted::read("any_sword", 1).told(), "my sword");
    }

    #[test]
    fn what_merged_into_a_pile_went_where_the_pile_went() {
        let logs = |count| Thrown { id: None, item: Item { id: 17, ..Default::default() }, name: "oak_log", count };
        let (mut theirs, mut others, mut missed) = (vec![logs(64)], Vec::new(), Vec::new());
        follow_the_piles(&mut theirs, &mut others, &mut missed, vec![logs(32)]);
        assert_eq!(told(&theirs), "96 oak log");
    }

    #[test]
    fn everything_leaves_one_weapon() {
        let names = ["stone_sword", "", "bread", "iron_axe", "iron_sword", "bow"];
        assert_eq!(all_but_a_weapon(&names), [0, 2, 3, 5]);
        assert_eq!(all_but_a_weapon(&["bow", "arrow"]), [1], "a bow when there's nothing else");
        assert_eq!(all_but_a_weapon(&["dirt", "iron_axe"]), [0], "an axe will do");
        assert!(all_but_a_weapon(&["", ""]).is_empty());
    }
}
