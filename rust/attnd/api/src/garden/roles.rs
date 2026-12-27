use attn_garden::garden::events;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Runs a change of who a member or a session is, while no seed's bell is decided from it.
    pub async fn changing_garden_roles<T>(&self, change: impl Future<Output = T>) -> T {
        let _roles = self.lock_garden_roles().await;
        change.await
    }
}

pub async fn validate_pending_bells(d: &Daemon) -> Result<()> {
    for name in d.store.pending_garden_seed_bell_names().await? {
        events::validate_pending_bell(&name)
            .map_err(|err| Error::Other(format!("garden seed mailbox cannot start: {err}")))?;
    }
    Ok(())
}
