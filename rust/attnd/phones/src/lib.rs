mod awaited;
mod home_gateway;
mod home_gateway_artifacts;
mod home_gateway_ask_commands;
mod home_gateway_asks;
mod home_gateway_attachments;
mod home_gateway_card_commands;
mod home_gateway_card_data;
mod home_gateway_cards;
mod home_gateway_chat;
mod home_gateway_commands;
mod home_gateway_drafts;
mod home_gateway_garden;
mod home_gateway_models;
mod home_gateway_queue;
mod home_gateway_session_ends;
mod home_gateway_surfaces;
mod home_gateway_terminal;
mod home_gateway_watches;
mod module_facts;
mod old_phones;
mod pairing;
mod phone_push;
mod phone_push_fit;
mod phone_push_note;
mod phone_push_rules;
mod prelude;
mod senders;
mod whatsnew;

use crate::prelude::*;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    home_gateway::register(f);
    home_gateway_artifacts::register(f);
    home_gateway_ask_commands::register(f);
    home_gateway_asks::register(f);
    home_gateway_attachments::register(f);
    home_gateway_cards::register(f);
    home_gateway_chat::register(f);
    home_gateway_commands::register(f);
    home_gateway_drafts::register(f);
    home_gateway_garden::register(f);
    home_gateway_models::register(f);
    home_gateway_queue::register(f);
    home_gateway_session_ends::register(f);
    home_gateway_surfaces::register(f);
    home_gateway_terminal::register(f);
    old_phones::register(f);
    pairing::register(f);
    phone_push::register(f);
    phone_push_rules::register(f);
    senders::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::phones::PhonesInterfaceTable =
    attnd_api::provide_phones!();
