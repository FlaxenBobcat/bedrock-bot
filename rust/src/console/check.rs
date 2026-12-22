//! Looks whether a server can be joined, without joining it, and puts the reasons for being turned away into plain words.

use std::net::Ipv4Addr;
use std::pin::pin;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket, lookup_host};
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
    /// How many players it takes, if it says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
    /// It answers, but there's no place left just now.
    #[serde(skip)]
    pub is_full: bool,
}

impl Verdict {
    fn yes(text: impl Into<String>, max: Option<u32>) -> Verdict {
        Verdict { ok: true, text: text.into(), max, is_full: false }
    }

    fn no(text: impl Into<String>) -> Verdict {
        Verdict { ok: false, text: text.into(), max: None, is_full: false }
    }
}

fn other_version(version: &str) -> String {
    let which = if version.is_empty() { String::new() } else { format!(" ({version})") };
    format!("The server runs a different version of Minecraft{which}. This program speaks {GAME_VERSION}.")
}

enum Web {
    Game,
    Website,
}

/// Servers from 1.26.70 on take the first handshake over HTTP.
async fn ask_web(host: &str, port: u16) -> std::io::Result<Web> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(format!("GET /v1/join/1 HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let mut head = Vec::new();
    (&mut stream).take(4096).read_to_end(&mut head).await?;
    let head = String::from_utf8_lossy(&head).to_lowercase();
    if !head.starts_with("http/") {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(if head.contains("text/html") { Web::Website } else { Web::Game })
}

/// What older servers say about themselves.
struct Pong {
    name: String,
    version: String,
    used: Option<u32>,
    max: Option<u32>,
}

async fn ping(host: &str, port: u16) -> std::io::Result<Pong> {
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

fn read_pong(answer: &[u8]) -> Option<Pong> {
    if answer.first() != Some(&0x1c) {
        return None;
    }
    let text = String::from_utf8_lossy(answer.get(35..)?);
    let parts: Vec<&str> = text.split(';').collect();
    if !parts[0].starts_with("MC") {
        return None;
    }
    let part = |i: usize| parts.get(i).copied().unwrap_or_default();
    // "§a" and the like are colours.
    let mut name = String::new();
    let mut letters = part(1).chars();
    while let Some(c) = letters.next() {
        if c == '§' {
            letters.next();
        } else if name.len() < 60 {
            name.push(c);
        }
    }
    Some(Pong { name, version: part(3).into(), used: part(4).parse().ok(), max: part(5).parse().ok().filter(|&m| m > 0) })
}

pub async fn check(host: &str, port: u16, offline: bool) -> Verdict {
    let (mut web, mut old) = (pin!(timeout(PATIENCE, ask_web(host, port))), pin!(timeout(PATIENCE, ping(host, port))));
    // Both at once. When it answers the way we need, there's no reason to wait for an answer of the old kind.
    let (web, old) = tokio::select! {
        web = &mut web => if let Ok(Ok(Web::Game)) = web { (web, None) } else { (web, Some(old.await)) },
        old = &mut old => (web.await, Some(old)),
    };
    if let Ok(Ok(Web::Game)) = web {
        if !offline && !is_this_pc(host) {
            return Verdict::no(NEEDS_THIS_PC);
        }
        return Verdict::yes(
            "Found the server. It doesn't say which version it runs or whether it has an allow list; the first bot will tell.",
            None,
        );
    }
    if let Some(Ok(Ok(pong))) = old {
        // It would answer over the web if it spoke the way we do.
        return match (pong.used, pong.max) {
            _ if !pong.version.split('.').take(3).eq(GAME_VERSION.split('.')) => Verdict::no(other_version(&pong.version)),
            (Some(used), Some(max)) if used >= max => {
                Verdict { is_full: true, ..Verdict::no(format!("The server is full: {used} of {max} players.")) }
            }
            (used, max) => {
                let places = used.zip(max).map(|(used, max)| format!(", with {used} of {max} players")).unwrap_or_default();
                let name = if pong.name.is_empty() { "the server" } else { &pong.name };
                Verdict::yes(format!("Found “{name}”{places}."), max)
            }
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
        assert_eq!((pong.name.as_str(), pong.version.as_str(), pong.used, pong.max), ("My server", "1.26.10", Some(3), Some(10)));
        assert!(read_pong(&answer[..20]).is_none());
        assert!(read_pong(&[&[0x1c][..], &[0; 34], b"hello"].concat()).is_none());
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
