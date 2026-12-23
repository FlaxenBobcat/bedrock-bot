//! The steps from an open connection to standing in the world.

use serde_json::{Map, Value};

use super::Failure;
use super::identity::{Key, Papers};
use crate::proto::packets::Event;
use crate::proto::{Outbox, send};

const VIEW_DISTANCE: u8 = 10;

mod play_status {
    pub const LOGIN_SUCCESS: i32 = 0;
    pub const PLAYER_SPAWN: i32 = 3;
}

pub struct Login<'a> {
    pub key: &'a Key,
    pub papers: &'a Papers,
    /// What the ids of the player's device are made from.
    pub account: &'a str,
    pub server: String,
    pub skin: Map<String, Value>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    /// From now on batches are marked.
    Marked,
    Spawned,
    Other,
}

impl Login<'_> {
    /// Answers what the server asks on the way in. `me` is our id once we have one.
    pub fn on(&mut self, event: &Event, me: u64, out: &mut Outbox) -> Result<Step, Failure> {
        match event {
            Event::NetworkSettings => {
                let (identity, client) = self.papers.login(self.key, self.account, &self.server, std::mem::take(&mut self.skin));
                out.push(send::login(&identity, &client));
                return Ok(Step::Marked);
            }
            // The connection is encrypted already, so the server only waits for our yes.
            Event::Handshake => out.push(send::handshake_done()),
            Event::PlayStatus(play_status::LOGIN_SUCCESS) => {}
            Event::PlayStatus(play_status::PLAYER_SPAWN) => {
                out.push(send::initialized(me));
                return Ok(Step::Spawned);
            }
            Event::PlayStatus(other) => return Err(refusal(*other).into()),
            Event::ResourcePacksInfo => {
                out.push(send::packs_done());
                out.push(send::no_cache());
            }
            Event::ResourcePackStack => out.push(send::packs_done()),
            Event::StartGame(_) => out.push(send::chunk_radius(VIEW_DISTANCE)),
            Event::Latency { timestamp, needs_response: true } => out.push(send::latency(*timestamp)),
            _ => {}
        }
        Ok(Step::Other)
    }
}

fn refusal(status: i32) -> &'static str {
    match status {
        1 => "the server runs an older version of the game than this bot",
        2 => "the server runs a newer version of the game than this bot",
        7 => "the server is full",
        _ => "the server does not let this player in",
    }
}
