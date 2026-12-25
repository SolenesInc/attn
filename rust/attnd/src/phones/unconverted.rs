//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::Unconverted;

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["sender_pair_decide", "sender_unpair", "senders_get"],
    socket: &[
        "model_call_log",
        "model_costs",
        "sender_list",
        "sender_model_call",
        "sender_pair",
        "sender_sessions",
        "sender_unpair",
    ],
    gateway: &[
        "approval_rule_revoke",
        "approval_rules",
        "ask_command_open",
        "chat_approve",
        "chat_continue",
        "chat_picture",
        "chat_rows",
        "chat_stop",
        "chat_watch",
        "courier_ack",
        "courier_close",
        "submit_prompt",
    ],
    parts: &[
        (
            "a phone's terminal on an outpost that went away",
            "no terminal of an outpost can be shown yet: the feature that converts them opens it again once the outpost answers",
        ),
        (
            "the harnesses of plugins in a card's data",
            "harness_catalog lists no harness yet, so a card names those built in; it is to read harness_catalog once that lists them",
        ),
    ],
    ..Unconverted::NOTHING
};
