use std::time::SystemTime;

use attn_documents::bot::Line;

/// What a bot's chat said last: the line that is news, and the one that its row shows.
#[derive(Default)]
pub struct BotSaid {
    pub line: Line,
    pub row: Line,
    pub row_at: Option<SystemTime>,
    /// It is a card that asks something.
    pub asks: bool,
    /// The entry that rings once by itself, whatever run ended: a card, or a message that no run was open for.
    pub rings_as: String,
    /// A run was open when it was said, which then rings as it ends.
    pub in_run: bool,
    /// A message that no run was open for, written with its own end.
    pub sent_alone: bool,
    pub seq: i64,
    pub at: Option<SystemTime>,
}
