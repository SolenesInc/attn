//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["install_codex_update", "restart_shared_codex"],
    socket: &[
        "codex_machine",
        "codex_machines",
        "codex_status",
        "restart_shared_codex",
    ],
    machine: &["adopt_server_conversation"],
    parts: &[
        (
            "chats, and starts with a command, with text typed for the user (as the app starts the shell of a failed move check), or in an ask or a chat sign-in",
            "the start is refused, and its error names what is not converted",
        ),
        (
            "naming the automation that started a session, and whether it is in the queue of automations",
            "the app shows such a session like any other",
        ),
    ],
    ..Unconverted::NOTHING
};
