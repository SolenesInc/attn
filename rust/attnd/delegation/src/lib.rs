mod commands_delegate;
mod commands_delegate_roles;
mod delegate;
mod delegate_request;
mod delegate_seed;
mod delegated_launch;
mod delegation_chain;
mod delegation_operation;
mod delegation_preferences;
mod delegation_routing;
mod prelude;
mod seed_handover;

use crate::prelude::*;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    commands_delegate::register(f);
    commands_delegate_roles::register(f);
    delegation_operation::register(f);
    delegation_preferences::register(f);
    delegation_routing::register(f);
    f.step(Step::ResumePendingDelegations, |d, _| async move {
        d.resume_pending_delegations().await;
        Ok(())
    });
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::delegation::DelegationInterfaceTable =
    attnd_api::provide_delegation!();
