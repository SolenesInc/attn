mod awaited;
mod unconverted;

use crate::daemon::Features;
pub use awaited::parse_module_screen;

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
