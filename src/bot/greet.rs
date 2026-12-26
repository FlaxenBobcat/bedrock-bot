//! Good manners: waves to players who turn up, walks over to those we know, and crouches and jumps along with whoever
//! does that in front of us. Only while there's nothing else to do, and never with other bots.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rustc_hash::FxHashMap;

use super::Bot;
use super::entities::{LONG_AGO, Player};
use super::script::{Look, Step, turn, wait, within};
use super::walk::{distance, feet_of, flat, heading};
use crate::path::router::Goal;
use crate::proto::{Vec3, send};

/// The wave that everyone in the game has, and how many ticks it takes.
const WAVE: &str = "4c8ae710-df2e-47cd-814d-cc7bf21a3d67";
const WAVE_TICKS: u32 = 60;
/// This close we wave, and from this far we walk over to somebody we know.
const HELLO: f64 = 8.0;
const COME_OVER: f64 = 32.0;
/// How near we go, and how long that may take.
const CLOSE: f64 = 3.0;
const WALK: u32 = 400;
/// Somebody who was away for this long is greeted again, and walked over to again.
const AWAY: i64 = 1200;
const LONG_AWAY: i64 = 6000;
/// So many of us walk over at once. The rest wave.
const PARTY: usize = 2;
const PARTY_OVER: Duration = Duration::from_secs(60);
/// How near somebody has to be for us to do as they do, and how squarely they face us, in degrees.
const PLAY: f64 = 6.0;
const FACING: f64 = 40.0;
/// We're a little behind them, in ticks.
const BEHIND: i64 = 5;
/// Off the ground by this much, at the same spot, is a jump.
const RISE: f64 = 0.4;
/// How long we go on crouching with them.
const TIRED: i64 = 200;

/// Who has just walked over to whom: the server, the player, the bot and when.
static PARTIES: Mutex<Vec<(String, String, String, Instant)>> = Mutex::new(Vec::new());

/// Whether there's room for one more to walk over to somebody.
fn joins(server: &str, player: &str, bot: &str) -> bool {
    let mut all = PARTIES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|p| p.3.elapsed() < PARTY_OVER);
    let is_full = all.iter().filter(|p| p.0 == server && p.1 == player && p.2 != bot).count() >= PARTY;
    if !is_full {
        all.push((server.into(), player.into(), bot.into(), Instant::now()));
    }
    !is_full
}

/// What somebody in front of us does, that we do a little later.
#[derive(Clone, Copy, Default)]
struct Mirror {
    who: i64,
    /// Where they stood last, on the ground.
    ground: Vec3,
    is_down: bool,
    /// When they last crouched or stood up, and when they jumped.
    changed: i64,
    jumped: Option<i64>,
}

impl Mirror {
    fn of(who: i64, at: Vec3, tick: i64) -> Mirror {
        Mirror { who, ground: at, is_down: false, changed: tick - TIRED, jumped: None }
    }

    /// Takes note of what they do in this tick.
    fn see(&mut self, at: Vec3, is_down: bool, tick: i64) {
        if is_down != self.is_down {
            (self.is_down, self.changed) = (is_down, tick);
        }
        let is_same_spot = flat(at, self.ground) < 0.5;
        if is_same_spot && at.y - self.ground.y > RISE {
            if self.jumped.is_none() {
                self.jumped = Some(tick);
            }
        } else {
            self.ground = at;
        }
    }

    /// Whether we crouch now, and whether we jump.
    fn answer(&mut self, tick: i64) -> (bool, bool) {
        let since = tick - self.changed;
        let is_down = if since < BEHIND { !self.is_down && since > 0 } else { self.is_down && since < TIRED };
        let is_up = self.jumped.is_some_and(|t| tick - t >= BEHIND);
        if is_up {
            self.jumped = None;
        }
        (is_down, is_up)
    }
}

#[derive(Default)]
pub struct Memory {
    /// When we last saw somebody near, by unique id, and when we last walked over to them.
    seen: RefCell<FxHashMap<i64, i64>>,
    visited: RefCell<FxHashMap<i64, i64>>,
    mirror: Cell<Option<Mirror>>,
}

impl Bot {
    /// Whether somebody looks our way.
    fn is_facing_us(&self, p: &Player) -> bool {
        let me = self.position.get();
        let off = p.yaw.map_or(180.0, |yaw| ((yaw - heading(me.x - p.pos.x, me.z - p.pos.z) + 540.0).rem_euclid(360.0) - 180.0).abs());
        off <= FACING
    }

    /// Whoever has been near us all along, also during a job, isn't greeted again. Called every tick.
    pub(super) fn note_company(&self) {
        const OFTEN: i64 = 20;
        let (tick, me) = (self.tick.get(), self.position.get());
        if tick % OFTEN != 0 {
            return;
        }
        let mut seen = self.work.greet.seen.borrow_mut();
        for p in self.players.borrow().iter().filter(|p| !p.gone && distance(p.pos, me) <= COME_OVER) {
            if let Some(last) = seen.get_mut(&p.unique).filter(|last| tick - **last < AWAY) {
                *last = tick;
            }
        }
    }

    /// The nearest player who's no bot.
    fn nearest_person(&self) -> Option<Player> {
        let me = self.position.get();
        let players = self.players.borrow();
        let near = players.iter().filter(|p| !p.gone && p.id.is_some() && distance(p.pos, me) <= COME_OVER);
        let near = near.min_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me)))?;
        // Asking who's a bot looks in a file, so that comes last.
        if !self.life.friends.include(&near.name) {
            return Some(near.clone());
        }
        let people = players.iter().filter(|p| !p.gone && p.id.is_some() && distance(p.pos, me) <= COME_OVER && !self.life.friends.include(&p.name));
        people.min_by(|a, b| distance(a.pos, me).total_cmp(&distance(b.pos, me))).cloned()
    }

    /// With nothing else to do: greets whoever turns up, and does as they do.
    pub(super) fn mind_manners(self: &Rc<Self>) -> Option<Step> {
        if self.is_riding() || self.duel_with().is_some() || self.is_dead.get() || self.sleep.is_asleep.get() {
            return None;
        }
        let (memory, tick) = (&self.work.greet, self.tick.get());
        let Some(p) = self.nearest_person() else {
            memory.mirror.set(None);
            return None;
        };
        let far = distance(p.pos, self.position.get());
        if self.greets(&p, far, tick) {
            return None;
        }
        if far > PLAY || !self.is_facing_us(&p) {
            memory.mirror.set(None);
            return None;
        }
        let mut mirror = memory.mirror.get().filter(|m| m.who == p.unique).unwrap_or_else(|| Mirror::of(p.unique, p.pos, tick));
        let is_down = p.id.and_then(|id| self.senses.other(id)).is_some_and(|o| o.sneaking);
        mirror.see(p.pos, is_down, tick);
        let (sneak, jump) = mirror.answer(tick);
        memory.mirror.set(Some(mirror));
        (sneak || jump).then(|| Step { sneak, jump: jump && self.on_ground(), gently: true, ..Step::look(self.face(p.pos)) })
    }

    /// `move crouch` and `move jump`: does that in front of whoever is nearest, to try out how others take it.
    pub(super) fn show_off(self: &Rc<Self>, jump: bool) -> bool {
        const FOR: i64 = 40;
        self.start_job("showing off", true, move |bot| async move {
            let began = bot.tick.get();
            while bot.tick.get() - began < 2 * FOR {
                let since = bot.tick.get() - began;
                let me = bot.position.get();
                let near = bot.players.borrow().iter().filter(|p| !p.gone).map(|p| p.pos).min_by(|a, b| distance(*a, me).total_cmp(&distance(*b, me)));
                let look = near.map(|p| bot.face(p));
                turn(Step { look, sneak: !jump && since >= FOR, jump: jump && since == FOR, ..Step::default() }).await;
            }
            Ok(())
        });
        true
    }

    /// Greets somebody who has turned up. Returns whether it does.
    fn greets(self: &Rc<Self>, p: &Player, far: f64, tick: i64) -> bool {
        let memory = &self.work.greet;
        let since = |when: &RefCell<FxHashMap<i64, i64>>| tick - when.borrow().get(&p.unique).copied().unwrap_or(LONG_AGO);
        let is_free = self.is_free() && !self.life.stays_put.get();
        let may_visit = is_free && since(&memory.visited) >= LONG_AWAY && self.can_see(vec3_feet(p));
        let goes = far > CLOSE && may_visit && self.is_with(&p.name) && since(&memory.seen) >= AWAY;
        if far > HELLO && !goes {
            return false;
        }
        let was_away = memory.seen.borrow_mut().insert(p.unique, tick).is_none_or(|t| tick - t >= AWAY);
        if !was_away {
            return false;
        }
        let goes = goes && joins(&self.life.settings.server(), &p.name, &self.life.player());
        if goes {
            memory.visited.borrow_mut().insert(p.unique, tick);
        } else if far > HELLO {
            return false;
        }
        self.log(format!("Greeting {}", p.name));
        let (name, goal) = (p.name.clone(), Goal::near(feet_of(p.pos), CLOSE, 2));
        self.start_job(format!("greeting {name}"), true, move |bot| {
            let (name, goal) = (name.clone(), goal.clone());
            async move {
                if goes {
                    within(WALK, bot.tread(goal)).await;
                    bot.mover.stop();
                }
                let look = |bot: &Bot| bot.player_in_view(&name).map(|p| bot.face(p.pos)).unwrap_or(bot.look.get());
                for _ in 0..10 {
                    turn(Step { gently: true, ..Step::look(look(&bot)) }).await;
                }
                bot.send(send::emote(bot.me.get(), WAVE, WAVE_TICKS));
                for _ in 0..WAVE_TICKS {
                    let look: Look = look(&bot);
                    turn(Step { gently: true, ..Step::look(look) }).await;
                }
                wait(1).await;
                Ok(())
            }
        });
        true
    }
}

/// Where somebody's feet are: what we know is where their eyes are.
fn vec3_feet(p: &Player) -> Vec3 {
    Vec3 { y: p.pos.y - crate::game::physics::EYE, ..p.pos }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::vec3;

    #[test]
    fn does_as_they_do_a_little_later() {
        let at = vec3(0.0, 65.6, 0.0);
        let mut m = Mirror::of(1, at, 0);
        m.see(at, true, 10);
        assert_eq!(m.answer(11), (false, false));
        assert_eq!(m.answer(15), (true, false));
        m.see(at, false, 30);
        assert_eq!((m.answer(31).0, m.answer(35).0), (true, false), "we stand up a little later, too");
        m.see(at, true, 40);
        assert!(!m.answer(40 + TIRED).0, "not all day");
    }

    #[test]
    fn a_jump_is_no_step_up() {
        let mut m = Mirror::of(1, vec3(0.0, 65.6, 0.0), 0);
        m.see(vec3(0.0, 66.1, 0.0), false, 1);
        assert_eq!((m.answer(3).1, m.answer(6).1, m.answer(7).1), (false, true, false), "once");
        let mut m = Mirror::of(1, vec3(0.0, 65.6, 0.0), 0);
        m.see(vec3(0.8, 66.6, 0.0), false, 1);
        assert!(!m.answer(10).1);
    }

    #[test]
    fn only_a_few_walk_over_at_once() {
        let go = |bot: &str| joins("greet.test:1", "Sam", bot);
        assert!(go("Rex") && go("Max") && !go("Ben") && go("Rex"));
        assert!(joins("greet.test:1", "Alex", "Ben"));
    }
}
