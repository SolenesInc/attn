use std::sync::Arc;

use attn_harness::harness::{Adapter, Harness, Kind};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::sessions::harnesses::Harnesses;

#[methods]
impl Harnesses {
    pub fn all(&self) -> Vec<Harness> {
        let mut all = self.builtin.clone();
        all.extend(self.plugins.harnesses());
        all
    }

    pub fn adapters(&self) -> Vec<(Harness, Kind, Arc<dyn Adapter>)> {
        let of = |harness: Harness| {
            let adapters: Vec<_> = harness.adapters().collect();
            adapters
                .into_iter()
                .map(move |(kind, adapter)| (harness.clone(), kind, adapter))
        };
        self.all().into_iter().flat_map(of).collect()
    }

    pub fn find(&self, id: &str) -> Result<Harness, String> {
        let id = to_lower(id);
        let id = id.trim();
        let mut all = self.all().into_iter();
        all.find(|harness| harness.id == id)
            .ok_or_else(|| format!("agent {} is not available", quote(id)))
    }

    pub fn adapter(&self, id: &str, kind: Kind) -> Result<Arc<dyn Adapter>, String> {
        let harness = self.find(id)?;
        harness.adapter(kind).ok_or_else(|| {
            let id = quote(&harness.id);
            format!("agent {id} does not run in a {kind} session")
        })
    }

    /// As `find`, and for a harness that attn does not know one whose plugin is not connected.
    pub fn harness_of(&self, id: &str) -> Harness {
        self.find(id)
            .unwrap_or_else(|_| self.plugins.unconnected(id))
    }

    pub fn adapter_of(&self, id: &str, kind: Kind) -> Arc<dyn Adapter> {
        self.adapter(id, kind).unwrap_or_else(|_| {
            let unconnected = self.plugins.unconnected(id).terminal;
            unconnected.expect("a plugin's harness runs in a terminal")
        })
    }
}

#[methods]
impl Daemon {
    pub async fn kind_of(&self, session: &str) -> Kind {
        let kind = self.store.session_kind(session).await;
        kind.and_then(|kind| Kind::from_wire(&kind))
            .unwrap_or(Kind::Terminal)
    }
}
