use std::time::{Duration, Instant};

use bedrock_bot::net::identity::{Key, Papers};
use bedrock_bot::net::link::{Link, Next, packets};
use bedrock_bot::net::login::{Login, Step};
use bedrock_bot::net::Failure;
use bedrock_bot::proto::packets::{self as proto, Event};
use bedrock_bot::proto::{Outbox, send};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let port: u16 = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(19132);
    str0m::crypto::from_feature_flags().install_process_default();
    let key = Key::new();
    let papers = Papers::offline("RustBot", &key);
    let started = Instant::now();
    let mut link = Link::connect("127.0.0.1", port, &key, &papers.token).await?;
    println!("{:?} answered", started.elapsed());
    let mut login = Login { key: &key, papers: &papers, account: "RustBot", server: format!("127.0.0.1:{port}"), skin: Default::default() };
    let mut out = Outbox::default();
    let mut me = 0;
    let mut seen = std::collections::BTreeMap::new();
    let end = started + Duration::from_secs(20);
    while Instant::now() < end {
        match link.next(end).await? {
            Next::Open => {
                println!("{:?} open", started.elapsed());
                out.push(send::request_network_settings());
            }
            Next::Batch(batch) => {
                for packet in packets(&batch) {
                    let id = packet[0] as u32 & 0x7f | if packet[0] > 127 { (packet[1] as u32) << 7 } else { 0 };
                    let event = match proto::read(packet) {
                        Ok(Some(e)) => e,
                        Ok(None) => { seen.entry((id, "skipped")).and_modify(|n| *n += 1).or_insert(1); continue }
                        Err(e) => { println!("packet {id}: {e}"); continue }
                    };
                    seen.entry((id, "read")).and_modify(|n| *n += 1).or_insert(1);
                    match &event {
                        Event::StartGame(g) => { me = g.runtime_id; println!("{g:?}") }
                        Event::Disconnect { .. } | Event::Text { .. } | Event::PlayStatus(_) | Event::PlayerList(_) => println!("{event:?}"),
                        _ => {}
                    }
                    match login.on(&event, me, &mut out)? {
                        Step::Marked => link.start_marking(),
                        Step::Spawned => {
                            println!("{:?} spawned", started.elapsed());
                            out.push(send::loading_screen(1, None));
                            out.push(send::loading_screen(2, None));
                            out.push(send::chat("RustBot", "Hello from Rust"));
                        }
                        Step::Other => {}
                    }
                }
            }
            Next::Quiet => {}
        }
        link.send(&mut out.waiting)?;
    }
    println!("{seen:?}");
    out.push(send::goodbye("bye"));
    link.send(&mut out.waiting)?;
    link.close().await;
    Ok(())
}
