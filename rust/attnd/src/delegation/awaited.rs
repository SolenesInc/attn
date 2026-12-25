use std::collections::BTreeMap;

use attn_foundation::command::HandlerError;
use attn_foundation::machinename::HOME_NAME;
use attn_protocol::SessionDelegationRole;
use attn_rt::golang::text::to_lower;

use crate::daemon::Daemon;

/// The machines that share a name of a group.
#[derive(Clone, Debug, Default)]
pub struct MachineGroup {
    /// The name as the first of them has it.
    pub text: String,
    pub hosts: Vec<String>,
}

/// Whether delegation routing gives the name a meaning of its own.
pub fn reserved_routing_name(name: &str) -> bool {
    ["here", "auto", HOME_NAME].contains(&to_lower(name.trim()).as_str())
}

impl Daemon {
    /// The groups by their name in lower case.
    pub async fn machine_groups(&self) -> Result<BTreeMap<String, MachineGroup>, HandlerError> {
        let mut machines = vec![self.store.self_machine().await?];
        machines.extend(self.store.list_outposts().await?);
        let mut groups: BTreeMap<String, MachineGroup> = BTreeMap::new();
        for row in &machines {
            for name in &row.groups {
                let group = groups.entry(to_lower(name)).or_default();
                if group.text.is_empty() {
                    group.text = name.clone();
                }
                group.hosts.push(row.id.clone());
            }
        }
        Ok(groups)
    }
}

/// The roles of delegated sessions.
impl Daemon {
    pub async fn session_delegation_role(&self, session: &str) -> Option<SessionDelegationRole> {
        let mut roles = self
            .store
            .session_delegation_roles()
            .await
            .unwrap_or_default();
        roles.remove(session)
    }
}
