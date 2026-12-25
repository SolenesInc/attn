mod awaited;
mod commands_delegate_roles;
mod delegation_preferences;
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
    commands_delegate_roles::register(f);
    delegation_preferences::register(f);
    delegation_routing::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
