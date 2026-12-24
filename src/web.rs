//! A small web server, for pages that only this PC can open.

use std::convert::Infallible;
use std::future::Future;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Frame, Incoming};
use hyper::header::{HOST, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use tokio::net::TcpListener;
use tokio::time::Interval;

/// How much of a message that's too long we still read. Without that, the sender never gets to see our answer.
const PATIENCE: usize = 5_000_000;
const HEADERS: [(&str, &str); 4] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    (
        "content-security-policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
];

/// What a page wants.
pub enum Ask {
    /// Something to look at: the path, and what follows a "?".
    Get(String, String),
    /// Something to do.
    Post(String, Vec<u8>),
}

pub struct Reply {
    status: StatusCode,
    kind: &'static str,
    body: Answer,
    /// It never changes, so the browser needn't ask again.
    is_lasting: bool,
}

impl Reply {
    pub fn text(kind: &'static str, text: impl Into<Bytes>) -> Reply {
        Reply { status: StatusCode::OK, kind, body: Answer::Whole(Some(text.into())), is_lasting: false }
    }

    pub fn json(value: &impl Serialize) -> Reply {
        Reply::text("application/json", serde_json::to_vec(value).expect("our answers have a JSON form"))
    }

    pub fn error(status: u16, why: impl Into<String>) -> Reply {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Reply { status, ..Reply::json(&serde_json::json!({ "error": why.into() })) }
    }

    pub fn not_found() -> Reply {
        Reply::error(404, "Not found")
    }

    pub fn with_status(self, status: u16) -> Reply {
        Reply { status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), ..self }
    }

    /// Never ends, until the page is closed. `held` is let go then.
    pub fn open(held: impl Sized + 'static) -> Reply {
        Reply {
            status: StatusCode::OK,
            kind: "text/event-stream",
            body: Answer::Open { beat: tokio::time::interval(Duration::from_secs(20)), _held: Box::new(held) },
            is_lasting: false,
        }
    }

    pub fn to_keep(self) -> Reply {
        Reply { is_lasting: true, ..self }
    }
}

enum Answer {
    Whole(Option<Bytes>),
    Open { beat: Interval, _held: Box<dyn std::any::Any> },
}

impl Body for Answer {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        match &mut *self {
            Answer::Whole(text) => Poll::Ready(text.take().map(|t| Ok(Frame::data(t)))),
            Answer::Open { beat, .. } => beat.poll_tick(context).map(|_| Some(Ok(Frame::data(Bytes::from_static(b": still here\n\n"))))),
        }
    }
}

/// The message that came with a request, unless it's longer than `most`.
async fn read_body(mut body: Incoming, most: usize) -> Option<Vec<u8>> {
    let (mut read, mut extra) = (Vec::new(), 0);
    while let Some(Ok(frame)) = body.frame().await {
        let Some(data) = frame.data_ref() else { continue };
        if extra == 0 && read.len() + data.len() <= most {
            read.extend_from_slice(data);
        } else {
            extra += data.len();
            if extra > PATIENCE {
                break;
            }
        }
    }
    (extra == 0).then_some(read)
}

/// Other websites open in the same browser can reach this PC's ports. The check of the address stops them reading a page
/// under another name, and the custom header can't be sent from another site, so they can't give orders.
async fn understand(request: Request<Incoming>, names: &Names, longest: fn(&str) -> usize) -> Result<Ask, Reply> {
    if !names.include(request.headers().get(HOST).and_then(|h| h.to_str().ok()).unwrap_or_default()) {
        return Err(Reply::error(403, "Wrong address"));
    }
    let path = request.uri().path().to_owned();
    if request.method() == Method::GET {
        return Ok(Ask::Get(path, request.uri().query().unwrap_or_default().to_owned()));
    }
    if request.method() != Method::POST {
        return Err(Reply::not_found());
    }
    if request.headers().get("x-panel").is_none_or(|v| v != "1") {
        return Err(Reply::error(403, "Not from our own page"));
    }
    let most = longest(&path);
    read_body(request.into_body(), most).await.map(|body| Ask::Post(path, body)).ok_or_else(|| Reply::error(413, "Too long"))
}

/// The names a page may be opened under.
pub struct Names {
    port: u16,
    /// When other computers may open it too, as in a container: the names it has besides those of a home network.
    /// Through a container's port mapping they come with any port.
    outside: Option<Vec<String>>,
}

/// If only a home network can have this name. A website can point a name of its own at any address, but not one of these.
fn is_at_home(name: &str) -> bool {
    if let Ok(ip) = name.parse::<Ipv4Addr>() {
        // The last are those of VPNs such as Tailscale.
        return ip.is_private() || ip.is_loopback() || ip.is_link_local() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64);
    }
    if let Some(ip) = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local());
    }
    let name = name.to_ascii_lowercase();
    let first = [".local", ".lan", ".internal", ".home.arpa"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(&name);
    !first.is_empty() && first.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Names {
    fn include(&self, host: &str) -> bool {
        let (name, port) = match host.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (name, port),
            _ => (host, ""),
        };
        let is_this_pc = matches!(name, "localhost" | "127.0.0.1") && port == self.port.to_string();
        is_this_pc || self.outside.as_ref().is_some_and(|names| is_at_home(name) || names.iter().any(|n| n.eq_ignore_ascii_case(name)))
    }
}

/// Answers pages for good. `outside`: see `Names`; without it only this PC can open them. `longest`: the
/// most that may be sent to an address. Needs a `LocalSet` around it.
pub async fn serve<F>(listener: TcpListener, outside: Option<Vec<String>>, longest: fn(&str) -> usize, answer: impl Fn(Ask) -> F + Clone + 'static)
where
    F: Future<Output = Reply> + 'static,
{
    let names = Rc::new(Names { port: listener.local_addr().map_or(0, |a| a.port()), outside });
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let (answer, names) = (answer.clone(), names.clone());
        let service = service_fn(move |request| {
            let (answer, names) = (answer.clone(), names.clone());
            async move {
                let reply = match understand(request, &names, longest).await {
                    Ok(ask) => answer(ask).await,
                    Err(refusal) => refusal,
                };
                let mut response = Response::builder().status(reply.status).header("content-type", format!("{}; charset=utf-8", reply.kind));
                let keep = if reply.is_lasting { "private, max-age=604800" } else { "no-store" };
                for (name, value) in HEADERS.into_iter().chain([("cache-control", keep)]) {
                    response = response.header(name, HeaderValue::from_static(value));
                }
                Ok::<_, Infallible>(response.body(reply.body).expect("the parts of a reply are valid"))
            }
        });
        tokio::task::spawn_local(async move {
            // A page that's closed in the middle of something is no news.
            let _ = http1::Builder::new().timer(TokioTimer::new()).serve_connection(TokioIo::new(stream), service).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_only_open_under_our_own_names() {
        let names = Names { port: 8440, outside: None };
        for good in ["localhost:8440", "127.0.0.1:8440"] {
            assert!(names.include(good), "{good}");
        }
        for bad in ["", "localhost", "localhost:8441", "evil.example:8440", "tower.local:8440", "192.168.1.5:8440"] {
            assert!(!names.include(bad), "{bad}");
        }
    }

    #[test]
    fn a_container_can_be_reached_from_the_home_network() {
        let names = Names { port: 8440, outside: Some(vec!["bots.example".into()]) };
        let home =
            ["192.168.1.5:8440", "10.0.0.2", "172.16.3.4:9000", "100.100.1.2:8440", "[fd00::5]:8440", "tower:8440", "Tower.local:9000", "tower.lan"];
        for good in home.into_iter().chain(["localhost:9000", "Bots.example:8440"]) {
            assert!(names.include(good), "{good}");
        }
        let far = ["", ":8440", ".local", "evil.example:8440", "tower.local.evil.example:8440", "evil.example.local", "tower.", "tower.local:80x"];
        for bad in far.into_iter().chain(["8.8.8.8:8440", "100.128.0.1", "172.32.0.1", "[2001:db8::1]:8440"]) {
            assert!(!names.include(bad), "{bad}");
        }
    }
}
