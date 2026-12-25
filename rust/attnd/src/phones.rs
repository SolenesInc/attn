mod awaited;
mod phone_push_rules;
mod unconverted;

pub use awaited::{PHONE_PICTURE_SUFFIX, PhoneConn};

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    phone_push_rules::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
