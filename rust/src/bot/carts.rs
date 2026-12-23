//! Fighting with TNT carts: a rail by their feet, a cart on it, and a burning arrow into the cart. The sums are those of the
//! crystals in `blasts`, for a smaller blast. A raised shield stops this one too, so the string stays drawn until theirs is
//! open.

use std::cell::{Cell, RefCell};

use rustc_hash::FxHashMap;

use super::Bot;
use super::bag::enchantment;
use super::fight::{ARROW_DROP, Foe, USE_SLOW};
use super::script::{Look, Step};
use super::walk::{distance, flat};
use crate::proto::send::{self, UseOn};
use crate::proto::{Pos, Vec3, pos, vec3};

const RADIUS: f64 = 6.0;
/// Only a burning arrow sets a cart off.
const FLAME: i64 = 21;
/// A string drawn for so many ticks is enough for something this near, and makes an arrow this fast.
const DRAW: i64 = 8;
const PACE: f64 = 0.96;
/// Slots of the hotbar.
const RAIL_SLOT: usize = 5;
const CART_SLOT: usize = 7;
const BOW_SLOT: usize = 6;

const BUILD_REACH: f64 = 5.0;
/// Carts further off than this are none of our business.
const NEAR: f64 = 10.0;
/// Health it has to cost them, less what it costs us.
const WORTH: f64 = 4.0;
/// A new rail costs time.
const BUILDING: f64 = 4.0;
/// Ticks until we try the same place again, and between two things we put down.
const AGAIN: i64 = 16;
const PAUSE: i64 = 2;
/// Ticks an arrow has to set the cart off, before we send another.
const ARRIVES: i64 = 12;
/// Ticks between their moving and our knowing of it.
const LATE: f64 = 2.0;
/// Ticks we wait with the string drawn for their shield to open.
const HOLDS: i64 = 30;
/// Blocks between them and a cart that will still do.
const CROWDED: f64 = 4.0;
/// How far we keep from whom we mean to blow up.
const STAND_OFF: f64 = 4.4;

#[derive(Default)]
pub(super) struct Carts {
    drawn: Cell<Option<i64>>,
    shot: Cell<i64>,
    next: Cell<i64>,
    /// Places we've just put something, and until when we leave them alone.
    done: RefCell<FxHashMap<(Pos, bool), i64>>,
}

/// Where a cart could go, or first the rail for one.
#[derive(Clone, Copy)]
struct Spot {
    at: Pos,
    has_rail: bool,
    worth: f64,
}

fn middle_of(p: Pos) -> Vec3 {
    vec3(f64::from(p.x) + 0.5, f64::from(p.y) + 0.3, f64::from(p.z) + 0.5)
}

impl Bot {
    fn flame_bow(&self) -> Option<usize> {
        self.bag.items().iter().position(|i| self.bag.name_of(i) == "bow" && enchantment(i, FLAME) > 0)
    }

    /// What a cart going off there costs them, less what it costs us, if it takes so many ticks yet.
    fn cart_worth(&self, foe: &Foe, cart: Vec3, ticks: f64) -> f64 {
        let theirs = self.costs_them(foe, self.soon(foe, ticks), cart, RADIUS);
        theirs - self.price(self.costs_us(self.landed(), cart, RADIUS, self.our_armour()))
    }

    /// Where they'll be in so many ticks.
    fn soon(&self, foe: &Foe, ticks: f64) -> Vec3 {
        let (x, z) = self.survival.fight.motion_of(foe.id);
        vec3(foe.at.x + x * ticks, foe.at.y, foe.at.z + z * ticks)
    }

    fn carts_near(&self) -> Vec<Vec3> {
        let me = self.position.get();
        self.entities.borrow().values().filter(|e| e.kind == "tnt_minecart" && flat(e.pos, me) < NEAR).map(|e| e.pos).collect()
    }

    /// Shoots a cart that they're near, or about to be. None: there's no reason to, so carries on as usual.
    pub(super) fn shoot_cart(&self, carts: &Carts, foe: &Foe) -> Option<Step> {
        let (tick, me) = (self.tick.get(), self.position.get());
        let bow = self.flame_bow().filter(|_| !self.is_frail() && self.bag.has("arrow").is_some() && tick - carts.shot.get() >= ARRIVES)?;
        let since = carts.drawn.get();
        let ready_in = since.map_or(DRAW + 1, |at| (DRAW - (tick - at)).max(0));
        let aims = self.carts_near().into_iter().map(|c| {
            let (look, flight) = self.arc(vec3(c.x, c.y + 0.3, c.z), PACE, ARROW_DROP);
            (c, look, self.cart_worth(foe, c, ready_in as f64 + flight + LATE))
        });
        let best = aims.filter(|a| a.2 > WORTH && self.can_see_from(me, a.0)).max_by(|a, b| a.2.total_cmp(&b.2));
        let Some((_, look, _)) = best.filter(|_| since.is_none_or(|at| tick - at < DRAW + HOLDS)) else {
            carts.drawn.set(None);
            return None;
        };
        let step = Step { look: Some(look), ..self.keep_off(foe) };
        if !self.bring_to_hand(bow, BOW_SLOT, || "bow ready to use".into()) {
            return None;
        }
        if since.is_none() {
            carts.drawn.set(Some(tick));
            self.use_held(UseOn::Air);
            return Some(Step { using: true, slow: USE_SLOW, ..step });
        }
        if ready_in == 0 && !self.is_shielded(foe) {
            carts.drawn.set(None);
            carts.shot.set(tick);
            self.send(send::release_item(self.bag.held.get(), &self.bag.held_item(), me));
            self.used("cart shot");
        }
        Some(Step { slow: USE_SLOW, ..step })
    }

    /// Faces them from a little way off.
    fn keep_off(&self, foe: &Foe) -> Step {
        let me = self.position.get();
        let push = ((foe.far - STAND_OFF) * 1.5).clamp(-1.0, 1.0) / flat(foe.at, me).max(0.1);
        Step { push: self.safe_push((foe.at.x - me.x) * push, (foe.at.z - me.z) * push), ..Step::look(self.face(foe.chest())) }
    }

    /// Puts down a cart, or the rail for one, if this is the tick for it. The rest of the fight goes on as usual meanwhile.
    /// Returns where to look.
    pub(super) fn place_cart(&self, carts: &Carts, foe: &Foe) -> Option<Look> {
        let tick = self.tick.get();
        let is_ready = carts.drawn.get().is_none() && tick >= carts.next.get() && foe.far <= BUILD_REACH && !self.is_frail();
        if !is_ready || self.bag.has("tnt_minecart").is_none() || self.flame_bow().is_none() {
            return None;
        }
        // One at a time: they'd set each other off.
        if self.carts_near().iter().any(|&c| flat(c, foe.at) < CROWDED) {
            return None;
        }
        let spot = self.cart_spot(carts, foe)?;
        let (what, hotbar) = if spot.has_rail { ("tnt_minecart", CART_SLOT) } else { ("rail", RAIL_SLOT) };
        if !self.bring_to_hand(self.bag.has(what)?, hotbar, || format!("{what} ready to use")) {
            return None;
        }
        self.click(if spot.has_rail { spot.at } else { pos(spot.at.x, spot.at.y - 1, spot.at.z) }, 1);
        self.used(what);
        carts.done.borrow_mut().insert((spot.at, spot.has_rail), tick + AGAIN);
        carts.next.set(tick + PAUSE);
        Some(self.face(middle_of(spot.at)))
    }

    fn cart_spot(&self, carts: &Carts, foe: &Foe) -> Option<Spot> {
        let (tick, eyes) = (self.tick.get(), self.position.get());
        let has_rails = self.bag.has("rail").is_some();
        let them = self.soon(foe, (DRAW + 6) as f64);
        let c = pos(them.x.floor() as i32, (them.y + 0.1).floor() as i32, them.z.floor() as i32);
        let mut spots = Vec::new();
        {
            let (world, done) = (self.world.borrow(), carts.done.borrow());
            for (x, y, z) in (-2..=2).flat_map(|x| (-2..=2).flat_map(move |z| (-2..=1).map(move |y| (c.x + x, c.y + y, c.z + z)))) {
                let Some(here) = world.kind(x, y, z) else { continue };
                let has_rail = here.name.ends_with("rail");
                let is_ground = has_rails && here.name == "air" && world.kind(x, y - 1, z).is_some_and(|k| k.full);
                let at = pos(x, y, z);
                let is_done = done.get(&(at, has_rail)).is_some_and(|&until| until > tick);
                if (has_rail || is_ground) && !is_done && distance(middle_of(at), eyes) <= BUILD_REACH {
                    spots.push((at, has_rail));
                }
            }
        }
        let takes = (DRAW + 6) as f64;
        let weigh = |(at, has_rail): (Pos, bool)| Spot {
            at,
            has_rail,
            worth: self.cart_worth(foe, middle_of(at), takes) - if has_rail { 0.0 } else { BUILDING },
        };
        spots.into_iter().map(weigh).filter(|s| s.worth > WORTH).max_by(|a, b| a.worth.total_cmp(&b.worth))
    }
}
