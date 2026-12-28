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
mod commands_worker;
mod drafts;
mod phone_shares;
mod prelude;
mod projections;
mod quick_captures;
mod reach;
mod reading;
mod seed_asks;

use attn_foundation::setting;

use crate::prelude::*;
use attnd_base::asks::one_of;
use attnd_state::daemon::features::Features;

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
    commands_worker::register(f);
    drafts::register(f);
    phone_shares::register(f);
    projections::register(f);
    quick_captures::register(f);
    reach::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::asks::AsksInterfaceTable = attnd_api::provide_asks!();
