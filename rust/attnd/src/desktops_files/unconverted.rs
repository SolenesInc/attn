//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "artifact_comment",
        "browser_control_result",
        "callout_result",
        "code_nav_setup",
        "tile_result",
    ],
    machine: &["tile_shot_write"],
    catalog: &[
        "browser back",
        "browser click",
        "browser command",
        "browser cookies",
        "browser find",
        "browser forward",
        "browser open",
        "browser pdf",
        "browser press",
        "browser reload",
        "browser screenshot",
        "browser scroll",
        "browser snapshot",
        "browser type",
        "browser wait",
        "callout anchors",
        "callout show",
        "tile call",
        "tile close",
        "tile ls",
        "tile press",
        "tile shot",
        "tile show",
        "tile wait",
    ],
    gateway: &["file_chunk", "file_close", "file_open"],
    parts: &[
        (
            "reading a relative path or evidence on the outpost that the caller runs on",
            "no outpost is connected, so every caller runs on this machine",
        ),
        (
            "telling the outposts to forget the files of a deleted profile",
            "no outpost is connected, and each prunes its own cache",
        ),
    ],
    ..Unconverted::NOTHING
};
