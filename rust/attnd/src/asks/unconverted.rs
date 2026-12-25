//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "ask_answer",
        "ask_dismiss",
        "ask_follow_up",
        "ask_get",
        "ask_seed_mentions",
        "attachment_discard",
        "attachment_get",
        "attachment_put",
        "draft_save",
        "file_bring",
        "file_open",
        "quick_capture_get",
        "quick_capture_list",
        "quick_capture_send",
    ],
    socket: &[
        "ask_amend",
        "ask_open",
        "attachment_discard",
        "attachment_get",
        "attachment_put",
        "quick_capture_get",
        "quick_capture_list",
        "quick_capture_send",
    ],
    machine: &["ask_command_check", "attachment_get"],
    catalog: &[
        "ask",
        "ask amend",
        "ask close",
        "ask list",
        "ask show",
        "tell",
    ],
    steps: &[
        Step::CopyImagesOfAsksOpenedBeforeImagesTravelled,
        Step::EndRunningAskCommandRuns,
        Step::RecoverAttachments,
    ],
    jobs: &["ask_default_due", "ask_replies_forget"],
    settings: &[
        &setting::ASKS_BUTTON_MOTION,
        &setting::ASKS_BUTTON_REMIND_SECONDS,
    ],
    ..Unconverted::NOTHING
};
