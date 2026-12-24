//! One bot by itself, as `config.json` describes it, with its own page.

use std::rc::Rc;

use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::LocalSet;

use crate::bot::life::{Journal, Life, Settings};
use crate::bot::run::{Order, run};
use crate::panel::{self, Handle};
use crate::pictures::Pictures;
use crate::web::{self, Ask};

/// Serves the bot's page for as long as the bot runs.
async fn serve_page(port: u16, bot: Handle, pictures: Rc<Pictures>) {
    let journal = bot.journal.clone();
    match TcpListener::bind(("127.0.0.1", port)).await {
        Ok(listener) => {
            journal.log(format!("Control panel: http://localhost:{port}"));
            let answer = move |ask: Ask| {
                let (bot, pictures) = (bot.clone(), pictures.clone());
                async move {
                    let (Ask::Get(path, _) | Ask::Post(path, _)) = &ask;
                    let path = path.trim_start_matches('/').to_string();
                    panel::answer(&bot, &pictures, &path, ask).await
                }
            };
            web::serve(listener, None, panel::longest, answer).await;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => journal.log(format!("Control panel not available: port {port} is already in use")),
        Err(e) => journal.log(format!("Control panel not available: {e}")),
    }
}

/// Runs the bot until it leaves.
pub fn open(settings: Settings) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    LocalSet::new().block_on(&runtime, async {
        let (orders, inbox) = mpsc::channel(16);
        let life = Rc::new(Life::new(settings, Journal::new(|line| println!("{line}"))));
        if let Some(port) = life.settings.panel_port {
            let bot = Handle { orders: orders.clone(), journal: life.journal.clone() };
            tokio::task::spawn_local(serve_page(port, bot, Rc::new(Pictures::new(&life.settings.folder))));
        }
        tokio::task::spawn_local(async move {
            crate::told_to_end().await;
            let _ = orders.send(Order::Leave).await;
        });
        run(life, inbox).await;
    });
    Ok(())
}
