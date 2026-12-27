use std::sync::{Arc, Weak};

use attn_adapters::brout_document::{Secrets, fill, parse_document};
use attn_foundation::setting;
use brout::gateway;
use brout::gateway::Config;

use crate::prelude::*;
use attnd_state::daemon::Daemon;

/// Where the gateway keeps its document: two settings of the home, one of them secret.
pub struct HomeStore(pub Weak<Daemon>);

impl HomeStore {
    pub fn daemon(&self) -> Result<Arc<Daemon>, String> {
        let stopping = || "the daemon is stopping".to_string();
        self.0.upgrade().ok_or_else(stopping)
    }
}

impl gateway::Store for HomeStore {
    fn load(&self) -> brout::BoxFuture<'_, Result<Config, gateway::Error>> {
        Box::pin(async {
            let d = self.daemon()?;
            if !d.role.active() {
                return Ok(Config::default());
            }
            let doc = parse_document(&d.store.setting(&setting::BROUT_CONFIG.key))?;
            let key = &setting::BROUT_SECRETS.key;
            let stored = match d.home.brout.loaded_secrets() {
                Some(loaded) => loaded?,
                None => d.secrets.secret(key).await.map_err(|err| err.to_string())?,
            };
            if stored.is_empty() {
                return Ok(doc);
            }
            let secrets: Secrets = serde_json::from_str(&stored)
                .map_err(|_| format!("{key} does not hold brout's secrets as JSON"))?;
            Ok(fill(doc, &secrets))
        })
    }

    fn save(&self, doc: Config) -> brout::BoxFuture<'_, Result<(), gateway::Error>> {
        Box::pin(async move {
            self.daemon()?.save_brout_document(doc).await?;
            Ok(())
        })
    }
}
