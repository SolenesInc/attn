mod ask_command_runs;
mod ask_images;
mod ask_references;
mod attachments;
pub mod awaited;
mod drafts;
mod projections;
mod quick_captures;
mod reading;
mod unconverted;

pub use drafts::DRAFTS_UPDATED;
pub use projections::ASKS_UPDATED;

use attn_foundation::setting;

use crate::daemon::Features;

const ASK_GONE: &str = "this ask was already answered or withdrawn";

/// What the asks keep in memory.
#[derive(Default)]
pub struct Asks {
    /// Held while the row of an attachment and its files change together.
    attachments: tokio::sync::Mutex<()>,
}

fn one_of(what: &str, value: &str, choices: &[&str]) -> Result<(), String> {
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
    attachments::register(f);
    drafts::register(f);
    projections::register(f);
    quick_captures::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
