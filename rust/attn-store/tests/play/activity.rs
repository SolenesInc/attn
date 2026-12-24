use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_garden::inbox;
use attn_git::prreadiness::{Cursor, Mode};
use attn_machine::analytics::Record;
use attn_protocol::{Attachment, AttachmentOwner, VentContext};
use attn_rt::golang::{self};
use attn_store::{
    JobRecord, ModelCallFilter, ModuleCommandRun, PullRequestWatch, PullRequestWatchReconcile,
    Result, SessionPullRequestRecord, SessionPullRequestStatus, Store, VentRows,
    WatchedPullRequest,
};
use rusqlite::{Connection, Row, params};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Given, told};

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    if let Some(answer) = pull_requests(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = jobs(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = analytics(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = records(store, op, given).await {
        return Some(answer);
    }
    Some(match op {
        "ApprovalRules" => store.approval_rules(&given.text()).await.and_then(told),
        "ApprovalRulesInScope" => {
            let (profile, session) = (given.text(), given.take());
            let rules = store.approval_rules_in_scope(&profile, &session).await;
            rules.and_then(told)
        }
        "KeepApprovalRules" => {
            let (profile, made_in) = (given.text(), given.take());
            let (scope, tool, patterns) = (given.text(), given.text(), given.take());
            let now = given.time().expect("a time");
            let kept = store
                .keep_approval_rules(&profile, &made_in, &scope, &tool, patterns, now)
                .await;
            kept.and_then(told)
        }
        "ApprovalRuleProfile" => {
            let profile = store.approval_rule_profile(&given.text()).await;
            profile.and_then(|found| {
                let known = found.is_some();
                told((found.unwrap_or_default(), known))
            })
        }
        "RevokeApprovalRule" => store
            .revoke_approval_rule(&given.text(), &given.text())
            .await
            .and_then(told),
        "RecordCodeNavSetup" => {
            let (host, repository, language) = (given.text(), given.text(), given.text());
            let recorded = store
                .record_code_nav_setup(&host, &repository, &language, &given.take())
                .await;
            recorded.and_then(told)
        }
        "CodeNavSetups" => {
            let setups = store.code_nav_setups(&given.text(), &given.text()).await;
            setups.and_then(|setups| told(setups.into_iter().collect::<BTreeMap<_, _>>()))
        }
        _ => return None,
    })
}

async fn records(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "RepositoryChoices" => store.repository_choices().await.map(|choices| {
            let choice = |c: attn_store::RepositoryChoice| {
                json!({"identity": c.identity, "host": c.host, "pinned": c.pinned, "default_clone": c.default_clone})
            };
            choices.into_iter().map(choice).collect()
        }),
        "PinRepository" => store
            .pin_repository(&given.text(), &given.text())
            .await
            .and_then(told),
        "SetRepositoryDefaultClone" => store
            .set_repository_default_clone(&given.text(), &given.text(), &given.text())
            .await
            .and_then(told),
        "StartModuleCommandRun" => {
            let r: Value = given.take();
            let run = ModuleCommandRun {
                profile_id: text(&r, "ProfileID"),
                run_id: text(&r, "RunID"),
                module: text(&r, "Module"),
                command: text(&r, "Command"),
                program: text(&r, "Program"),
                caller: text(&r, "Caller"),
                outcome: String::new(),
                reason: String::new(),
                result: None,
                started_at: moment(&r, "StartedAt"),
            };
            store.start_module_command_run(run).await.and_then(told)
        }
        "ModuleCommandRun" => {
            let found = store.module_command_run(&given.text(), &given.text()).await;
            found.map(|found| {
                let known = found.is_some();
                json!([module_command_run(found), known])
            })
        }
        "EndModuleCommandRun" => {
            let (profile, run) = (given.text(), given.text());
            let (outcome, reason) = (given.text(), given.text());
            let result = golang::json(&given.take::<Value>()).expect("a result");
            let ended = store.end_module_command_run(
                &profile,
                &run,
                &outcome,
                &reason,
                Some(&result),
                at(given),
            );
            ended.await.and_then(told)
        }
        "EndRunningModuleCommandRuns" => store
            .end_running_module_command_runs(at(given), &given.text())
            .await
            .and_then(told),
        "AddModelCall" => {
            let (profile, report) = (given.text(), given.text());
            let added = store.add_model_call(&profile, &report, given.take()).await;
            added.and_then(told)
        }
        "ModelCalls" => {
            let (profile, filter) = (given.text(), model_filter(given.take()));
            store.model_calls(&profile, filter).await.and_then(told)
        }
        "TaskCosts" => store
            .task_costs(&given.text(), at(given))
            .await
            .and_then(told),
        "PruneModelCalls" => store.prune_model_calls(at(given)).await.and_then(told),
        "RecordCommandUsage" => {
            let (profile, command) = (given.text(), given.text());
            let recorded = store.record_command_usage(&profile, &command);
            recorded.await.and_then(told)
        }
        "GetCommandUsage" => store
            .command_usage(&given.text())
            .await
            .map(command_usage),
        "QuickCaptureReplay" => store
            .quick_capture_replay(&given.text(), given.take())
            .await
            .and_then(told),
        "SaveQuickCapture" => {
            let (profile, msg) = (given.text(), given.take());
            let to = address(given);
            let saved = store.save_quick_capture(&profile, msg, to, at(given));
            saved.await.and_then(told)
        }
        "QuickCapture" => store
            .quick_capture(&given.text(), &given.text())
            .await
            .and_then(told),
        "QuickCaptures" => {
            let (profile, limit, cursor) = (given.text(), given.take(), given.text());
            let page = store.quick_captures(&profile, limit, &cursor);
            page.await.and_then(told)
        }
        _ => return None,
    })
}

async fn jobs(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let list = |jobs: Vec<JobRecord>| jobs.into_iter().map(|rec| job(Some(rec))).collect();
    let found = |found: Option<JobRecord>| {
        let known = found.is_some();
        json!([found.map_or(Value::Null, |rec| job(Some(rec))), known])
    };
    Some(match op {
        "UpsertJob" => {
            let r: Value = given.take();
            let record = JobRecord {
                id: text(&r, "ID"),
                kind: text(&r, "Kind"),
                unique_key: text(&r, "UniqueKey"),
                priority: r["Priority"].as_i64().unwrap_or_default(),
                payload: text(&r, "Payload"),
                result: text(&r, "Result"),
                state: text(&r, "State"),
                attempts: r["Attempts"].as_i64().unwrap_or_default(),
                max_attempts: r["MaxAttempts"].as_i64().unwrap_or_default(),
                scheduled_at: moment(&r, "ScheduledAt"),
                last_error: text(&r, "LastError"),
                last_diagnostic: text(&r, "LastDiagnostic"),
                requeued: r["Requeued"].as_bool().unwrap_or_default(),
                created_at: moment(&r, "CreatedAt"),
                updated_at: moment(&r, "UpdatedAt"),
            };
            store.upsert_job(record).await.and_then(told)
        }
        "GetJob" => store.job(&given.text()).await.map(found),
        "GetJobByUniqueKey" => store
            .job_by_unique_key(&given.text(), &given.text())
            .await
            .map(found),
        "DeleteJob" => store.delete_job(&given.text()).await.and_then(told),
        "ListJobs" => store.jobs().await.map(list),
        "EligibleJobs" => {
            let (now, limit) = (at(given), given.take());
            let kinds = rest(given);
            store.eligible_jobs(now, limit, &kinds).await.map(list)
        }
        "NextScheduledJob" => {
            let next = store.next_scheduled_job(&rest(given)).await;
            next.map(|next| {
                let known = next.is_some();
                json!([next.map_or(Value::Null, time), known])
            })
        }
        "RecoverRunningJobs" => store.recover_running_jobs(at(given)).await.and_then(told),
        "TrimDoneJobs" => store.trim_done_jobs(at(given)).await.and_then(told),
        _ => return None,
    })
}

async fn analytics(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AppendAnalyticsRecord" | "AppendAnalyticsStreamRecord" => {
            let record = reread(&given.take::<Value>());
            let build = given.take();
            let secret = given.text().into_bytes();
            let home = given.text();
            match op {
                "AppendAnalyticsRecord" => store
                    .append_analytics_record(record, build, secret, &home)
                    .await
                    .and_then(told),
                _ => store
                    .append_analytics_stream_record(record, build, secret, &home)
                    .await
                    .and_then(told),
            }
        }
        "UnsentAnalyticsRecords" => {
            let (limit, unrecorded, home) = (given.take(), given.take(), given.text());
            let unsent = store
                .unsent_analytics_records(limit, unrecorded, &home)
                .await;
            unsent.map(|unsent| {
                json!({"build": unsent.build, "rows": rows(unsent.rows), "generation": unsent.generation})
            })
        }
        "MarkAnalyticsSent" => {
            let records: Vec<Value> = given.take();
            let records: Vec<Record> = records.iter().map(reread).collect();
            let vents = VentRows {
                columns: VENT_COLUMNS,
                read: vent,
            };
            let sent = store.mark_analytics_sent(records, at(given), vents).await;
            sent.and_then(told)
        }
        "DeleteUnsentAnalyticsRecords" => {
            store.delete_unsent_analytics_records().await.and_then(told)
        }
        "ImportAnalyticsRecords" => {
            let (build, records) = (given.take(), given.take());
            let generation = given.text();
            let imported = store.import_analytics_records(build, records, &generation);
            imported.await.and_then(told)
        }
        "AnalyticsRecords" => {
            let (profile, stream) = (given.text(), given.text());
            let (before, limit) = (given.take(), given.take());
            let page = store.analytics_records(&profile, &stream, before, limit);
            page.await
                .map(|page| json!({"rows": rows(page.rows), "waiting": page.waiting}))
        }
        "PruneAnalyticsOutbox" => store
            .prune_analytics_outbox(at(given), at(given))
            .await
            .and_then(told),
        "AnalyticsStatus" => store.analytics_status().await.map(|status| {
            json!({
                "records": status.records, "bytes": status.bytes, "waiting": status.waiting,
                "last_sent_at": status.last_sent_at.map_or(Value::Null, time),
            })
        }),
        "ClearAnalyticsOutbox" => store.clear_analytics_outbox().await.and_then(told),
        "DatabaseBytes" => store.database_bytes().await.and_then(told),
        "CountDesktops" => store.count_desktops().await.and_then(told),
        _ => return None,
    })
}

async fn pull_requests(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "WatchPullRequest" => {
            let r: Value = given.take();
            let rec = SessionPullRequestRecord {
                session_id: text(&r, "SessionID"),
                pr_id: text(&r, "PRID"),
                repository: text(&r, "Repository"),
                number: r["Number"].as_i64().unwrap_or_default(),
                url: text(&r, "URL"),
                ..SessionPullRequestRecord::default()
            };
            let to = address(given);
            let mode = Mode::stored(&given.text());
            let reviewer = given.text();
            let watched = store.watch_pull_request(rec, to, mode, &reviewer, at(given));
            watched.await.and_then(told)
        }
        "StopPullRequestWatch" => store
            .stop_pull_request_watch(address(given), &given.text())
            .await
            .and_then(told),
        "MovePullRequestWatch" => store
            .move_pull_request_watch(address(given), address(given), &given.text())
            .await
            .and_then(told),
        "PullRequestWatches" => {
            let watches = store.pull_request_watches().await;
            Ok(watches.iter().map(|w| watch(Some(w))).collect())
        }
        "PullRequestWatch" => {
            let found = store
                .pull_request_watch(address(given), &given.text())
                .await;
            Ok(json!([watch(found.as_ref()), found.is_some()]))
        }
        "PullRequestWatchesTo" => store
            .pull_request_watches_to(address(given))
            .await
            .map(watched),
        "PullRequestWatchesToWaitingSeeds" => {
            let by_seed = store.pull_request_watches_to_waiting_seeds().await;
            by_seed.map(|by_seed| {
                let seed = |(seed, list)| (seed, watched(list));
                Value::Object(by_seed.into_iter().map(seed).collect())
            })
        }
        "WatchedSessionPullRequests" => {
            let records = store.watched_session_pull_requests().await;
            Ok(records.iter().map(session_pull_request).collect())
        }
        "SessionPullRequestSessionIDs" => store
            .session_pull_request_session_ids(&given.text())
            .await
            .and_then(told),
        "ReconcilePullRequestWatch" => {
            let update = reconcile(&given.take());
            let reconciled = store.reconcile_pull_request_watch(update).await;
            reconciled.map(|(items, changed)| {
                let items: Vec<Value> = items.iter().map(delivery).collect();
                json!([items, changed])
            })
        }
        "RecordPullRequestWatchFailure" => {
            let to = address(given);
            let session = given.take();
            let (pr, created_at) = (given.text(), given.text());
            let mode = Mode::stored(&given.text());
            let (reviewer, message) = (given.text(), given.text());
            let outage: Value = given.take();
            let outage = (!outage.is_null()).then(|| item(&outage));
            let recorded = store.record_pull_request_watch_failure(
                to,
                &session,
                &pr,
                &created_at,
                mode,
                &reviewer,
                &message,
                outage,
                at(given),
            );
            recorded
                .await
                .map(|(put, changed)| json!([put.as_ref().map_or(Value::Null, delivery), changed]))
        }
        _ => return None,
    })
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_string()
}

fn moment(value: &Value, name: &str) -> SystemTime {
    golang::parse_rfc3339(&text(value, name)).unwrap_or_else(golang::zero_time)
}

fn at(given: &mut Given<'_>) -> SystemTime {
    given.time().unwrap_or_else(golang::zero_time)
}

fn time(at: SystemTime) -> Value {
    match at == golang::zero_time() {
        true => Value::Null,
        false => golang::sortable(at).into(),
    }
}

pub(super) fn address(given: &mut Given<'_>) -> Address {
    Address::parse(&given.text()).expect("an address")
}

fn rest(given: &mut Given<'_>) -> Vec<String> {
    given
        .0
        .by_ref()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// A value as its text reads, which keeps the raw JSON inside it.
pub(super) fn reread<T: DeserializeOwned>(value: &Value) -> T {
    let text = golang::json(value).expect("a value");
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{text}: {err}"))
}

fn job(rec: Option<JobRecord>) -> Value {
    let Some(rec) = rec else { return Value::Null };
    json!({
        "id": rec.id, "kind": rec.kind, "unique_key": rec.unique_key, "priority": rec.priority,
        "payload": rec.payload, "result": rec.result, "state": rec.state, "attempts": rec.attempts,
        "max_attempts": rec.max_attempts, "scheduled_at": time(rec.scheduled_at),
        "last_error": rec.last_error, "last_diagnostic": rec.last_diagnostic, "requeued": rec.requeued,
        "created_at": time(rec.created_at), "updated_at": time(rec.updated_at),
    })
}

pub(super) fn rows(rows: Vec<attn_store::AnalyticsRow>) -> Value {
    let row = |row: attn_store::AnalyticsRow| json!({"id": row.id, "record": row.record});
    rows.into_iter().map(row).collect()
}

pub(super) fn command_usage(usage: Vec<attn_store::CommandUsage>) -> Value {
    let entry = |u: attn_store::CommandUsage| json!({"command_id": u.command_id, "score": u.score, "last_used_at": time(u.last_used_at)});
    usage.into_iter().map(entry).collect()
}

pub(super) fn model_filter(filter: Value) -> ModelCallFilter {
    ModelCallFilter {
        sender: text(&filter, "Sender"),
        task: text(&filter, "Task"),
        since: golang::parse_rfc3339(&text(&filter, "Since")),
        limit: filter["Limit"].as_i64().unwrap_or_default(),
    }
}

pub(super) fn module_command_run(run: Option<ModuleCommandRun>) -> Value {
    let run = run.unwrap_or(ModuleCommandRun {
        profile_id: String::new(),
        run_id: String::new(),
        module: String::new(),
        command: String::new(),
        program: String::new(),
        caller: String::new(),
        outcome: String::new(),
        reason: String::new(),
        result: None,
        started_at: golang::zero_time(),
    });
    json!({
        "profile_id": run.profile_id, "run_id": run.run_id, "module": run.module,
        "command": run.command, "program": run.program, "caller": run.caller,
        "outcome": run.outcome, "reason": run.reason, "result": run.result.unwrap_or_default(),
        "started_at": time(run.started_at),
    })
}

fn cursor(cursor: &Cursor) -> Value {
    let mut value = serde_json::to_value(cursor).expect("a cursor");
    value["head_observed_at"] = cursor.head_observed_at.map_or(Value::Null, time);
    value
}

fn watch(watch: Option<&PullRequestWatch>) -> Value {
    let Some(w) = watch else {
        return json!({
            "to": null, "session_id": "", "prid": "", "mode": "", "reviewer": "", "created_at": "",
            "cursor": cursor(&Cursor::default()), "last_error": "", "feedback_error": "",
            "outage_active": false, "readiness_state": "", "readiness_reason": "",
            "settling_until": "", "last_checked_at": "",
        });
    };
    json!({
        "to": w.to.to_string(), "session_id": w.session_id.to_string(), "prid": w.pr_id, "mode": w.mode.as_str(),
        "reviewer": w.reviewer, "created_at": w.created_at, "cursor": cursor(&w.cursor),
        "last_error": w.last_error, "feedback_error": w.feedback_error,
        "outage_active": w.outage_active, "readiness_state": w.readiness_state,
        "readiness_reason": w.readiness_reason, "settling_until": w.settling_until,
        "last_checked_at": w.last_checked_at,
    })
}

fn session_pull_request(r: &SessionPullRequestRecord) -> Value {
    json!({
        "session_id": r.session_id.to_string(), "prid": r.pr_id, "repository": r.repository,
        "number": r.number, "url": r.url, "created_at": r.created_at, "title": r.status.title,
        "draft": r.status.draft, "state": r.status.state, "ci_status": r.status.ci_status,
        "review_status": r.status.review_status, "mergeable_state": r.status.mergeable_state,
        "head_sha": r.status.head_sha, "head_branch": r.status.head_branch,
        "status_fetched_at": r.status_fetched_at, "last_activity_at": r.last_activity_at,
        "status_checked_at": r.status_checked_at,
    })
}

fn watched(list: Vec<WatchedPullRequest>) -> Value {
    let entry = |w: &WatchedPullRequest| json!({"watch": watch(Some(&w.watch)), "record": session_pull_request(&w.record)});
    list.iter().map(entry).collect()
}

fn item(value: &Value) -> inbox::Item {
    inbox::Item {
        id: text(value, "ID"),
        to: Address::parse(&text(value, "To")).expect("an address"),
        kind: text(value, "Kind"),
        text: text(value, "Text"),
        hint: text(value, "Hint"),
        source: text(value, "Source"),
        key: text(value, "Key"),
        notice: serde_json::from_value(value["Notice"].clone()).expect("a notice"),
    }
}

/// Go's InboxDelivery of an item that was just put.
fn delivery(item: &inbox::Item) -> Value {
    json!({
        "item": {
            "id": item.id, "to": item.to.to_string(), "kind": item.kind, "text": item.text, "hint": item.hint,
            "source": item.source, "key": item.key, "notice": item.notice, "attempts": 0,
            "attempted_at": "", "notified_at": "", "read_at": "", "read_by": "",
            "created_at": "", "bell_name": "", "after_seq": 0,
        },
        "peer": null,
    })
}

fn reconcile(u: &Value) -> PullRequestWatchReconcile {
    let status = &u["Status"];
    let items = u["MailboxItems"].as_array();
    PullRequestWatchReconcile {
        to: Address::parse(&text(u, "To")).expect("an address"),
        session_id: text(u, "SessionID"),
        pr_id: text(u, "PRID"),
        created_at: text(u, "CreatedAt"),
        mode: Mode::stored(&text(u, "Mode")),
        reviewer: text(u, "Reviewer"),
        cursor: serde_json::from_value(u["Cursor"].clone()).unwrap_or_default(),
        status: SessionPullRequestStatus {
            title: text(status, "Title"),
            draft: status["Draft"].as_bool().unwrap_or_default(),
            state: text(status, "State"),
            ci_status: text(status, "CIStatus"),
            review_status: text(status, "ReviewStatus"),
            mergeable_state: text(status, "MergeableState"),
            head_sha: text(status, "HeadSHA"),
            head_branch: text(status, "HeadBranch"),
        },
        evaluation: serde_json::from_value(u["Evaluation"].clone()).unwrap_or_default(),
        feedback_error: text(u, "FeedbackError"),
        clear_action: u["ClearAction"].as_bool().unwrap_or_default(),
        terminal: u["Terminal"].as_bool().unwrap_or_default(),
        mailbox_items: items.into_iter().flatten().map(item).collect(),
        at: moment(u, "At"),
    }
}

/// attachments.go's committedAttachments.
fn committed_attachments(
    conn: &Connection,
    profile: &str,
    owner: &AttachmentOwner,
) -> Result<Vec<Attachment>> {
    let mut query = conn.prepare(
        "SELECT attachment_id,name,media_type,byte_count FROM attachments WHERE profile_id=? AND owner_kind=? AND owner_id=? AND state='committed' ORDER BY position,attachment_id",
    )?;
    let rows = query.query_map(params![profile, owner.kind, owner.id], |row| {
        Ok(Attachment {
            id: row.get(0)?,
            name: row.get(1)?,
            media_type: row.get(2)?,
            bytes: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// vents.go's ventColumns.
const VENT_COLUMNS: &str = "id, profile_id, session_id, kind, turn, text, context, created_at, withdrawn_at, dismissed_at, planted_seed_id, sent_at, EXISTS (SELECT 1 FROM analytics_outbox WHERE stream = 'vent' AND seq = vents.outbox_seq AND sent_at IS NULL)";

/// vents.go's scanVent, as far as a comparison reads a vent.
fn vent(row: &Row) -> rusqlite::Result<Value> {
    let optional =
        |at| Ok::<_, rusqlite::Error>(row.get::<_, Option<String>>(at)?.unwrap_or_default());
    let stamp = |text: String| golang::parse_rfc3339(&text).map_or(Value::Null, time);
    let context: VentContext = serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default();
    Ok(json!({
        "id": row.get::<_, String>(0)?, "profile_id": row.get::<_, String>(1)?,
        "session_id": row.get::<_, String>(2)?, "kind": row.get::<_, String>(3)?,
        "turn": row.get::<_, String>(4)?, "text": row.get::<_, String>(5)?, "context": context,
        "created_at": stamp(row.get(7)?), "withdrawn_at": stamp(optional(8)?),
        "dismissed_at": stamp(optional(9)?), "planted_seed_id": optional(10)?,
        "sent_at": stamp(optional(11)?), "queued": row.get::<_, bool>(12)?,
    }))
}
