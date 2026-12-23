pub mod buf;
pub mod nbt;
pub mod packets;
pub mod send;

pub use buf::{Broken, Pos, Read, Reader, Vec3, Writer, pos, vec3};

/// Packets on their way out, each with its length in front.
#[derive(Default)]
pub struct Outbox {
    pub waiting: Vec<u8>,
}

impl Outbox {
    pub fn push(&mut self, packet: Writer) {
        let mut w = Writer { out: std::mem::take(&mut self.waiting) };
        w.sized(&packet.out);
        self.waiting = w.out;
    }
}
