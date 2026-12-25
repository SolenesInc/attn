//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "cancel_countdown",
        "clear_warnings",
        "fork_offer_dismiss",
        "fork_offer_open",
        "get_recent_locations",
        "install_codex_update",
        "recent_files",
        "rename_session",
        "restart_shared_codex",
        "set_session_context_window_cap",
        "set_session_priority",
        "settle_turn",
        "snooze_turn",
        "wait_session",
        "wake_turn",
    ],
    socket: &[
        "codex_machine",
        "codex_machines",
        "codex_status",
        "rename_session",
        "restart_shared_codex",
        "set_session_context_window_cap",
        "set_session_priority",
        "snooze_turn",
        "wake_turn",
    ],
    machine: &["adopt_server_conversation", "find_missing_files"],
    catalog: &["list", "turn hide", "turn open", "turn settle"],
    settings: &[&setting::SESSIONS_FILTERS],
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
