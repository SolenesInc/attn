mod awaited;
mod home_gateway;
mod home_gateway_asks;
mod home_gateway_commands;
mod home_gateway_drafts;
mod home_gateway_garden;
mod home_gateway_surfaces;
mod home_gateway_watches;
mod pairing;
mod phone_push_rules;
mod unconverted;

pub use awaited::PHONE_PICTURE_SUFFIX;
pub use home_gateway::PhoneConn;
pub use home_gateway_commands::{Unread, read_address, read_command};
pub use pairing::{PHONES_UPDATED, Phones};

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    home_gateway::register(f);
    home_gateway_asks::register(f);
    home_gateway_commands::register(f);
    home_gateway_drafts::register(f);
    home_gateway_garden::register(f);
    home_gateway_surfaces::register(f);
    pairing::register(f);
    phone_push_rules::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
