pub mod bridge_socket;
pub mod forward;

use std::collections::HashMap;

use attn_protocol::{MachineAgents, MachineReach, MachineReading, SessionState};
use attn_rt::golang::text::to_lower;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_base::machines::outposts;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The machines, with the live agents that somebody sees who sees such profiles.
    pub async fn machine_readings(
        &self,
        sees: impl Fn(&str) -> bool,
    ) -> Result<Vec<MachineReading>, PartError> {
        let own = self.store.self_machine().await?;
        let mut rows = self.store.list_outposts().await?;
        rows.sort_by_key(|row| to_lower(&row.name));
        let mut agents: HashMap<String, MachineAgents> = HashMap::new();
        for session in self
            .store
            .across_profiles("filtered by the caller's sees predicate below")
            .sessions("")
            .await
        {
            if session.state == SessionState::Recoverable || !sees(session.profile_id.as_str()) {
                continue;
            }
            let on = self.machine_for(session.host.as_deref().unwrap_or_default());
            let count = agents.entry(on.id().into()).or_default();
            count.live += 1;
            count.working += i64::from(session.state == SessionState::Working);
        }
        let home = self.enrollment_status().is_home();
        let here = std::iter::once((own, MachineReach::Here));
        let reached = rows.into_iter().map(|row| {
            let dial = self.machines.outposts.dial(&row.id).map(|dial| dial.view());
            let (_, reach) = outposts::reach(home, dial.as_ref());
            (row, MachineReach::from_wire(reach.as_str()))
        });
        let read = here.chain(reached).map(|(row, reach)| MachineReading {
            reach,
            agents: agents.get(&row.id).cloned().unwrap_or_default(),
            clones: self.last_scan(&row.id),
            id: row.id,
            name: row.name,
            groups: row.groups,
            ..MachineReading::default()
        });
        Ok(read.collect())
    }
}
