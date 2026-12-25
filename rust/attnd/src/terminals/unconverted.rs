//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["get_kitty_image", "get_screen_snapshot", "support_snapshot"],
    machine: &[
        "chat_start",
        "codex_machine",
        "get_kitty_image",
        "get_screen_snapshot",
        "get_settings",
        "pty_resize",
        "read_secret",
        "set_setting",
        "terminal_exited",
        "terminal_kill",
        "terminal_launch",
        "terminal_pointer_activity",
        "terminal_read_text",
        "terminal_remove",
        "terminal_restart",
        "terminal_shell",
        "terminal_start",
        "terminal_theme",
        "terminal_wait_block",
        "terminal_write",
    ],
    catalog: &[
        "terminal close",
        "terminal ls",
        "terminal move",
        "terminal open",
        "terminal read",
        "terminal run",
        "terminal send",
        "terminal wait",
    ],
    bridge_channels: &["attach"],
    steps: &[
        Step::NoticeCommandsCutByRestart,
        Step::ReviveRecoverableAgents,
        Step::SettleAskTerminals,
        Step::SettleStartupMoveCheckTerminals,
        Step::UpgradeStaleTerminals,
    ],
    parts: &[
        (
            "terminals held by an ask, a home move check or a chat sign-in",
            "the start is refused, naming the holder",
        ),
        (
            "replacing a running terminal host with a newer build",
            "terminals stay on the host that started them until they end",
        ),
        ("program titles", "a session is named for its folder"),
        (
            "a session's terminal ending while another of its terminals runs, which only a plugin harness opens",
            "the session is taken as ended: it shows not running, a clean exit closes it, and its other terminals go with it",
        ),
    ],
    ..Unconverted::NOTHING
};
