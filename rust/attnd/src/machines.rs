pub mod awaited;
mod unconverted;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    awaited::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
