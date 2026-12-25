#[expect(dead_code, reason = "no command that names a machine is converted")]
pub mod awaited;
mod unconverted;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
