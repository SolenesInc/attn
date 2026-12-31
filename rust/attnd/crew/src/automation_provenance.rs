use std::collections::HashMap;

use attn_protocol::SessionID;
use attn_store::AutomationProvenanceRecord;

use crate::prelude::*;
use attnd_base::crew::automation_provenance::{StartingRun, automation_provenance};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl StartingRun {
    fn read(record: &AutomationProvenanceRecord) -> (StartingRun, Result<(), String>) {
        let (provenance, spec, complete) = automation_provenance(record);
        let run = StartingRun {
            provenance,
            in_automations_queue: spec.runs_in_automations_queue(),
        };
        (run, complete)
    }
}

#[methods]
impl Daemon {
    /// The run of each session that an automation started.
    pub async fn starting_runs(&self) -> HashMap<SessionID, StartingRun> {
        let records = match self.store.latest_automation_provenance_records().await {
            Ok(records) => records,
            Err(err) => {
                self.logf(&format!("list automation provenance: {err}"));
                return HashMap::new();
            }
        };
        let mut by_session = HashMap::new();
        for record in records {
            if record.session_id.is_empty() || by_session.contains_key(&record.session_id) {
                continue;
            }
            let (run, complete) = StartingRun::read(&record);
            if let Err(err) = complete {
                self.logf(&format!("automation provenance: {err}"));
            }
            by_session.insert(record.session_id, run);
        }
        by_session
    }

    /// The run that started this session. None when no automation did.
    pub async fn starting_run(&self, session: &str) -> Option<StartingRun> {
        let id = SessionID::new(session);
        let latest = self
            .store
            .latest_automation_provenance_record_for_session(&id);
        let record = latest.await.unwrap_or_else(|err| {
            self.logf(&format!(
                "load automation provenance for session {session}: {err}"
            ));
            None
        });
        let (run, complete) = StartingRun::read(&record?);
        if let Err(err) = complete {
            self.logf(&format!(
                "automation provenance for session {session}: {err}"
            ));
        }
        Some(run)
    }

    /// Whether the run that started the session belongs in the queue of the automations.
    pub async fn session_in_automations_queue(&self, session: &str) -> bool {
        let run = self.starting_run(session).await;
        run.is_some_and(|run| run.in_automations_queue)
    }
}
