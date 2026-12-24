//! Looks whether a server can be joined, without joining it, and puts the reasons for being turned away into plain words.

use std::net::Ipv4Addr;
use std::pin::pin;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket, lookup_host};
use tokio::time::error::Elapsed;
use tokio::time::timeout;

use crate::net::identity::GAME_VERSION;
use crate::net::is_this_pc;

const PATIENCE: Duration = Duration::from_secs(4);
const ASK_AGAIN: Duration = Duration::from_millis(700);
const MAGIC: [u8; 16] = [0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78];

const NEEDS_THIS_PC: &str = "A Microsoft account can't be used here: this server's connection isn't protected, so your sign-in could be read on the way. It only works with a server on this PC. Choose “Offline” if the server allows it.";

#[derive(Debug, PartialEq, Serialize)]
pub struct Verdict {
    pub ok: bool,
    pub text: String,
    /// It answers, but there's no place left just now.
    #[serde(skip)]
    pub is_full: bool,
}

impl Verdict {
    fn yes(text: impl Into<String>) -> Verdict {
        Verdict { ok: true, text: text.into(), is_full: false }
    }

    fn no(text: impl Into<String>) -> Verdict {
        Verdict { ok: false, text: text.into(), is_full: false }
    }
}

/// How many are playing on a server and how many it takes, as far as it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Crowd {
    pub used: Option<u32>,
    pub max: Option<u32>,
}

impl Crowd {
    /// Both numbers, if there's no place left.
    fn full(self) -> Option<(u32, u32)> {
        self.used.zip(self.max).filter(|(used, max)| used >= max)
    }

    fn no_place(used: u32, max: u32) -> Verdict {
        Verdict { is_full: true, ..Verdict::no(format!("The server is full: {used} of {max} players.")) }
    }

    fn found(self, name: &str) -> String {
        let places = self.used.zip(self.max).map(|(used, max)| format!(", with {used} of {max} players")).unwrap_or_default();
        if name.is_empty() { format!("Found the server{places}.") } else { format!("Found “{name}”{places}.") }
    }
}

fn other_version(version: &str) -> String {
    let which = if version.is_empty() { String::new() } else { format!(" ({version})") };
    format!("The server runs a different version of Minecraft{which}. This program speaks {GAME_VERSION}.")
}

enum Web {
    Game(About),
    Website,
}

/// What a server says about itself.
#[derive(Debug, Default, PartialEq)]
struct About {
    name: String,
    /// Only older servers are asked for it.
    version: String,
    crowd: Crowd,
}

/// Servers from 1.26.70 on take the first handshake over HTTP. The address it goes to also tells about the server.
async fn ask_web(host: &str, port: u16) -> std::io::Result<Web> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(format!("GET /v1/join HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let mut head = Vec::new();
    (&mut stream).take(4096).read_to_end(&mut head).await?;
    read_web(&String::from_utf8_lossy(&head)).ok_or(std::io::ErrorKind::InvalidData.into())
}

fn read_web(answer: &str) -> Option<Web> {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Told {
        name: String,
        players: Option<u32>,
        max_players: Option<u32>,
    }
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((answer, ""));
    let head = head.to_lowercase();
    if !head.starts_with("http/") {
        return None;
    }
    if head.contains("text/html") {
        return Some(Web::Website);
    }
    // One that doesn't tell can still be joined.
    let told: Told = serde_json::from_str(body).unwrap_or_default();
    let crowd = Crowd { used: told.players, max: told.max_players.filter(|&m| m > 0) };
    Some(Web::Game(About { name: plain(&told.name), version: String::new(), crowd }))
}

/// A server's name without its colours, which are "§a" and the like, and not too long.
fn plain(name: &str) -> String {
    let mut plain = String::new();
    let mut letters = name.chars();
    while let Some(c) = letters.next() {
        if c == '§' {
            letters.next();
        } else if plain.len() < 60 {
            plain.push(c);
        }
    }
    plain
}

/// Asks the way older servers understand.
async fn ping(host: &str, port: u16) -> std::io::Result<About> {
    let server = lookup_host((host, port)).await?.find(|a| a.is_ipv4()).ok_or(std::io::ErrorKind::NotFound)?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    let question = [&[1u8][..], &[0; 8], &MAGIC, &rand::random::<[u8; 8]>()].concat();
    let mut answer = [0; 2048];
    loop {
        socket.send_to(&question, server).await?;
        // Windows reports a question that found nobody home as an error here.
        let Ok(Ok((size, _))) = timeout(ASK_AGAIN, socket.recv_from(&mut answer)).await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        if let Some(pong) = read_pong(&answer[..size]) {
            return Ok(pong);
        }
    }
}

fn read_pong(answer: &[u8]) -> Option<About> {
    if answer.first() != Some(&0x1c) {
        return None;
    }
    let text = String::from_utf8_lossy(answer.get(35..)?);
    let parts: Vec<&str> = text.split(';').collect();
    if !parts[0].starts_with("MC") {
        return None;
    }
    let part = |i: usize| parts.get(i).copied().unwrap_or_default();
    let crowd = Crowd { used: part(4).parse().ok(), max: part(5).parse().ok().filter(|&m| m > 0) };
    Some(About { name: plain(part(1)), version: part(3).into(), crowd })
}

type Answer<T> = Result<std::io::Result<T>, Elapsed>;

/// Asks in both ways. When the server answers the way we need, there's no answer of the old kind.
async fn ask(host: &str, port: u16) -> (Answer<Web>, Option<Answer<About>>) {
    let (mut web, mut old) = (pin!(timeout(PATIENCE, ask_web(host, port))), pin!(timeout(PATIENCE, ping(host, port))));
    tokio::select! {
        web = &mut web => if let Ok(Ok(Web::Game(_))) = web { (web, None) } else { (web, Some(old.await)) },
        old = &mut old => (web.await, Some(old)),
    }
}

/// How many are playing there. Nothing if no server answers.
pub async fn crowd(host: &str, port: u16) -> Option<Crowd> {
    match ask(host, port).await {
        (Ok(Ok(Web::Game(about))), _) | (_, Some(Ok(Ok(about)))) => Some(about.crowd),
        _ => None,
    }
}

pub async fn check(host: &str, port: u16, offline: bool) -> Verdict {
    let (web, old) = ask(host, port).await;
    if let Ok(Ok(Web::Game(about))) = web {
        if !offline && !is_this_pc(host) {
            return Verdict::no(NEEDS_THIS_PC);
        }
        if let Some((used, max)) = about.crowd.full() {
            return Crowd::no_place(used, max);
        }
        let found = about.crowd.found(&about.name);
        return Verdict::yes(format!("{found} If it has an allow list, the bots have to be on it."));
    }
    if let Some(Ok(Ok(pong))) = old {
        // It would answer over the web if it spoke the way we do.
        return match pong.crowd.full() {
            _ if !pong.version.split('.').take(3).eq(GAME_VERSION.split('.')) => Verdict::no(other_version(&pong.version)),
            Some((used, max)) => Crowd::no_place(used, max),
            None => Verdict::yes(pong.crowd.found(&pong.name)),
        };
    }
    if let Ok(Ok(Web::Website)) = web {
        return Verdict::no("Something answers there, but it is a website, not a Minecraft Bedrock server. Check the port.");
    }
    if lookup_host((host, port)).await.is_err() {
        return Verdict::no(format!("There's no computer called “{host}”. Check the address."));
    }
    Verdict::no(format!(
        "Nothing answers at {host}, port {port}. Is the server on, and are the address and port right? A firewall can also be in the way."
    ))
}

/// Why a bot isn't in the game, from the last thing it wrote about that.
pub fn explain(text: &str, name: &str) -> String {
    let text = text.strip_prefix("Disconnected: ").unwrap_or(text);
    match text {
        t if name_is!(t, r"(?i)server_?full|server is full|max(imum)? players") => "Can't join: the server is full. It keeps trying.".into(),
        t if name_is!(t, r"(?i)not_?allowed|not invited|allow-?_?list|white-?_?list") => {
            format!("Can't join: the server only lets in players on its allow list. Ask its owner to add {name}.")
        }
        t if name_is!(t, r"(?i)outdated|(older|newer) version|unsupported (server )?(protocol|version)|incompatible") => {
            format!("Can't join. {}", other_version(""))
        }
        t if name_is!(t, r"(?i)not_?authenticated|authenticate to microsoft|requires? (xbox|microsoft)") => {
            "Can't join: the server wants players to sign in with a Microsoft account. You can choose that in Settings.".into()
        }
        t if name_is!(t, r"(?i)isn't protected") => format!("Can't join. {NEEDS_THIS_PC}"),
        t if name_is!(t, r"(?i)server_?id_?conflict|logged_?in_?other") => {
            format!("Can't join: the server says {name} is already playing. It keeps trying.")
        }
        t if name_is!(t, r"(?i)can't reach|in time|connection is lost|closed the connection|has no address") => {
            "Can't reach the server. Is it on? It keeps trying.".into()
        }
        t => format!("Can't join. {t}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_an_older_server_says() {
        let text = "MCPE;§aMy §lserver;898;1.26.10;3;10;123;level;Survival;1;19132;19133;";
        let answer = [&[0x1c][..], &[0; 34], text.as_bytes()].concat();
        let pong = read_pong(&answer).unwrap();
        let crowd = Crowd { used: Some(3), max: Some(10) };
        assert_eq!(pong, About { name: "My server".into(), version: "1.26.10".into(), crowd });
        assert!(read_pong(&answer[..20]).is_none());
        assert!(read_pong(&[&[0x1c][..], &[0; 34], b"hello"].concat()).is_none());
    }

    #[test]
    fn reads_what_a_server_says_over_the_web() {
        let read = |kind: &str, body: &str| read_web(&format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n\r\n{body}"));
        let about = |body: &str| match read("application/json", body) {
            Some(Web::Game(about)) => (about.name, about.crowd.used, about.crowd.max),
            _ => panic!("not taken for a server: {body}"),
        };
        // As 1.26.71 puts it.
        let text = r#"{"name":"§aMy server","protocol":2259,"version":"1.26.71","level":"level","players":3,"maxPlayers":17,"gameType":0}"#;
        assert_eq!(about(text), ("My server".into(), Some(3), Some(17)));
        for silent in ["Not Found", "", "{}", r#"{"players":-1}"#] {
            assert_eq!(about(silent), (String::new(), None, None), "{silent}");
        }
        assert!(matches!(read("text/html", "{}"), Some(Web::Website)));
        assert!(read_web("SSH-2.0-x\r\n").is_none());
    }

    #[test]
    fn explains_being_turned_away() {
        let says = |text: &str, part: &str| assert!(explain(text, "Rex").contains(part), "{text} -> {}", explain(text, "Rex"));
        says("Disconnected: Kicked: (no message) [reason: server_full]", "is full");
        says("Disconnected: Kicked: (no message) [reason: server_id_conflict]", "Rex is already playing");
        says("Disconnected: Kicked: You are not invited to play on this server. [reason: not_allowed]", "allow list");
        says("Disconnected: the server did not answer in time", "Can't reach");
        says("Disconnected: Kicked: Bad manners [reason: kicked]", "Kicked: Bad manners");
    }

    #[tokio::test]
    async fn tells_a_website_from_a_server_and_from_nothing() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let answers = tokio::spawn(async move {
            for kind in ["text/html", "application/json"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 1000]).await.unwrap();
                stream
                    .write_all(format!("HTTP/1.1 404 Not Found\r\nContent-Type: {kind}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
            }
        });
        assert!(check("127.0.0.1", port, true).await.text.contains("a website"));
        assert!(check("127.0.0.1", port, true).await.ok);
        answers.await.unwrap();
        assert!(check("127.0.0.1", port, true).await.text.contains("Nothing answers"));
    }
}
