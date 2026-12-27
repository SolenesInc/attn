use std::collections::HashSet;

use attn_garden::garden::WaitEnd;
use attn_garden::inbox::Item;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Ends the waits that somebody's reading of these items answered.
    pub async fn end_waits_on_read(&self, read: impl IntoIterator<Item = &Item>) {
        let mut ended = HashSet::new();
        for item in read {
            let Some(id) = item.to.as_tender_of().filter(|id| !ended.contains(*id)) else {
                continue;
            };
            let Ok((seed, _)) = self.read_seed(id).await else {
                continue;
            };
            let Ok(Some(row)) = self.open_wait_of(&seed).await else {
                continue;
            };
            let end = match self.wait_end_of(&seed, &row.wait, item).await {
                Ok(Some(end)) => end,
                Ok(None) => continue,
                Err(err) => {
                    self.logf(&format!(
                        "seed wait: read what {id}'s mail means for its wait: {err}"
                    ));
                    continue;
                }
            };
            ended.insert(id.to_string());
            let end = WaitEnd {
                woke: seed.tender.clone(),
                ..end
            };
            self.end_seed_wait(id, row.wait.set_at, end).await;
        }
    }
}
