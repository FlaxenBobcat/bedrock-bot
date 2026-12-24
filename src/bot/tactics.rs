//! Numbers for fighting other players. They were found by playing many thousands of simulated duels, not by guessing, and
//! there's a set for each kind of fight in `assets/data/tactics.json`. What isn't in a set is as below.

use std::sync::{Arc, LazyLock};

use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Tactics {
    // ---- Footwork ----
    /// Go at them on foot from this far off.
    pub engage: f64,
    /// Jump if we'll meet in this many ticks, so that the blow lands on the way down.
    pub meet_min: f64,
    pub meet_max: f64,
    /// Ticks to wait for that at most.
    pub wait: i64,
    /// Close in this many ticks before we can hurt them again.
    pub in_lead: i64,
    /// Keep away this many ticks before they can hurt us again.
    pub fear: i64,
    /// How far off to be: when we can hit, when neither can, and when only they can.
    pub near: f64,
    pub mid: f64,
    pub far: f64,
    /// Go round them this fast.
    pub orbit: f64,
    pub sprint_at: f64,
    /// Round the target, away from friends who fight the same one.
    pub surround: bool,
    /// So many degrees apart from a friend on the same target, at this distance.
    pub flank: f64,
    pub flank_at: f64,
    /// They have this little left: no more holding back.
    pub finish: f64,
    /// Someone swinging at us isn't running away, and we don't back off when low.
    pub steady: bool,

    // ---- Shield ----
    /// Keep the shield up against someone this close.
    pub counter_gap: f64,
    /// Ticks to wait behind it before going in anyway.
    pub patience: i64,
    /// Ticks to hold back while theirs is up.
    pub respect: i64,
    /// Strike back for so many ticks after a block, or after being hurt.
    pub hit_block: i64,
    pub hit_hurt: i64,
    /// Whoever has just swung can't block for a moment: hit them within so many ticks.
    pub punish: i64,
    /// But only if everyone else near has swung within so many.
    pub punish_safe: i64,
    /// Hit a shield that has been up this long, to draw their swing.
    pub tap: i64,
    /// Circle a raised shield from this far off, and how fast.
    pub dance: f64,
    pub dance_turn: f64,
    /// Jump behind the shield while they're this near, so that our blows land on the way down.
    pub hop2: f64,
    /// Ticks a blow may wait for that.
    pub hop_wait: i64,
    /// Both swinging at once are both blocked: wait up to so many ticks for their swing, and strike for so many after it.
    pub bait: i64,
    pub bait_for: i64,
    /// Break a raised shield's guard with an axe, and press on while it's down.
    pub axe: bool,
    pub axe_press: bool,
    /// The shield up while only they can hit: this many ticks before, this close, and below this health.
    pub guard_lead: i64,
    pub guard_gap: f64,
    pub guard_low: f64,
    /// Turn behind the shield so that the next foe is within this many degrees of where we look.
    pub span: f64,
    /// The greatest chance of being hit back at which we still swing, and how many times that for a falling blow.
    pub dare: f64,
    pub dare_fall: f64,

    // ---- Bow ----
    /// Draw from this far off, and keep at it down to that.
    pub bow_from: f64,
    pub bow_keep: f64,
    pub weave: i64,
    pub hold_fire: i64,
    pub rest: i64,
    /// Go in behind the shield rather than shoot back.
    pub rush: bool,
    /// The shield up against an arrow this many ticks into their draw, for this many arrows.
    pub volley_cover: i64,
    pub volley_max: u32,
    /// Arrows land this many ticks later than their speed says.
    pub lands_late: i64,
    /// Running down an archer: leap into cover from this far off, with the shield up from so far into their draw, for so long.
    pub air_cover: f64,
    pub up_at: i64,
    pub up_max: i64,
    /// Aim this many ticks ahead of them.
    pub lead: f64,
    /// Shoot after this many ticks of getting no closer.
    pub back: i64,

    // ---- Apples and potions ----
    /// A golden apple at this health, with them this far off.
    pub eat_at: f64,
    pub eat_gap: f64,
    /// The enchanted one early, from this far off.
    pub first_bite: f64,
    /// Against several, eat at this much health whoever is near: the enchanted one, and any.
    pub brave: f64,
    pub brave_plain: f64,
    pub heal_at: f64,
    pub regen_at: f64,
    /// Throw at them from up to this far off.
    pub harm_max: f64,
    pub curse_max: f64,
    /// Harm only whoever has this little left.
    pub harm_at: f64,
    /// Weakness before harm.
    pub curse_first: bool,
    /// Drink with them this far off.
    pub buff_gap: f64,
    /// Before the first blow: keep away for so many ticks at most while drinking, and until what they've drunk wears off.
    pub prep: i64,
    pub prep_gap: f64,
    pub outrun: i64,
    pub outrun_all: bool,

    // ---- Several at once ----
    /// Foes this near count as several.
    pub many_at: f64,
    /// Ticks between swings.
    pub swing_gap: i64,
    /// Open for so many ticks after a block, or after being hurt, with this many in reach at most.
    pub open_for: i64,
    pub open_hurt: i64,
    pub open_most: usize,
    /// After so many ticks of nothing, strike for so many.
    pub wait_out: i64,
    pub burst: i64,
    /// Keep this far from the nearest.
    pub hold: f64,
    /// Run if more than so many are close.
    pub string_out: usize,
    pub jump_hit: bool,
    /// Hit someone who swings at our shield within so many ticks, though theirs is up.
    pub riposte: i64,
    pub skip_shield: bool,
    /// Whoever faces someone else is open.
    pub backstab: bool,
    /// Blocks of distance that's worth when choosing.
    pub pick_busy: f64,
    /// An arrow while the nearest is further off than this, let go when they're closer than that; at the furthest.
    pub volley: f64,
    pub volley_keep: f64,
    pub volley_far: bool,
    /// Give ground for so many ticks after a swing, with the nearest this close; turned round.
    pub back_off: i64,
    pub back_from: f64,
    pub back_run: bool,
    /// Stay behind the shield below this health, until that, for so long without healing.
    pub hide_at: f64,
    pub show_at: f64,
    pub hide_for: i64,
    /// Step in after so many ticks of standing off, with at most so many left.
    pub step_in: i64,
    pub crowd: usize,
    /// Keep the second in line behind the first.
    pub line_up: f64,
    /// Back off when two are more than this many degrees apart.
    pub front: f64,
    /// Thrown up by a hit, wait so many ticks to strike on the way down.
    pub fall_hit: i64,
}

impl Default for Tactics {
    fn default() -> Self {
        Tactics {
            engage: 9.0,
            meet_min: 5.78,
            meet_max: 3.47,
            wait: 1,
            in_lead: 6,
            fear: 4,
            near: 1.82,
            mid: 1.45,
            far: 5.53,
            orbit: 0.0,
            sprint_at: 0.57,
            surround: false,
            flank: 0.0,
            flank_at: 4.0,
            finish: 4.0,
            steady: false,
            counter_gap: 6.5,
            patience: 40,
            respect: 60,
            hit_block: 5,
            hit_hurt: 4,
            punish: 0,
            punish_safe: 0,
            tap: 0,
            dance: 0.0,
            dance_turn: 0.7,
            hop2: 0.0,
            hop_wait: 0,
            bait: 40,
            bait_for: 9,
            axe: false,
            axe_press: true,
            guard_lead: -99,
            guard_gap: 4.5,
            guard_low: 0.0,
            span: 0.0,
            dare: 0.0,
            dare_fall: 1.5,
            bow_from: 6.5,
            bow_keep: 4.0,
            weave: 17,
            hold_fire: 0,
            rest: 4,
            rush: true,
            volley_cover: 0,
            volley_max: 2,
            lands_late: 4,
            air_cover: 5.0,
            up_at: 14,
            up_max: 20,
            lead: 8.0,
            back: 25,
            eat_at: 10.0,
            eat_gap: 5.0,
            first_bite: 8.0,
            brave: 12.0,
            brave_plain: 0.0,
            heal_at: 9.0,
            regen_at: 0.0,
            harm_max: 6.0,
            curse_max: 5.0,
            harm_at: 0.0,
            curse_first: false,
            buff_gap: 7.0,
            prep: 0,
            prep_gap: 8.0,
            outrun: 0,
            outrun_all: false,
            many_at: 48.0,
            swing_gap: 1,
            open_for: 5,
            open_hurt: 4,
            open_most: 5,
            wait_out: 1_000_000,
            burst: 1,
            hold: 3.2,
            string_out: 0,
            jump_hit: false,
            riposte: 3,
            skip_shield: true,
            backstab: false,
            pick_busy: 0.0,
            volley: 0.0,
            volley_keep: 5.0,
            volley_far: false,
            back_off: 0,
            back_from: 4.5,
            back_run: false,
            hide_at: 0.0,
            show_at: 16.0,
            hide_for: 200,
            step_in: 0,
            crowd: 2,
            line_up: 0.0,
            front: 0.0,
            fall_hit: 0,
        }
    }
}

struct Sets {
    usual: Arc<Tactics>,
    one: Arc<Tactics>,
    many: Arc<Tactics>,
    one_pots: Arc<Tactics>,
    many_pots: Arc<Tactics>,
    many_open: Arc<Tactics>,
}

static SETS: LazyLock<Sets> = LazyLock::new(|| {
    let mut sets: Map<String, Value> = serde_json::from_str(include_str!("../../assets/data/tactics.json")).expect("the tactics are JSON");
    let mut set = |name: &str| Arc::new(serde_json::from_value(sets.remove(name).expect("a set for every kind of fight")).expect("tactics we know"));
    Sets {
        usual: Arc::default(),
        one: set("one"),
        many: set("many"),
        one_pots: set("onePots"),
        many_pots: set("manyPots"),
        many_open: set("manyOpen"),
    }
});

/// What a fight is like.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub several: bool,
    /// We have potions or an enchanted apple.
    pub strong: bool,
    /// They hardly ever raise their shields.
    pub open: bool,
}

/// The settings for a kind of duel.
pub fn tactics_for(kind: Kind) -> Arc<Tactics> {
    let set = match kind {
        Kind { several: false, strong: false, .. } => &SETS.one,
        Kind { several: false, strong: true, .. } => &SETS.one_pots,
        Kind { several: true, strong: true, .. } => &SETS.many_pots,
        Kind { several: true, strong: false, open: true } => &SETS.many_open,
        Kind { several: true, strong: false, open: false } => &SETS.many,
    };
    set.clone()
}

/// The settings for everything that isn't a duel.
pub fn usual() -> Arc<Tactics> {
    SETS.usual.clone()
}

#[derive(Deserialize)]
struct Risk {
    base: f64,
    /// By how long ago they swung (8 steps) and how far off they are (5), with their shield down and up.
    weights: Vec<[f64; 2]>,
}

static RISK: LazyLock<Risk> = LazyLock::new(|| serde_json::from_str(include_str!("../../assets/data/swing-risk.json")).expect("the risks are JSON"));

/// The chance that someone hits us while our shield is down after a swing. Learned from simulated fights.
/// For each foe: ticks since they swung, how far off they are, and whether their shield is up.
pub fn swing_risk(foes: impl Iterator<Item = (i64, f64, bool)>) -> f64 {
    let risk = &*RISK;
    let sum: f64 = foes
        .filter(|f| f.1 < 6.0)
        .map(|(ago, far, up)| {
            let step = [2, 5, 8, 11, 14, 19, 29].iter().filter(|&&x| ago > x).count() * 5 + [2.7, 3.2, 3.6, 4.6].iter().filter(|&&x| far > x).count();
            risk.weights[step][usize::from(up)]
        })
        .sum();
    1.0 / (1.0 + (-(risk.base + sum)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_fight_has_its_settings() {
        let of = |several, strong, open| tactics_for(Kind { several, strong, open });
        assert_eq!(of(false, false, true).patience, 400);
        assert!(!of(true, false, true).skip_shield);
        assert!(of(true, true, true).outrun_all);
        assert_eq!(usual().patience, 40);
    }

    #[test]
    fn swinging_at_someone_who_has_just_swung_is_safer() {
        let risk = |ago| swing_risk([(ago, 2.5, false)].into_iter());
        assert!(risk(1) < risk(12));
        assert!((swing_risk([(100, 9.0, false)].into_iter()) - 1.0 / (1.0 + 0.951f64.exp())).abs() < 1e-9);
    }
}
