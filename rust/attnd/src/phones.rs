mod awaited;
mod unconverted;

pub use awaited::{PHONE_PICTURE_SUFFIX, PhoneConn};

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
