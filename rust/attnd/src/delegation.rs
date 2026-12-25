mod commands_delegate;
mod commands_delegate_roles;
mod delegate;
mod delegate_request;
mod delegate_seed;
mod delegated_launch;
mod delegation_chain;
mod delegation_operation;
mod delegation_preferences;
pub mod delegation_routing;
mod seed_handover;
mod unconverted;

pub use delegated_launch::{exit_error, screen_tail};
pub use delegation_operation::WaitEnded;

use crate::daemon::{Features, Step};

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Delegation {
    start_picks: delegation_routing::StartPicks,
    operations: delegation_operation::Operations,
    /// Held from the admission of a start until its agent runs, so that the next start sees it in the checkout.
    checkouts: tokio::sync::Mutex<()>,
}

pub fn register(f: &mut Features) {
    commands_delegate::register(f);
    commands_delegate_roles::register(f);
    delegation_preferences::register(f);
    delegation_routing::register(f);
    f.step(Step::ResumePendingDelegations, |d, _| async move {
        d.resume_pending_delegations().await;
        Ok(())
    });
    f.left_out(&unconverted::UNCONVERTED);
}
