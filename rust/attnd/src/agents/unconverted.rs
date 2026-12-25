//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "approval_rule_revoke",
        "approval_rules",
        "chat_approve",
        "chat_continue",
        "chat_install",
        "chat_model",
        "chat_permission_mode",
        "chat_providers",
        "chat_remove",
        "chat_rows",
        "chat_send",
        "chat_sign_in",
        "chat_sign_in_answer",
        "chat_sign_out",
        "chat_stop",
        "chat_watch",
        "courier_ack",
        "courier_close",
    ],
    machine: &[
        "approval_rules_keep",
        "chat_approve",
        "chat_continue",
        "chat_install",
        "chat_model",
        "chat_permission_mode",
        "chat_place",
        "chat_providers",
        "chat_remove",
        "chat_rows",
        "chat_sign_in",
        "chat_sign_in_answer",
        "chat_sign_out",
        "chat_stop",
        "session_agent_save",
    ],
    catalog: &[
        "agent attachment",
        "agent peek",
        "agent reload",
        "chat place",
        "session instructions",
        "workflow install",
    ],
    bridge_channels: &["courier"],
    http: &["/agents"],
    settings: &[
        &setting::CHAT_IDLE_COMPACTION,
        &setting::BOT_CHAT_SHOWS,
        &setting::MODEL_TIER_OVERRIDES,
        &setting::NEW_CHAT_HARNESS,
    ],
    ..Unconverted::NOTHING
};
