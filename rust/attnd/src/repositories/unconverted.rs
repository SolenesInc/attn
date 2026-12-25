//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
        "repositories_read",
        "repository_default_clone",
        "repository_pin",
        "repository_resolve",
    ],
    socket: &[
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
    ],
    machine: &["repository_clone", "repository_scan"],
    parts: &[(
        "showing the branch that the folder of a session moves to",
        "a session keeps the branch it had",
    )],
    ..Unconverted::NOTHING
};
