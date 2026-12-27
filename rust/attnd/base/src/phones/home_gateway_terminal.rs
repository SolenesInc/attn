use attnd_macros::methods;
use attnd_state::phones::home_gateway_terminal::{Chunk, Held};

/// Bounds output held for a phone that stopped granting credit. Past it, a fresh screen replaces the backlog.
const PENDING_TRIPWIRE: usize = 1 << 20;

#[methods]
impl Held {
    fn needs_screen(&self) -> bool {
        self.screens_asked > self.screens_covered
    }

    fn ask_screen(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
        self.screens_asked += 1;
    }

    /// Whether the phone fell too far behind for this output, and gets a screen instead.
    fn output(&mut self, seq: u32, data: Vec<u8>) -> bool {
        if self.detached || (!self.needs_screen() && seq <= self.floor) {
            return false;
        }
        if self.pending_bytes + data.len() > PENDING_TRIPWIRE {
            self.ask_screen();
            return true;
        }
        self.pending_bytes += data.len();
        self.pending.push_back(Chunk::Output { data, sent: 0, seq });
        false
    }

    /// The screen holds what the terminal printed up to its floor, so only what came after is still to send.
    fn cover(&mut self, floor: u32, screen_bytes: usize) {
        self.floor = floor;
        self.screens_covered = self.screens_asked;
        self.credit -= screen_bytes as i64;
        self.pending
            .retain(|chunk| !matches!(chunk, Chunk::Output { seq, .. } if *seq <= floor));
        let unsent = self.pending.iter().map(|chunk| match chunk {
            Chunk::Output { data, sent, .. } => data.len() - sent,
            _ => 0,
        });
        self.pending_bytes = unsent.sum();
    }
}
