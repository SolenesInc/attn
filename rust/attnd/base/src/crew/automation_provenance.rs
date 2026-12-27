use attn_asks::automation::{DefinitionSpec, ScheduleSpec, parse_pull_request_input};
use attn_protocol::{AutomationProvenance, PullRequestProvenance};
use attn_store::AutomationProvenanceRecord;

/// The run that started a session last.
pub struct StartingRun {
    pub provenance: AutomationProvenance,
    pub in_automations_queue: bool,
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
