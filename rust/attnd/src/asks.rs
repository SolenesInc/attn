mod answering;
mod ask_command_files;
mod ask_command_runs;
mod ask_defaults;
mod ask_images;
mod ask_mentions;
mod ask_references;
mod asking;
mod attachments;
mod commands_ask;
mod drafts;
mod projections;
mod quick_captures;
mod reach;
mod reading;
pub mod seed_asks;

pub use ask_command_runs::AskCommandOpen;
pub use attachments::{failed, failed_between, is_chat};
pub use drafts::{DRAFTS_UPDATED, FOR_CHAT};
pub use projections::ASKS_UPDATED;
pub use reading::{ShownAsk, some_text};

use attn_foundation::setting;

use crate::daemon::{Features, Unconverted};

pub const ASK_GONE: &str = "this ask was already answered or withdrawn";

/// What the asks keep in memory.
#[derive(Default)]
pub struct Asks {
    /// Held while the row of an attachment and its files change together.
    attachments: tokio::sync::Mutex<()>,
}

pub fn one_of(what: &str, value: &str, choices: &[&str]) -> Result<(), String> {
    match choices.contains(&value) {
        true => Ok(()),
        false => Err(format!(
            "invalid {what}: {value} (must be {})",
            choices.join(", ")
        )),
    }
}

pub fn register(f: &mut Features) {
    f.setting_check(&setting::ASKS_BUTTON_MOTION, |_, _, value| async move {
        one_of("asks button motion", &value, &["off", "arrival", "remind"])
    });
    f.setting_check(
        &setting::ASKS_BUTTON_REMIND_SECONDS,
        |_, _, value| async move {
            one_of(
                "asks button remind seconds",
                &value,
                &["30", "60", "120", "300"],
            )
        },
    );
    answering::register(f);
    ask_command_runs::register(f);
    ask_defaults::register(f);
    ask_images::register(f);
    ask_mentions::register(f);
    asking::register(f);
    attachments::register(f);
    commands_ask::register(f);
    drafts::register(f);
    projections::register(f);
    quick_captures::register(f);
    reach::register(f);
    f.left_out(&Unconverted {
        catalog: &["ask answer"],
        ..Unconverted::NOTHING
    });
}
