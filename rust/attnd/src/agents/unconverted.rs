//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    catalog: &["workflow install"],
    bridge_channels: &["courier"],
    settings: &[&setting::BOT_CHAT_SHOWS],
    ..Unconverted::NOTHING
};
