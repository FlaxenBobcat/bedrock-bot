//! What a bot says about itself, for its page and for the console.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Bot;
use super::bag::{BAG_SIZE, Slot, spaced, wear};
use super::life::{Life, Line, Progress, SignIn};
use super::walk::{distance, feet_of};
use crate::game::data::data;
use crate::proto::Pos;
use crate::proto::packets::Item;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Thing {
    /// What the game calls it, such as "Iron Ingot", and its id.
    pub name: String,
    pub id: &'static str,
    pub count: u16,
    pub max: i32,
    pub damage: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Person {
    pub name: String,
    #[serde(flatten)]
    pub at: Place,
    /// In view, not just somewhere on the server.
    pub seen: bool,
    pub distance: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl From<Pos> for Place {
    fn from(p: Pos) -> Self {
        Place { x: p.x, y: p.y, z: p.z }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub name: String,
    pub online: bool,
    pub task: String,
    /// The order it goes back to after a fight or a meal.
    pub order: String,
    pub following: Option<String>,
    pub commands: Vec<&'static str>,
    pub folder: PathBuf,
    pub job: Option<String>,
    pub walking: bool,
    pub guarding: Option<String>,
    pub duel: Option<String>,
    pub skilled: bool,
    /// Whether it works on goals of its own, and the one it's on.
    pub on_its_own: bool,
    pub goal: Option<&'static str>,
    /// Whether it looks after the food for the home it shares, or nothing without one.
    pub cook: Option<bool>,
    pub roster: Vec<String>,
    pub position: Option<Place>,
    /// 0 the overworld, 1 the Nether, 2 the End.
    pub dimension: i32,
    pub health: f64,
    pub absorption: f64,
    pub hunger: f64,
    pub held: usize,
    pub armour: Vec<Option<Thing>>,
    pub offhand: Option<Thing>,
    pub items: Vec<Option<Thing>>,
    pub players: Vec<Person>,
    pub log: Vec<Line>,
    /// It has said that it can't find a way.
    pub stuck: bool,
    pub sign_in: Option<SignIn>,
    /// What it's called in the game.
    #[serde(skip)]
    pub player: String,
    #[serde(skip)]
    pub progress: Progress,
    #[serde(skip)]
    pub skin_file: Option<PathBuf>,
    #[serde(skip)]
    pub plans_folder: PathBuf,
}

impl Report {
    /// For a bot that isn't in the game.
    pub fn away(life: &Life) -> Report {
        Report {
            name: life.settings.username.clone(),
            player: life.player().to_string(),
            task: "Not in the game".into(),
            commands: super::orders::FROM_PANEL.to_vec(),
            folder: life.settings.folder.clone(),
            armour: vec![None; 4],
            items: vec![None; BAG_SIZE],
            progress: life.progress.borrow().clone(),
            sign_in: life.sign_in.borrow().clone(),
            skin_file: life.settings.skin_file.clone(),
            plans_folder: life.settings.plans(),
            ..Default::default()
        }
    }
}

impl Bot {
    fn describe_item(&self, item: &Item) -> Option<Thing> {
        if item.is_empty() {
            return None;
        }
        let id = self.bag.name_of(item);
        let (max, damage) = wear(id, item);
        Some(Thing { name: data().item(id).map_or_else(|| spaced(id), |i| i.label.clone()), id, count: item.count, max, damage })
    }

    pub(super) fn describe_task(&self) -> String {
        if self.is_dead.get() {
            return "Dead, waiting to respawn".into();
        }
        if let Some(what) = self.urgent_task() {
            return what;
        }
        let plans = self.course.plans();
        if self.is_working() {
            let status = self.job_status();
            return if status.is_empty() { "Working out what to do".into() } else { status };
        }
        match (plans.following, plans.target) {
            (Some(name), _) if plans.ward.as_ref() == Some(&name) => format!("Guarding {name}"),
            (Some(name), Some(_)) => format!("Following {name}"),
            (Some(name), None) => format!("Staying close to {name}"),
            (None, Some(target)) if plans.leading.is_some() => format!("Showing {} the way to {}", plans.leading.unwrap_or_default(), target.label),
            (None, Some(target)) => format!("Walking to {}", target.label),
            (None, None) => "Standing by".into(),
        }
    }

    pub fn report(&self) -> Report {
        if !self.is_here.get() {
            return Report::away(&self.life);
        }
        let (plans, task, job) = (self.course.plans(), self.describe_task(), self.job_label());
        let order = match (&job, &plans.following, &plans.target) {
            (Some(label), ..) => format!("Job: {label}"),
            _ if ["Following", "Staying", "Walking"].iter().any(|w| task.starts_with(w)) => String::new(),
            (_, Some(name), _) => format!("Then: following {name}"),
            (_, _, Some(target)) => format!("Then: walking to {}", target.label),
            _ => String::new(),
        };
        let me = self.position.get();
        let roster = self.roster.borrow();
        let mut players: Vec<Person> = self
            .players
            .borrow()
            .iter()
            .filter(|p| !p.gone || roster.iter().any(|r| r.0 == p.unique))
            .map(|p| Person { name: p.name.clone(), at: feet_of(p.pos).into(), seen: !p.gone, distance: distance(p.pos, me).round() as i64 })
            .collect();
        players.sort_by(|a, b| a.name.cmp(&b.name));
        let mut names: Vec<String> = Vec::new();
        for (_, name) in roster.iter() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        Report {
            online: true,
            task,
            order,
            following: plans.following.clone(),
            job: job.map(|j| j.to_string()),
            walking: plans.target.is_some() && plans.following.is_none(),
            guarding: plans.ward,
            duel: self.duel_with(),
            skilled: self.is_skilled.get(),
            on_its_own: self.life.on_its_own.get(),
            goal: self.goal(),
            cook: self.household().map(|_| self.is_cook()),
            roster: names,
            position: Some(feet_of(me).into()),
            dimension: self.world.borrow().dimension,
            health: self.health.get(),
            absorption: self.absorption.get(),
            hunger: self.hunger.get(),
            held: self.bag.held.get(),
            armour: (0..4).map(|i| self.describe_item(&self.bag.item(Slot::Armour(i)))).collect(),
            offhand: self.describe_item(&self.bag.item(Slot::Offhand)),
            items: self.bag.items().iter().map(|i| self.describe_item(i)).collect(),
            players,
            stuck: self.is_stuck(),
            ..Report::away(&self.life)
        }
    }

    pub fn status_text(&self, full: bool) -> String {
        format!("Health {}/20, hunger {}/20. {}", self.health.get().ceil(), self.hunger.get().ceil(), self.bag.describe(full))
    }
}
