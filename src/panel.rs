//! A bot's own page: what it's doing, what it carries, and buttons for the usual orders.

use std::sync::Arc;

use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};

use crate::bot::build::plans;
use crate::bot::life::Journal;
use crate::bot::report::Report;
use crate::bot::run::{Answer, Order};
use crate::pictures::Pictures;
use crate::skin::Skin;
use crate::web::{Ask, Reply};

pub const LONGEST_ORDER: usize = 2000;
/// The longest thing a page sends other than a building plan is a skin.
const LONGEST: usize = 1 << 20;

/// The most that may be sent to an address.
pub fn longest(path: &str) -> usize {
    if path.ends_with("/plan") { plans::LONGEST_UPLOAD } else { LONGEST }
}

/// An order as a page sends it.
#[derive(Debug, Deserialize)]
struct Command {
    name: String,
    #[serde(default)]
    args: Vec<Word>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Word {
    Text(String),
    Number(serde_json::Number),
}

pub const GONE: &str = "The bot isn't running.";

/// A running bot, as others see it.
#[derive(Clone)]
pub struct Handle {
    pub orders: mpsc::Sender<Order>,
    pub journal: Arc<Journal>,
}

impl Handle {
    /// None: the bot has ended.
    pub async fn state(&self) -> Option<Report> {
        let (reply, answer) = oneshot::channel();
        self.orders.send(Order::State(reply)).await.ok()?;
        answer.await.ok()
    }

    pub async fn command(&self, name: impl Into<String>, args: Vec<String>) -> Answer {
        let (reply, answer) = oneshot::channel();
        self.orders.send(Order::Command { name: name.into(), args, reply }).await.map_err(|_| GONE)?;
        answer.await.map_err(|_| GONE)?
    }
}

/// Answers the page of one bot. `path` starts after the address of the page itself.
pub async fn answer(bot: &Handle, pictures: &Pictures, path: &str, ask: Ask) -> Reply {
    match (ask, path) {
        (Ask::Get(..), "") => Reply::text("text/html", include_str!("../assets/pages/panel.html")),
        (Ask::Get(..), "panel.css") => Reply::text("text/css", include_str!("../assets/pages/panel.css")),
        (Ask::Get(..), "panel.js") => Reply::text("text/javascript", include_str!("../assets/pages/panel.js")),
        (Ask::Get(..), "state") => match bot.state().await {
            Some(report) => Reply::json(&Report { log: bot.journal.recent(), ..report }),
            None => Reply::error(503, GONE),
        },
        (Ask::Get(..), "skin") => {
            let file = bot.state().await.and_then(|report| report.skin_file);
            let own = file.and_then(|f| Skin::read(&f).ok()?);
            Reply::json(&own.as_ref().unwrap_or(&Skin::all_built_in()[0]).for_page())
        }
        (Ask::Get(..), "plans") => match bot.state().await {
            Some(report) => Reply::json(&serde_json::json!({ "names": plans::names(&report.plans_folder) })),
            None => Reply::error(503, GONE),
        },
        (Ask::Get(..), path) if let Some(reply) = pictures.answer(path).await => reply,
        (Ask::Post(_, body), "plan") => {
            let Some(report) = bot.state().await else { return Reply::error(503, GONE) };
            match plans::answer(report.plans_folder, body).await {
                Some(Ok(told)) => Reply::json(&told),
                Some(Err(why)) => Reply::error(400, why),
                None => Reply::error(400, "Not understood"),
            }
        }
        (Ask::Post(_, body), "command") if body.len() <= LONGEST_ORDER => {
            let Ok(Command { name, args }) = serde_json::from_slice(&body) else { return Reply::error(400, "Bad command") };
            let args = args
                .into_iter()
                .map(|a| match a {
                    Word::Text(text) => text,
                    Word::Number(number) => number.to_string(),
                })
                .collect();
            match bot.command(name, args).await {
                Ok((reply, _)) => Reply::json(&serde_json::json!({ "reply": reply })),
                Err(why) => Reply::error(400, why),
            }
        }
        _ => Reply::not_found(),
    }
}
