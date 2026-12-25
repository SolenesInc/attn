mod awaited;
#[expect(dead_code, reason = "the starts that pick a machine are not converted")]
pub mod delegation_routing;
mod unconverted;

use crate::daemon::Features;

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Delegation {
    start_picks: delegation_routing::StartPicks,
}

pub fn register(f: &mut Features) {
    delegation_routing::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
