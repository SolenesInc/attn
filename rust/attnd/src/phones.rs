mod awaited;
mod home_gateway;
mod home_gateway_artifacts;
mod home_gateway_ask_commands;
mod home_gateway_asks;
mod home_gateway_card_commands;
mod home_gateway_card_data;
mod home_gateway_cards;
mod home_gateway_chat;
mod home_gateway_commands;
mod home_gateway_drafts;
mod home_gateway_garden;
mod home_gateway_surfaces;
mod home_gateway_terminal;
mod home_gateway_watches;
mod module_facts;
mod pairing;
mod phone_picture;
mod phone_push;
mod phone_push_fit;
mod phone_push_note;
mod phone_push_rules;
mod senders;
mod unconverted;
mod whatsnew;

pub use awaited::PHONE_PICTURE_SUFFIX;
pub use home_gateway::PhoneConn;
pub use home_gateway_commands::{
    NOTHING, Unread, artifact_comment_unread, file_unread, read_address, read_command,
};
pub use pairing::{PHONES_UPDATED, Phones};
pub use phone_picture::{
    PHONE_PICTURE_BYTES, PHONE_PICTURE_PIXELS, encode_phone_picture, phone_picture,
};
pub use senders::SENDERS_UPDATED;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    home_gateway::register(f);
    home_gateway_artifacts::register(f);
    home_gateway_ask_commands::register(f);
    home_gateway_asks::register(f);
    home_gateway_cards::register(f);
    home_gateway_chat::register(f);
    home_gateway_commands::register(f);
    home_gateway_drafts::register(f);
    home_gateway_garden::register(f);
    home_gateway_surfaces::register(f);
    home_gateway_terminal::register(f);
    pairing::register(f);
    phone_push::register(f);
    phone_push_rules::register(f);
    senders::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
