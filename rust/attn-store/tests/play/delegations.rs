//! The stand-ins here do what Go's own functions of other files do, until those are converted: putInbox and
//! withdrawInbox, loadLiveProfile, endSeedWait, upsertJob of a zero job and ModelCallTime.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::who::{Address, Party};
use attn_garden::garden::Wait;
use attn_garden::inbox::Item;
use attn_protocol::DelegationPreferences;
use attn_rt::docstore::{Change, Write};
use attn_rt::golang;
use attn_store::{
    DelegationChanges, DelegationHandoverSnapshot, DelegationOperationRecord,
    DelegationPreferencesNote, DelegationPreferencesRevision, GardenSeedBellDelivery,
    GardenSeedMailboxItem, InboxKey, JobRecord, LegacyTaskRecord, NotebookFolderKey, Result,
    SeedChangeEffects, SeedWait, Store, WaitEnding,
};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{Given, time, told};

type Heard = Arc<Mutex<Vec<Value>>>;

impl Given<'_> {
    fn moment(&mut self) -> SystemTime {
        self.time().unwrap_or_else(golang::zero_time)
    }
}

fn moment(at: SystemTime) -> Value {
    time(Some(at).filter(|at| *at != golang::zero_time()))
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_string()
}

fn party(value: &Value) -> Option<Party> {
    let text = value.as_str().unwrap_or_default();
    (!text.is_empty()).then(|| Party::parse(text).unwrap())
}

fn ending(given: &Value) -> Option<WaitEnding> {
    (!given.is_null()).then(|| WaitEnding {
        end: serde_json::from_value(given["End"].clone()).unwrap(),
        unless_tender: party(&given["UnlessTender"]),
    })
}

fn adopted() -> JobRecord {
    JobRecord {
        id: String::new(),
        kind: String::new(),
        unique_key: String::new(),
        priority: 0,
        payload: String::new(),
        result: String::new(),
        state: String::new(),
        attempts: 0,
        max_attempts: 0,
        scheduled_at: golang::zero_time(),
        last_error: String::new(),
        last_diagnostic: String::new(),
        requeued: false,
        created_at: golang::zero_time(),
        updated_at: golang::zero_time(),
    }
}

fn item(given: &Value) -> Item {
    Item {
        id: text(given, "ID"),
        to: Address::parse(&text(given, "To")).unwrap(),
        kind: text(given, "Kind"),
        text: text(given, "Text"),
        hint: text(given, "Hint"),
        source: text(given, "Source"),
        key: text(given, "Key"),
        notice: None,
    }
}

fn told_item(item: Item) -> Value {
    json!({
        "id": item.id, "to": item.to.to_string(), "kind": item.kind, "text": item.text, "hint": item.hint,
        "source": item.source, "key": item.key, "notice": null,
    })
}

pub(super) fn operation(record: DelegationOperationRecord) -> Value {
    json!({
        "operation": record.operation, "resolved_preferences": record.resolved_preferences,
        "request_json": record.request_json, "worktree_owned": record.worktree_owned,
        "worktree_token": record.worktree_token, "chief_session_id": record.chief_session_id,
        "base_commit": record.base_commit, "parent_seed_id": record.parent_seed_id,
        "handoff_note_id": record.handoff_note_id, "handover_seed_rev": record.handover_seed_rev,
        "handover_tender": record.handover_tender.map(|party| party.to_string()),
    })
}

fn note(given: &Value) -> DelegationPreferencesNote {
    DelegationPreferencesNote {
        origin: text(given, "Origin"),
        message: text(given, "Message"),
    }
}

fn revision(revision: DelegationPreferencesRevision) -> Value {
    json!({
        "config": revision.config, "previous": revision.previous, "restores": revision.restores,
        "origin": revision.note.origin, "message": revision.note.message,
        "created_at": time(revision.created_at),
    })
}

fn mailbox(items: Vec<GardenSeedMailboxItem>) -> Value {
    items
        .into_iter()
        .map(|item| json!({"to": item.to.to_string(), "seed_id": item.seed_id, "bell_name": item.bell_name}))
        .collect()
}

fn told_wait(row: SeedWait) -> Value {
    let conditions = row.wait.conditions.iter();
    let conditions: Vec<Value> = conditions
        .map(|c| json!({"kind": c.kind, "target": c.target}))
        .collect();
    let ended = row.ended.map(|end| {
        let mut told = json!({"at": moment(end.at.0), "cause": end.cause});
        if let Some(woke) = end.woke {
            told["woke"] = woke.to_string().into();
        }
        if !end.detail.is_empty() {
            told["detail"] = end.detail.into();
        }
        told
    });
    json!({
        "profile_id": row.profile_id, "tender": row.tender.map(|tender| tender.to_string()), "note": row.wait.note,
        "deadline": moment(row.wait.deadline.0), "conditions": conditions,
        "set_at": moment(row.wait.set_at.0), "set_by": row.wait.set_by.map(|by| by.to_string()), "ended": ended,
        "resume_blocked": row.resume_blocked,
    })
}

fn wait(given: &Value) -> SeedWait {
    let wait: Wait = serde_json::from_value(given.clone()).unwrap();
    let ended = &given["Ended"];
    SeedWait {
        profile_id: text(given, "ProfileID"),
        tender: party(&given["Tender"]),
        wait,
        ended: (!ended.is_null()).then(|| serde_json::from_value(ended.clone()).unwrap()),
        resume_blocked: text(given, "ResumeBlocked"),
    }
}

fn document_write(commit: &Value) -> Write {
    let write = &commit["Write"];
    let body: Option<Vec<u8>> = serde_json::from_value(write["Body"].clone()).unwrap();
    let body = body.unwrap_or_default();
    Write {
        namespace: text(&write["Schema"], "namespace"),
        collection: text(&write["Schema"], "collection"),
        id: text(write, "ID"),
        change: match write["Delete"].as_bool().unwrap_or_default() {
            true => Change::Delete,
            false => Change::Put(String::from_utf8(body).unwrap()),
        },
        expected: write["Expected"].as_i64(),
    }
}

async fn commit_seed_change(store: &Store, given: &mut Given<'_>) -> Result<Value> {
    let commits: Vec<Value> = given.take::<Option<Vec<Value>>>().unwrap_or_default();
    let writes = commits.iter().map(document_write).collect();
    let events = given.take::<Option<Vec<Value>>>().unwrap_or_default();
    let events = events.iter().map(super::event).collect();
    let given_effects: Value = given.take();
    let post = &given_effects["Post"];
    let withdraw = &given_effects["Withdraw"];
    let waiting = &given_effects["Wait"];
    let effects = SeedChangeEffects {
        seed_id: text(&given_effects, "SeedID"),
        post: (!post.is_null()).then(|| item(post)),
        withdraw: (!withdraw.is_null()).then(|| InboxKey {
            to: Address::parse(&text(withdraw, "To")).unwrap(),
            kind: text(withdraw, "Kind"),
            key: text(withdraw, "Key"),
        }),
        wait: (!waiting.is_null()).then(|| wait(waiting)),
        end: ending(&given_effects["End"]),
    };
    let now = given.moment();
    let (written, seqs) = store
        .commit_seed_change(writes, events, effects, now)
        .await?;
    let written: Vec<Value> = written
        .into_iter()
        .map(|w| json!({"rev": w.rev, "seq": w.seq, "changed": w.changed}))
        .collect();
    Ok(json!([written, seqs]))
}

pub async fn answer(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    heard: &Heard,
) -> Option<Result<Value>> {
    Some(match op {
        "ClaimDelegationOperationWithHandoverSnapshot"
        | "GetDelegationOperation"
        | "SessionDelegationRoles"
        | "SessionDelegationRole"
        | "RecordDelegationResolution"
        | "MarkDelegationWorktreeOwned"
        | "UpdateDelegationOperation"
        | "PendingDelegationOperations"
        | "DelegationSessionReserved"
        | "SessionDelegated" => operations(store, op, given).await,
        "GetDelegationPreferences"
        | "SaveDelegationPreferences"
        | "RollbackDelegationPreferences"
        | "DelegationPreferencesHistory" => preferences(store, op, given).await,
        "SetGardenSeedWatch"
        | "GardenSeedWatching"
        | "GardenSeedWatches"
        | "GardenSeedsWatchedBy"
        | "HandleGardenSeedEvent"
        | "UnreadGardenSeedMailboxItems"
        | "PendingGardenSeedMailboxItems"
        | "UnreadAuthorizations"
        | "PendingGardenSeedBellNames" => garden(store, op, given).await,
        "SeedWait"
        | "SeedWaits"
        | "AnyOpenSeedWait"
        | "BlockSeedWaitResume"
        | "UnblockSeedWaitResume"
        | "DueSeedWaits"
        | "PostWaitWake"
        | "WaitsNaming"
        | "OpenWaitsTendedBy"
        | "InboxItemsByID" => waits(store, op, given).await,
        "CommitSeedChange" => commit_seed_change(store, given).await,
        "MigrateLegacyTasks" | "AddNoticeRun" | "NoticeRunCost" | "PruneNoticeRuns"
        | "NotebookFolderKeys" => others(store, op, given, heard).await,
        _ => return None,
    })
}

async fn operations(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    let changes = DelegationChanges::default();
    Ok(match op {
        "ClaimDelegationOperationWithHandoverSnapshot" => {
            let (request, operation_id) = (given.text(), given.text());
            let (session, chief, seed) = (given.text(), given.text(), given.text());
            let (request_json, preferences) = (given.text(), given.text());
            let (base_commit, parent_seed) = (given.text(), given.text());
            let handover: Value = given.take();
            let handover = DelegationHandoverSnapshot {
                seed_rev: handover["SeedRev"].as_i64().unwrap_or_default(),
                tender: party(&handover["Tender"]),
            };
            let now = given.moment();
            let (record, claimed) = store
                .claim_delegation_operation_with_handover_snapshot(
                    &request,
                    &operation_id,
                    &attn_protocol::SessionID::new(session),
                    &attn_protocol::SessionID::new(chief),
                    &seed,
                    &request_json,
                    &preferences,
                    &base_commit,
                    &parent_seed,
                    handover,
                    now,
                )
                .await?;
            json!([operation(record), claimed])
        }
        "GetDelegationOperation" => operation(
            store
                .across_profiles("play")
                .delegation_operation(&given.text())
                .await?,
        ),
        "SessionDelegationRoles" => told(store.session_delegation_roles().await?)?,
        "SessionDelegationRole" => told(
            store
                .session_delegation_role(&attn_protocol::SessionID::new(given.text()))
                .await?,
        )?,
        "RecordDelegationResolution" => {
            let (id, seed, directory) = (given.text(), given.text(), given.text());
            let (branch, base_commit, note) = (given.text(), given.text(), given.text());
            let now = given.moment();
            told(
                store
                    .record_delegation_resolution(
                        &id,
                        &seed,
                        &directory,
                        &branch,
                        &base_commit,
                        &note,
                        now,
                        &changes,
                    )
                    .await?,
            )?
        }
        "MarkDelegationWorktreeOwned" => {
            let (id, path, token) = (given.text(), given.text(), given.text());
            let now = given.moment();
            told(
                store
                    .mark_delegation_worktree_owned(&id, &path, &token, now, &changes)
                    .await?,
            )?
        }
        "UpdateDelegationOperation" => {
            let (id, state, progress) = (given.text(), given.text(), given.text());
            let (profile, seed, worktree) = (given.text(), given.text(), given.text());
            let result = given.take();
            let error: Option<String> = given.take();
            let now = given.moment();
            told(
                store
                    .update_delegation_operation(
                        &id,
                        &state,
                        &progress,
                        &profile,
                        &seed,
                        &worktree,
                        result,
                        error.as_deref(),
                        now,
                        &changes,
                    )
                    .await?,
            )?
        }
        "PendingDelegationOperations" => {
            let pending = store.pending_delegation_operations().await?;
            pending.into_iter().map(operation).collect()
        }
        "DelegationSessionReserved" => told(
            store
                .delegation_session_reserved(&attn_protocol::SessionID::new(given.text()))
                .await,
        )?,
        _ => told(
            store
                .session_delegated(&attn_protocol::SessionID::new(given.text()))
                .await,
        )?,
    })
}

async fn preferences(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    Ok(match op {
        "GetDelegationPreferences" => told(store.delegation_preferences().await?)?,
        "SaveDelegationPreferences" => {
            let config: DelegationPreferences = given.take();
            let note = note(&given.take());
            revision(
                store
                    .save_delegation_preferences(config, note, Vec::new())
                    .await?,
            )
        }
        "RollbackDelegationPreferences" => {
            let target = given.take();
            let note = note(&given.take());
            revision(
                store
                    .rollback_delegation_preferences(target, note, Vec::new())
                    .await?,
            )
        }
        _ => {
            let history = store.delegation_preferences_history(given.take()).await?;
            history.into_iter().map(revision).collect()
        }
    })
}

async fn garden(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    let watcher = |given: &mut Given<'_>| Party::parse(&given.text()).unwrap();
    Ok(match op {
        "SetGardenSeedWatch" => {
            let (watcher, seed) = (watcher(given), given.text());
            let (watching, now) = (given.take(), given.moment());
            told(
                store
                    .set_garden_seed_watch(&watcher, &seed, watching, now)
                    .await?,
            )?
        }
        "GardenSeedWatching" => {
            let watcher = watcher(given);
            told(store.garden_seed_watching(&watcher, &given.text()).await?)?
        }
        "GardenSeedWatches" => {
            let seeds = given.0.by_ref().map(|seed| seed.as_str().unwrap().into());
            let watches = store.garden_seed_watches(seeds.collect()).await?;
            watches
                .into_iter()
                .map(
                    |watch| json!({"watcher": watch.watcher.to_string(), "seed_id": watch.seed_id}),
                )
                .collect()
        }
        "GardenSeedsWatchedBy" => told(store.garden_seeds_watched_by(&watcher(given)).await?)?,
        "HandleGardenSeedEvent" => {
            let sequence = given.take();
            let (seed, event, body, bell) =
                (given.text(), given.text(), given.text(), given.text());
            let deliveries = given.take::<Option<Vec<Value>>>().unwrap_or_default();
            let deliveries = deliveries
                .iter()
                .map(|delivery| GardenSeedBellDelivery {
                    to: Address::parse(&text(delivery, "To")).unwrap(),
                    item_id: text(delivery, "ItemID"),
                })
                .collect();
            let now = given.moment();
            let (rung, handled) = store
                .handle_garden_seed_event(sequence, &seed, &event, &body, &bell, deliveries, now)
                .await?;
            json!([rung, handled])
        }
        "UnreadGardenSeedMailboxItems" => {
            let to = Address::parse(&given.text()).unwrap();
            mailbox(store.unread_garden_seed_mailbox_items(&to).await?)
        }
        "PendingGardenSeedMailboxItems" => {
            mailbox(store.pending_garden_seed_mailbox_items().await?)
        }
        "UnreadAuthorizations" => {
            let keys = store.unread_authorizations().await?.into_iter();
            keys.map(|key| json!({"to": key.to.to_string(), "kind": key.kind, "key": key.key}))
                .collect()
        }
        _ => told(store.pending_garden_seed_bell_names().await?)?,
    })
}

async fn waits(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    Ok(match op {
        "SeedWait" => {
            let found = store.seed_wait(&given.text()).await?;
            found.map_or(Value::Null, told_wait)
        }
        "SeedWaits" => {
            let waits = store.seed_waits(given.moment()).await?.into_iter();
            waits.map(|(seed, row)| (seed, told_wait(row))).collect()
        }
        "AnyOpenSeedWait" => told(store.any_open_seed_wait().await?)?,
        "BlockSeedWaitResume" => {
            let (seed, reason) = (given.text(), given.text());
            told(store.block_seed_wait_resume(&seed, &reason).await?)?
        }
        "UnblockSeedWaitResume" => told(store.unblock_seed_wait_resume(&given.text()).await?)?,
        "DueSeedWaits" => told(store.due_seed_waits(given.moment()).await?)?,
        "PostWaitWake" => {
            let item = item(&given.take());
            let seed = given.text();
            let (set_at, at) = (given.moment(), given.moment());
            let (replace, existing) = (given.take(), given.text());
            told(
                store
                    .post_wait_wake(item, &seed, set_at, at, replace, &existing)
                    .await?,
            )?
        }
        "WaitsNaming" => told(store.waits_naming(&given.text()).await?)?,
        "OpenWaitsTendedBy" => {
            let profile = given.text();
            let tender = Party::parse(&given.text()).unwrap();
            told(
                store
                    .across_profiles("play")
                    .open_waits_tended_by(&profile, &tender)
                    .await?,
            )?
        }
        _ => {
            let ids = given.take::<Option<Vec<String>>>().unwrap_or_default();
            let items = store.inbox_items_by_id(ids).await?.into_iter();
            items.map(told_item).collect()
        }
    })
}

fn legacy_task(record: &LegacyTaskRecord) -> Value {
    json!({
        "id": record.id, "kind": record.kind, "subject": record.subject, "state": record.state,
        "attempts": record.attempts, "next_attempt_at": time(record.next_attempt_at),
        "last_error": record.last_error, "meta_json": record.meta_json,
        "requeued": record.requeued, "created_at": time(record.created_at),
        "updated_at": time(record.updated_at),
    })
}

async fn others(store: &Store, op: &str, given: &mut Given<'_>, heard: &Heard) -> Result<Value> {
    let heard = heard.clone();
    Ok(match op {
        "MigrateLegacyTasks" => {
            given.hook();
            let moved = store.migrate_legacy_tasks(move |record| {
                heard.lock().push(legacy_task(&record));
                adopted()
            });
            told(moved.await?)?
        }
        "AddNoticeRun" => {
            let (profile, report) = (given.text(), given.text());
            told(
                store
                    .add_notice_run(&profile, &report, given.take())
                    .await?,
            )?
        }
        "NoticeRunCost" => {
            let (profile, since) = (given.text(), given.moment());
            told(
                store
                    .across_profiles("play")
                    .notice_run_cost(&profile, since)
                    .await?,
            )?
        }
        "PruneNoticeRuns" => told(store.prune_notice_runs(given.moment()).await?)?,
        _ => {
            let roots = given.take::<Option<Vec<String>>>().unwrap_or_default();
            let answer: Value = given.take();
            let keys = store.notebook_folder_keys(roots, move |root| {
                if answer.is_null() {
                    heard.lock().push(root.into());
                }
                NotebookFolderKey {
                    id: text(&answer, "ID"),
                    key: text(&answer, "Key"),
                    copy_name: text(&answer, "CopyName"),
                }
            });
            let told = keys.await?.into_iter().map(|(root, key)| {
                let key = json!({"id": key.id, "key": key.key, "copy_name": key.copy_name});
                (root, key)
            });
            told.collect()
        }
    })
}
