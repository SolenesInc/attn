mod awaited;
mod unconverted;

pub use awaited::PhoneConn;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
