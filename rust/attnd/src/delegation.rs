pub mod awaited;
mod unconverted;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
