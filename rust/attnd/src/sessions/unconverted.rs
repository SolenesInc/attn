//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "cancel_countdown",
        "clear_warnings",
        "fork_offer_dismiss",
        "fork_offer_open",
        "get_recent_locations",
        "install_codex_update",
        "recent_files",
        "reload_session",
        "rename_session",
        "restart_shared_codex",
        "session_messages_get",
        "set_session_context_window_cap",
        "set_session_priority",
        "settle_turn",
        "snooze_turn",
        "wait_session",
        "wake_turn",
    ],
    socket: &[
        "caller_session",
        "codex_machine",
        "codex_machines",
        "codex_status",
        "inject_test_session",
        "rename_session",
        "restart_shared_codex",
        "set_session_context_window_cap",
        "set_session_priority",
        "snooze_turn",
        "unregister",
        "wake_turn",
    ],
    machine: &[
        "adopt_server_conversation",
        "agent_catalog",
        "agent_launch_close",
        "conversation_readiness",
        "find_missing_files",
        "launch_committed",
    ],
    catalog: &["list", "turn open", "turn settle"],
    steps: &[
        Step::RecoverChatHarnesses,
        Step::RecoverHarnessMonitors,
        Step::ResumeLaunches,
        Step::SeedSessionLifecycles,
        Step::StartHarnesses,
        Step::WatchRecoveredLaunches,
    ],
    settings: &[&setting::SESSIONS_FILTERS],
    parts: &[
        (
            "resuming a launch that a restart cut",
            "the launch is marked failed, and its error says to close the terminal and open another",
        ),
        (
            "starting the terminal of a session that is open already",
            "the start is refused; attaching to the terminal of a recoverable session starts it",
        ),
        (
            "a turn for a launch that failed",
            "only the launch step carries the failure",
        ),
        (
            "agents and chats that the Go daemon started",
            "they keep the state it left them in, and starting one again is refused",
        ),
        (
            "running on a folder where the Go daemon has agents or a launch in progress",
            "do not: recovery ends the adapters' terminals, marks a step of the launch failed, and overwrites the agents' states",
        ),
    ],
    ..Unconverted::NOTHING
};
