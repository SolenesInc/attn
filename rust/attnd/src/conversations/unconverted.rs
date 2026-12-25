//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "resolve_sessions",
        "retry_launch",
        "session_list",
        "session_reopen",
        "session_show",
    ],
    socket: &["session_list", "session_reopen", "session_show"],
    machine: &["reopen_inspect", "reopen_worktree"],
    catalog: &[
        "session bell",
        "session list",
        "session priority",
        "session rename",
        "session reopen",
        "session routing",
        "session show",
        "session snooze",
        "session transcript",
        "session unsnooze",
    ],
    ..Unconverted::NOTHING
};
