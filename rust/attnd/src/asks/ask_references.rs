use std::collections::HashMap;

use attn_foundation::machinename::HOME_NAME;
use attn_protocol::AskReference;

use crate::daemon::Daemon;

impl Daemon {
    /// The names of the machines by the host that the wire gives them. This one has the empty host.
    pub async fn machine_names_by_host(&self) -> HashMap<String, String> {
        let machines = self.machine_names().await.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading machine names: {err}"));
            Vec::new()
        });
        let named = machines.into_iter().map(|machine| {
            let host = self.store.wire_host(&machine.id).unwrap_or_default();
            let name = match machine.name.is_empty() {
                true => HOME_NAME.into(),
                false => machine.name,
            };
            (host, name)
        });
        named.collect()
    }

    pub fn wire_references(&self, stored: &[AskReference]) -> Vec<AskReference> {
        let wired = stored.iter().map(|reference| AskReference {
            host: (self.store).wire_host(reference.host.as_deref().unwrap_or_default()),
            ..reference.clone()
        });
        wired.collect()
    }
}
