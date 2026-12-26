//! What the console's page can ask for, by address.

use std::rc::Rc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::check::check;
use super::jobs::Wish;
use super::member::Member;
use super::schedule::Rules;
use super::{Console, Refusal, Server, refuse};
use crate::panel;
use crate::skin::Skin;
use crate::web::{self, Ask, Reply};

/// A page that's open. It counts for as long as it is.
struct Window(Rc<Console>);

impl Drop for Window {
    fn drop(&mut self) {
        self.0.windows.set(self.0.windows.get() - 1);
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Order {
    bots: Vec<String>,
    job: Wish,
    when: String,
    id: u64,
    on: bool,
    name: String,
    anyway: bool,
    text: String,
    most: f64,
    /// For a schedule: when and how.
    rules: Option<Rules>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Setup {
    host: String,
    port: Option<f64>,
    offline: Option<bool>,
}

impl Setup {
    fn server(&self) -> Result<Server, Refusal> {
        let host = self.host.trim();
        if host.len() > 253 || !name_is!(host, r"(?i)^([a-z0-9]([a-z0-9.-]*[a-z0-9])?|[0-9a-f:.]*:[0-9a-f:.]+)$") {
            return refuse(400, "Type the server address, such as 192.168.1.20 or play.example.com.");
        }
        let port = self.port.filter(|p| p.fract() == 0.0 && (1.0..=65535.0).contains(p));
        let Some(port) = port else { return refuse(400, "The port has to be a number from 1 to 65535. Minecraft normally uses 19132.") };
        Ok(Server { host: host.into(), port: port as u16, offline: self.offline != Some(false) })
    }
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, Refusal> {
    serde_json::from_slice(body).or_else(|_| refuse(400, "Not understood"))
}

impl Console {
    fn chosen(&self, names: &[String]) -> Result<Vec<Rc<Member>>, Refusal> {
        let mut bots: Vec<Rc<Member>> = Vec::new();
        for name in names {
            let member = self.member(name).or_else(|_| refuse(404, "One of those bots is gone."))?;
            if !bots.iter().any(|b| b.name == member.name) {
                bots.push(member);
            }
        }
        if bots.is_empty() { refuse(400, "Choose a bot first.") } else { Ok(bots) }
    }

    async fn obey(self: &Rc<Self>, what: &str, body: &[u8]) -> Result<Value, Refusal> {
        match what {
            "skin" => return self.set_skin(read(body)?),
            "test" => {
                let Server { host, port, offline } = read::<Setup>(body)?.server()?;
                return Ok(json!(check(&host, port, offline).await));
            }
            "settings" => {
                let setup: Setup = read(body)?;
                return self.change_settings(setup.server()?);
            }
            _ => {}
        }
        let order: Order = read(body)?;
        let bots = || self.chosen(&order.bots);
        match what {
            "job" => match order.when.as_str() {
                when @ ("now" | "queue") => self.give_jobs(bots()?, order.job.clone(), when == "now").await,
                _ => refuse(400, "Now or in the queue?"),
            },
            "stop" => self.stop_jobs(&bots()?).await,
            "tell" => self.tell(&bots()?, &order.text).await,
            "skip" => self.skip_jobs(&bots()?).await,
            "clear" => self.clear_queues(&bots()?).await,
            "unqueue" => self.unqueue(&bots()?, order.id).await,
            "skill" | "goals" | "cook" => self.turn(&bots()?, what, order.on).await,
            "start" => self.start(order.name.trim(), order.anyway).await.map(|()| json!({ "done": 1 })),
            "leave" => self.leave(&bots()?).await,
            "remove" => self.remove(&bots()?).await,
            "wipe-map" => self.wipe_map().await,
            "preview" => self.preview(order.name).await,
            "listen" => self.set_listener(&order.name, order.on),
            "ore" => self.set_choice("onlyOreInSight", order.on),
            "chores" => self.set_choice("autoChores", order.on),
            "own-gear" => self.set_choice("autoGear", order.on),
            "warn" => self.set_choice("warnPlayers", order.on),
            "most" => self.set_most_bots(order.most),
            "home-size" => self.set_home_size(order.most),
            "schedule" => match order.rules {
                Some(rules) if order.id > 0 => self.set_schedule(order.id, rules),
                Some(rules) => self.add_schedule(&bots()?, &order.job, rules),
                None => refuse(400, "Say when."),
            },
            "schedule-on" => self.pause_schedule(order.id, order.on),
            "schedule-now" => self.run_schedule_now(order.id).await,
            "schedule-remove" => self.remove_schedule(order.id),
            "quit" if self.is_outside => refuse(409, "This program is started and stopped from outside."),
            "quit" => {
                self.log("Closing.");
                self.close().await;
                Ok(json!({ "done": 1 }))
            }
            _ => refuse(404, "Not found"),
        }
    }

    async fn answer(self: Rc<Self>, ask: Ask) -> Reply {
        let result = match ask {
            Ask::Get(ref path, ref query) => {
                let name = query.strip_prefix("name=").unwrap_or_default();
                match path.as_str() {
                    "/" => return Reply::text("text/html", include_str!("../../assets/pages/console.html")),
                    "/console.css" => return Reply::text("text/css", include_str!("../../assets/pages/console.css")),
                    "/console.js" => return Reply::text("text/javascript", include_str!("../../assets/pages/console.js")),
                    "/api/window" => {
                        self.windows.set(self.windows.get() + 1);
                        return Reply::open(Window(self));
                    }
                    "/api/items" => return Reply::json(&self.items.iter().collect::<Vec<_>>()),
                    "/api/state" => {
                        self.watch();
                        Ok(self.overview())
                    }
                    "/api/settings" => Ok(self.shown_settings()),
                    "/api/bot" => self.details(name),
                    "/api/skin" => self.skin_of(name),
                    "/api/plans" => self.plan_names(),
                    "/api/homes" => self.shared_homes(),
                    "/map.js" => return Reply::text("text/javascript", include_str!("../../assets/pages/map.js")),
                    "/map.css" => return Reply::text("text/css", include_str!("../../assets/pages/map.css")),
                    "/api/skins" => return Reply::json(&Skin::all_built_in().iter().map(|s| s.built_in).collect::<Vec<_>>()),
                    path if let Some(png) = path.strip_prefix("/skins/").and_then(Skin::file) => return Reply::text("image/png", png),
                    path if let Some(what) = path.strip_prefix("/api/land/") => self.land(what).await,
                    path if let Some(which) = path.strip_prefix("/land/") => {
                        // Its address changes along with it.
                        return self.land_picture(which).await.map_or_else(Reply::not_found, |png| Reply::text("image/png", png).to_keep());
                    }
                    "/solid.js" => return Reply::text("text/javascript", include_str!("../../assets/pages/solid.js")),
                    // The page asks for it by its version.
                    "/three.js" => return Reply::text("text/javascript", include_str!("../../assets/pages/three.js")).to_keep(),
                    path if let Some(where_) = path.strip_prefix("/relief/") => {
                        return self.relief(where_).await.map_or_else(Reply::not_found, |land| Reply::text("application/octet-stream", land));
                    }
                    path if let Some(id) = path.strip_prefix("/faces/") => match self.plan_faces(id).await {
                        Ok(faces) => return Reply::text("application/octet-stream", faces).to_keep(),
                        Err(refusal) => Err(refusal),
                    },
                    path if let Some(which) = path.strip_prefix("/plan/") => {
                        return self.plan_picture(which).await.map_or_else(Reply::not_found, |png| Reply::text("image/png", png).to_keep());
                    }
                    path => return self.answer_other(path, Ask::Get(path.into(), String::new())).await,
                }
            }
            Ask::Post(path, body) => match path.strip_prefix("/api/") {
                Some("plan") => self.take_plan(body).await,
                Some(what) => self.obey(what, &body).await,
                None => return self.answer_other(&path.clone(), Ask::Post(path, body)).await,
            },
        };
        match result {
            Ok(answer) => Reply::json(&answer),
            Err(Refusal { status, why, is_full }) => Reply::json(&json!({ "error": why, "full": is_full })).with_status(status),
        }
    }

    /// Each bot's own page is at /bot/<name>/.
    async fn answer_other(&self, path: &str, ask: Ask) -> Reply {
        if let Ask::Get(..) = ask
            && let Some(reply) = self.pictures.answer(path.trim_start_matches('/')).await
        {
            return reply;
        }
        let Some((name, rest)) = path.strip_prefix("/bot/").and_then(|p| p.split_once('/')) else { return Reply::not_found() };
        let handle = self.member(name).ok().and_then(|m| m.state.borrow().handle());
        match handle {
            Some(handle) => panel::answer(&handle, &self.pictures, rest, ask).await,
            None => Reply::error(503, panel::GONE),
        }
    }

    /// How many bots are running and pages are open.
    pub fn in_use(&self) -> (usize, usize) {
        (self.running().len(), self.windows.get())
    }
}

/// Serves the page for good. `outside`: as in `Setup`.
pub async fn serve(console: Rc<Console>, listener: TcpListener, outside: Option<Vec<String>>) {
    web::serve(listener, outside, panel::longest, move |ask| console.clone().answer(ask)).await;
}
