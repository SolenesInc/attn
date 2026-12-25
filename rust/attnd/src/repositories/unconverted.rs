//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
    ],
    socket: &[
        "kept_conversation_forget",
        "kept_conversation_keep",
        "kept_conversation_list",
    ],
    parts: &[
        (
            "showing the branch that the folder of a session moves to",
            "a session keeps the branch it had",
        ),
        (
            "picking the machine and the clone for a start that names only a repository",
            "a start names its folder",
        ),
    ],
    ..Unconverted::NOTHING
};
