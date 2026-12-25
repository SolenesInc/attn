use std::collections::HashMap;

use attn_asks::automation::{DefinitionSpec, ScheduleSpec, parse_pull_request_input};
use attn_protocol::{AutomationProvenance, PullRequestProvenance, SessionID};
use attn_store::AutomationProvenanceRecord;

use crate::daemon::Daemon;

/// The run that started a session last.
pub struct StartingRun {
    pub provenance: AutomationProvenance,
    pub in_automations_queue: bool,
}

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
        let id = &session.to_string();
        let latest = self
            .store
            .latest_automation_provenance_record_for_session(id);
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

/// What started a run, with what the definition says now, and why a part of it is missing.
pub fn automation_provenance(
    record: &AutomationProvenanceRecord,
) -> (AutomationProvenance, DefinitionSpec, Result<(), String>) {
    let mut provenance = AutomationProvenance {
        run_id: record.run_id.clone(),
        definition_id: record.definition_id,
        definition_name: record.definition_name.clone(),
        trigger_type: "unknown".into(),
        ..AutomationProvenance::default()
    };
    let spec: DefinitionSpec = match serde_json::from_str(&record.definition_spec_json) {
        Ok(spec) => spec,
        Err(err) => {
            let id = record.definition_id;
            let why = format!("parse automation definition {id} provenance: {err}");
            return (provenance, DefinitionSpec::default(), Err(why));
        }
    };
    let trigger = &spec.trigger;
    provenance.trigger_type = trigger.kind.clone();
    let once = trigger
        .schedule
        .as_ref()
        .is_some_and(ScheduleSpec::one_time);
    let follows_one_session =
        record.provider == "schedule" && trigger.continuity == "singleton" && !once;
    if follows_one_session && record.singleton_session_id != record.session_id {
        provenance.superseded = Some(true);
    }
    if record.provider != "github" {
        return (provenance, spec, Ok(()));
    }
    let input = match parse_pull_request_input(&record.payload_json) {
        Ok(input) => input,
        Err(err) => {
            let run = &record.run_id;
            let why = format!("parse automation run {run} pull request provenance: {err}");
            return (provenance, spec, Err(why));
        }
    };
    let title = input.title.trim();
    provenance.pull_request = Some(PullRequestProvenance {
        repository: input.repository_identity(),
        title: (!title.is_empty()).then(|| title.into()),
        number: input.number,
        url: input.url,
        head_sha: input.head_sha,
    });
    (provenance, spec, Ok(()))
}
