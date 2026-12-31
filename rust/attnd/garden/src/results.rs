//! Whether what came of a closed seed has been read, and told to the user.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_garden::garden::closed;
use attn_protocol::go_values::STATUS_WITHERED;
use attn_protocol::{Seed, SeedResult, SessionID};
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};

use crate::prelude::*;
use attnd_base::garden::error::Result;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn millis(at: SystemTime) -> i64 {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

#[methods]
impl Daemon {
    /// One for each of these seeds that is closed.
    pub async fn results_of_seeds(self: &Arc<Self>, seeds: &[Seed]) -> Vec<SeedResult> {
        drop(self.lock_garden_roles().await);
        let mut results = Vec::new();
        for seed in seeds.iter().filter(|seed| closed(&seed.status)) {
            match self.result_of(seed).await {
                Ok(result) => results.push(result),
                Err(err) => {
                    let id = &seed.id;
                    self.logf(&format!("garden: who has told the result of {id}: {err}"));
                }
            }
        }
        results
    }

    /// Whether the session worked at the seed and handed it to another.
    async fn handed_over(&self, session: &SessionID, seed: &str) -> Result<bool> {
        let sent = self.dispatch_document(session.as_str()).await?;
        Ok(sent.is_some_and(|(sent, _)| sent.crown == *seed && !sent.superseded_by.is_empty()))
    }

    /// Whether the seed was given up after its agent had closed, so that nothing came of the work.
    async fn stopped_before_it_closed(&self, seed: &Seed, agent: &SessionID) -> bool {
        if seed.status != STATUS_WITHERED {
            return false;
        }
        let entry = self
            .store
            .for_profile(seed.profile_id.as_str())
            .session_ledger_entry(agent.as_str())
            .await;
        let agent_closed = entry.and_then(|entry| parse_rfc3339(entry.closed_at.as_deref()?));
        agent_closed.is_some_and(|at| Some(at) < parse_rfc3339(&seed.state_changed_at))
    }

    async fn result_of(self: &Arc<Self>, seed: &Seed) -> Result<SeedResult> {
        let mut result = SeedResult {
            seed_id: seed.id.clone(),
            reader: None,
            told_at: None,
        };
        let agent = seed.last_execution_id.clone().unwrap_or_default();
        if self.stopped_before_it_closed(seed, &agent).await {
            return Ok(result);
        }
        let dispatches = self.dispatches().await;
        let mut reader = None;
        for above in dispatches.chain(agent.as_str()) {
            if !self.handed_over(&above, &seed.id).await? {
                reader = Some(above);
                break;
            }
        }
        let Some(reader) = reader else {
            return Ok(result);
        };
        result.reader = Some(reader.clone());
        let addresses = self.inbox_addresses_of(reader.as_str()).await?;
        let told = self.store.told_of_seed(addresses, &seed.id, &agent).await?;
        let closed_at = parse_rfc3339(&seed.state_changed_at);
        let read_at = told.last_read_at.max(closed_at);
        let Some(read_at) = read_at.filter(|_| !told.unread) else {
            return Ok(result);
        };
        let log = self.open_chat_log().await;
        let chat = log.map_err(|err| err.to_string())?.chat(reader.as_str());
        let told = chat.told_since(millis(read_at)).await;
        if let Some(at) = told.map_err(|err| err.to_string())? {
            let at = UNIX_EPOCH + Duration::from_millis(at.unsigned_abs());
            result.told_at = Some(rfc3339_nano(at));
        }
        Ok(result)
    }
}
