mod awaited;
mod commands_agent;
mod unconverted;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    commands_agent::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
