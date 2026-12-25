//! Duels: with whom, until when, and how to fight one opponent. Against several, see `outnumbered`.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde_json::json;

use super::Bot;
use super::bag::Slot;
use super::blasts::{Blasts, TOTEM, glance};
use super::carts::Carts;
use super::entities::LONG_AGO;
use super::fight::{ARROW_SPEED, Foe, SKILLED_REACH, SNEAK_SLOW, SWING_TICKS, behind_shield};
use super::food::meal_points;
use super::life::End;
use super::mace::Mace;
use super::pearls::Pearls;
use super::script::{Look, Step};
use super::senses::Tally;
use super::sentry::Post;
use super::survive::{Errand, HURT_START};
use super::tactics::{Kind, Tactics, swing_risk, tactics_for};
use super::walk::{flat, heading};
use crate::game::physics::EYE;
use crate::proto::{Vec3, vec3};

/// Ticks to get ready before a duel with a person starts.
const COUNTDOWN: i64 = 100;
/// The most a duel lasts, and one to the death.
const LENGTH: i64 = 2400;
const LONG_LENGTH: i64 = 6000;
/// Gives in at this health, so that nobody dies sparring.
const YIELD: f64 = 7.0;
/// Out of sight in a fight to the death: they have thirty seconds to turn up again.
const MISSING: i64 = 600;
/// The same for somebody who attacked the place we guard: then they've gone.
const GONE: i64 = 100;
/// With so little life left, the totem stays in our hand: it does nothing in the bag.
const FRAIL: f64 = 8.0;
/// A shield broken with an axe stays down for so many ticks.
const BROKEN_TICKS: i64 = 90;
/// A swing lowers a shield for so many ticks. An answer to one of theirs comes within so many.
const SHIELD_DOWN: i64 = 6;
const ANSWER: i64 = 4;
/// Two who both wait behind their shields never get anywhere. After so many ticks without harm to either, at least and at
/// most, one of us strikes anyway. Drawn anew each time, or both would do it at once. Once a duel has gone on for so long,
/// there's hardly any waiting left.
const LULL: RangeInclusive<i64> = 10..=35;
const SHORT_LULL: RangeInclusive<i64> = 0..=10;
const DRAGS_ON: i64 = 1200;
/// With crystals about, whoever strikes first mostly loses, so they get much longer to do it.
const CRYSTAL_LULL: RangeInclusive<i64> = 100..=300;
/// How long it takes someone to eat something.
const MEAL: i64 = 32;
/// Someone near us with their shield down is about to swing. How long we wait for that.
const LURE: i64 = 20;
/// The game takes them out for good if they're still down after so many ticks. A totem brings them back at once.
const DOWN_TICKS: i64 = 4;

/// Waiting for someone to swing first. `till` is drawn anew each time, so two who wait don't fall into step.
#[derive(Clone, Copy)]
struct Bait {
    id: u64,
    till: i64,
    seen: i64,
}

/// Nobody has been hurt for a while: what they have left, when we were last hurt, and until when that's all right.
#[derive(Clone, Copy, Default)]
struct Lull {
    left: f64,
    hurt: i64,
    till: i64,
}

/// Running after someone who keeps their distance or shoots.
#[derive(Clone, Copy)]
struct Chase {
    id: u64,
    seen: i64,
    /// The closest we've got, and when.
    best: f64,
    since: i64,
    at: Option<Vec3>,
    /// Since when they've been drawing their bow, and the last time they did.
    drawn: Option<i64>,
    began: Option<i64>,
    /// Until when their arrow may hit us.
    lands: i64,
    leapt: bool,
}

/// Someone's bow: the draw we've seen, and until when their last arrow may hit us.
#[derive(Clone, Copy)]
struct Bow {
    drew: Option<i64>,
    lands: i64,
}

pub struct Duel {
    /// Everyone still against us, and whom we're after now.
    names: RefCell<Vec<String>>,
    pub(super) name: RefCell<String>,
    starts: i64,
    /// The seconds last called out while counting down. None: there's no countdown.
    called: Cell<Option<i64>>,
    has_begun: Cell<bool>,
    pub(super) to_death: bool,
    /// It's no duel but someone who attacked us at the place we guard: only there, and with nothing that blows it up.
    pub(super) post: Option<Post>,
    /// The order it came with, by number.
    order: u64,
    /// When and where we last saw one of them.
    met: Cell<Option<(i64, Vec3)>>,
    tactics: RefCell<Arc<Tactics>>,
    /// How often they were near, how often with their shield up, and what that says.
    seen_near: Cell<(f64, f64)>,
    is_open: Cell<bool>,

    /// Since when we've been waiting behind the shield, and when we last were.
    pub(super) waiting: Cell<Option<i64>>,
    countered: Cell<i64>,
    /// Since when they've been in reach with their shield down.
    lured: Cell<Option<i64>>,
    /// When we last hit their raised shield, or they had it down.
    tapped: Cell<Option<i64>>,
    lull: Cell<Lull>,
    /// Ticks they've been hiding behind theirs.
    hiding: Cell<i64>,
    baited: Cell<Option<Bait>>,
    archer: Cell<Option<(u64, i64)>>,
    chase: Cell<Option<Chase>>,
    bows: RefCell<FxHashMap<u64, Bow>>,
    volleys: Cell<u32>,
    /// Strike whenever we can until then.
    pub(super) burst_until: Cell<i64>,
    /// Staying behind the shield since then, with this much health at best.
    pub(super) hide: Cell<Option<(i64, f64)>>,
    /// Whose turn it is to be finished off.
    pub(super) mark: Cell<Option<u64>>,
    /// We've done our drinking, or had no reason to.
    pub(super) is_prepared: Cell<bool>,
    pub(super) began: Cell<Option<i64>>,
    pub(super) way_out: Cell<Option<(f64, f64)>>,
    /// When we last threw what.
    pub(super) thrown: RefCell<FxHashMap<&'static str, i64>>,
    pub(super) blasts: Blasts,
    pub(super) mace: Mace,
    pub(super) carts: Carts,
    pub(super) pearls: Pearls,
}

impl Duel {
    fn new(names: Vec<String>, starts: i64, has_countdown: bool, to_death: bool, order: u64, tactics: Arc<Tactics>) -> Duel {
        Duel {
            name: RefCell::new(names.first().cloned().unwrap_or_default()),
            names: RefCell::new(names),
            starts,
            called: Cell::new(has_countdown.then_some(i64::MAX)),
            has_begun: Cell::default(),
            to_death,
            post: None,
            order,
            met: Cell::default(),
            tactics: RefCell::new(tactics),
            seen_near: Cell::default(),
            is_open: Cell::default(),
            waiting: Cell::default(),
            countered: Cell::new(LONG_AGO),
            lured: Cell::default(),
            tapped: Cell::default(),
            lull: Cell::default(),
            hiding: Cell::default(),
            baited: Cell::default(),
            archer: Cell::default(),
            chase: Cell::default(),
            bows: RefCell::default(),
            volleys: Cell::default(),
            burst_until: Cell::new(LONG_AGO),
            hide: Cell::default(),
            mark: Cell::default(),
            is_prepared: Cell::default(),
            began: Cell::default(),
            way_out: Cell::default(),
            thrown: RefCell::default(),
            blasts: Blasts::default(),
            mace: Mace::default(),
            carts: Carts::default(),
            pearls: Pearls::default(),
        }
    }

    pub fn tactics(&self) -> Arc<Tactics> {
        self.tactics.borrow().clone()
    }

    pub fn is_counting_down(&self, tick: i64) -> bool {
        self.starts > tick
    }

    pub fn is_against(&self, name: &str) -> bool {
        self.names.borrow().iter().any(|n| n == name)
    }

    pub(super) fn has_several(&self) -> bool {
        self.names.borrow().len() > 1
    }

    /// Counts how long someone has been hiding behind their shield.
    pub(super) fn note_hiding(&self, is_blocking: bool) -> i64 {
        self.hiding.set(if is_blocking && self.tactics().respect > 0 { self.hiding.get() + 1 } else { 0 });
        self.hiding.get()
    }

    /// Until when someone's arrow may hit us.
    pub(super) fn arrow_until(&self, id: u64) -> i64 {
        self.bows.borrow().get(&id).map_or(LONG_AGO, |b| b.lands)
    }
}

impl Bot {
    // ---- Agreeing on it ----

    /// Spars: to the death between bots, or until one of us is down to 7 health with a person, unless they say otherwise.
    /// People get a countdown first. Only with other bots of ours, or with whoever asks for it themselves.
    pub(super) fn order_duel(self: &Rc<Self>, args: &[&str], sender: &str) {
        let (asked, rule) = match args.split_last() {
            Some((&rule @ ("friendly" | "death"), names)) => (names, rule),
            _ => (args, ""),
        };
        let asked = if asked.is_empty() { &[sender][..] } else { asked };
        let mut foes: Vec<String> = Vec::new();
        for name in asked {
            let Some(p) = self.sparring_partner(name) else { return self.refuse_for_now(format!("I can't see {name}. They have to come closer.")) };
            if !foes.contains(&p.name) {
                foes.push(p.name);
            }
        }
        let is_bot = |n: &String| self.life.friends.include(n);
        if let Some(name) = foes.iter().find(|n| !is_bot(n) && *n != sender) {
            let prefix = &self.life.settings.command_prefix;
            return self.refuse(format!("I only spar with people who ask for it themselves. {name} can type {prefix}duel."));
        }
        if !self.life.settings.survival || !self.bag.ready.get() {
            return self.refuse_for_now("I am not ready yet. Ask again in a moment.");
        }
        self.stop_job();
        let has_people = !foes.iter().all(is_bot);
        let to_death = rule == "death" || !has_people && rule != "friendly";
        let starts = self.tick.get() + if has_people { COUNTDOWN } else { 0 };
        let tactics = tactics_for(Kind { several: foes.len() > 1, strong: self.is_strong(), open: false });
        self.say(format!(
            "Duel with {}: {}!{}",
            foes.join(" and "),
            if to_death { "to the death" } else { "first to 7 health loses" },
            if has_people { " Get ready." } else { "" }
        ));
        self.senses.tally.replace(Tally::default());
        self.survival.throwing.set(None);
        self.survival.fight.lower_bow();
        self.survival.duel.replace(Some(Rc::new(Duel::new(foes, starts, has_people, to_death, self.life.order(), tactics))));
    }

    /// Fights whoever attacked us at the place we guard.
    pub(super) fn take_on(&self, names: Vec<String>, post: Post) {
        // It belongs to no order: guarding goes on when it's over.
        const NO_ORDER: u64 = u64::MAX;
        let tactics = tactics_for(Kind { several: names.len() > 1, strong: self.is_strong(), open: false });
        self.senses.tally.replace(Tally::default());
        self.survival.throwing.set(None);
        self.survival.fight.lower_bow();
        let duel = Duel { post: Some(post), ..Duel::new(names, self.tick.get(), false, true, NO_ORDER, tactics) };
        self.survival.duel.replace(Some(Rc::new(duel)));
    }

    /// Whom we're sparring with.
    pub(super) fn duel_with(&self) -> Option<String> {
        self.survival.duel().map(|d| d.name.borrow().clone())
    }

    /// We've been told to stop.
    pub(super) fn stop_duel(&self) {
        self.survival.duel.take();
        self.survival.throwing.set(None);
    }

    fn log_result(&self, duel: &Duel, end: &str) {
        let mut result = json!({ "against": *duel.name.borrow(), "end": end, "health": (self.health.get() * 10.0).round() / 10.0, "absorption": self.absorption.get() });
        if let (Some(result), Ok(serde_json::Value::Object(tally))) = (result.as_object_mut(), serde_json::to_value(&*self.senses.tally.borrow())) {
            result.extend(tally);
        }
        self.log(format!("RESULT {result}"));
    }

    fn end_duel(&self, why: &str) {
        let Some(duel) = self.survival.duel.take() else { return };
        self.log_result(&duel, why);
        self.survival.throwing.set(None);
        self.survival.fight.stop();
        let (name, health) = (duel.name.borrow(), self.health.get().ceil());
        if duel.post.is_some() {
            if why != "won" {
                self.forget_raiders();
            }
            return self.log(format!("The fight with {name} is over: {why} (health {health})"));
        }
        self.life.conclude(
            duel.order,
            End::Done(match why {
                "won" => "Won.".into(),
                "yield" => "Lost.".into(),
                _ => format!("The fight is over: {why}."),
            }),
        );
        match why {
            // With a person there was a countdown. Between bots nobody needs to read who won, but giving in does count: the
            // other bot listens for that.
            "won" if duel.called.get().is_none() => self.log(format!("Duel won against {name} (health {health})")),
            "won" => self.announce(format!("Duel won against {name} (health {health})")),
            "yield" => self.announce(format!("I yield to {name}! (health {health})")),
            _ => self.announce(format!("Duel with {name} over: {why}. (health {health})")),
        }
    }

    /// We died in it.
    pub(super) fn lose_duel(&self) {
        if let Some(duel) = self.survival.duel.take() {
            self.log_result(&duel, "lost");
            self.forget_raiders();
            self.life.conclude(duel.order, End::Done("Lost.".into()));
        }
    }

    /// Another bot says when it gives in or thinks it's over.
    pub(super) fn hear_rival(&self, sender: &str, message: &str) {
        let Some(duel) = self.survival.duel() else { return };
        if duel.post.is_none() && !duel.has_several() && *duel.name.borrow() == sender && name_is!(message, r"^(I yield|Duel with .*over)") {
            self.survival.duel.take();
            self.survival.fight.stop();
            self.life.conclude(duel.order, End::Done("Won.".into()));
            self.log(format!("Duel won against {sender} with {:.1} health left", self.health.get()));
        }
    }

    // ---- Who's against us ----

    /// Everyone still against us in this duel, nearest first.
    pub(super) fn rivals(&self, duel: &Duel) -> Vec<Foe> {
        let me = self.position.get();
        let most = if duel.to_death { 160.0 } else { 48.0 };
        let players = self.players.borrow();
        let mut all: Vec<Foe> = players
            .iter()
            .filter(|p| !p.gone && duel.is_against(&p.name) && duel.post.is_none_or(|post| post.is_about(p.pos)))
            .filter_map(|p| {
                let id = p.id?;
                let at = vec3(p.pos.x, p.pos.y - EYE, p.pos.z);
                let o = self.senses.other(id).map(|o| o.clone()).unwrap_or_default();
                let towards_us = heading(me.x - p.pos.x, me.z - p.pos.z);
                let turned = p.yaw.is_some_and(|yaw| turn(yaw - towards_us).abs() > 100.0);
                let left = o.health + o.absorption;
                let foe = Foe {
                    id,
                    kind: "player",
                    at,
                    far: self.reach_to(at),
                    hit: o.hit,
                    held: o.held,
                    using: o.using,
                    blocking: o.blocking,
                    swung: o.swung,
                    broken: o.broken,
                    popped: o.popped,
                    left,
                    turned,
                };
                (o.health > 0.0 && foe.far < most).then_some(foe)
            })
            .collect();
        all.sort_by(|a, b| a.far.total_cmp(&b.far));
        all
    }

    /// The player to fight now, if we've agreed to spar with one.
    pub(super) fn rival(&self) -> Option<Foe> {
        let duel = self.survival.duel()?;
        let tick = self.tick.get();
        // We've been told to do something else.
        if duel.post.is_some() && duel.post != self.work.sentry.post() {
            self.end_duel("no longer on guard");
            return None;
        }
        if duel.is_counting_down(tick) {
            let left = (duel.starts - tick + 19) / 20;
            if duel.called.replace(Some(left)) != Some(left) {
                self.announce(format!("{left}..."));
            }
            return None;
        }
        if duel.called.get().is_some_and(|left| left != 0) {
            duel.called.set(Some(0));
            let health = self.health.get();
            self.announce(if health < HURT_START { format!("Fight! (I'm starting with {} health.)", health.ceil()) } else { "Fight!".into() });
        }
        if tick > duel.starts + if duel.to_death { LONG_LENGTH } else { LENGTH } {
            self.end_duel("time is up");
            return None;
        }
        if !duel.to_death && self.health.get() <= YIELD {
            self.end_duel("yield");
            return None;
        }
        // Whoever has gone down is out of it, also once they're back on their feet. But someone last seen dead who has come
        // back since doesn't count as beaten before we've started.
        let is_first = !duel.has_begun.replace(true);
        duel.names.borrow_mut().retain(|name| {
            let Some(id) = self.player_in_view(name).and_then(|p| p.id) else { return true };
            self.senses.note(id, |o| {
                if is_first && o.health <= 0.0 {
                    o.health = 20.0;
                }
                o.down = (o.health <= 0.0).then(|| o.down.unwrap_or(tick));
                o.down.is_none_or(|since| tick - since < DOWN_TICKS)
            })
        });
        if duel.names.borrow().is_empty() {
            self.end_duel("won");
            return None;
        }
        let me = self.position.get();
        let busy = duel.tactics().pick_busy;
        let name_of = |id: u64| self.players.borrow().iter().find(|p| p.id == Some(id)).map(|p| p.name.clone()).unwrap_or_default();
        // The nearest, or a weak one not much further off. Doesn't keep changing, and one who's busy with someone else is
        // the cheap one to go for.
        let cost = |f: &Foe| {
            flat(f.at, me) + f.left * 0.15 - if *duel.name.borrow() == name_of(f.id) { 1.5 } else { 0.0 } - if f.turned { busy } else { 0.0 }
        };
        let Some(foe) = self.rivals(&duel).into_iter().min_by(|a, b| cost(a).total_cmp(&cost(b))) else {
            let patience = if duel.post.is_some() { GONE } else { MISSING };
            if !duel.to_death || duel.met.get().is_some_and(|m| tick - m.0 > patience) {
                self.end_duel(if duel.post.is_some() { "they've gone" } else { "time is up" });
            }
            return None;
        };
        duel.met.set(Some((tick, foe.at)));
        let name = name_of(foe.id);
        if *duel.name.borrow() != name {
            duel.name.replace(name);
            self.survival.fight.lower_bow();
        }
        Some(foe)
    }

    /// They leapt or ran out of view: over to where we last saw them, rather than standing about until time is up.
    pub(super) fn seek_rival(&self) -> Option<Step> {
        let duel = self.survival.duel().filter(|d| d.to_death)?;
        let (when, at) = duel.met.get()?;
        if self.tick.get() - when < 5 || flat(at, self.position.get()) < 3.0 {
            return None;
        }
        self.charge(at, self.face(vec3(at.x, at.y + 1.0, at.z)), true)
    }

    // ---- The fight ----

    /// How to fight depends on the fight: how many are after us, whether we have potions, and how they use their shields.
    /// That shows within seconds from how much of the time these are up near us.
    fn read_manner(&self, duel: &Duel) {
        let (mut near, mut up) = duel.seen_near.get();
        for f in self.rivals(duel).iter().filter(|f| f.far < 5.0) {
            near += 1.0;
            up += f64::from(u8::from(f.blocking));
        }
        if near > 400.0 {
            near /= 2.0;
            up /= 2.0;
        }
        duel.seen_near.set((near, up));
        let was = duel.is_open.get();
        let is_open = if near < 30.0 { was } else { up / near < if was { 0.2 } else { 0.1 } };
        if duel.is_open.replace(is_open) != is_open {
            duel.tactics.replace(tactics_for(Kind { several: duel.has_several(), strong: self.is_strong(), open: is_open }));
        }
    }

    pub(super) fn fight_rival(self: &Rc<Self>, foe: Foe) -> Step {
        let Some(duel) = self.survival.duel() else { return Step::default() };
        self.read_manner(&duel);
        self.begin_fight(&foe);
        self.mind_lull(&duel, &foe);
        if duel.to_death {
            self.ready_off_hand(&duel);
            // The totems at hand are used up: more from the bag.
            if self.tick.get() % 10 == 0 && self.bag.has(TOTEM).is_some_and(|slot| slot >= 9) {
                self.ready_kit();
            }
        }
        let is_busy = self.survival.is_eating() || self.survival.throwing.get().is_some() || self.survival.fight.drawing_since().is_some();
        let is_free = duel.is_all_out() && !is_busy;
        let is_down = is_free && !duel.mace.is_in_air() && duel.post.is_none();
        let glimpse = if is_down { self.mind_crystals(&duel.blasts, &foe).or_else(|| self.place_cart(&duel.carts, &foe)) } else { None };
        let own = self.pearl_back(&duel.pearls).or_else(|| if is_free { self.special_way(&duel, &foe) } else { None });
        let step = own.unwrap_or_else(|| self.duel_step(&duel, foe));
        let stays_low = duel.is_all_out() && !self.is_restless(&duel) && foe.far < 4.5 && self.bag.has("end_crystal").is_some();
        glance(self.spanned(&duel, step), glimpse, stays_low)
    }

    /// The ways to fight that need something special, for whoever has it. None: the usual way.
    fn special_way(&self, duel: &Duel, foe: &Foe) -> Option<Step> {
        let mace = self.mace_step(duel, foe);
        if duel.post.is_some() {
            return mace;
        }
        mace.or_else(|| self.brace(duel, foe))
            .or_else(|| self.shoot_cart(&duel.carts, foe))
            .or_else(|| self.pearl_after(&duel.pearls, duel, foe))
    }

    /// Whether the next blow might be the last, with our only totem in the hand we fight with.
    pub(super) fn is_frail(&self) -> bool {
        self.health.get() + self.absorption.get() <= FRAIL && self.bag.name_in(Slot::Offhand) != TOTEM && self.bag.has(TOTEM).is_some()
    }

    /// One smash of a mace can take all our health, whatever the other hand is busy with, and no shield stops it. So then a
    /// totem goes in the off hand, and a new one as soon as it's used. The same once we've no shield left, and while we eat:
    /// that keeps the other hand busy, and a shield down.
    fn ready_off_hand(&self, duel: &Duel) {
        let last = |what| self.bag.items().iter().rposition(|i| self.bag.name_of(i) == what);
        let there = self.bag.name_in(Slot::Offhand);
        let has_mace = self.bag.has("mace").is_some() || duel.mace.is_feared();
        let has_shield = there == "shield" || last("shield").is_some();
        let wanted =
            if (has_mace || !has_shield || self.survival.is_eating()) && (there == TOTEM || last(TOTEM).is_some()) { TOTEM } else { "shield" };
        if there != wanted
            && let Some(slot) = last(wanted)
        {
            self.move_item(Slot::Bag(slot), Slot::Offhand, format!("{wanted} in the off hand"));
        }
    }

    fn duel_step(self: &Rc<Self>, duel: &Duel, foe: Foe) -> Step {
        let s = duel.tactics();
        // What matters is the nearest, not who we were after.
        let foe = if duel.to_death && duel.has_several() { self.rivals(duel).first().copied().unwrap_or(foe) } else { foe };
        if duel.to_death
            && let Some(step) = self.see_to_health(duel, foe)
        {
            return step;
        }
        if foe.far > 4.6
            && let Some(archer) = self.incoming(duel)
        {
            self.survival.fight.lower_bow();
            self.hold_ready(Some(duel));
            let look = self.face(archer.chest());
            let way = self.charge(foe.at, look, false).unwrap_or_default();
            return Step { jump: way.jump, ..behind_shield(look, way.push) };
        }
        // Only who is near enough to join in makes it several. One near and the rest far off is a duel.
        let mut near = self.rivals(duel);
        near.retain(|f| f.far <= s.many_at);
        if near.len() > 1 {
            return self.outnumbered(duel, &near);
        }
        self.survival.eating.take();
        if let Some(step) = self.run_down(duel, &foe) {
            return step;
        }
        if !(s.rush && self.bag.has_shield())
            && let Some(step) = self.shoot(&foe, Some(duel), false)
        {
            return step;
        }
        self.ready_weapon();
        self.hold_ready(Some(duel));
        self.close_combat(foe, Some(duel))
    }

    // ---- Shields ----

    /// Until when to wait for them this time.
    fn next_lull(&self, duel: &Duel) -> i64 {
        let tick = self.tick.get();
        let has_crystals = self.bag.has("end_crystal").is_some() || duel.blasts.are_expected(tick);
        tick + rand::random_range(match tick - duel.starts > DRAGS_ON {
            _ if has_crystals => CRYSTAL_LULL,
            true => SHORT_LULL,
            false => LULL,
        })
    }

    /// Notices when one of us has been hurt: then there's no need to force anything for a while.
    fn mind_lull(&self, duel: &Duel, foe: &Foe) {
        let (hurt, lull) = (self.senses.hurt.get(), duel.lull.get());
        let is_over = lull.till == 0 || foe.left < lull.left || hurt != lull.hurt;
        let till = if is_over { self.next_lull(duel) } else { lull.till };
        duel.lull.set(Lull { left: foe.left, hurt, till });
    }

    /// It's a standoff, and up to us to end it.
    pub(super) fn is_restless(&self, duel: &Duel) -> bool {
        duel.is_all_out() && duel.post.is_none() && self.tick.get() > duel.lull.get().till
    }

    /// The slot of an axe to break a shield with, if theirs is up and we haven't just broken it.
    pub(super) fn axe_for(&self, duel: &Duel, foe: &Foe) -> Option<usize> {
        if !duel.tactics().axe || !foe.blocking || self.is_broken(foe) {
            return None;
        }
        (1..9).find(|&i| self.bag.name_in(Slot::Bag(i)).ends_with("_axe"))
    }

    pub(super) fn is_broken(&self, foe: &Foe) -> bool {
        self.tick.get() - foe.broken < BROKEN_TICKS
    }

    /// They have just swung, so their shield is down for a moment.
    pub(super) fn has_spent_swing(&self, duel: &Duel, foe: &Foe) -> bool {
        let s = duel.tactics();
        s.bait > 0 && foe.has_swung_within(s.bait_for, self.tick.get())
    }

    /// Their shield is up and so is ours: lets them swing first, for a while.
    pub(super) fn is_baiting(&self, duel: &Duel, foe: &Foe) -> bool {
        let (tick, s) = (self.tick.get(), duel.tactics());
        if s.bait == 0 || !self.bag.has_shield() {
            return false;
        }
        if !foe.blocking || self.axe_for(duel, foe).is_some() || self.is_broken(foe) || self.has_spent_swing(duel, foe) {
            duel.baited.set(None);
            return false;
        }
        let last = duel.baited.get().filter(|b| b.id == foe.id && tick - b.seen <= 12 && self.survival.fight.last_attack.get() <= b.seen);
        let till = last.map_or_else(|| tick + rand::random_range(0..=s.bait), |b| b.till);
        duel.baited.set(Some(Bait { id: foe.id, till, seen: tick }));
        tick < till
    }

    /// On the way up after a block: a moment later the same blow does half as much again.
    pub(super) fn is_climbing(&self, s: &Tactics) -> bool {
        s.hop_wait > 0 && !self.on_ground() && !self.is_falling() && self.tick.get() - self.senses.blocked.get() <= s.hop_wait
    }

    /// Whether we'd likely be hit while our shield is down after a swing.
    pub(super) fn is_too_risky(&self, s: &Tactics, foes: &[Foe]) -> bool {
        if s.dare <= 0.0 || self.was_hurt(4) {
            return false;
        }
        let is_falling = !self.on_ground() && self.is_falling();
        let tick = self.tick.get();
        swing_risk(foes.iter().map(|f| (tick - f.swung, f.far, f.blocking))) > s.dare * if is_falling { s.dare_fall } else { 1.0 }
    }

    /// One against one, a raised shield stops everything, and each swing opens our own for a moment. So whoever swings first
    /// gets hurt: lets them, answers while theirs is down, and is out of reach by the time they can swing again.
    fn riposte(self: &Rc<Self>, duel: &Duel, foe: &Foe, look: Look) -> Option<Step> {
        let (fight, tick, s) = (&self.survival.fight, self.tick.get(), duel.tactics());
        // Without a shield we'd only stand off out of reach. A guard is there to drive them away, so it goes in.
        let goes_in = duel.post.is_some() && !self.bag.has_shield();
        if duel.has_several() || foe.far > s.counter_gap || goes_in {
            duel.lured.set(None);
            return None;
        }
        let is_eating = self.is_eating_up(foe);
        if is_eating && foe.far > s.near {
            if foe.far <= SKILLED_REACH && foe.can_be_hurt(tick) && self.can_see(foe.at) {
                self.attack(foe, Some(duel));
            }
            if let Some(step) = self.charge(foe.at, look, true) {
                return Some(step);
            }
        }
        if tick - fight.last_attack.get() < SHIELD_DOWN && !is_eating {
            return Some(self.draw_back(foe, look));
        }
        let is_in_reach = foe.far <= SKILLED_REACH && foe.can_be_hurt(tick) && self.can_see(foe.at);
        let is_shut = self.is_shielded(foe) && self.axe_for(duel, foe).is_none();
        // Their shield is down, but they've yet to swing: any moment now.
        let lured = duel.lured.get().filter(|_| is_in_reach && !is_shut).unwrap_or(tick);
        duel.lured.set((is_in_reach && !is_shut).then_some(lured));
        let is_harmless = !self.bag.has_shield() || foe.using.is_some() || foe.turned || self.is_broken(foe) || tick - lured >= LURE;
        if is_in_reach && !is_shut && (is_harmless || foe.has_swung_within(ANSWER, tick)) && !self.is_climbing(&s) {
            duel.lured.set(None);
            duel.waiting.set(Some(tick));
            self.attack(foe, Some(duel));
            return Some(self.draw_back(foe, look));
        }
        if self.is_restless(duel) {
            // Our swing opens our own shield too, so away again at once.
            if is_in_reach && !self.is_climbing(&s) {
                duel.lull.set(Lull { till: self.next_lull(duel), ..duel.lull.get() });
                self.attack(foe, Some(duel));
                return Some(self.draw_back(foe, look));
            }
            // Obsidian may be in the way: over it, or round it.
            if (foe.far > SKILLED_REACH || !self.can_see(foe.at))
                && let Some(way) = self.charge(foe.at, look, true)
            {
                return Some(Step { jump: way.jump, ..behind_shield(look, way.push) });
            }
        }
        let waiting = duel.waiting.get().filter(|_| tick - duel.countered.get() <= 20).unwrap_or(tick);
        duel.waiting.set(Some(waiting));
        duel.countered.set(tick);
        if tick - waiting > s.patience {
            return None;
        }
        let me = self.position.get();
        // With our shield worn out, out of reach is the only place to wait.
        let near = if self.bag.has_shield() { s.near } else { SKILLED_REACH + 0.4 };
        let push = ((foe.far - near) * 1.5).clamp(-1.0, 1.0) / foe.far.max(0.1);
        let push = self.safe_push((foe.at.x - me.x) * push, (foe.at.z - me.z) * push);
        // Down in a hole, or up on something.
        if push.is_none()
            && foe.far > SKILLED_REACH
            && let Some(step) = self.travel_to(Errand::Mob(foe.id), foe.at)
        {
            return Some(Step { look: Some(look), ..step });
        }
        if !self.bag.has_shield() {
            return Some(Step { push, ..Step::look(look) });
        }
        let jump = foe.far < s.hop2 && self.on_ground() && !self.has_low_ceiling();
        Some(Step { jump, ..behind_shield(look, push) })
    }

    /// They can't block or strike while they eat, nor for a moment after.
    pub(super) fn is_eating_up(&self, foe: &Foe) -> bool {
        let has_begun = foe.using.is_some_and(|since| self.tick.get() - since < MEAL);
        has_begun && (foe.held.contains("apple") || meal_points(foe.held) > 0.0)
    }

    /// The shield is down after a swing: away from them for that long.
    fn draw_back(&self, foe: &Foe, look: Look) -> Step {
        let me = self.position.get();
        let to = vec3(2.0 * me.x - foe.at.x, me.y, 2.0 * me.z - foe.at.z);
        self.charge(to, look, true)
            .map_or_else(|| behind_shield(look, None), |way| Step { look: way.push.map(|(x, z)| Look { yaw: heading(x, z), pitch: 0.0 }), ..way })
    }

    /// Behind the shield: lets them hit it, then strikes before they can swing again. A swing lowers it for 6 ticks, and
    /// they need 10.
    pub(super) fn counter(self: &Rc<Self>, duel: &Duel, foe: &Foe, target: Option<&Foe>, look: Look) -> Option<Step> {
        let (fight, tick, s) = (&self.survival.fight, self.tick.get(), duel.tactics());
        if !duel.has_several() {
            return self.riposte(duel, foe, look);
        }
        if !self.bag.has_shield() || foe.far > s.counter_gap {
            duel.waiting.set(None);
            return None;
        }
        // Off doing something else in between: the wait starts again.
        let waiting = duel.waiting.get().filter(|_| tick - duel.countered.get() <= 20).unwrap_or(tick);
        duel.waiting.set(Some(waiting));
        duel.countered.set(tick);
        let ready = target.filter(|t| t.can_be_hurt(tick) && self.can_see(t.at));
        let can_axe = |t: &Foe| s.axe && (self.axe_for(duel, t).is_some() || s.axe_press && self.is_broken(t));
        let is_open = tick - self.senses.blocked.get() <= s.hit_block
            || self.was_hurt(s.hit_hurt)
            || s.punish > 0 && target.is_some_and(|t| t.has_swung_within(s.punish, tick))
            || ready.is_some_and(can_axe);
        let swings = ready.is_some_and(|t| (is_open || self.has_spent_swing(duel, t)) && !self.is_baiting(duel, t));
        let tapped = duel.tapped.get().filter(|_| foe.blocking).unwrap_or(tick);
        let taps = s.tap > 0 && foe.blocking && tick - tapped >= s.tap && ready.is_some_and(|t| !self.is_baiting(duel, t));
        duel.tapped.set(Some(if taps { tick } else { tapped }));
        if !is_open && !taps && tick - waiting > s.patience {
            return None;
        }
        if (swings || taps)
            && !self.is_climbing(&s)
            && !self.is_too_risky(&s, &self.rivals(duel))
            && let Some(target) = ready
        {
            duel.waiting.set(Some(tick));
            self.attack(target, Some(duel));
        }
        if s.flank > 0.0
            && let Some(round) = self.flank_step(duel, foe)
        {
            return Some(Step { look: Some(look), ..round });
        }
        let me = self.position.get();
        let far = if foe.far == 0.0 { 1.0 } else { foe.far };
        let (tx, tz) = ((foe.at.x - me.x) / far, (foe.at.z - me.z) / far);
        // Circles a raised shield with ours down, until they come out from behind it.
        if s.dance > 0.0 && foe.blocking && !is_open && foe.far > s.dance - 1.2 {
            let go = (foe.far - s.dance).clamp(-1.0, 1.0);
            if tick % 31 == 0 && rand::random() {
                fight.turn_round();
            }
            for side in [fight.side.get(), -fight.side.get()] {
                let (x, z) = (tx * go - tz * s.dance_turn * side, tz * go + tx * s.dance_turn * side);
                if self.is_safe_way(x, z) {
                    fight.side.set(side);
                    return Some(Step { push: Some((x, z)), ..Step::look(look) });
                }
            }
        }
        let push = ((foe.far - s.near) * 1.5).clamp(-1.0, 1.0);
        let jump = foe.far < s.hop2 && self.on_ground() && !self.has_low_ceiling();
        Some(Step { jump, ..behind_shield(look, self.safe_push(tx * push, tz * push)) })
    }

    /// A shield covers all of the half we face: turns away from the nearest just so far that the next one is in it too.
    /// Whoever has their bow out goes before someone who only stands there.
    fn spanned(&self, duel: &Duel, step: Step) -> Step {
        let (tick, span) = (self.tick.get(), duel.tactics().span);
        let Some(look) = step.look.filter(|_| span > 0.0 && step.sneak && self.survival.fight.last_attack.get() != tick) else { return step };
        let foes = self.rivals(duel);
        let me = self.position.get();
        let to = |f: &Foe| heading(f.at.x - me.x, f.at.z - me.z);
        let Some((first, rest)) = foes.split_first() else { return step };
        let from = to(first);
        let is_unarmed = |f: &Foe| f.held != "bow" && tick > duel.arrow_until(f.id);
        let next = rest.iter().filter(|f| f.far < 24.0 && turn(to(f) - from).abs() < 2.0 * span).min_by_key(|f| is_unarmed(f));
        let Some(off) = next.map(|f| turn(to(f) - from)).filter(|off| off.abs() > span) else { return step };
        let yaw = turn(from + off.signum() * (off.abs() - span));
        Step { look: Some(Look { yaw, ..look }), ..step }
    }

    // ---- Friends on the same target ----

    fn friends_near(&self, duel: &Duel) -> Vec<Vec3> {
        self.company(5.0).into_iter().filter(|p| !duel.is_against(&p.name) && self.life.friends.include(&p.name)).map(|p| p.pos).collect()
    }

    /// Friends fighting the same one: the nearest to it holds the front, the other goes round behind it.
    fn flank_step(&self, duel: &Duel, foe: &Foe) -> Option<Step> {
        let (me, s, d) = (self.position.get(), duel.tactics(), foe.far);
        if d < 0.1 {
            return None;
        }
        let mates = self.friends_near(duel).into_iter().map(|p| (p, flat(p, foe.at))).filter(|m| m.1 < 7.0 && m.1 > 0.1 && m.1 <= d);
        let (mate, away) = mates.min_by(|a, b| a.1.total_cmp(&b.1))?;
        let (ax, az) = ((mate.x - foe.at.x) / away, (mate.z - foe.at.z) / away);
        let (bx, bz) = ((me.x - foe.at.x) / d, (me.z - foe.at.z) / d);
        if ax * bx + az * bz < s.flank.to_radians().cos() {
            return None; // far enough round
        }
        let side = if ax * bz - az * bx >= 0.0 { 1.0 } else { -1.0 };
        let out = ((d - s.flank_at) * 1.5).clamp(-1.0, 1.0);
        let push = [side, -side].into_iter().find_map(|t| self.safe_push(-bz * t - bx * out, bx * t - bz * out))?;
        let behind_shield = d < 4.2 && self.bag.has_shield();
        Some(Step {
            push: Some(push),
            sneak: behind_shield,
            sprint: !behind_shield,
            slow: if behind_shield { SNEAK_SLOW } else { 1.0 },
            ..Default::default()
        })
    }

    /// The way to the target, bent away from where our friends are.
    pub(super) fn round_from_friends(&self, duel: &Duel, target: Vec3, to: (f64, f64)) -> (f64, f64) {
        let mut sides = 0;
        for p in self.friends_near(duel) {
            let (x, z, far) = (p.x - target.x, p.z - target.z, flat(p, target));
            if (0.1..=6.0).contains(&far) && (-to.0 * x - to.1 * z) / far > -0.3 {
                sides += if -to.0 * z + to.1 * x >= 0.0 { 1 } else { -1 };
            }
        }
        if sides == 0 {
            return to;
        }
        let k = 0.9 * f64::from(sides).signum();
        let (x, z) = (to.0 - to.1 * k, to.1 + to.0 * k);
        (x / x.hypot(z), z / x.hypot(z))
    }

    // ---- Bows ----

    /// Someone whose arrow is about to be here: from when they've nearly drawn until it has flown.
    pub(super) fn incoming(&self, duel: &Duel) -> Option<Foe> {
        let (tick, s) = (self.tick.get(), duel.tactics());
        if s.volley_cover == 0 || !self.bag.has_shield() {
            return None;
        }
        let foes = self.rivals(duel);
        if foes.len() == 1 && duel.volleys.get() >= s.volley_max {
            return None;
        }
        let mut worst = None;
        let mut bows = duel.bows.borrow_mut();
        for f in foes.into_iter().filter(|f| f.far >= 5.0) {
            let bow = bows.entry(f.id).or_insert(Bow { drew: None, lands: LONG_AGO });
            let mut is_due = false;
            if let (true, Some(since)) = (f.held == "bow", f.using) {
                bow.drew = Some(since);
                is_due = tick - since >= s.volley_cover;
            } else if let Some(drew) = bow.drew.take()
                && tick - drew >= 8
            {
                duel.volleys.set(duel.volleys.get() + 1);
                bow.lands = tick + (f.far / ARROW_SPEED).ceil() as i64 + 3;
            }
            if (is_due || tick <= bow.lands) && worst.is_none() {
                worst = Some(f);
            }
        }
        worst
    }

    /// They keep their distance, or shoot: gets to them.
    fn run_down(self: &Rc<Self>, duel: &Duel, foe: &Foe) -> Option<Step> {
        let (fight, tick, s, d) = (&self.survival.fight, self.tick.get(), duel.tactics(), foe.far);
        let me = self.position.get();
        let new = Chase { id: foe.id, seen: tick, best: d, since: tick, at: None, drawn: None, began: None, lands: LONG_AGO, leapt: false };
        let mut c = duel.chase.get().filter(|c| c.id == foe.id && tick - c.seen < 40).unwrap_or(new);
        c.seen = tick;
        let pace = c.at.map_or(0.0, |at| flat(at, me));
        c.at = Some(me);
        if d < c.best - 1.0 {
            c.best = d;
            c.since = tick;
        }
        let is_stuck = tick - c.since > s.back;
        let has_bow = foe.held == "bow";
        // Running from us, or busy with their bow: no reason to wait behind the shield. But only someone who shoots. Backing
        // off with a sword is how two of them draw us in.
        if foe.is_drawing() {
            duel.archer.set(Some((foe.id, tick)));
        }
        let is_archer = duel.archer.get().is_some_and(|(id, at)| id == foe.id && tick - at < 200);
        let (mx, mz) = fight.motion_of(foe.id);
        let fleeing = (mx * (foe.at.x - me.x) + mz * (foe.at.z - me.z)) / if d == 0.0 { 1.0 } else { d };
        // Someone swinging at us is no runaway: it's our own hit or shield that throws them back.
        let fights = s.steady && !has_bow && (foe.has_swung_within(30, tick) || tick - foe.hit <= 15 || tick - self.senses.blocked.get() <= 15);
        let is_prey = is_archer && !fights && !foe.blocking && (fleeing > 0.12 || foe.is_drawing());
        // Just out of reach and not getting closer: an arrow in the back.
        let shoots_back = is_stuck && fleeing > 0.12 && d > SKILLED_REACH + 0.2;
        let look = self.face(foe.chest());
        if is_prey && d < 4.5 && !shoots_back {
            fight.lower_bow();
            self.hold_ready(Some(duel));
            if d <= SKILLED_REACH && foe.can_be_hurt(tick) && tick - fight.last_attack.get() >= SWING_TICKS && self.can_see(foe.at) {
                self.attack(foe, Some(duel));
            }
            if let Some(step) = self.charge(vec3(foe.at.x + mx * 3.0, foe.at.y, foe.at.z + mz * 3.0), look, true) {
                duel.chase.set(Some(c));
                let jump = step.jump || d > 3.0 && self.on_ground() && !self.has_low_ceiling();
                return Some(Step { jump, ..step });
            }
        }
        // They may have put the bow away, but the arrow is on its way.
        let is_coming = is_archer && tick <= c.lands;
        if d < 4.5 && !shoots_back || !has_bow && !is_stuck && !is_prey && !is_coming {
            c.drawn = None;
            duel.chase.set((d >= 4.5).then_some(c));
            fight.lower_bow();
            return None;
        }
        // When their arrow can be here: from nearly drawn until it has had time to fly. On a real server that's later than
        // its speed says, more so from far.
        if foe.is_drawing() {
            c.drawn = foe.using;
            c.began = foe.using;
        } else if let Some(drawn) = c.drawn.take()
            && tick - drawn >= 8
        {
            let flight = (d / ARROW_SPEED * if s.lands_late > 0 { 1.5 } else { 1.0 }).ceil() as i64 + s.lands_late;
            c.lands = tick + flight + if is_archer { 3 } else { 2 };
        }
        let drawn = c.drawn.map(|at| tick - at);
        // An arrow takes its time to fly: the further off, the later we need the shield.
        let from = s.up_at + (d / ARROW_SPEED).floor() as i64;
        if self.senses.blocked.get() > c.began.unwrap_or(tick) {
            c.lands = LONG_AGO; // that was it
        }
        let is_due = drawn.is_some_and(|t| (from..=from + s.up_max).contains(&t)) || tick <= c.lands;
        // Their arrow would be here before ours is away and the shield up again: lets ours go.
        if is_archer
            && let (Some(ours), Some(theirs)) = (fight.drawing_since(), drawn)
            && (28 - (tick - ours)) as f64 > (20 - theirs) as f64 + d / ARROW_SPEED
        {
            fight.lower_bow();
        }
        let is_late = is_archer && fight.drawing_since().is_none() && drawn.is_some();
        if is_due && self.bag.has_shield() && fight.drawing_since().is_none() {
            self.hold_ready(Some(duel));
            let way = self.charge(foe.at, look, false);
            // Leaps into it: sneaking costs hardly any speed in the air, and the shield is up before we land.
            let leaps = !c.leapt && d > s.air_cover && self.on_ground() && !self.has_low_ceiling();
            c.leapt = true;
            duel.chase.set(Some(c));
            return Some(match way {
                Some(way) if leaps => Step { jump: true, ..way },
                way => {
                    let way = way.unwrap_or_default();
                    Step { jump: way.jump, ..behind_shield(look, way.push) }
                }
            });
        }
        c.leapt = false;
        // We don't get any closer: an arrow in the back then.
        if is_stuck && !is_late {
            let shots = self.senses.tally.borrow().shots;
            let shot = self.shoot(foe, Some(duel), shoots_back);
            if self.senses.tally.borrow().shots != shots {
                c.since = tick;
                c.best = d;
            }
            if shot.is_some() {
                duel.chase.set(Some(c));
                return shot;
            }
        }
        duel.chase.set(Some(c));
        fight.lower_bow();
        self.hold_ready(Some(duel));
        let ahead = s.lead.min(d);
        let to = vec3(foe.at.x + mx * ahead, foe.at.y, foe.at.z + mz * ahead);
        let straight = if self.can_see(foe.at) { self.charge(to, look, true) } else { None };
        let step = straight.or_else(|| self.travel_to(Errand::Mob(foe.id), foe.at))?;
        let has_time = !is_archer || pace > 0.2 && drawn.is_none_or(|t| from - t > 11);
        let jump = step.jump || self.on_ground() && d > 5.0 && has_time && !self.has_low_ceiling();
        Some(Step { look: Some(look), sprint: true, jump, ..step })
    }
}

/// An angle between -180 and 180 degrees.
pub(super) fn turn(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_stay_within_half_a_turn() {
        assert_eq!(turn(190.0), -170.0);
        assert_eq!(turn(-190.0), 170.0);
        assert_eq!(turn(720.0), 0.0);
    }
}
