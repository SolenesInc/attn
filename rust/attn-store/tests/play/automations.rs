use std::time::SystemTime;

use attn_rt::golang;
use attn_store::{
    AutomationContinuityBinding, AutomationDefinition, AutomationGuardCheck, AutomationOccurrence,
    AutomationProvenanceRecord, AutomationReviewRequestObservation, AutomationRun,
    AutomationRunFix, AutomationRunReservation, AutomationRunWithOccurrenceKey, AutomationVersion,
    LaunchDesktopSetting, Result, RoutineChat, Store,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Given, told};

#[derive(Deserialize)]
struct Reservation {
    #[serde(rename = "RunID", default)]
    run_id: String,
    #[serde(rename = "OccurrenceID", default)]
    occurrence_id: String,
    #[serde(rename = "SeedID", default)]
    seed_id: String,
    #[serde(rename = "SessionID", default)]
    session_id: String,
}

#[derive(Deserialize)]
struct Observation {
    #[serde(rename = "SubjectKey", default)]
    subject_key: String,
    #[serde(rename = "HeadSHA", default)]
    head_sha: String,
}

#[derive(Deserialize)]
struct Check {
    #[serde(rename = "Guard", default)]
    guard: String,
    #[serde(rename = "HandledOutput", default)]
    handled_output: String,
}

#[derive(Deserialize)]
struct Fix {
    #[serde(rename = "Agent", default)]
    agent: String,
    #[serde(rename = "Directory", default)]
    directory: String,
}

pub(super) fn at(given: &mut Given<'_>) -> SystemTime {
    given.time().unwrap_or_else(golang::zero_time)
}

fn moment(at: SystemTime) -> Value {
    super::time(Some(at).filter(|at| *at != golang::zero_time()))
}

pub(super) fn maybe(at: Option<SystemTime>) -> Value {
    at.map_or(Value::Null, moment)
}

fn reservation(given: &mut Given<'_>) -> AutomationRunReservation {
    let ids: Reservation = given.take();
    AutomationRunReservation {
        run_id: ids.run_id,
        occurrence_id: ids.occurrence_id,
        seed_id: ids.seed_id,
        session_id: attn_protocol::SessionID::new(ids.session_id),
    }
}

pub(super) fn launch_setting(asked: Value) -> LaunchDesktopSetting {
    LaunchDesktopSetting {
        desktop_id: asked["DesktopID"].as_str().unwrap_or_default().into(),
        desktop_name: asked["DesktopName"].as_str().unwrap_or_default().into(),
        own: asked["Own"].as_bool().unwrap_or_default(),
    }
}

/// The first of the names that are left, or none.
pub(super) fn changed_fact(given: &mut Given<'_>) -> String {
    let mut facts = given.0.by_ref().filter_map(Value::as_str);
    let first = facts.find(|fact| !fact.is_empty()).unwrap_or_default();
    facts.for_each(drop);
    first.into()
}

pub(super) fn definition(d: AutomationDefinition) -> Value {
    json!({
        "id": d.id, "name": d.name, "spec_json": d.spec_json, "profile_id": d.profile_id,
        "enabled": d.enabled, "revision": d.revision, "created_at": moment(d.created_at),
        "updated_at": moment(d.updated_at), "deleted_at": maybe(d.deleted_at),
    })
}

fn run_fields(r: AutomationRun) -> Map<String, Value> {
    let fix = r
        .fix
        .map(|fix| json!({"agent": fix.agent, "directory": fix.directory}));
    let value = json!({
        "id": r.id, "occurrence_id": r.occurrence_id, "definition_id": r.definition_id,
        "definition_revision": r.definition_revision, "snapshot_json": r.snapshot_json,
        "state": r.state, "cancel_reason": r.cancel_reason, "attempts": r.attempts,
        "last_error": r.last_error, "fix": fix, "seed_id": r.seed_id, "session_id": r.session_id,
        "profile_id": r.profile_id, "resolved_location_json": r.resolved_location_json,
        "created_at": moment(r.created_at), "updated_at": moment(r.updated_at),
        "delivered_at": maybe(r.delivered_at), "launched_at": maybe(r.launched_at),
        "outcome": r.outcome, "line": r.line, "ended_at": maybe(r.ended_at),
    });
    match value {
        Value::Object(fields) => fields,
        _ => unreachable!("a run is an object"),
    }
}

pub(super) fn run(r: AutomationRun) -> Value {
    Value::Object(run_fields(r))
}

fn runs(found: Result<Vec<AutomationRun>>) -> Result<Value> {
    Ok(found?.into_iter().map(run).collect())
}

fn claimed(claim: Result<(Option<AutomationRun>, bool)>) -> Result<Value> {
    let (found, made) = claim?;
    Ok(json!([found.map(run), made]))
}

pub(super) fn record(p: AutomationProvenanceRecord) -> Value {
    json!({
        "run_id": p.run_id, "definition_name": p.definition_name,
        "definition_spec_json": p.definition_spec_json,
        "singleton_session_id": p.singleton_session_id, "definition_id": p.definition_id,
        "session_id": p.session_id, "seed_id": p.seed_id, "provider": p.provider,
        "subject_key": p.subject_key, "payload_json": p.payload_json,
        "created_at": moment(p.created_at),
    })
}

pub(super) fn with_key(r: AutomationRunWithOccurrenceKey) -> Value {
    let mut fields = run_fields(r.run);
    fields.insert("occurrence_key".into(), r.occurrence_key.into());
    fields.insert("provenance".into(), record(r.provenance));
    Value::Object(fields)
}

fn binding(b: AutomationContinuityBinding) -> Value {
    json!({
        "id": b.id, "continuity_key": b.continuity_key, "definition_id": b.definition_id,
        "seed_id": b.seed_id, "origin_run_id": b.origin_run_id, "session_id": b.session_id,
        "profile_id": b.profile_id, "status": b.status, "released_reason": b.released_reason,
        "released_at": maybe(b.released_at), "created_at": moment(b.created_at),
        "updated_at": moment(b.updated_at),
    })
}

fn occurrence(o: AutomationOccurrence) -> Value {
    json!({
        "id": o.id, "provider": o.provider, "occurrence_key": o.occurrence_key,
        "subject_key": o.subject_key, "payload_json": o.payload_json,
        "definition_id": o.definition_id, "observed_at": moment(o.observed_at),
        "created_at": moment(o.created_at),
    })
}

pub(super) fn guard_check(c: AutomationGuardCheck) -> Value {
    json!({
        "guard": c.guard, "checked_at": moment(c.checked_at), "outcome": c.outcome,
        "detail": c.detail, "checks_since_run": c.checks_since_run,
        "handled_output": c.handled_output, "handled_run_id": c.handled_run_id,
        "handled_run_state": c.handled_run_state,
    })
}

fn version(v: AutomationVersion) -> Value {
    json!({
        "revision": v.revision, "spec_json": v.spec_json, "removed": v.removed,
        "saved_at": moment(v.saved_at),
    })
}

fn chat(c: &RoutineChat) -> Value {
    json!({
        "session": c.session, "routine": c.routine, "name": c.name, "bot": c.bot,
        "profile_id": c.profile_id, "removed": c.removed,
    })
}

fn found_chat(found: Result<Option<RoutineChat>>) -> Result<Value> {
    let found = found?;
    let known = found.is_some();
    Ok(json!([chat(&found.unwrap_or_default()), known]))
}

pub(super) fn listed<T>(found: Result<Vec<T>>, shape: impl Fn(T) -> Value) -> Result<Value> {
    Ok(found?.into_iter().map(shape).collect())
}

pub(super) fn one<T>(found: Result<Option<T>>, shape: impl Fn(T) -> Value) -> Result<Value> {
    Ok(found?.map_or(Value::Null, shape))
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AutomationReviewRequestHeadNeedsClaim" => {
            let (id, subject, cycle) = (given.take(), given.text(), given.take());
            let needs = store
                .automation_review_request_head_needs_claim(id, &subject, cycle, &given.text())
                .await;
            needs.and_then(told)
        }
        "UpsertAutomationDefinitionWithLaunch" => {
            let (id, name, spec, profile) =
                (given.take(), given.text(), given.text(), given.text());
            let now = at(given);
            let (launch, restore): (Option<Value>, bool) = (given.take(), given.take());
            let launch = launch.map(launch_setting);
            let fact = changed_fact(given);
            let written = store
                .across_profiles("play")
                .upsert_automation_definition_with_launch(
                    id, &name, &spec, &profile, now, launch, restore, "", &fact,
                )
                .await;
            written.map(definition)
        }
        "SetAutomationEnabled" => {
            let (id, enabled, now) = (given.take(), given.take(), at(given));
            let set = store
                .across_profiles("play")
                .set_automation_enabled(id, enabled, now, given.facts())
                .await;
            set.map(|(found, changed)| json!([found.map(definition), changed]))
        }
        "GetAutomationDefinition" => one(
            store
                .across_profiles("play")
                .automation_definition(given.take())
                .await,
            definition,
        ),
        "GetAutomationDefinitionIncludingDeleted" => one(
            store
                .across_profiles("play")
                .automation_definition_including_deleted(given.take())
                .await,
            definition,
        ),
        "GetActiveAutomationContinuityBinding" => {
            let (id, key) = (given.take(), given.text());
            one(
                store.active_automation_continuity_binding(id, &key).await,
                binding,
            )
        }
        "OriginAutomationRunIDForSeed" => {
            let (id, seed) = (given.take(), given.text());
            let origin = store.origin_automation_run_id_for_seed(id, &seed).await;
            origin.and_then(told)
        }
        "ReleaseAutomationContinuityBinding" => {
            let (id, key, reason, now) = (given.take(), given.text(), given.text(), at(given));
            let released = store
                .release_automation_continuity_binding(id, &key, &reason, now)
                .await;
            released.and_then(told)
        }
        "ReleaseAutomationContinuityBindings" => {
            let (id, reason, now) = (given.take(), given.text(), at(given));
            let released = store
                .release_automation_continuity_bindings(id, &reason, now)
                .await;
            released.and_then(told)
        }
        "AutomationSessionAwaitsRotatedSeed" => {
            let (id, seed, session, previous) = (
                given.take(),
                given.text(),
                attn_protocol::SessionID::new(given.text()),
                attn_protocol::SessionID::new(given.text()),
            );
            let awaits = store
                .automation_session_awaits_rotated_seed(id, &seed, &session, &previous)
                .await;
            awaits.and_then(told)
        }
        "AutomationSessionHasContinuityBinding" => {
            let session = attn_protocol::SessionID::new(given.text());
            let has = store.automation_session_has_continuity_binding(&session);
            has.await.and_then(told)
        }
        "DeactivateAutomationReviewRequestEdges" => {
            let (id, now) = (given.take(), at(given));
            let done = store.deactivate_automation_review_request_edges(id, now);
            done.await.and_then(told)
        }
        "FenceAutomationProviderCursors" => {
            let (id, now) = (given.take(), at(given));
            let done = store.fence_automation_provider_cursors(id, now).await;
            done.and_then(told)
        }
        "DeleteAutomationDefinition" => {
            let (id, now) = (given.take(), at(given));
            let done = store
                .delete_automation_definition(id, now, given.facts())
                .await;
            done.and_then(told)
        }
        "ListAutomationDefinitions" => listed(
            store.across_profiles("play").automation_definitions().await,
            definition,
        ),
        "ListAutomationDefinitionIDsIncludingDeleted" => store
            .automation_definition_ids_including_deleted()
            .await
            .and_then(told),
        "ClaimManualAutomationRun" => {
            let (id, request, subject, payload) =
                (given.take(), given.text(), given.text(), given.text());
            let (revision, snapshot, observed) = (given.take(), given.text(), at(given));
            let ids = reservation(given);
            claimed(
                store
                    .claim_manual_automation_run(
                        id, &request, &subject, &payload, revision, &snapshot, observed, ids,
                    )
                    .await,
            )
        }
        "ClaimScheduledAutomationRun" => {
            let (id, key, continuity, revision) =
                (given.take(), given.text(), given.text(), given.take());
            let (payload, snapshot, observed) = (given.text(), given.text(), at(given));
            let ids = reservation(given);
            let check: Option<Check> = given.take();
            let check = check.map(|check| AutomationGuardCheck {
                guard: check.guard,
                checked_at: golang::zero_time(),
                outcome: String::new(),
                detail: String::new(),
                checks_since_run: 0,
                handled_output: check.handled_output,
                handled_run_id: String::new(),
                handled_run_state: String::new(),
            });
            claimed(
                store
                    .claim_scheduled_automation_run(
                        id,
                        &key,
                        &continuity,
                        revision,
                        &payload,
                        &snapshot,
                        observed,
                        ids,
                        check,
                        Vec::new(),
                    )
                    .await,
            )
        }
        "GetAutomationScheduleCursor" => {
            let cursor = store
                .across_profiles("play")
                .automation_schedule_cursor(given.take())
                .await;
            cursor.map(|at| json!([maybe(at), at.is_some()]))
        }
        "SetAutomationScheduleCursor" => {
            let (id, moment) = (given.take(), at(given));
            let done = store.set_automation_schedule_cursor(id, moment).await;
            done.and_then(told)
        }
        "ReconcileAutomationReviewRequestHeads" => {
            let (id, host) = (given.take(), given.text());
            let observations: Option<Vec<Observation>> = given.take();
            let observations = observations.unwrap_or_default().into_iter();
            let observations = observations
                .map(|o| AutomationReviewRequestObservation {
                    subject_key: o.subject_key,
                    head_sha: o.head_sha,
                })
                .collect();
            let observed = at(given);
            let candidates = store
                .reconcile_automation_review_request_heads(id, &host, observations, observed)
                .await;
            listed(
                candidates,
                |c| json!({"subject_key": c.subject_key, "head_sha": c.head_sha, "cycle": c.cycle}),
            )
        }
        "ListWithdrawnGitHubReviewUndeliveredRuns" => {
            let (id, host) = (given.take(), given.text());
            runs(
                store
                    .withdrawn_github_review_undelivered_runs(id, &host)
                    .await,
            )
        }
        "ClaimGitHubReviewAutomationRun" => {
            let (id, subject, cycle, revision) =
                (given.take(), given.text(), given.take(), given.take());
            let (payload, snapshot, observed) = (given.text(), given.text(), at(given));
            let ids = reservation(given);
            claimed(
                store
                    .claim_github_review_automation_run(
                        id,
                        &subject,
                        cycle,
                        revision,
                        &payload,
                        &snapshot,
                        observed,
                        ids,
                        Vec::new(),
                    )
                    .await,
            )
        }
        "GetAutomationRun" => one(
            store
                .across_profiles("play")
                .automation_run(&given.text())
                .await,
            run,
        ),
        "GetManualAutomationRun" => {
            let (id, request) = (given.take(), given.text());
            one(store.manual_automation_run(id, &request).await, run)
        }
        "ListAutomationRunsWithOccurrenceKeys" => {
            let (id, limit) = (given.take(), given.take());
            let found = store
                .across_profiles("play")
                .automation_runs_with_occurrence_keys(id, limit)
                .await;
            listed(found, with_key)
        }
        "LatestAutomationRunPerDefinition" => {
            let found = store.latest_automation_run_per_definition().await;
            found.map(|found| {
                let found = found.into_iter();
                Value::Object(found.map(|(id, r)| (id.to_string(), with_key(r))).collect())
            })
        }
        "ListLatestAutomationProvenanceRecords" => {
            listed(store.latest_automation_provenance_records().await, record)
        }
        "GetAutomationProvenanceRecord" => one(
            store
                .across_profiles("play")
                .automation_provenance_record(&given.text())
                .await,
            record,
        ),
        "GetLatestAutomationProvenanceRecordForSession" => one(
            store
                .latest_automation_provenance_record_for_session(&attn_protocol::SessionID::new(
                    given.text(),
                ))
                .await,
            record,
        ),
        "ListPendingAutomationRuns" => runs(store.pending_automation_runs().await),
        "AutomationHasPendingRun" => {
            let pending = store.automation_has_pending_run(given.take()).await;
            pending.and_then(told)
        }
        "SetAutomationRunLaunched" => {
            let (id, now) = (given.text(), at(given));
            let done = store.set_automation_run_launched(&id, now).await;
            done.and_then(told)
        }
        "MarkAutomationRunDelivered" => {
            let (id, now) = (given.text(), at(given));
            let done = store
                .mark_automation_run_delivered(&id, now, Vec::new())
                .await;
            done.and_then(told)
        }
        "MarkAutomationRunDeliveredWithEvent" => {
            let (id, resolved, event, now) = (given.text(), given.text(), given.event(), at(given));
            let done = store
                .mark_automation_run_delivered_with_event(&id, &resolved, event, now, Vec::new())
                .await;
            done.and_then(told)
        }
        "RecordAutomationRunRetryableFailure" => {
            let (id, message, now) = (given.text(), given.text(), at(given));
            let done = store
                .record_automation_run_retryable_failure(&id, &message, now, Vec::new())
                .await;
            done.and_then(told)
        }
        "MarkAutomationRunFailed" => {
            let (id, message) = (given.text(), given.text());
            let fix: Option<Fix> = given.take();
            let fix = fix.map(|fix| AutomationRunFix {
                agent: fix.agent,
                directory: fix.directory,
            });
            let (release, now) = (given.take(), at(given));
            let done = store
                .mark_automation_run_failed(&id, &message, fix, release, now, Vec::new(), None)
                .await;
            done.and_then(told)
        }
        "MarkAutomationRunCancelled" => {
            let (id, reason, now) = (given.text(), given.text(), at(given));
            let done = store
                .mark_automation_run_cancelled(&id, &reason, now, Vec::new(), None)
                .await;
            done.and_then(told)
        }
        "ListPrunableAutomationRuns" => {
            let (id, keep, older) = (given.take(), given.take(), at(given));
            runs(store.prunable_automation_runs(id, keep, older).await)
        }
        "ListTerminalAutomationRuns" => runs(store.terminal_automation_runs(given.take()).await),
        "DeleteAutomationRun" => {
            let done = store.delete_automation_run(&given.text()).await;
            done.and_then(told)
        }
        "GetAutomationOccurrence" => {
            one(store.automation_occurrence(&given.text()).await, occurrence)
        }
        "GetAutomationGuardCheck" => one(
            store
                .across_profiles("play")
                .automation_guard_check(given.take())
                .await,
            guard_check,
        ),
        "RecordAutomationGuardSkip" => {
            let (id, guard, outcome) = (given.take(), given.text(), given.text());
            let (detail, moment) = (given.text(), at(given));
            let done = store
                .record_automation_guard_skip(id, &guard, &outcome, &detail, moment, Vec::new())
                .await;
            done.and_then(told)
        }
        "ListAutomationVersions" => listed(store.automation_versions(given.take()).await, version),
        "ForProfile.ListAutomationDefinitionsIncludingDeleted" => {
            let found = store
                .profile_automation_definitions_including_deleted(&given.text())
                .await;
            listed(found, definition)
        }
        "ListExpiredAutomationDefinitionIDs" => store
            .expired_automation_definition_ids(at(given))
            .await
            .and_then(told),
        "DeleteExpiredAutomationDefinition" => {
            let (id, cutoff) = (given.take(), at(given));
            let done = store.delete_expired_automation_definition(id, cutoff).await;
            done.and_then(told)
        }
        "RoutineChats" => listed(store.routine_chats().await, |c| chat(&c)),
        "RoutineChatOfSession" => found_chat(
            store
                .routine_chat_of_session(&attn_protocol::SessionID::new(given.text()))
                .await,
        ),
        "RoutineChatOf" => found_chat(store.routine_chat_of(given.take()).await),
        "ListRoutines" => listed(store.routines(&given.text()).await, definition),
        "ListRoutineRuns" => {
            let (id, limit) = (given.take(), given.take());
            runs(store.routine_runs(id, limit).await)
        }
        "SetAutomationRunSession" => {
            let (id, session, now) = (
                given.text(),
                attn_protocol::SessionID::new(given.text()),
                at(given),
            );
            let done = store.set_automation_run_session(&id, &session, now).await;
            done.and_then(told)
        }
        "SetAutomationRunOutcome" => {
            let (id, outcome, line) = (given.text(), given.text(), given.text());
            let (ended, now) = (at(given), at(given));
            let done = store
                .set_automation_run_outcome(&id, &outcome, &line, ended, now, given.facts())
                .await;
            done.and_then(told)
        }
        _ => return None,
    })
}
