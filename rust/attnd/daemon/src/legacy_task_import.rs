use std::time::SystemTime;

use attn_machine::jobs::State;
use attn_rt::golang;
use attn_store::{JobRecord, LegacyTaskRecord};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn import_legacy_tasks(&self) {
        match self.store.migrate_legacy_tasks(job_of).await {
            Ok(0) => {}
            Ok(imported) => self.logf(&format!(
                "jobs: imported {imported} task record(s) from the retired task runner"
            )),
            Err(err) => self.logf(&format!(
                "jobs: hand over the retired task runner's records: {err} — nothing was moved and the old rows are intact; the next daemon start retries it"
            )),
        }
    }
}

fn job_of(rec: LegacyTaskRecord) -> JobRecord {
    let known = |at: Option<SystemTime>| at.unwrap_or_else(golang::zero_time);
    JobRecord {
        id: rec.id,
        kind: rec.kind,
        unique_key: rec.subject,
        state: match rec.state.is_empty() {
            true => State::Queued.as_str().into(),
            false => rec.state,
        },
        attempts: rec.attempts,
        scheduled_at: known(rec.next_attempt_at),
        last_error: rec.last_error,
        requeued: rec.requeued,
        created_at: known(rec.created_at),
        updated_at: known(rec.updated_at),
        priority: 0,
        payload: String::new(),
        result: String::new(),
        max_attempts: 0,
        last_diagnostic: String::new(),
    }
}
