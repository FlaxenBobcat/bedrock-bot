//! The connection to a server. Since 1.26.70 that's WebRTC: we post an offer to the server's port over HTTP,
//! and packets then go through an encrypted data channel over UDP.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use str0m::change::SdpAnswer;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket, lookup_host};

use super::Failure;
use super::identity::Key;
use crate::proto::Reader;

const JOIN_TIME: Duration = Duration::from_secs(12);
/// How long the last packets get to arrive before we close, and the closing itself after that.
const LAST_WORDS: Duration = Duration::from_millis(600);
const GOODBYE: Duration = Duration::from_millis(200);
/// The most that goes into one message on the channel. More is cut up.
const PIECE: usize = 10_000;
/// Squeezing less than this costs more than it saves.
const WORTH_SQUEEZING: usize = 512;
const LARGEST_BATCH: u64 = 64 << 20;

const RAW_DEFLATE: u8 = 0;
const NOT_SQUEEZED: u8 = 255;

pub struct Link {
    rtc: Rtc,
    socket: UdpSocket,
    /// What the other side knows us by.
    local: SocketAddr,
    channel: ChannelId,
    open: bool,
    /// Whether batches start with a byte that says how they're squeezed. From `network_settings` on they do.
    marked: bool,
    /// The pieces so far of a message that was cut up.
    pieces: Vec<u8>,
    buffer: Box<[u8; 2048]>,
}

/// What `Link::next` found.
pub enum Next {
    /// The server's packets, each with its length in front: see `packets`.
    Batch(Vec<u8>),
    Open,
    /// Nothing until the time that was given.
    Quiet,
}

impl Link {
    /// Connects to the server. After `Next::Open`, packets can be sent.
    pub async fn connect(host: &str, port: u16, key: &Key, token: &str) -> Result<Link, Failure> {
        let server = lookup_host((host, port)).await?.find(SocketAddr::is_ipv4).ok_or_else(|| format!("{host} has no address"))?;
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let local = SocketAddr::new(own_address(server.ip()).await, socket.local_addr()?.port());

        let mut rtc = RtcConfig::new().clear_codecs().set_sctp_max_buffered_amount(8 << 20).build(Instant::now());
        rtc.add_local_candidate(Candidate::host(local, "udp")?);
        let mut changes = rtc.sdp_api();
        let channel = changes.add_channel_with_config(ChannelConfig { label: "ReliableDataChannel".into(), ..Default::default() });
        changes.add_channel_with_config(ChannelConfig {
            label: "UnreliableDataChannel".into(),
            ordered: false,
            reliability: Reliability::MaxRetransmits { retransmits: 0 },
            ..Default::default()
        });
        let (offer, pending) = changes.apply().ok_or("there is nothing to offer")?;
        let offer = offer.to_sdp_string();
        let identity = key.sign_offer(&offer, token)?;
        let offer = offer.replacen("\r\nm=", &format!("\r\na=identity:{identity}\r\nm="), 1);
        let path = format!("/v1/join/{}", rand::random::<u64>());
        let answer = tokio::time::timeout(JOIN_TIME, post(server, host, &path, &offer)).await.map_err(|_| "the server did not answer in time")??;
        let answer = SdpAnswer::from_sdp_string(&usable(&answer, server.ip())).map_err(|e| format!("the server's answer makes no sense: {e}"))?;
        rtc.sdp_api().accept_answer(pending, answer)?;
        Ok(Link { rtc, socket, local, channel, open: false, marked: false, pieces: Vec::new(), buffer: Box::new([0; 2048]) })
    }

    /// From now on batches are marked, both ways.
    pub fn start_marking(&mut self) {
        self.marked = true;
    }

    /// Sends the packets that are waiting, as one batch.
    pub fn send(&mut self, waiting: &mut Vec<u8>) -> Result<(), Failure> {
        if waiting.is_empty() || !self.open {
            return Ok(());
        }
        let mut message = Vec::with_capacity(waiting.len() + 1);
        if !self.marked {
            message.append(waiting);
        } else if waiting.len() > WORTH_SQUEEZING {
            message.push(RAW_DEFLATE);
            let mut squeeze = DeflateEncoder::new(message, Compression::default());
            squeeze.write_all(waiting)?;
            message = squeeze.finish()?;
            waiting.clear();
        } else {
            message.push(NOT_SQUEEZED);
            message.append(waiting);
        }
        let count = message.len().div_ceil(PIECE);
        let mut channel = self.rtc.channel(self.channel).ok_or("the channel is closed")?;
        let mut piece = Vec::with_capacity(PIECE.min(message.len()) + 1);
        for (i, part) in message.chunks(PIECE).enumerate() {
            piece.clear();
            piece.push(u8::try_from(count - 1 - i).map_err(|_| "that is too much to send at once")?);
            piece.extend_from_slice(part);
            if !channel.write(true, &piece)? {
                return Err("the server takes nothing any more".into());
            }
        }
        Ok(())
    }

    /// Keeps the connection going until something for us arrives or it's `until`.
    pub async fn next(&mut self, until: Instant) -> Result<Next, Failure> {
        loop {
            let wake = match self.rtc.poll_output()? {
                Output::Transmit(t) => {
                    // A send that fails is a packet lost, and those are sent again.
                    let _ = self.socket.send_to(&t.contents, t.destination).await;
                    continue;
                }
                Output::Event(event) => match event {
                    Event::ChannelOpen(id, _) if id == self.channel => {
                        self.open = true;
                        return Ok(Next::Open);
                    }
                    Event::ChannelData(data) if data.id == self.channel => match self.receive(&data.data)? {
                        Some(batch) => return Ok(Next::Batch(batch)),
                        None => continue,
                    },
                    Event::ChannelClose(id) if id == self.channel => return Err("the server closed the connection".into()),
                    Event::Closed => return Err("the server closed the connection".into()),
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => return Err("the connection is lost".into()),
                    _ => continue,
                },
                Output::Timeout(at) => at.min(until),
            };
            let now = Instant::now();
            if now >= until {
                return Ok(Next::Quiet);
            }
            if now < wake {
                tokio::select! {
                    biased;
                    got = self.socket.recv_from(&mut self.buffer[..]) => {
                        // Windows reports an earlier packet that found nobody home as an error here.
                        if let Ok((size, source)) = got {
                            let contents = self.buffer[..size].try_into()?;
                            let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: self.local, contents });
                            if self.rtc.accepts(&input) {
                                self.rtc.handle_input(input)?;
                            }
                        }
                        continue;
                    }
                    () = tokio::time::sleep_until(wake.into()) => {}
                }
            }
            self.rtc.handle_input(Input::Timeout(Instant::now()))?;
        }
    }

    /// Takes a message. Gives a whole batch, unpacked, once all its pieces are here.
    fn receive(&mut self, message: &[u8]) -> Result<Option<Vec<u8>>, Failure> {
        let (&more, part) = message.split_first().ok_or("an empty message")?;
        self.pieces.extend_from_slice(part);
        if more > 0 {
            return Ok(None);
        }
        let batch = std::mem::take(&mut self.pieces);
        if !self.marked {
            return Ok(Some(batch));
        }
        match batch.split_first() {
            Some((&NOT_SQUEEZED, plain)) => Ok(Some(plain.to_vec())),
            Some((&RAW_DEFLATE, squeezed)) => {
                let mut plain = Vec::with_capacity(squeezed.len() * 4);
                DeflateDecoder::new(squeezed).take(LARGEST_BATCH).read_to_end(&mut plain)?;
                Ok(Some(plain))
            }
            Some((other, _)) => Err(format!("packets are squeezed in an unknown way ({other})").into()),
            None => Ok(None),
        }
    }

    /// Gives what was sent a moment to arrive, then tells the other side that this is the end. Otherwise the server would
    /// keep our place for a while, and we couldn't come back.
    pub async fn close(mut self) {
        self.run_until(Instant::now() + LAST_WORDS).await;
        if self.rtc.close().is_ok() {
            self.run_until(Instant::now() + GOODBYE).await;
        }
    }

    async fn run_until(&mut self, until: Instant) {
        while self.rtc.is_alive() && matches!(self.next(until).await, Ok(Next::Batch(_) | Next::Open)) {}
    }
}

/// The packets in a batch.
pub fn packets(batch: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut r = Reader::new(batch);
    std::iter::from_fn(move || if r.left() > 0 { r.sized().ok() } else { None })
}

/// The address this PC reaches another one from. (Connecting a UDP socket sends nothing.)
async fn own_address(server: IpAddr) -> IpAddr {
    // A server on this PC lists the PC's address in the network, not the one that only works inside the PC.
    let towards = if server.is_loopback() { IpAddr::from([192, 0, 2, 1]) } else { server };
    let ask = async {
        let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        probe.connect((towards, 9)).await?;
        probe.local_addr()
    };
    ask.await.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |a| a.ip())
}

/// The answer as our side can use it. A server behind a router may only list its private addresses, so the one
/// we were given goes in as well, on the same UDP port.
fn usable(answer: &str, server: IpAddr) -> String {
    let mut lines: Vec<String> = answer.lines().filter(|l| !l.starts_with("a=identity:")).map(Into::into).collect();
    let address = server.to_string();
    let candidates: Vec<(usize, Vec<&str>)> =
        lines.iter().enumerate().filter(|(_, l)| l.starts_with("a=candidate:")).map(|(i, l)| (i, l.split(' ').collect())).collect();
    let listed = candidates.iter().any(|(_, c)| c.get(4) == Some(&address.as_str()));
    let first = candidates.iter().find(|(_, c)| c.len() > 5 && c[2].eq_ignore_ascii_case("udp"));
    if let (false, false, Some((at, first))) = (server.is_loopback(), listed, first) {
        let mut more = first.clone();
        more[0] = "a=candidate:1";
        more[4] = &address;
        let (at, more) = (*at, more.join(" "));
        lines.insert(at, more);
    }
    lines.join("\r\n") + "\r\n"
}

/// Posts our offer and returns the server's answer.
async fn post(server: SocketAddr, host: &str, path: &str, body: &str) -> Result<String, Failure> {
    let mut stream = TcpStream::connect(server).await?;
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{}\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        server.port(),
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    let mut reply = Vec::new();
    let mut part = [0; 4096];
    loop {
        if let Some((status, text)) = whole(&reply)? {
            if status != 200 || !text.starts_with("v=") {
                return Err(format!("the server refused the connection (HTTP {status}): {}", text.chars().take(200).collect::<String>()).into());
            }
            return Ok(text);
        }
        let size = stream.read(&mut part).await?;
        if size == 0 || reply.len() > 1 << 20 {
            return Err("the server's answer is incomplete".into());
        }
        reply.extend_from_slice(&part[..size]);
    }
}

/// The status and text of an HTTP reply, once all of it is there.
fn whole(reply: &[u8]) -> Result<Option<(u16, String)>, Failure> {
    let Some(end) = reply.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
    let head = String::from_utf8_lossy(&reply[..end]);
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.split(' ').nth(1)?.parse().ok()).ok_or("the server doesn't speak HTTP there")?;
    let header = |name: &str| {
        lines.clone().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned())
    };
    let mut body = &reply[end + 4..];
    if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        let mut text = Vec::new();
        loop {
            let Some(line) = body.windows(2).position(|w| w == b"\r\n") else { return Ok(None) };
            let size = usize::from_str_radix(std::str::from_utf8(&body[..line])?.split(';').next().unwrap_or("").trim(), 16)?;
            if size == 0 {
                return Ok(Some((status, String::from_utf8_lossy(&text).into_owned())));
            }
            let Some(part) = body.get(line + 2..line + 2 + size) else { return Ok(None) };
            text.extend_from_slice(part);
            let Some(rest) = body.get(line + 4 + size..) else { return Ok(None) };
            body = rest;
        }
    }
    let size: usize = header("content-length").and_then(|v| v.parse().ok()).ok_or("the server doesn't say how long its answer is")?;
    Ok(body.get(..size).map(|b| (status, String::from_utf8_lossy(b).into_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_replies_of_both_kinds() {
        let plain = b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nv=0";
        assert_eq!(whole(plain).unwrap(), Some((200, "v=0".into())));
        assert_eq!(whole(&plain[..plain.len() - 1]).unwrap(), None);
        let cut = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nv=\r\n1\r\n0\r\n0\r\n\r\n";
        assert_eq!(whole(cut).unwrap(), Some((200, "v=0".into())));
        assert_eq!(whole(&cut[..60]).unwrap(), None);
    }

    #[test]
    fn adds_the_address_we_were_given() {
        let answer = "v=0\r\na=identity:abc\r\nm=application\r\na=candidate:7 1 udp 21 10.0.0.5 7000 typ host\r\n";
        let given = usable(answer, IpAddr::from([203, 0, 113, 9]));
        assert!(given.contains("a=candidate:1 1 udp 21 203.0.113.9 7000 typ host\r\na=candidate:7 "));
        assert!(!given.contains("identity"));
        assert!(!usable(answer, IpAddr::from([127, 0, 0, 1])).contains("127.0.0.1"));
        assert!(!usable(answer, IpAddr::from([10, 0, 0, 5])).contains("a=candidate:1 "));
    }
}
