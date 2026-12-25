//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "ask_answer",
        "ask_dismiss",
        "ask_follow_up",
        "ask_get",
        "ask_seed_mentions",
        "file_bring",
        "file_open",
    ],
    socket: &["ask_amend", "ask_open"],
    machine: &["ask_command_check"],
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
    ],
    jobs: &["ask_default_due", "ask_replies_forget"],
    ..Unconverted::NOTHING
};
