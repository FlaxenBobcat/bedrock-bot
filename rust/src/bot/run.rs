//! The life of a bot: joins, runs its ticks, answers orders, and joins again when the connection is lost.

use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};

use super::Bot;
use super::life::Life;
use super::report::Report;
use crate::net::Failure;
use crate::net::identity::{Key, Papers};
use crate::net::link::{Link, Next, packets};
use crate::net::login::{Login, Step};
use crate::proto::packets::{self, Event};
use crate::proto::send;

const TICK: Duration = Duration::from_millis(50);
/// After a longer pause than this, such as the PC having slept, the ticks we missed are skipped.
const LONGEST_PAUSE: Duration = Duration::from_millis(500);
/// Time to leave before the next tick when thinking about a route.
const SPARE: Duration = Duration::from_millis(3);
/// How long the server gets to let us in.
const JOIN_TIME: Duration = Duration::from_secs(30);
const FILES_EVERY: Duration = Duration::from_secs(1);

/// What others may ask of a running bot.
pub enum Order {
    /// An order from the panel, with where its answer goes.
    Command { name: String, args: Vec<String>, reply: oneshot::Sender<Result<String, String>> },
    State(oneshot::Sender<Report>),
    Leave,
}

enum Ended {
    /// We left ourselves.
    Left,
    Lost(Failure),
}

/// Runs a bot until it's told to leave, or until it has lost its connection and isn't to join again.
pub async fn run(life: Rc<Life>, mut orders: mpsc::Receiver<Order>) {
    let files = ["STOP", "CMD"].map(|f| life.settings.folder.join(f));
    for file in &files {
        let _ = std::fs::remove_file(file);
    }
    loop {
        match live(&life, &mut orders).await {
            Ended::Left => return,
            Ended::Lost(why) => life.log(format!("Disconnected: {why}")),
        }
        let pause = life.settings.reconnect_seconds;
        if pause == 0 {
            return;
        }
        life.log(format!("Reconnecting in {pause}s"));
        if meanwhile(&life, &mut orders, tokio::time::sleep(Duration::from_secs(pause))).await.is_none() {
            return;
        }
    }
}

/// Does something that takes a while when we aren't in the game, and answers whoever asks meanwhile. None: we're to leave.
async fn meanwhile<T>(life: &Life, orders: &mut mpsc::Receiver<Order>, task: impl Future<Output = T>) -> Option<T> {
    let mut task = std::pin::pin!(task);
    let mut files = tokio::time::interval(FILES_EVERY);
    loop {
        tokio::select! {
            biased;
            done = &mut task => return Some(done),
            order = orders.recv() => match order {
                Some(Order::Command { reply, .. }) => _ = reply.send(Ok("The bot is not in the game right now.".into())),
                Some(Order::State(reply)) => _ = reply.send(Report::away(life)),
                Some(Order::Leave) | None => return None,
            },
            _ = files.tick() => if is_told_to_stop(life) {
                return None;
            },
        }
    }
}

/// A file named STOP in the bot's folder makes it leave.
fn is_told_to_stop(life: &Life) -> bool {
    std::fs::remove_file(life.settings.folder.join("STOP")).is_ok()
}

/// A file named CMD runs the command written in it, as if typed in chat, such as "goto ~5 ~0".
fn read_command(life: &Life) -> Option<String> {
    let file = life.settings.folder.join("CMD");
    let text = std::fs::read_to_string(&file).ok()?;
    std::fs::remove_file(&file).ok()?;
    let (text, prefix) = (text.trim_start_matches('\u{feff}').trim(), &life.settings.command_prefix);
    match text {
        "" => None,
        text if text.starts_with(prefix) => Some(text.into()),
        text => Some(format!("{prefix}{text}")),
    }
}

/// One connection, from joining to its end.
async fn live(life: &Rc<Life>, orders: &mut mpsc::Receiver<Order>) -> Ended {
    let settings = &life.settings;
    life.log(format!("Connecting to {}:{} as {} ({})...", settings.host, settings.port, settings.username, if settings.offline { "offline" } else { "Microsoft account" }));
    let key = Key::default();
    let papers = Papers::offline(&settings.username, &key);
    let link = match meanwhile(life, orders, Link::connect(&settings.host, settings.port, &key, &papers.token)).await {
        Some(Ok(link)) => link,
        Some(Err(why)) => return Ended::Lost(why),
        None => return Ended::Left,
    };
    let login = Login { key: &key, papers: &papers, account: &settings.username, server: format!("{}:{}", settings.host, settings.port), skin: Default::default() };
    let bot = Bot::new(life.clone());
    let mut session = Session { bot: bot.clone(), link, login, spawned: false, began: Instant::now() };
    let ended = session.run(orders).await.unwrap_or_else(Ended::Lost);
    bot.end();
    if matches!(ended, Ended::Left) {
        life.log("Leaving...");
        life.unfinished.take();
        bot.send(send::goodbye("Bot shutting down"));
        if session.flush().is_ok() {
            session.link.close().await;
        }
    }
    ended
}

struct Session<'a> {
    bot: Rc<Bot>,
    link: Link,
    login: Login<'a>,
    spawned: bool,
    began: Instant,
}

impl Session<'_> {
    async fn run(&mut self, orders: &mut mpsc::Receiver<Order>) -> Result<Ended, Failure> {
        let mut due = Instant::now();
        let mut look_at_files = Instant::now();
        loop {
            let now = Instant::now();
            if now >= look_at_files {
                look_at_files = now + FILES_EVERY;
                if is_told_to_stop(&self.bot.life) {
                    return Ok(Ended::Left);
                }
                if let Some(text) = read_command(&self.bot.life) {
                    self.bot.hear("console", &text, true);
                }
            }
            if now >= due {
                if now - due > LONGEST_PAUSE {
                    due = now;
                }
                due += TICK;
                if self.spawned {
                    self.bot.run_tick();
                } else if self.began.elapsed() > JOIN_TIME {
                    return Err("the server did not let me in in time".into());
                }
                self.flush()?;
                continue;
            }
            // There's thinking to do about a route: in slices, as long as nothing else comes up.
            if now + SPARE < due && self.bot.ponder() {
                tokio::select! {
                    biased;
                    next = self.link.next(due) => self.take(next?)?,
                    order = orders.recv() => if !self.obey(order) {
                        return Ok(Ended::Left);
                    },
                    () = tokio::task::yield_now() => {}
                }
                continue;
            }
            tokio::select! {
                biased;
                next = self.link.next(due) => self.take(next?)?,
                order = orders.recv() => if !self.obey(order) {
                    return Ok(Ended::Left);
                },
            }
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.link.send(&mut self.bot.out.borrow_mut().waiting)
    }

    fn take(&mut self, next: Next) -> Result<(), Failure> {
        match next {
            Next::Open => self.bot.send(send::request_network_settings()),
            Next::Batch(batch) => {
                for packet in packets(&batch) {
                    match packets::read(packet) {
                        Ok(Some(event)) => self.react(event)?,
                        Ok(None) => {}
                        Err(e) => self.bot.log(format!("A message of the server makes no sense ({}): {e}", packet.first().copied().unwrap_or_default())),
                    }
                }
            }
            Next::Quiet => return Ok(()),
        }
        self.flush()
    }

    fn react(&mut self, event: Event) -> Result<(), Failure> {
        if let Event::Disconnect { message, reason } = &event {
            let why = if message.is_empty() { "(no message)" } else { message };
            return Err(format!("Kicked: {why} [reason: {reason}]").into());
        }
        let step = self.login.on(&event, self.bot.me.get(), &mut self.bot.out.borrow_mut())?;
        if step == Step::Marked {
            self.link.start_marking();
        }
        self.bot.on(event);
        if step == Step::Spawned && !self.spawned {
            self.spawned = true;
            self.bot.on_spawned();
        }
        Ok(())
    }

    /// Returns whether to stay.
    fn obey(&self, order: Option<Order>) -> bool {
        match order {
            Some(Order::Command { name, args, reply }) => _ = reply.send(self.bot.order_from_panel(&name, &args)),
            Some(Order::State(reply)) => _ = reply.send(self.bot.report()),
            Some(Order::Leave) | None => return false,
        }
        true
    }
}
