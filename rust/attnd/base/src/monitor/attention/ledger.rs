use std::time::SystemTime;

use attn_harness::attention::LogEntry;
use attn_protocol::SessionAttention;
use attn_rt::golang;

use attnd_macros::methods;
use attnd_state::monitor::attention::ledger::{Kept, SurfacedTurn};

pub fn session_attention(entry: &LogEntry, at: Option<SystemTime>) -> SessionAttention {
    let fallback = entry.fallback.map(|failure| failure.to_string());
    SessionAttention {
        at: stamp(at),
        decider: entry.decider.clone(),
        fallback_reason: fallback.is_some().then(|| entry.fallback_reason.clone()),
        fallback,
        label: entry.label.map(|label| label.to_string()),
        reason: entry.reason.clone(),
        verdict: entry
            .verdict
            .map(|kind| kind.to_string())
            .unwrap_or_default(),
    }
}

pub fn stamp(at: Option<SystemTime>) -> String {
    golang::rfc3339_nano(at.unwrap_or_else(golang::zero_time))
}

#[methods]
impl Kept {
    pub fn surface(&mut self, entry: &LogEntry) {
        let turn = SurfacedTurn {
            opened_at: entry.at,
            attention: session_attention(entry, entry.verdict_at),
        };
        self.surfaced.insert(entry.session.clone(), turn);
    }
}
