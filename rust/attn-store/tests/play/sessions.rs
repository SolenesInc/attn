use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::runtime::{
    ConversationObservation, RunRecordExtra, RuntimeCore, RuntimeRecord, decode_stored_json,
};
use attn_protocol::Session;
use attn_rt::golang;
use attn_store::{
    ActiveAgentDriverRun, AgentDriverReportCursor, ChatHarness, KeptConversation, LaunchIntent,
    Result, SessionActivity, SessionConversation, SessionCostWrite, SessionExitScreen,
    SessionExitWrite, SessionLaunch, SessionRuntimeBundle, Store, TurnStamps,
};
use serde_json::{Value, json};

use super::{Given, Heard, time, told};

/// A struct of Go without JSON names, given by the names of its fields.
struct Fields(Value);

impl Fields {
    fn text(&self, name: &str) -> String {
        self.0[name].as_str().unwrap_or_default().into()
    }

    fn flag(&self, name: &str) -> bool {
        self.0[name].as_bool().unwrap_or_default()
    }

    fn number(&self, name: &str) -> i64 {
        self.0[name].as_i64().unwrap_or_default()
    }

    fn at(&self, name: &str) -> Option<SystemTime> {
        golang::parse_rfc3339(&self.text(name)).filter(|at| *at != golang::zero_time())
    }

    fn inner(&self, name: &str) -> Fields {
        Fields(self.0[name].clone())
    }

    fn some(&self, name: &str) -> Option<Fields> {
        Some(self.inner(name)).filter(|inner| !inner.0.is_null())
    }
}

fn given_cursor(given: &Fields) -> AgentDriverReportCursor {
    AgentDriverReportCursor {
        route: given.text("Route"),
        terminal_id: attn_protocol::TerminalID::new(given.text("TerminalID")),
        plugin_name: given.text("PluginName"),
        run_id: given.text("RunID"),
        seq: given.0["Seq"].as_u64().unwrap_or_default(),
    }
}

fn given_runtime(given: &Fields) -> RuntimeRecord {
    let (turn, branch) = (given.inner("Turn"), given.inner("Branch"));
    let driver = given_cursor(&given.inner("Driver"));
    RuntimeRecord {
        core: RuntimeCore {
            live: given.flag("Live"),
            state: attn_protocol::SessionState::from_wire(given.text("State")),
            state_since: given.at("Since"),
            state_updated: given.at("Updated"),
            turn: TurnStamps {
                opened_at: turn.at("OpenedAt"),
                settled_at: turn.at("SettledAt"),
                snoozed_until: turn.at("SnoozedUntil"),
                agent_at: turn.at("AgentAt"),
                requested_at: turn.at("RequestedAt"),
                capture_at: turn.at("CaptureAt"),
                ..TurnStamps::default()
            },
            last_model_request_at: given.at("LastModelRequestAt"),
            driver_run_id: driver.run_id,
            driver_path: given.text("DriverTranscript"),
            branch: BranchInfo {
                branch: branch.text("Branch"),
                is_worktree: branch.flag("IsWorktree"),
                main_repo: branch.text("MainRepo"),
                repository: branch.text("Repository"),
                origin: branch.text("Origin"),
            },
            harness_title: given.text("HarnessTitle"),
            last_seen: given.at("LastSeen"),
            notification_stop: given.flag("NotificationStop"),
            failure: given.text("Failure"),
            pick_failure: given.text("PickFailure"),
            ..RuntimeCore::default()
        },
        judged_through: given.at("JudgedThrough"),
        conversation: ConversationObservation {
            native_id: given.text("ConversationNativeID"),
            transcript_path: given.text("ConversationTranscriptPath").into(),
            forked: false,
        },
        run_record_extra: RunRecordExtra {
            route: driver.route,
            owner: driver.plugin_name,
            sequence: driver.seq,
            note: given.text("DriverMetadata"),
        },
        pull_requests: std::sync::Arc::new(decode_stored_json(&given.text("PullRequests"))),
        background: decode_stored_json(&given.text("Background")),
        ..RuntimeRecord::default()
    }
}

fn given_exit(given: &Fields) -> SessionExitWrite {
    let screen = given.inner("Screen");
    SessionExitWrite {
        screen: SessionExitScreen {
            session_id: attn_protocol::SessionID::new(screen.text("SessionID")),
            text: screen.text("Text"),
            cols: screen.number("Cols"),
            rows: screen.number("Rows"),
            exit_code: screen.number("ExitCode"),
            exit_signal: screen.text("ExitSignal"),
            exited_at: String::new(),
        },
        at: given.at("At").expect("a time"),
    }
}

fn given_bundle(given: &Fields) -> SessionRuntimeBundle {
    let cost = |cost: Fields| SessionCostWrite {
        checkpoint: serde_json::from_value(cost.0["Checkpoint"].clone()).unwrap(),
        durable: cost.flag("Durable"),
    };
    SessionRuntimeBundle {
        runtime: given.some("Runtime").as_ref().map(given_runtime),
        cost: given.some("Cost").map(cost),
        exit_screen: given.some("ExitScreen").as_ref().map(given_exit),
        file_reports: given.0["FileReports"].as_str().map(String::from),
        pull_requests: Vec::new(),
        after_exit: None,
    }
}

fn given_kept(given: &Fields) -> KeptConversation {
    KeptConversation {
        resume_id: given.text("ResumeID"),
        agent: given.text("Agent"),
        source_path: given.text("SourcePath"),
        bytes: given.number("Bytes"),
        stored_bytes: given.number("StoredBytes"),
        copied_at: given.at("CopiedAt"),
        released_at: given.at("ReleasedAt"),
        deleted_at: given.at("DeletedAt"),
        deleted_by: given.text("DeletedBy"),
    }
}

/// JSON as Go's json.RawMessage gets it: in the words of json.Marshal.
fn raw(value: &Value) -> String {
    golang::json(value).unwrap()
}

fn given_launch(given: &Value) -> SessionLaunch {
    SessionLaunch {
        request: raw(&given["request"]),
        steps: serde_json::from_value(given["steps"].clone()).unwrap(),
    }
}

fn cursor(cursor: AgentDriverReportCursor) -> Value {
    json!({
        "route": cursor.route, "terminal_id": cursor.terminal_id, "plugin_name": cursor.plugin_name,
        "run_id": cursor.run_id, "seq": cursor.seq,
    })
}

fn runs(runs: Vec<ActiveAgentDriverRun>) -> Value {
    let run = |run: ActiveAgentDriverRun| {
        json!({
            "session_id": run.session_id, "run_id": run.run_id, "metadata": run.metadata,
            "seq": run.seq, "plugin_name": run.plugin_name,
        })
    };
    runs.into_iter().map(run).collect()
}

pub(super) fn exit_screen(screen: SessionExitScreen) -> Value {
    json!({
        "session_id": screen.session_id, "text": screen.text, "cols": screen.cols,
        "rows": screen.rows, "exit_code": screen.exit_code, "exit_signal": screen.exit_signal,
        "exited_at": screen.exited_at,
    })
}

pub(super) fn conversation(of: SessionConversation) -> Value {
    json!({"native_id": of.native_id, "transcript_path": of.transcript_path})
}

pub(super) fn activity(of: SessionActivity) -> Value {
    json!({"line": of.line, "at": time(of.at), "cursor": of.cursor})
}

fn launch(launch: SessionLaunch) -> Value {
    json!({"request": launch.request, "steps": launch.steps})
}

fn kept(kept: KeptConversation) -> Value {
    json!({
        "resume_id": kept.resume_id, "agent": kept.agent, "source_path": kept.source_path,
        "bytes": kept.bytes, "stored_bytes": kept.stored_bytes, "copied_at": time(kept.copied_at),
        "released_at": time(kept.released_at), "deleted_at": time(kept.deleted_at),
        "deleted_by": kept.deleted_by,
    })
}

/// Go's answer of a value and whether there is one.
fn found<T: Default>(value: Option<T>, tell: impl Fn(T) -> Value) -> Result<Value> {
    let known = value.is_some();
    Ok(json!([tell(value.unwrap_or_default()), known]))
}

fn now(given: &mut Given<'_>) -> SystemTime {
    given.time().expect("a time")
}

fn fields(given: &mut Given<'_>) -> Fields {
    Fields(given.take())
}

pub async fn answer(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    heard: &Heard,
) -> Option<Result<Value>> {
    if let Some(answer) = sessions(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = closing(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = conversations(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = kept_conversations(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = launches(store, op, given).await {
        return Some(answer);
    }
    runtime(store, op, given, heard).await
}

async fn sessions(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let added = |added: Result<Session>| added.map(|_| Value::Null);
    Some(match op {
        "AddChecked" => added(store.add_checked(given.take(), &given.text()).await),
        "AddCheckedUnlessTeardown" => {
            let (session, label) = (given.take(), given.text());
            added(store.add_checked_unless_teardown(session, &label).await)
        }
        "Get" => told(store.across_profiles("play").session(&given.text()).await),
        "List" => told(store.across_profiles("play").sessions(&given.text()).await),
        "ListForProfile" => {
            let (profile, state) = (given.text(), given.text());
            told(
                store
                    .across_profiles("play")
                    .sessions_of_profile(&profile, &state)
                    .await,
            )
        }
        "StartedConversationDirectories" => told(
            store
                .across_profiles("play")
                .started_conversation_directories(&given.text())
                .await,
        ),
        "StartedRepositoryOrigins" => told(
            store
                .across_profiles("play")
                .started_repository_origins(&given.text())
                .await,
        ),
        "HasSessionInDirectory" => told(store.has_session_in_directory(&given.text()).await),
        "SessionLabels" => {
            let labels = store.session_labels(&given.text()).await;
            Ok(json!({"user_label": labels.user_label, "harness_title": labels.harness_title}))
        }
        "UpdateSessionLabel" => {
            let (id, label) = (given.text(), given.text());
            let updated =
                store
                    .across_profiles("play")
                    .update_session_label(&id, &label, given.facts());
            updated.await.and_then(told)
        }
        "SetSessionAgent" => {
            let (id, to) = (given.text(), fields(given));
            let to = ChatHarness {
                agent: to.text("Agent"),
                model: to.text("Model").into(),
                effort: to.text("Effort"),
                agent_tools: to.flag("AgentTools"),
            };
            let set = store.set_session_agent(&id, to, given.facts());
            set.await.and_then(told)
        }
        "SetLaunchIntent" => {
            let (id, intent) = (given.text(), given.take());
            store.set_launch_intent(&id, intent).await.and_then(told)
        }
        "LaunchIntent" => {
            let intent = store.launch_intent(&given.text()).await;
            found(intent, |intent: LaunchIntent| json!(intent))
        }
        "SetSessionRouting" => {
            let (id, routing) = (given.text(), given.text());
            store
                .across_profiles("play")
                .set_session_routing(&id, &routing, Vec::new())
                .await
                .and_then(told)
        }
        "SessionRoutings" => store.session_routings().await.and_then(told),
        "SetSessionContextWindowCap" => {
            let (id, cap) = (given.text(), given.take());
            told(
                store
                    .across_profiles("play")
                    .set_session_context_window_cap(&id, cap, Vec::new())
                    .await,
            )
        }
        "RecordSessionFocus" => {
            let (id, at) = (given.text(), now(given));
            store
                .across_profiles("play")
                .record_session_focus(&id, at)
                .await
                .and_then(told)
        }
        "SessionFocusTimes" => store
            .across_profiles("play")
            .session_focus_times()
            .await
            .and_then(told),
        "GetAgentMetadata" => told(store.agent_metadata(&given.text()).await),
        "GetAgentDriverTranscriptPath" => {
            told(store.agent_driver_transcript_path(&given.text()).await)
        }
        "GetAgentDriverRun" => Ok(cursor(store.agent_driver_run(&given.text()).await)),
        "ListAgentDriverRuns" => Ok(runs(store.agent_driver_runs(&given.text()).await)),
        "ListPluginDriverRuns" => Ok(runs(store.plugin_driver_runs().await)),
        _ => return None,
    })
}

async fn closing(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "MarkSessionIntentionalClose" => {
            let (id, at) = (given.text(), now(given));
            let marked = store.mark_session_intentional_close(&id, at);
            marked.await.and_then(told)
        }
        "SessionCloseIntentional" => told(store.session_close_intentional(&given.text()).await),
        "SessionCloseIntentionalChecked" => {
            let id = given.text();
            let checked = store.session_close_intentional_checked(&id);
            checked.await.and_then(told)
        }
        "PrepareSessionTeardown" => {
            let (id, terminal) = (given.text(), given.text());
            let current = given_cursor(&fields(given));
            let prepared = store.prepare_session_teardown(&id, &terminal, current, now(given));
            prepared.await.map(cursor)
        }
        "PrepareExistingSessionTeardown" => {
            let (id, at) = (given.text(), now(given));
            let prepared = store.prepare_existing_session_teardown(&id, at);
            prepared.await.and_then(|run| found(run, cursor))
        }
        "SessionTeardownIntentIDs" => told(store.session_teardown_intent_ids().await),
        "ClaimSessionTeardownDriverRun" => {
            let (id, run) = (given.text(), given.text());
            let claimed = store.claim_session_teardown_driver_run(&id, &run);
            claimed.await.and_then(told)
        }
        "CancelSessionTeardown" => {
            let id = given.text();
            store.cancel_session_teardown(&id).await.and_then(told)
        }
        "ClearSessionIntentionalClose" => {
            store.clear_session_intentional_close(&given.text()).await;
            Ok(Value::Null)
        }
        "GetSessionExitScreen" => {
            let screen = store
                .across_profiles("play")
                .session_exit_screen(&given.text())
                .await;
            told(screen.map(exit_screen))
        }
        "GetSessionExit" => told(
            store
                .across_profiles("play")
                .session_exit(&given.text())
                .await,
        ),
        "DeleteSessionExitScreenBefore" => {
            let (id, before) = (given.text(), now(given));
            let deleted = store.delete_session_exit_screen_before(&id, before);
            deleted.await.and_then(told)
        }
        _ => return None,
    })
}

async fn conversations(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "SetResumeSessionID" => {
            let (id, resume) = (given.text(), given.text());
            store.set_resume_session_id(&id, &resume).await;
            Ok(Value::Null)
        }
        "GetResumeSessionID" => told(store.resume_session_id(&given.text()).await),
        "GetSessionTranscriptPath" => told(store.session_transcript_path(&given.text()).await),
        "TransitionSessionConversation" => {
            let (id, native, path) = (given.text(), given.text(), given.text());
            let moved = store.transition_session_conversation(&id, &native, &path, Vec::new());
            moved.await.and_then(told)
        }
        "ClaimSessionConversation" => {
            let (id, native, path) = (given.text(), given.text(), given.text());
            let claimed = store.claim_session_conversation(&id, &native, &path, Vec::new());
            claimed.await.and_then(told)
        }
        "TransitionSessionResumeID" => {
            let (id, native) = (given.text(), given.text());
            let moved = store.transition_session_resume_id(&id, &native, Vec::new());
            moved.await.and_then(told)
        }
        "GetSessionConversation" => Ok(conversation(
            store
                .across_profiles("play")
                .session_conversation(&given.text())
                .await,
        )),
        "ConversationOwner" => {
            let (id, native) = (given.text(), given.text());
            told(store.conversation_owner(&id, &native).await)
        }
        "SetSessionLaunchedAt" => {
            let (id, at) = (given.text(), now(given));
            store.set_session_launched_at(&id, at).await;
            Ok(Value::Null)
        }
        "SessionLaunchedAt" => Ok(time(store.session_launched_at(&given.text()).await)),
        "ConversationsOpenInManySessions" => {
            told(store.conversations_open_in_many_sessions().await)
        }
        "GetSessionActivity" => Ok(activity(
            store
                .across_profiles("play")
                .session_activity(&given.text())
                .await,
        )),
        "UpdateSessionActivity" => {
            let (id, line) = (given.text(), given.text());
            let (at, cursor) = (given.time(), given.text());
            let updated = store.update_session_activity(&id, &line, at, &cursor, Vec::new());
            told(updated.await)
        }
        "UpdateSessionActivityForConversation" => {
            let (id, resume, line) = (given.text(), given.text(), given.text());
            let (at, cursor) = (given.time(), given.text());
            let updated = store.update_session_activity_for_conversation(
                &id,
                &resume,
                &line,
                at,
                &cursor,
                Vec::new(),
            );
            told(updated.await)
        }
        "SetSessionActivityCursor" => {
            let (id, cursor) = (given.text(), given.text());
            told(store.set_session_activity_cursor(&id, &cursor).await)
        }
        "SetSessionActivityCursorForConversation" => {
            let (id, resume, cursor) = (given.text(), given.text(), given.text());
            let set = store.set_session_activity_cursor_for_conversation(&id, &resume, &cursor);
            told(set.await)
        }
        _ => return None,
    })
}

async fn kept_conversations(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    let key = |given: &mut Given<'_>| (given.text(), given.text());
    Some(match op {
        "KeptConversation" => {
            let (agent, id) = key(given);
            found(store.kept_conversation(&agent, &id).await, kept)
        }
        "KeptConversations" => {
            let all = store.kept_conversations().await;
            all.map(|all| all.into_iter().map(kept).collect())
        }
        "PutKeptConversation" => {
            let put = store.put_kept_conversation(given_kept(&fields(given)));
            put.await.and_then(told)
        }
        "ReleaseKeptConversation" => {
            let (agent, id) = key(given);
            told(
                store
                    .release_kept_conversation(&agent, &id, now(given))
                    .await,
            )
        }
        "RetainKeptConversation" => {
            let (agent, id) = key(given);
            told(store.retain_kept_conversation(&agent, &id).await)
        }
        "TombstoneKeptConversation" => {
            let ((agent, id), at, by) = (key(given), now(given), given.text());
            let marked = store.tombstone_kept_conversation(&agent, &id, at, &by);
            marked.await.and_then(told)
        }
        "PinConversation" => {
            let ((agent, id), session) = (key(given), given.text());
            let pinned = store.pin_conversation(&agent, &id, &session, now(given), Vec::new());
            pinned.await.and_then(told)
        }
        "UnpinConversation" => {
            let (agent, id) = key(given);
            store
                .unpin_conversation(&agent, &id, Vec::new())
                .await
                .and_then(told)
        }
        "ForgetKeptConversation" => {
            let (agent, id) = key(given);
            let forgotten = store.forget_kept_conversation(&agent, &id, now(given), Vec::new());
            forgotten.await.and_then(told)
        }
        "ConversationPins" => store.conversation_pins().await.map(|pins| {
            let pin = |pin: attn_store::ConversationPin| {
                json!({
                    "agent": pin.agent, "resume_id": pin.resume_id, "session_id": pin.session_id,
                    "pinned_at": time(pin.pinned_at),
                })
            };
            pins.into_iter().map(pin).collect()
        }),
        "ConversationSessions" => {
            let session = |of: attn_store::ConversationSession| {
                json!({
                    "id": of.id, "label": of.label, "agent": of.agent, "resume_id": of.resume_id,
                    "profile_id": of.profile_id,
                })
            };
            let sessions = store.conversation_sessions(&given.text()).await;
            sessions.map(|sessions| sessions.into_iter().map(session).collect())
        }
        _ => return None,
    })
}

async fn launches(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AddWithLaunchUnlessTeardown" => {
            let (session, label) = (given.take(), given.text());
            let (launch, facts) = (given_launch(&given.take()), given.facts());
            let added = store.add_with_launch_unless_teardown(session, &label, launch, facts);
            added.await.map(|_| Value::Null)
        }
        "SessionLaunch" => found(store.session_launch(&given.text()).await, launch),
        "SessionLaunches" => {
            let launches = store.session_launches().await.into_iter();
            Ok(launches
                .map(|(id, of)| (id.into_inner(), launch(of)))
                .collect())
        }
        "SetLaunchStep" => {
            let (id, index, step) = (given.text(), given.take(), given.take());
            let set = store.set_launch_step(&id, index, step, given.facts());
            set.await.and_then(told)
        }
        "SetLaunchRequest" => {
            let (id, request) = (given.text(), raw(&given.take()));
            store.set_launch_request(&id, &request).await.and_then(told)
        }
        "RemoveSessionLaunch" => {
            let (id, facts) = (given.text(), given.facts());
            store.remove_session_launch(&id, facts).await.and_then(told)
        }
        "UnfinishedLaunches" => told(store.unfinished_launches().await),
        _ => return None,
    })
}

async fn runtime(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    heard: &Heard,
) -> Option<Result<Value>> {
    Some(match op {
        "SaveSessionRuntimeBundle" => {
            let (id, bundle) = (given.text(), given_bundle(&fields(given)));
            let (facts, now) = (given.events(), now(given));
            given.hook();
            let heard = heard.clone();
            let hear = move |seqs: &[i64]| heard.lock().push(json!(seqs));
            let saved = store.save_session_runtime_bundle(&id, bundle, facts, now, hear);
            saved
                .await
                .and_then(|outcome| told((outcome.saved, outcome.seqs)))
        }
        "MarkSessionRecoverable" => {
            let (id, at) = (given.text(), now(given));
            store.mark_session_recoverable(&id, at).await.and_then(told)
        }
        "SessionRuntimeRecords" => {
            let of = store
                .load_runtime_record(&given.text())
                .await
                .unwrap_or_default();
            Ok(json!({
                "live": of.record.core.live, "agent": of.agent, "pending_conversations": of.pending_conversations,
                "pull_requests": of.record.encode_pull_requests(), "file_reports": of.record.encode_file_reports(),
                "home_id": of.home_id, "conversation_native_id": of.record.conversation.native_id,
                "conversation_transcript_path": of.record.conversation.transcript_path,
                "server_completion": 0, "background": of.record.encode_background(),
                "notification_stop": of.record.core.notification_stop, "judged_through": time(of.record.judged_through),
                "failure": of.record.core.failure, "pick_failure": of.record.core.pick_failure,
            }))
        }
        "HasSessionRuntime" => told(store.has_session_runtime(&given.text()).await),
        "SaveSessionPendingConversations" => {
            let saved = store.save_session_pending_conversations(given.take());
            saved.await.and_then(told)
        }
        "PendingSessionConversations" => told(store.pending_session_conversations().await),
        _ => return None,
    })
}
