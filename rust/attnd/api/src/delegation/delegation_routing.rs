use std::collections::BTreeMap;

use attn_machine::start_picks::StartReservation;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Picks a machine for a start and reserves it there, in one step. `pick` gets the starts in flight for each machine and
    /// returns the machine, with whatever else the caller wants back. The caller drops the reservation once the start is
    /// stored, or when it is given up.
    pub async fn reserve_start<T>(
        &self,
        pick: impl FnOnce(&BTreeMap<String, i64>) -> Result<(String, T), String>,
    ) -> Result<(StartReservation, T), String> {
        let stored = self.delegations_in_flight();
        self.delegation.start_picks.reserve(stored, pick).await
    }
}
