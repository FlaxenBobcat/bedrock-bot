//! The life of a bot: joins, runs its ticks, answers orders, and joins again when the connection is lost.

use std::future::Future;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};

use super::Bot;
use super::life::{Life, Progress, SignIn};
use super::orders::NOT_HERE;
use super::report::Report;
use crate::game::data::data;
use crate::mistake;
use crate::net::identity::{Key, Papers, Passport, unix_time};
use crate::net::link::{Link, Next, packets};
use crate::net::login::{Login, Step};
use crate::net::{Failure, is_this_pc, microsoft};
use crate::proto::packets::{self, Event};
use crate::proto::send;
use crate::skin::Skin;

const TICK: Duration = Duration::from_millis(50);
/// After a longer pause than this, such as the PC having slept, the ticks we missed are skipped.
const LONGEST_PAUSE: Duration = Duration::from_millis(500);
/// Time to leave before the next tick when thinking about a route.
const SPARE: Duration = Duration::from_millis(3);
/// The wait before joining again doubles with every try that comes to nothing, up to this.
const LONGEST_WAIT: f64 = 120.0;
const FILES_EVERY: Duration = Duration::from_secs(1);

/// What the bot said to an order and how far the order has got, or why it isn't one.
pub type Answer = Result<(String, Progress), String>;

/// What others may ask of a running bot.
pub enum Order {
    /// An order from the panel, with where its answer goes.
    Command {
        name: String,
        args: Vec<String>,
        reply: oneshot::Sender<Answer>,
    },
    State(oneshot::Sender<Report>),
    Leave,
}

enum Ended {
    /// We left ourselves.
    Left,
    Lost(Failure),
}

/// How long to wait before joining again, after so many tries in a row that came to nothing. Up to a fifth more, so that
/// bots don't all come back at once.
fn wait_to_rejoin(seconds: u64, failures: u32, chance: f64) -> Duration {
    let seconds = seconds as f64;
    let wait = (seconds * 2f64.powi(failures.min(20) as i32)).min(seconds.max(LONGEST_WAIT));
    Duration::from_secs_f64(wait * (1.0 + chance / 5.0))
}

/// Runs a bot until it's told to leave, or until it has lost its connection and isn't to join again.
pub async fn run(life: Rc<Life>, mut orders: mpsc::Receiver<Order>) {
    let files = ["STOP", "CMD"].map(|f| life.settings.folder.join(f));
    for file in &files {
        let _ = std::fs::remove_file(file);
    }
    loop {
        match mistake::catch_in(live(&life, &mut orders)).await {
            Ok(Ended::Left) => return,
            Ok(Ended::Lost(why)) => {
                let why = why.to_string();
                if name_is!(&why, "(?i)skin")
                    && let Some(skin) = life.worn_skin.take()
                {
                    life.refused_skin.replace(Some(skin));
                    life.log("The server does not accept this skin. Trying again with the default one.");
                }
                if name_is!(&why, "(?i)authenticat") {
                    life.passport.take();
                }
                life.log(format!("Disconnected: {why}"));
            }
            Err(why) => life.log(format!("Disconnected: {why}")),
        }
        if life.settings.reconnect_seconds == 0 {
            return;
        }
        let failures = life.failures.replace(life.failures.get() + 1);
        let pause = wait_to_rejoin(life.settings.reconnect_seconds, failures, rand::random());
        life.log(format!("Reconnecting in {:.0}s", pause.as_secs_f64()));
        if meanwhile(&life, &mut orders, tokio::time::sleep(pause)).await.is_none() {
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
                Some(Order::Command { reply, .. }) => _ = reply.send(Err(NOT_HERE.into())),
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

/// Who we are to this server. For a Microsoft account that can mean waiting until someone has signed in.
async fn passport(life: &Life) -> Result<Rc<Passport>, Failure> {
    let settings = &life.settings;
    let key = Key::default();
    if settings.offline {
        let papers = Papers::offline(&settings.username, &key);
        return Ok(Rc::new(Passport { key, papers }));
    }
    if !is_this_pc(&settings.host) {
        return Err("the connection to a server on another computer isn't protected, so a Microsoft account can't be used there".into());
    }
    if let Some(passport) = life.passport.borrow().as_ref().filter(|p| p.papers.good_until > unix_time()) {
        return Ok(passport.clone());
    }
    let folder = settings.sign_in_folder.clone().unwrap_or_else(|| settings.folder.join("auth-cache"));
    let show = |code: Option<(&str, &str)>| {
        life.sign_in.replace(code.map(|(url, code)| SignIn { url: url.into(), code: code.into() }));
        if let Some((url, code)) = code {
            life.log(format!("Microsoft sign-in: open {url} and enter the code {code}"));
        }
    };
    let papers = microsoft::sign_in(&settings.username, &folder, &key, show).await?;
    life.log(format!("Signed in with Microsoft as {}.", papers.name));
    let passport = Rc::new(Passport { key, papers });
    life.take_passport(passport.clone());
    Ok(passport)
}

/// Our own skin for the login, if we have one.
fn dress(life: &Life) -> serde_json::Map<String, serde_json::Value> {
    let skin = life.settings.skin_file.as_deref().map_or(Ok(None), Skin::read).unwrap_or_else(|why| {
        life.log(format!("Can't use the skin, so it has the default one: {why}"));
        None
    });
    let skin = skin.filter(|s| life.refused_skin.borrow().as_ref() != Some(s));
    let fields = skin.as_ref().map(|skin| {
        life.log(format!("Wearing its own skin ({} arms).", skin.arms.name()));
        skin.for_login()
    });
    life.worn_skin.replace(skin);
    fields.unwrap_or_default()
}

/// One connection, from joining to its end.
async fn live(life: &Rc<Life>, orders: &mut mpsc::Receiver<Order>) -> Ended {
    let settings = &life.settings;
    life.log(format!(
        "Connecting to {}:{} as {} ({})...",
        settings.host,
        settings.port,
        settings.username,
        if settings.offline { "offline" } else { "Microsoft account" }
    ));
    let way_in = async {
        let passport = passport(life).await?;
        let link = Link::connect(&settings.host, settings.port, &passport.key, &passport.papers.token).await?;
        Ok((passport, link))
    };
    let asked = meanwhile(life, orders, way_in).await;
    life.sign_in.take();
    let (passport, link) = match asked {
        Some(Ok(both)) => both,
        Some(Err(why)) => return Ended::Lost(why),
        None => return Ended::Left,
    };
    let login = Login {
        key: &passport.key,
        papers: &passport.papers,
        account: &settings.username,
        server: format!("{}:{}", settings.host, settings.port),
        skin: dress(life),
    };
    let bot = Bot::new(life.clone());
    let mut session = Session { bot: bot.clone(), link, login, spawned: false, began: Instant::now() };
    let ended = session.run(orders).await.unwrap_or_else(Ended::Lost);
    bot.end();
    if matches!(ended, Ended::Left) {
        life.log("Leaving...");
        life.unfinished.take();
        bot.send(send::goodbye("Bot shutting down"));
        let _ = session.flush();
    }
    session.link.close().await;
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
                    if self.bot.is_dropped() {
                        return Err("the server has gone quiet".into());
                    }
                } else if self.began.elapsed().as_secs() >= self.bot.life.settings.join_seconds {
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
                        Err(e) => {
                            self.bot.log(format!("A message of the server makes no sense ({}): {e}", packet.first().copied().unwrap_or_default()))
                        }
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
            return Err(format!("Kicked: {why} [reason: {}]", data().reason(*reason)).into());
        }
        let step = self.login.on(&event, self.bot.me.get(), &mut self.bot.out.borrow_mut())?;
        if step == Step::Marked {
            self.link.start_marking();
        }
        self.bot.on(event);
        if step == Step::Spawned && !self.spawned {
            self.spawned = true;
            self.bot.life.failures.set(0);
            self.bot.on_spawned();
        }
        Ok(())
    }

    /// Returns whether to stay.
    fn obey(&self, order: Option<Order>) -> bool {
        match order {
            Some(Order::Command { name, args, reply }) => {
                let answer = self.bot.order_from_panel(&name, &args);
                _ = reply.send(answer.map(|text| (text, self.bot.life.progress.borrow().clone())));
            }
            Some(Order::State(reply)) => _ = reply.send(self.bot.report()),
            Some(Order::Leave) | None => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_longer_after_every_failure() {
        let waits = |seconds| [0, 1, 2, 3, 4, 9, 1000].map(|failures| wait_to_rejoin(seconds, failures, 0.0).as_secs());
        assert_eq!(waits(10), [10, 20, 40, 80, 120, 120, 120]);
        assert_eq!(waits(300), [300; 7]);
        assert_eq!(wait_to_rejoin(10, 0, 1.0).as_secs(), 12);
    }

    /// A server that lets us in and then says nothing more, though its side of the connection stays up: that's what's left of
    /// us once the game has dropped us there.
    async fn mute_server(listener: tokio::net::TcpListener) {
        use str0m::change::SdpOffer;
        use str0m::net::{Protocol, Receive};
        use str0m::{Candidate, Input, Output, RtcConfig};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut asked = Vec::new();
        let offer = loop {
            stream.read_buf(&mut asked).await.unwrap();
            let text = String::from_utf8_lossy(&asked).into_owned();
            let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
            let size: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
            if body.len() >= size {
                break body.lines().filter(|l| !l.starts_with("a=identity")).map(|l| format!("{l}\r\n")).collect::<String>();
            }
        };
        let offer = SdpOffer::from_sdp_string(&offer).unwrap();
        // The bot lists the address it has in the network.
        let line = offer.to_sdp_string();
        let address = line.lines().find(|l| l.starts_with("a=candidate:")).unwrap().split(' ').nth(4).unwrap().to_owned();
        let socket = tokio::net::UdpSocket::bind((address.as_str(), 0)).await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut rtc = RtcConfig::new().clear_codecs().build(Instant::now());
        rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
        let answer = rtc.sdp_api().accept_offer(offer).unwrap().to_sdp_string();
        stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}", answer.len()).as_bytes()).await.unwrap();
        let mut buffer = [0; 2048];
        loop {
            let wake = match rtc.poll_output().unwrap() {
                Output::Transmit(t) => {
                    socket.send_to(&t.contents, t.destination).await.unwrap();
                    continue;
                }
                Output::Event(_) => continue,
                Output::Timeout(at) => at,
            };
            tokio::select! {
                got = socket.recv_from(&mut buffer) => {
                    let (size, source) = got.unwrap();
                    let contents = buffer[..size].try_into().unwrap();
                    let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents });
                    rtc.handle_input(input).unwrap();
                }
                () = tokio::time::sleep_until(wake.into()) => rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            }
        }
    }

    #[tokio::test]
    async fn notices_that_the_server_has_dropped_us() {
        use crate::bot::life::Settings;
        use crate::bot::life::Journal;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stay = async {
            let key = Key::default();
            let papers = Papers::offline("Test", &key);
            let link = Link::connect("127.0.0.1", port, &key, &papers.token).await.unwrap();
            let settings = Settings { folder: std::env::temp_dir().join("bedrock-bot-dropped"), ..Settings::default() };
            let life = Rc::new(Life::new(settings, Journal::new(|_| ())));
            let login = Login { key: &key, papers: &papers, account: "Test", server: String::new(), skin: serde_json::Map::new() };
            let mut session = Session { bot: Bot::new(life), link, login, spawned: true, began: Instant::now() };
            let (_orders, mut inbox) = mpsc::channel(1);
            tokio::time::timeout(Duration::from_secs(75), session.run(&mut inbox)).await
        };
        let ended = tokio::select! {
            ended = stay => ended,
            () = mute_server(listener) => unreachable!(),
        };
        let Ok(Err(why)) = ended else { panic!("it still thinks it's in the game") };
        assert!(why.to_string().contains("quiet"), "{why}");
    }
}
