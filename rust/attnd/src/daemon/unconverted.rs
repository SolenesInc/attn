//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "profile_create",
        "profile_delete",
        "profile_rename",
        "profile_select",
        "set_client_presence",
    ],
    http: &["/ws/machine"],
    steps: &[Step::RemoveLegacyStateFile],
    parts: &[
        (
            "the app's warnings about terminals that recovery could not reach",
            "only the log tells of them",
        ),
        (
            "a start by the home's systemd unit, which waits for the running daemon to exit",
            "it is refused as any second start is, and systemd tries again every 2 seconds",
        ),
    ],
    ..Unconverted::NOTHING
};
