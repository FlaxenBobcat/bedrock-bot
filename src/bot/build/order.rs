//! The order `build <plan> [at x y z]`.

use std::rc::Rc;

use super::{plans, site};
use crate::bot::Bot;
use crate::bot::buildings;
use crate::bot::orders::coordinate;
use crate::game::blueprint::Blueprint;
use crate::proto::{Pos, pos};

/// The words before `at x y z`, and those three.
fn split_off_place<'a, 'b>(args: &'a [&'b str]) -> (&'a [&'b str], Option<&'a [&'b str]>) {
    match args.len().checked_sub(4).filter(|&i| args[i].eq_ignore_ascii_case("at")) {
        Some(i) => (&args[..i], Some(&args[i + 1..])),
        None => (args, None),
    }
}

impl Bot {
    pub(in crate::bot) fn order_build(self: &Rc<Self>, args: &[&str], sender: &str) {
        let (words, place) = split_off_place(args);
        if words.is_empty() {
            return self.say_plans();
        }
        let at = match place {
            Some([x, y, z]) => {
                let me = self.feet();
                let number = |text: &str, here: i32| coordinate(text, here.into()).map(|v| v.floor() as i32);
                let (Some(x), Some(y), Some(z)) = (number(x, me.x), number(y, me.y), number(z, me.z)) else {
                    return self.refuse("Those coordinates aren't numbers.");
                };
                Some(pos(x, y, z))
            }
            _ => None,
        };
        let name = words.join(" ");
        match plans::read(&self.life.settings.plans(), &name) {
            Ok((name, plan)) => self.start_building(name, plan, at, sender),
            Err(why) => self.refuse(format!("I can't build that: {why}.")),
        }
    }

    fn say_plans(&self) {
        let names = plans::names(&self.life.settings.plans());
        let p = &self.life.settings.command_prefix;
        if names.is_empty() {
            return self.say("I have no plans. Put .schem, .schematic, .litematic or .mcstructure files in the folder \"plans\".");
        }
        const MOST: usize = 12;
        let more = if names.len() > MOST { format!(" and {} more", names.len() - MOST) } else { String::new() };
        self.say(format!("Plans: {}{more}. Say {p}build <name>, or add at x y z.", names[..names.len().min(MOST)].join(", ")));
    }

    /// Goes on with a building of this plan if there is one, or else finds a place for a new one.
    fn start_building(self: &Rc<Self>, name: String, plan: Blueprint, at: Option<Pos>, sender: &str) {
        let (server, dimension) = (self.life.settings.server(), self.world.borrow().dimension);
        let known = buildings::find(&self.life.buildings.all(), &name, &server, dimension, self.feet(), at).map(buildings::Building::origin);
        let origin = match known.or(at) {
            Some(origin) => origin,
            None => {
                let asker = self.find_player(sender);
                let (anchor, yaw) = asker.map_or((self.position.get(), Some(self.look.get().yaw)), |p| (p.pos, p.yaw));
                let taken = self.kept();
                let found = site::choose(&self.world.borrow(), plan.size, site::sunk_layers(&plan), anchor, yaw, &taken);
                match found {
                    Ok(origin) => {
                        // Written down at once, so that another bot with the same order joins us here.
                        let (record, _) = self.building_at(&plan, &name, origin);
                        self.write_down(&record);
                        origin
                    }
                    Err(why) => return self.refuse(format!("I can't build that here: {why}. Say where with at x y z.")),
                }
            }
        };
        let plan = Rc::new(plan);
        self.stand_down("starting a job");
        let what = if known.is_some() { "Going on with" } else { "Building" };
        self.say(format!("{what} {name} at {}, {}, {}.", origin.x, origin.y, origin.z));
        self.start_task(format!("building {name}"), move |bot| {
            let (plan, name) = (plan.clone(), name.clone());
            async move { bot.build(plan, name, origin).await }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_comes_after_the_name() {
        let split = |args: &'static str| {
            let args: Vec<&str> = args.split(' ').collect();
            let (name, place) = split_off_place(&args);
            (name.join(" "), place.map(|p| p.join(" ")))
        };
        assert_eq!(split("my house at 1 64 -3"), ("my house".into(), Some("1 64 -3".into())));
        assert_eq!(split("hut"), ("hut".into(), None));
        assert_eq!(split("look at this"), ("look at this".into(), None));
    }
}
