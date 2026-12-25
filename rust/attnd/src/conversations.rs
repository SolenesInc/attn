mod agent_peek;
pub mod awaited;
mod unconverted;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    agent_peek::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
