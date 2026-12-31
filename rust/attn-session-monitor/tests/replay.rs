//! Replays what the monitors of the Go daemon were told in its wire tests (testdata/recorded.json), against the answers
//! that daemon gave (testdata/replayed.json).
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use attn_git::git::BranchInfo;
use attn_harness::harness::*;
use attn_harness::harness::{Command, Conversation};
use attn_harness::sessionstate::{self, Claim, ConversationEvidence, TerminalEvidence};
use attn_harness::{Error, Named};
use attn_rt::{CancelCtx, Clock, Lifetime as Life, clock, golang};
use attn_session_monitor as monitor;
use attn_session_monitor::Host;
use attn_session_monitor::*;
use attn_terminals::{pty, ptybackend::ExitInfo};
use attn_transcript::sessioncost;
use attn_transcript::transcript::{
    self, ClaudeUsageSourceResolver, CodexUsageSourceResolver, Format, UsageSourceResolver,
};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use support::Hub;

mod support;

fn data_dir() -> PathBuf {
    PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("testdata")
}

#[derive(Deserialize)]
struct Script {
    name: String,
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Line {
    op: String,
    #[serde(default)]
    m: usize,
    #[serde(default)]
    a: Vec<Value>,
}

fn read<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_slice(&std::fs::read(data_dir().join(name)).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_monitor_answers_its_recorded_evidence_as_gos() {
    let hub = Hub::start();
    let scripts: Vec<Script> = read("recorded.json");
    let mut printed: BTreeMap<String, BTreeMap<String, Vec<Value>>> = read("replayed.json");
    let mut wrong = Vec::new();
    for script in &scripts {
        let mut printed = printed.remove(&script.name).unwrap();
        let watchers = printed.remove("watchers").unwrap();
        let watchers = watchers[0].as_str().unwrap().split_whitespace();
        let watchers = watchers.map(|count| count.parse().unwrap());
        let answers = replay(&hub, script, &watchers.collect::<Vec<_>>()).await;
        for (monitor, answers) in answers {
            let printed = printed.remove(&monitor).unwrap_or_default();
            let same = answers
                .iter()
                .zip(&printed)
                .take_while(|(is, was)| is == was);
            let same = same.count();
            if same < answers.len().max(printed.len()) {
                let show = |of: &[Value]| of.get(same).map_or("nothing".into(), Value::to_string);
                wrong.push(format!(
                    "{} monitor {monitor} answer {same}\n  go   {}\n  rust {}",
                    script.name,
                    show(&printed),
                    show(&answers)
                ));
            }
        }
        wrong.extend(
            printed
                .keys()
                .map(|id| format!("{} lacks monitor {id}", script.name)),
        );
    }
    assert!(
        wrong.is_empty(),
        "{} differ\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

struct Replayer {
    life: Life,
    clock: Clock,
    root: PathBuf,
    told: Mutex<Told>,
}

#[derive(Default)]
struct Told {
    monitors: HashMap<u64, Weak<Monitor>>,
    signals: HashMap<String, Signals>,
    owners: HashMap<String, String>,
    keys: HashMap<String, Duration>,
    queued: HashMap<(String, String), VecDeque<Vec<Value>>>,
    starts: Vec<SystemTime>,
    labels: HashMap<SystemTime, String>,
    answers: BTreeMap<String, Vec<Value>>,
    views: HashMap<usize, serde_json::Map<String, Value>>,
    saved: HashMap<String, View>,
}

/// Go says how many transcript watchers go on after each line, so that the last read of a stopped one ends before the next.
async fn replay(hub: &Hub, script: &Script, watchers: &[usize]) -> BTreeMap<String, Vec<Value>> {
    let dir = tempfile::tempdir().unwrap();
    let r = Arc::new(Replayer {
        life: Life::new(),
        clock: clock::process(),
        root: dir.path().to_path_buf(),
        told: Mutex::default(),
    });
    r.told.lock().starts.push(r.clock.wall());
    for line in &script.lines {
        if let Some(kind) = line.op.strip_prefix("host.") {
            let (key, answer) = match kind {
                "Custody" => (
                    format!("{} {}", text(&line.a[0]), text(&line.a[1])),
                    &line.a[2..],
                ),
                _ => (text(&line.a[0]), &line.a[1..]),
            };
            let mut told = r.told.lock();
            let queue = told.queued.entry((kind.to_string(), key)).or_default();
            queue.push_back(answer.to_vec());
        }
    }
    let registry = Registry::new(Arc::new(ReplayedHost(r.clone())));
    for (line, watchers) in script.lines.iter().zip(watchers) {
        r.play(hub, &registry, line).await;
        r.sync_monitors(&registry);
        r.settled(hub, *watchers).await;
    }
    for monitor in registry.monitors() {
        monitor.stop_transcript_watchers();
    }
    r.settled(hub, 0).await;
    r.life.end();
    r.life.wait(|_| {}).await;
    let mut told = r.told.lock();
    let queued = std::mem::take(&mut told.queued);
    let left = queued.iter().filter(|(_, queue)| !queue.is_empty());
    let left = left.map(|((kind, key), queue)| format!("{kind} {key} x{}", queue.len()));
    let mut left: Vec<_> = left.collect();
    left.sort();
    if !left.is_empty() {
        let left = left.into_iter().map(Value::from).collect();
        told.answers.insert("never asked".into(), left);
    }
    std::mem::take(&mut told.answers)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().into()
}

fn yes(value: &Value) -> bool {
    value.as_bool().unwrap_or_default()
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn millis(value: &Value) -> Duration {
    Duration::from_millis(value.as_u64().unwrap_or_default())
}

fn list<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value.as_array().into_iter().flatten().map(read).collect()
}

fn stated<T>(value: &Value, read: impl Fn(&Value) -> T) -> Option<T> {
    (!value.is_null()).then(|| read(value))
}

fn failure(value: &Value) -> Result<(), Error> {
    value.as_str().map_or(Ok(()), |error| Err(error.into()))
}

impl Replayer {
    async fn settled(&self, hub: &Hub, watchers: usize) {
        let working = || {
            let running = self.life.stragglers();
            let mut running = running.split(", ").filter(|name| !name.is_empty());
            running.any(|name| {
                let watching = name.strip_prefix("runTranscriptWatcher x");
                watching.is_none_or(|count| count.parse::<usize>().unwrap() > watchers)
            })
        };
        loop {
            while working() {
                tokio::task::yield_now().await;
            }
            if hub.idle() && !working() {
                return;
            }
            tokio::task::yield_now().await;
        }
    }

    async fn play(self: &Arc<Self>, hub: &Hub, registry: &Arc<Registry>, line: &Line) {
        let a = |at: usize| line.a.get(at).unwrap_or(&Value::Null);
        match line.op.as_str() {
            op if op.starts_with("host.") => return,
            "advance" => {
                let step = text(a(0));
                let by = golang::parse_duration(&step).unwrap();
                if !by.is_zero() {
                    let start = self.clock.wall() + by;
                    self.told.lock().starts.push(start);
                }
                hub.command(&format!("advance {step}"), "advanced ");
                return;
            }
            "fire" => {
                let name = text(a(0));
                hub.command(&format!("fire {name}"), &format!("fired {name}"));
                return;
            }
            "transcript" => {
                self.write(&text(a(0)), a(1));
                hub.command("fire transcript-poll", "fired transcript-poll");
                return;
            }
            "Registry.Reuse" => {
                let previous = self.named(a(0));
                registry.reuse(previous.as_ref(), self.start(a(1))).await;
                return;
            }
            "Registry.Start" => {
                let previous = self.named(a(0));
                registry.start(previous.as_ref(), self.start(a(1))).await;
                return;
            }
            "Registry.DropPendingConversations" => {
                return registry.drop_pending_conversations(&text(a(0))).await;
            }
            _ => {}
        }
        if let Some(monitor) = self.monitor(line.m) {
            self.tell(&monitor, &line.op, &a).await;
        }
    }

    async fn tell<'a>(
        &self,
        m: &Arc<Monitor>,
        op: &str,
        a: &(dyn Fn(usize) -> &'a Value + Send + Sync),
    ) {
        let ctx = CancelCtx::background();
        let at = |i: usize| self.at(a(i));
        let now = |i: usize| self.at(a(i)).unwrap_or_else(golang::zero_time);
        let words = |i: usize| self.text(a(i));
        match op {
            "Reported" => m.reported().await,
            "SetTerminals" => {
                let terminals: Vec<TerminalID> =
                    list(a(1), text).into_iter().map(TerminalID::new).collect();
                let mut told = self.told.lock();
                for terminal in &terminals {
                    told.owners.insert(terminal.as_str().to_owned(), text(a(0)));
                }
                m.set_terminals(text(a(0)), terminals);
            }
            "Place" => {
                let placed = m.place(&ctx, self.delivery(a(0))).await;
                let error = placed.err.map(|err| self.unrooted(&err.to_string()));
                self.typed(json!({
                    "stage": placed.stage as u8, "error": error.unwrap_or_default(),
                    "held": placed.held, "taken as": placed.taken_as, "uncertain": placed.uncertain,
                }));
            }
            "RecordPTY" => {
                let seen = pty::Observation {
                    source: text(&a(0)["Source"]),
                    claim: text(&a(0)["Claim"]),
                    detail: text(&a(0)["Detail"]),
                    at: self.at(&a(0)["At"]).unwrap_or_else(golang::zero_time),
                };
                m.record_pty(&seen).await;
            }
            "ReportTerminalTitle" => drop(m.report_terminal_title(&words(0)).await),
            "ReportHarnessTitle" => drop(m.report_harness_title(&words(0)).await),
            "Arm" => m.arm().await,
            "SetConversation" => m.set_conversation(self.observation(a(0))),
            "Touch" => drop(m.touch(now(0)).await),
            "QueueDuringLaunch" => {
                m.queue_during_launch(&text(a(0)), &text(a(1)), Box::pin(async {}), || {});
            }
            "ProposeConversation" => {
                let observation = self.observation(a(0));
                let proposal = proposal(a(1));
                let (terminal, run) = (text(a(2)), text(a(3)));
                m.propose_conversation(observation, proposal, &terminal, &run)
                    .await;
            }
            "TitleFromPrompt" => m.title_from_prompt(&words(0), yes(a(1))).await,
            "TitleFromTranscript" => m.title_from_transcript(&words(0)).await,
            "ApplyState" => drop(m.apply_state(self.change(a(0))).await),
            "Restart" => {
                let launch = self.launch(a(0));
                m.restart(launch, self.evidence(a(1))).await;
            }
            "ObservePromptSubmitted" => drop(m.observe_prompt_submitted(at(0)).await),
            "EnsureTranscriptWatcher" => m.ensure_transcript_watcher(&words(0)),
            "StartTranscriptWatcher" => m.start_transcript_watcher(&words(0)),
            "StopTranscriptWatchers" => m.stop_transcript_watchers(),
            "ActivateLaunch" => drop(m.activate_launch().await),
            "HarnessStarting" => m.harness_starting(&text(a(0))).await,
            "RememberInitialPrompt" => m.remember_initial_prompt(&words(0)),
            "ForgetInitialPrompt" => m.forget_initial_prompt(),
            "Launched" => m.launched(now(0)),
            "FinishLaunch" => drop(m.finish_launch(&text(a(0))).await),
            "AbortLaunch" => drop(m.abort_launch()),
            "BeginLaunch" => m.begin_launch(&text(a(0)), &text(a(1)), &text(a(2))),
            "ClearExitBefore" => drop(m.clear_exit_before(now(0)).await),
            "TakeQueuedConversation" => drop(m.take_queued_conversation()),
            "StartCost" => m.start_cost().await,
            "ResetInput" => m.reset_input().await,
            "FenceInput" => m.fence_input().await,
            "ReopenInput" => m.reopen_input(),
            "RecordBracket" => {
                m.record_bracket(&attn_protocol::SessionState::from_wire(text(a(0))))
                    .await
            }
            "ReportStep" => drop(m.report_step(now(0)).await),
            "SettleConversation" => {
                let bound = self.named(a(1)).unwrap();
                m.settle_conversation(&text(a(0)), &bound, &text(a(2)))
                    .await;
            }
            "ReportServerUsage" => {
                let observations = list(a(2), |seen| sessioncost::Observation {
                    observation_id: text(&seen["ObservationID"]),
                    model: text(&seen["Model"]),
                    purpose: text(&seen["Purpose"]),
                    fast_mode: yes(&seen["FastMode"]),
                    usage: usage(&seen["Usage"]),
                    is_final: yes(&seen["Final"]),
                });
                m.report_server_usage(&words(0), yes(a(1)), observations)
                    .await;
            }
            "CheckBranch" => m.check_branch().await,
            "SetPolicy" => m.set_policy(policy(a(0))),
            "ConsumeForcedStop" => drop(m.consume_forced_stop()),
            "MarkForcedStop" => m.mark_forced_stop(),
            "CancelAutoSettle" => m.cancel_auto_settle(&text(a(0))).await,
            "HoldAutoSettle" => m.hold_auto_settle().await,
            "ClearAutoSettle" => m.clear_auto_settle().await,
            "AnswerCountdown" => drop(m.answer_countdown().await),
            "RecordBackgroundTasks" => {
                let tasks = list(a(0), |task| serde_json::from_value(task.clone()).unwrap());
                m.record_background_tasks(tasks, now(1)).await;
            }
            "RecordBackgroundReported" => m.record_background_reported().await,
            "RecordStopFacts" => {
                m.record_stop(
                    Some(StopBackground {
                        running: yes(a(0)),
                        pending_cron: yes(a(1)),
                    }),
                    false,
                    false,
                )
                .await
            }
            "ClassifyStop" => {
                m.classify_stop(&ctx, &words(0), stop(a(1)), self.clock.wall())
                    .await
            }
            "ClassifyMessage" => {
                m.classify_message(&words(0), stop(a(1)), self.clock.wall())
                    .await
            }
            "RecordTurnEnded" => m.record_stop(None, true, yes(a(0))).await,
            "EndRun" => drop(m.end_run().await),
            "WriteInput" => {
                let typed = text(a(1));
                let (terminal, source) = (text(a(0)), text(a(2)));
                drop(
                    m.write_input(&ctx, &terminal, typed.as_bytes(), &source)
                        .await,
                );
            }
            "Forget" => m.forget().await,
            "Stop" => m.stop().await,
            "StopWake" => m.stop_wake(),
            "CloseUsage" => m.close_usage().await,
            "FinishUsage" => m.finish_usage().await,
            "EndRunsAtClose" => m.end_runs_at_close().await,
            "Refresh" => drop(m.refresh().await),
            "NoteDriverReport" => drop(m.note_driver_report()),
            "ArmDriverSilence" => m.arm_driver_silence(&text(a(0)), &text(a(1))),
            "RecordCompaction" => m.record_compaction(yes(a(0)), &text(a(1))).await,
            "ReportExit" => drop(m.report_exit(self.exit(a(0))).await),
            "RecordExitPublished" => m.record_exit_published(&self.exit(a(0))).await,
            "RecordProcessExit" => m.record_process_exit().await,
            "Execute" => {
                let kinds = [
                    CommandKind::Settle,
                    CommandKind::HandBack,
                    CommandKind::Snooze,
                    CommandKind::Wake,
                    CommandKind::CancelCountdown,
                ];
                let kind = kinds[number(a(0)) as usize];
                drop(m.execute(kind, at(1), at(2), now(3)).await);
            }
            "RecordServerStatus" => drop(m.record_server_status(&text(a(0)), now(1), false).await),
            "RebuildCandidates" => {
                for (candidate, _, recomputes) in m.rebuild_candidates().await {
                    if recomputes {
                        candidate.recompute().await;
                    }
                }
            }
            "ResolveSoon" => m.recompute().await,
            "QueueExitDuringLaunch" => drop(m.queue_exit_during_launch(exited(a(0)), || {})),
            "SupersededExitDuringLaunch" => drop(m.superseded_exit_during_launch(&exited(a(0)))),
            "ReportRunNote" => {
                let sequence = number(a(1)) as u64;
                m.report_run_note(&text(a(0)), sequence, &text(a(2))).await;
            }
            "ReportRunPath" => drop(m.report_run_path(&text(a(0)), &words(1)).await),
            "ObserveResumeID" => drop(m.observe_resume_id(&text(a(0))).await),
            "SetEvidence" => {
                let evidence = self.evidence(a(0));
                m.update_evidence(|_| false, |kept| *kept = evidence).await;
            }
            "RecordApproval" => m.record_approval(&words(0)).await,
            "RestoreRun" => m.restore_run(self.run_record(a(0))).await,
            "ResolveRoute" => {
                m.resolve_route(&text(a(0)), &text(a(1)), &text(a(2))).await;
            }
            "RestLink" => drop(m.rest_link(&link_turn(a(0)), yes(a(1)), yes(a(2))).await),
            "RecordReviewer" => m.record_reviewer(yes(a(0))).await,
            "Switched" => m.switched(&text(a(0))).await,
            "RecordPromptIdle" => m.record_prompt_idle().await,
            "NoteActivity" => m.note_activity(),
            "RecordRunAnswer" => m.record_run_answer(&words(0)),
            "RecordTurnAborted" => m.record_turn_aborted(&words(0), at(1), at(2)).await,
            "RecordStopFailure" => m.record_stop_failure(&words(0), &words(1)).await,
            "ReportPullRequest" => {
                let link = PullRequest {
                    repository: text(&a(1)["Repository"]),
                    number: number(&a(1)["Number"]),
                    url: text(&a(1)["URL"]),
                    sequence: 0,
                };
                m.report_pull_request(&text(a(0)), link).await;
            }
            "ResumeAtFolderTrustQuestion" => {
                m.resume_at_folder_trust_question(&text(a(0)), &text(a(1)))
                    .await;
            }
            "OpenFailedLaunchTurn" => m.open_failed_launch_turn(now(0)).await,
            other => panic!("the replay knows no {other}"),
        }
    }

    fn monitor(&self, id: usize) -> Option<Arc<Monitor>> {
        self.told.lock().monitors.get(&(id as u64))?.upgrade()
    }

    fn named(&self, value: &Value) -> Option<Arc<Monitor>> {
        self.monitor(value["monitor"].as_u64()? as usize)
    }

    fn text(&self, value: &Value) -> String {
        text(value).replace("$W", self.root.to_str().unwrap())
    }

    /// Reads a time that was recorded as the start of a step of the clock, or by its distance from the call. The
    /// distance counts from the start of the step here, so that how fast the replay runs reorders no times.
    fn at(&self, value: &Value) -> Option<SystemTime> {
        let recorded = value.as_str().filter(|text| !text.is_empty())?;
        let now = self.clock.wall();
        let mut told = self.told.lock();
        let last = told.starts.len() - 1;
        if let Some(step) = recorded.strip_prefix('@') {
            return Some(told.starts[last.min(step.parse().unwrap())]);
        }
        let away = recorded.strip_prefix("now").unwrap();
        if away.is_empty() {
            return Some(now);
        }
        let by = Duration::from_millis(away[1..].parse().unwrap());
        let at = match away.starts_with('-') {
            true => told.starts[last] - by,
            false => told.starts[last] + by,
        };
        told.labels.insert(at, format!("@{last}{away}"));
        Some(at)
    }

    /// Names the step of the clock in which a time was taken, so that the answers hold no time of the run itself.
    fn step(&self, at: Option<SystemTime>) -> String {
        let Some(at) = at else {
            return String::new();
        };
        let now = self.clock.wall();
        let told = self.told.lock();
        if let Some(label) = told.labels.get(&at) {
            return label.clone();
        }
        if at > now {
            let away = at.duration_since(*told.starts.last().unwrap()).unwrap();
            return format!("later+{}s", away.as_secs() / 5 * 5);
        }
        let step = told.starts.iter().rposition(|start| at >= *start);
        step.map_or("before".into(), |step| format!("@{step}"))
    }

    fn write(&self, path: &str, lines: &Value) {
        let path = path.replace("$W", self.root.to_str().unwrap());
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        let mut written = String::new();
        for line in list(lines, |line| self.text(line)) {
            let mut parts = line.split('<');
            written += parts.next().unwrap();
            for part in parts {
                let stamp = part.split_once('>').filter(|(stamp, _)| {
                    let away = stamp.strip_prefix("now").or(stamp.strip_prefix('@'));
                    away.is_some_and(|away| {
                        away.trim_start_matches(['-', '+'])
                            .bytes()
                            .all(|b| b.is_ascii_digit())
                    })
                });
                match stamp {
                    Some((stamp, rest)) => {
                        let at = self.at(&json!(stamp)).unwrap();
                        written += &golang::rfc3339_nano(at);
                        written += rest;
                    }
                    None => {
                        written.push('<');
                        written += part;
                    }
                }
            }
            written.push('\n');
        }
        let mut file = std::fs::OpenOptions::new();
        let mut file = file.create(true).append(true).open(path).unwrap();
        file.write_all(written.as_bytes()).unwrap();
    }

    fn start(self: &Arc<Self>, value: &Value) -> Start {
        let policy = policy(&value["Policy"]);
        let session = text(&value["Session"]);
        let signals = policy.signals.clone();
        self.told.lock().signals.insert(session.clone(), signals);
        let launch = self.launch(&value["Launch"]);
        let candidate = self.named(&value["Candidate"]);
        let saved = candidate.is_some().then(|| self.view(&value["Saved"]));
        let replayer = self.clone();
        let initial_saved = saved.clone();
        let session_for_start = session.clone();
        Start {
            session: SessionID::new(session),
            terminal: TerminalID::new(text(&value["Terminal"])),
            conversation: text(&value["Conversation"]),
            linked: yes(&value["Linked"]),
            candidate,
            saved,
            fresh_cost: yes(&value["FreshCost"]),
            launch: Box::pin(async move { launch }),
            policy,
            on_start: Some(Box::new(move |monitor: &Arc<Monitor>, initial: View| {
                let mut told = replayer.told.lock();
                told.monitors.insert(monitor.id(), Arc::downgrade(monitor));
                told.saved
                    .insert(session_for_start, initial_saved.unwrap_or(initial));
            })),
        }
    }

    fn launch(&self, value: &Value) -> Launch {
        let mut record = attn_session_monitor::RuntimeRecord {
            core: attn_session_monitor::RuntimeCore {
                branch: self.branch(&value["Branch"]),
                harness_title: self.text(&value["HarnessTitle"]),
                state: attn_protocol::SessionState::from_wire(text(&value["State"])),
                state_since: self.at(&value["StateSince"]),
                state_updated: self.at(&value["StateUpdated"]),
                last_model_request_at: self.at(&value["LastModelRequestAt"]),
                turn: self.turn(&value["Turn"]),
                last_seen: self.at(&value["LastSeen"]),
                notification_stop: yes(&value["NotificationStop"]),
                ..attn_session_monitor::RuntimeCore::default()
            },
            exit: stated(&value["Exit"], |exit| self.exit(exit)).map(Arc::new),
            conversation: self.observation(&value["Conversation"]),
            judged_through: self.at(&value["JudgedThrough"]),
            background: Background {
                reported: yes(&value["Background"]["Reported"]),
                tasks: Arc::default(),
            },
            ..attn_session_monitor::RuntimeRecord::default()
        };
        record.set_run_record(self.run_record(&value["RunRecord"]));
        Launch {
            known: yes(&value["Known"]),
            agent: text(&value["Agent"]),
            profile: text(&value["Profile"]),
            lifetime: Lifetime::read(&text(&value["Lifetime"])),
            started_at: self.at(&value["StartedAt"]),
            directory: self.text(&value["Directory"]).into(),
            record,
            cost: self.stored(&value["Cost"]),
            pending_conversations: list(&value["PendingConversations"], |saved| {
                SavedConversation {
                    conversation: self.conversation_of(&saved["Conversation"]),
                    progress: stated(&saved["Progress"], |progress| ConversationProgress {
                        state: attn_protocol::SessionState::from_wire(text(&progress["State"])),
                        since: self.at(&progress["Since"]),
                        updated: self.at(&progress["Updated"]),
                        turn: self.turn(&progress["Turn"]),
                        last_model_request_at: self.at(&progress["LastModelRequestAt"]),
                        judged_through: self.at(&progress["JudgedThrough"]),
                        standing_verdict: self.seen(&progress["Verdict"]).and_then(|seen| {
                            let claim = match seen.claim {
                                Claim::NeedsInput => attn_session_monitor::VerdictClaim::Waiting,
                                Claim::Idle => attn_session_monitor::VerdictClaim::Idle,
                                Claim::Parked => attn_session_monitor::VerdictClaim::Parked,
                                _ => return None,
                            };
                            Some(attn_session_monitor::StandingVerdict {
                                claim,
                                observed_at: seen.observed_at,
                                reply_at: self.at(&progress["JudgedThrough"]),
                                turn_applied: !yes(&progress["JudgementWaits"]),
                                applied_at: None,
                            })
                        }),
                        harness_event: self.seen(&progress["HarnessEvent"]),
                    }),
                }
            }),
        }
    }

    /// Reads what Go recorded in its stored JSON.
    fn stored<T: DeserializeOwned + Default>(&self, value: &Value) -> T {
        if value.is_null() {
            return T::default();
        }
        let stored = value.to_string();
        serde_json::from_str(&stored.replace("$W", self.root.to_str().unwrap())).unwrap()
    }

    fn view(&self, value: &Value) -> View {
        let fact = |name: &str| &value[name]["V"];
        let state = fact("State");
        let mut record = RuntimeRecord {
            core: RuntimeCore {
                last_model_request_at: self.at(fact("LastModelRequestAt")),
                last_seen: self.at(fact("LastSeen")),
                live: yes(fact("Live")),
                state: attn_protocol::SessionState::from_wire(text(&state["State"])),
                state_since: self.at(&state["Since"]),
                state_updated: self.at(&state["Updated"]),
                turn: self.turn(fact("Turn")),
                ..RuntimeCore::default()
            },
            conversation: self.conversation_of(fact("Conversation")).observation,
            judged_through: self.at(fact("JudgedThrough")),
            background: Background {
                reported: yes(fact("BackgroundReported")),
                tasks: Arc::default(),
            },
            ..RuntimeRecord::default()
        };
        record.set_run_record(self.run_record(fact("RunRecord")));
        View {
            cost_initialized: yes(fact("CostInitialized")),
            cost: Arc::new(
                self.stored::<BTreeMap<String, sessioncost::SourceTotals>>(
                    &value["Cost"]["Entries"],
                ),
            ),
            record,
            ..View::default()
        }
    }

    fn branch(&self, value: &Value) -> BranchInfo {
        BranchInfo {
            branch: text(&value["Branch"]),
            is_worktree: yes(&value["IsWorktree"]),
            main_repo: self.text(&value["MainRepo"]),
            repository: self.text(&value["Repository"]),
            origin: text(&value["Origin"]),
        }
    }

    fn turn(&self, value: &Value) -> TurnStamps {
        TurnStamps {
            opened_at: self.at(&value["OpenedAt"]),
            settled_at: self.at(&value["SettledAt"]),
            settled_by: Settler::read(&text(&value["SettledBy"])),
            snoozed_until: self.at(&value["SnoozedUntil"]),
            agent_at: self.at(&value["AgentAt"]),
            requested_at: self.at(&value["RequestedAt"]),
            capture_at: self.at(&value["CaptureAt"]),
        }
    }

    fn run_record(&self, value: &Value) -> RunRecord {
        RunRecord {
            route: text(&value["Route"]),
            owner: text(&value["Owner"]),
            id: text(&value["ID"]),
            sequence: number(&value["Sequence"]) as u64,
            note: text(&value["Note"]),
            path: self.text(&value["Path"]),
        }
    }

    fn exit(&self, value: &Value) -> Exit {
        Exit {
            lifecycle_id: text(&value["LifecycleID"]),
            terminal: TerminalID::new(text(&value["Terminal"])),
            stopped: yes(&value["Stopped"]),
            held: yes(&value["Held"]),
            text: self.text(&value["Text"]),
            cols: number(&value["Cols"]),
            rows: number(&value["Rows"]),
            code: number(&value["Code"]),
            signal: text(&value["Signal"]),
            at: self.at(&value["At"]),
        }
    }

    fn observation(&self, value: &Value) -> ConversationObservation {
        ConversationObservation {
            native_id: text(&value["NativeID"]),
            transcript_path: self.text(&value["TranscriptPath"]).into(),
            forked: yes(&value["Forked"]),
        }
    }

    fn conversation_of(&self, value: &Value) -> monitor::Conversation {
        monitor::Conversation {
            observation: self.observation(&value["ConversationObservation"]),
            proposal: proposal(&value["Proposal"]),
            terminal: TerminalID::new(text(&value["Terminal"])),
            run: text(&value["Run"]),
        }
    }

    fn seen(&self, value: &Value) -> Option<sessionstate::Observation> {
        stated(value, |seen| sessionstate::Observation {
            source: sessionstate::Source::read(&text(&seen["Source"])).unwrap(),
            claim: sessionstate::Claim::read(&text(&seen["Claim"])).unwrap(),
            detail: self.text(&seen["Detail"]),
            observed_at: self
                .at(&seen["ObservedAt"])
                .unwrap_or_else(golang::zero_time),
        })
    }

    fn evidence(&self, value: &Value) -> Evidence {
        let (terminal, conversation) = (&value["TerminalEvidence"], &value["ConversationEvidence"]);
        Evidence {
            terminal: TerminalEvidence {
                heartbeat: self.seen(&terminal["Heartbeat"]),
                program_status: self.seen(&terminal["ProgramStatus"]),
                process: self.seen(&terminal["Process"]),
                reviewer_in_loop: yes(&terminal["ReviewerInLoop"]),
                last_busy_at: self.at(&terminal["LastBusyAt"]),
                last_movement: self.at(&terminal["LastMovement"]),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: self.seen(&conversation["LastHarnessEvent"]),
                standing_verdict: self.seen(&conversation["LastClassifier"]).and_then(|seen| {
                    let claim = match seen.claim {
                        Claim::NeedsInput => attn_session_monitor::VerdictClaim::Waiting,
                        Claim::Idle => attn_session_monitor::VerdictClaim::Idle,
                        Claim::Parked => attn_session_monitor::VerdictClaim::Parked,
                        _ => return None,
                    };
                    Some(attn_session_monitor::StandingVerdict {
                        claim,
                        observed_at: seen.observed_at,
                        reply_at: None,
                        turn_applied: false,
                        applied_at: None,
                    })
                }),
                link_parked_at: None,
                turn_open: yes(&conversation["TurnOpen"]),
                turn_ever_opened: yes(&conversation["TurnEverOpened"]),
                turn_since: self.at(&conversation["TurnSince"]),
                tool_open: yes(&conversation["ToolOpen"]),
                background_work: yes(&conversation["BackgroundWork"]),
                background_ended_at: self.at(&conversation["BackgroundEndedAt"]),
                pending_cron: yes(&conversation["PendingCron"]),
                compacting: yes(&conversation["Compacting"]),
                idle_compaction: yes(&conversation["IdleCompaction"]),
                busy_at_stop: self.at(&conversation["BusyAtStop"]),
                initial_prompt_owed: yes(&conversation["InitialPromptOwed"]),
                prompt_idle_at: self.at(&conversation["PromptIdleAt"]),
                classifying_since: self.at(&conversation["ClassifyingSince"]),
            },
        }
    }

    fn change(&self, value: &Value) -> Change {
        let cause = match value["Cause"]["cause"].as_str() {
            Some("link_turn") => Cause::LinkTurn(link_turn(&value["Cause"])),
            Some("startup_recovery") => Cause::StartupRecovery,
            Some("runtime_lost") => Cause::RuntimeLost,
            Some("routine_start") => Cause::RoutineStart,
            _ => Cause::LiveSignal,
        };
        Change {
            request_started_at: self.at(&value["RequestStartedAt"]),
            origin: Origin {
                source: text(&value["Origin"]["Source"]),
                detail: self.text(&value["Origin"]["Detail"]),
                observed_at: self.at(&value["Origin"]["ObservedAt"]),
            },
            ..Change::new(
                attn_protocol::SessionState::from_wire(text(&value["State"])),
                cause,
            )
        }
    }

    fn delivery(&self, value: &Value) -> Delivery {
        let id = text(&value["ID"]);
        let (domain, key) = id.split_once('/').unwrap_or((&id, ""));
        let words = self.text(&value["Text"]);
        let placement = match number(&value["Placement"]) {
            0 => Placement::WhenPromptReady,
            1 => Placement::WhenWorkingOrPromptReady,
            _ => Placement::AtTurnBoundary,
        };
        let voice = match value["Voice"].as_str() {
            Some("1") => Voice::User,
            _ => Voice::Attn,
        };
        let mut delivery = match (yes(&value["User"]), value["Source"].as_str()) {
            (true, _) => Delivery::user_conversation(key, &words, placement),
            (_, Some("inbox-ring")) => Delivery::inbox_ring(key, &words, placement, voice),
            _ => Delivery::maintenance(domain, key, &words, placement),
        };
        delivery.id = AttemptID::new(domain, key);
        delivery.turn = turn_use(&value["Turn"]);
        delivery.allow_user_composer = yes(&value["AllowUserComposer"]);
        delivery.bypass_initial_gate = yes(&value["BypassInitialGate"]);
        delivery.compact = yes(&value["Compact"]);
        delivery.after_turn = yes(&value["AfterTurn"]);
        delivery.expected_driver_run = text(&value["ExpectedDriverRun"]);
        delivery.expected_conversation = text(&value["ExpectedConversation"]);
        delivery.pictures = vec![Default::default(); number(&value["Pictures"]) as usize];
        delivery.ring = stated(&value["Ring"], |ring| {
            serde_json::from_value(ring.clone()).unwrap()
        });
        delivery
    }

    fn answer(&self, kind: &str, key: &str) -> Option<Vec<Value>> {
        let key = key.replace(self.root.to_str().unwrap(), "$W");
        let mut told = self.told.lock();
        told.queued.get_mut(&(kind.to_string(), key))?.pop_front()
    }

    /// Timers stand still between steps while `wall` runs on, and all scripts share the clock of this one process.
    fn on_the_timers_clock(&self, at: SystemTime) -> SystemTime {
        at - self.clock.wall().duration_since(self.clock.now()).unwrap()
    }

    fn unrooted(&self, text: &str) -> String {
        text.replace(self.root.to_str().unwrap(), "$W")
    }

    fn typed(&self, input: Value) {
        let mut told = self.told.lock();
        told.answers.entry("input".into()).or_default().push(input);
    }

    fn said(&self, monitor: usize, answer: Value) {
        let mut told = self.told.lock();
        let said = told.answers.entry(monitor.to_string()).or_default();
        said.push(answer);
    }

    /// Says what a view changed since the monitor's last one.
    fn shown(&self, monitor: usize, view: Value) {
        let Value::Object(view) = view else {
            unreachable!()
        };
        let last = self.told.lock().views.insert(monitor, view.clone());
        let last = last.unwrap_or_default();
        let changed = view.into_iter();
        let changed = changed.filter(|(name, value)| last.get(name) != Some(value));
        let changed: serde_json::Map<_, _> = changed.collect();
        if !changed.is_empty() {
            self.said(monitor, changed.into());
        }
    }

    fn sync_monitors(&self, registry: &Arc<Registry>) {
        let mut told = self.told.lock();
        for monitor in registry.monitors() {
            told.monitors
                .entry(monitor.id())
                .or_insert_with(|| Arc::downgrade(&monitor));
        }
    }

    fn id(&self, monitor: &Arc<Monitor>) -> usize {
        self.told
            .lock()
            .monitors
            .entry(monitor.id())
            .or_insert_with(|| Arc::downgrade(monitor));
        monitor.id() as usize
    }
}

fn proposal(value: &Value) -> ConversationProposal {
    match number(value) {
        0 => ConversationProposal::Observed,
        _ => ConversationProposal::Reported,
    }
}

fn turn_use(value: &Value) -> TurnUse {
    match number(value) {
        0 => TurnUse::Queue,
        1 => TurnUse::Steer,
        _ => TurnUse::Interrupt,
    }
}

fn link_turn(value: &Value) -> LinkTurn {
    LinkTurn {
        run: text(&value["Run"]),
        seq: number(&value["Seq"]) as u64,
        silent: yes(&value["Silent"]),
        failure: text(&value["Failure"]),
    }
}

fn stop(value: &Value) -> StopClassification {
    StopClassification {
        yielded: yes(&value["Yielded"]),
        running_background_tasks: list(&value["RunningBackgroundTasks"], text),
    }
}

fn exited(value: &Value) -> ExitInfo {
    ExitInfo {
        id: text(&value["ID"]),
        exit_code: number(&value["ExitCode"]) as i32,
        signal: text(&value["Signal"]),
        lifecycle_id: text(&value["LifecycleID"]),
    }
}

fn usage(value: &Value) -> sessioncost::Usage {
    sessioncost::Usage {
        input_tokens: number(&value["InputTokens"]),
        output_tokens: number(&value["OutputTokens"]),
        cache_read_input_tokens: number(&value["CacheReadInputTokens"]),
        cache_write_5m_input_tokens: number(&value["CacheWrite5mInputTokens"]),
        cache_write_1h_input_tokens: number(&value["CacheWrite1hInputTokens"]),
        unclassified_cache_write_tokens: number(&value["UnclassifiedCacheWriteTokens"]),
        reported_cost_usd: value["ReportedCostUSD"].as_f64().unwrap_or_default(),
    }
}

fn policy(value: &Value) -> Policy {
    let (settle, signals) = (&value["AutoSettle"], &value["Signals"]);
    Policy {
        chief_of_staff: yes(&value["ChiefOfStaff"]),
        auto_settle: AutoSettleSettings {
            enabled: yes(&settle["Enabled"]),
            arm: millis(&settle["Arm"]),
            countdown: millis(&settle["Countdown"]),
        },
        headless: yes(&value["Headless"]),
        titles_allowed: yes(&value["TitlesAllowed"]),
        crew_bound: yes(&value["CrewBound"]),
        bot: yes(&value["Bot"]),
        routine: yes(&value["Routine"]),
        worker: yes(&value["Worker"]),
        quiet_notifications: yes(&value["QuietNotifications"]),
        signals: Signals {
            turn_starts: match number(&signals["TurnStarts"]) {
                0 => TurnStarts::Inferred,
                _ => TurnStarts::Reported,
            },
            state_authority: match number(&signals["StateAuthority"]) {
                0 => StateAuthority::ByResolver,
                _ => StateAuthority::ByHarness,
            },
            heartbeat: millis(&signals["Heartbeat"]),
            reviewer_dwell: millis(&signals["ReviewerDwell"]),
            reports_tools: yes(&signals["ReportsTools"]),
            reports_background_tasks: yes(&signals["ReportsBackgroundTasks"]),
            reports_steps: yes(&signals["ReportsSteps"]),
            confirms_first_turn: yes(&signals["ConfirmsFirstTurn"]),
            titles: TitleKind::read(&text(&signals["Titles"])),
            stops_readable: yes(&signals["StopsReadable"]),
            stops_classified: yes(&signals["StopsClassified"]),
            forgets_recovered_claim: yes(&signals["ForgetsRecoveredClaim"]),
            launches_working: yes(&signals["LaunchesWorking"]),
            fork_start: text(&signals["ForkStart"]),
        },
    }
}

struct ReplayedHost(Arc<Replayer>);

impl std::ops::Deref for ReplayedHost {
    type Target = Replayer;

    fn deref(&self) -> &Replayer {
        &self.0
    }
}

impl Host for ReplayedHost {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn log(&self, _line: String) {}

    fn debug(&self) -> bool {
        false
    }

    fn commit_runtime<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        view: View,
        cost: Option<CostSave>,
    ) -> BoxFuture<'a, Result<After, Error>> {
        Box::pin(async move {
            let monitor_id = self.id(monitor);
            let session = monitor.session();
            let saved = self
                .told
                .lock()
                .saved
                .get(&session)
                .cloned()
                .unwrap_or_default();
            let skip_save = cost.is_none()
                && saved.record.standing_verdict != view.record.standing_verdict
                && {
                    let mut without_verdict = saved.record.clone();
                    without_verdict.standing_verdict = view.record.standing_verdict.clone();
                    without_verdict.same_persisted(&view.record)
                };
            if !skip_save {
                let mut save = json!({"state": [saved.record.core.state, view.record.core.state]});
                if let Some(cost) = cost {
                    let checkpoint = cost.checkpoint();
                    let root = self.root.to_str().unwrap();
                    let sources = checkpoint.sources.iter().map(|(id, source)| {
                        let (seen, finalized) = (source.observations.len(), source.finalized.len());
                        let counted = json!([source.ledger, seen, finalized, source.initialized]);
                        (id.replace(root, "$W"), counted)
                    });
                    save["cost"] = json!(sources.collect::<BTreeMap<_, _>>());
                    save["durable"] = json!(cost.durable);
                    save["initialized"] = json!(checkpoint.initialized);
                }
                self.saved(&session, save);
            }
            self.told.lock().saved.insert(session, view.clone());
            self.record_shown(monitor_id, &view);
            Ok(None)
        })
    }

    fn resolve_conversation<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        view: View,
    ) -> BoxFuture<'a, ConversationOutcome> {
        Box::pin(async move {
            let monitor_id = self.id(monitor);
            let native = &view.pending_conversation.observation.native_id;
            let answer = self.answer("ResolveConversation", native);
            let Some(answer) = answer.filter(|_| !native.is_empty()) else {
                return ConversationOutcome::default();
            };
            let kinds = [
                ConversationOutcomeKind::Bound,
                ConversationOutcomeKind::Opened,
                ConversationOutcomeKind::Shows,
                ConversationOutcomeKind::InPlace,
                ConversationOutcomeKind::Dropped,
            ];
            let kind = text(&answer[0]["Kind"]);
            let outcome = ConversationOutcome {
                conversation: text(&answer[0]["Conversation"]),
                kind: kinds.into_iter().find(|known| known.as_str() == kind),
                session: SessionID::new(text(&answer[0]["Session"])),
                reason: text(&answer[0]["Reason"]),
            };
            let said = json!({"conversation": outcome.conversation, "outcome": kind});
            self.said(monitor_id, said);
            outcome
        })
    }

    fn move_pending<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        remaining: Vec<SavedConversation>,
        moved: Vec<SavedConversation>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let natives = |saved: Vec<SavedConversation>| -> Vec<String> {
            let ids = saved.into_iter();
            ids.map(|one| one.conversation.observation.native_id)
                .collect()
        };
        let moved = json!({
            "moved to": to, "remaining": natives(remaining), "moved": natives(moved),
        });
        self.saved(from, moved);
        Box::pin(async { Ok(()) })
    }

    fn classify<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        request: ClassifyRequest,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            let answer = self.answer("Classify", request.session.as_str());
            let answer = answer.ok_or("no verdict was recorded")?;
            failure(&answer[1]).map(|()| text(&answer[0]))
        })
    }

    fn read_branch<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        directory: &'a str,
    ) -> BoxFuture<'a, Result<BranchInfo, Error>> {
        Box::pin(async move {
            let answer = self.answer("ReadBranch", directory);
            let answer = answer.filter(|answer| !answer[0].is_null());
            let answer = answer.ok_or("no branch was recorded")?;
            failure(&answer[1]).map(|()| self.branch(&answer[0]))
        })
    }

    fn read_screen<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            let answer = self.answer("ReadScreen", terminal);
            let answer = answer.ok_or("no screen was recorded")?;
            failure(&answer[1]).map(|()| text(&answer[0]))
        })
    }

    fn live_terminals<'a>(&'a self, _ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async { HashSet::new() })
    }

    fn view_owner(&self, terminal: &str) -> String {
        let told = self.told.lock();
        told.owners.get(terminal).cloned().unwrap_or_default()
    }

    fn input<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.typed(json!([terminal, String::from_utf8_lossy(data)]));
        let answer = self.answer("Input", terminal);
        let answer = answer.map_or(Ok(()), |answer| failure(&answer[0]));
        Box::pin(async { answer })
    }

    fn place_input<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
        _within: Duration,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.typed(json!([
            terminal,
            self.unrooted(&String::from_utf8_lossy(data))
        ]));
        Box::pin(async move {
            let answer = self.answer("PlaceInput", terminal);
            answer.map_or(Ok(()), |answer| failure(&answer[0]))
        })
    }

    fn conversation(&self, facts: &SessionFacts) -> Box<dyn Conversation> {
        Box::new(ReplayedConversation {
            replayer: self.0.clone(),
            session: facts.session.to_string(),
        })
    }

    fn locate_transcript(&self, conversation: ConversationRef) -> BoxFuture<'_, String> {
        Box::pin(async move { conversation.path })
    }

    fn adapter(&self, session: &str, agent: &str) -> Arc<dyn Adapter> {
        let signals = self.told.lock().signals.get(session).cloned();
        Arc::new(ReplayedAdapter {
            agent: agent.into(),
            signals: signals.unwrap_or_default(),
        })
    }

    fn note_key(&self, terminal: &str, at: Duration) {
        self.told.lock().keys.insert(terminal.into(), at);
    }

    fn last_key(&self, terminal: &str) -> Option<Duration> {
        self.told.lock().keys.get(terminal).copied()
    }

    fn enqueue_title<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        conversation: &'a str,
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), TitleError>> {
        let title = json!({"title from": source, "conversation": conversation});
        self.said(self.id(monitor), title);
        let answer = self.answer("EnqueueTitle", conversation);
        let answer = answer.map_or(Ok(()), |answer| failure(&answer[1]));
        Box::pin(async { answer.map_err(TitleError::Failed) })
    }

    fn conversation_applied<'a>(
        &'a self,
        _monitor: &'a Arc<Monitor>,
        _outcome: ConversationOutcome,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn run_ended<'a>(&'a self, monitor: &'a Arc<Monitor>, run: Run) -> BoxFuture<'a, ()> {
        let ended = json!({
            "run": run.started_by.as_str(), "end": run.ended,
            "started": self.step(run.started_at), "ended": self.step(run.ended_at),
            "opened turn": run.opened_turn, "quiet stop": run.quiet_stop,
            "after stop": run.turn_after_stop.as_str(), "approvals": run.approvals, "tokens": run.tokens,
        });
        self.said(self.id(monitor), ended);
        Box::pin(async {})
    }
}

struct ReplayedConversation {
    replayer: Arc<Replayer>,
    session: String,
}

impl Conversation for ReplayedConversation {
    fn deliver<'a>(&'a self, _ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(async move {
            let key = format!("{} {}", self.session, input.id);
            let Some(answer) = self.replayer.answer("Custody", &key) else {
                return Custody {
                    outcome: Outcome::NotMine,
                    ..Custody::default()
                };
            };
            let outcomes = [
                Outcome::Deferred,
                Outcome::Taken,
                Outcome::Held,
                Outcome::Rejected,
                Outcome::Stopped,
                Outcome::NotMine,
            ];
            let outcome = outcomes[number(&answer[0]["Outcome"]) as usize];
            let mut at = self.replayer.at(&answer[0]["At"]);
            if outcome == Outcome::Stopped {
                at = at.map(|at| self.replayer.on_the_timers_clock(at));
            }
            Custody {
                outcome,
                at,
                reason: text(&answer[0]["Reason"]),
                failure: None,
                took_as: turn_use(&answer[0]["TookAs"]),
                uncertain: yes(&answer[0]["Uncertain"]),
            }
        })
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        self.deliver(ctx, input)
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

/// Reads a transcript as the harness of the agent does. What it leaves out, the monitor does not ask.
struct ReplayedAdapter {
    agent: String,
    signals: Signals,
}

impl ReplayedAdapter {
    fn claude(&self) -> bool {
        self.agent == "claude"
    }
}

#[expect(
    clippy::unimplemented,
    reason = "replay adapter double stubs trait methods never called during replay"
)]
impl Adapter for ReplayedAdapter {
    fn facts(&self) -> AdapterFacts {
        AdapterFacts {
            signals: self.signals.clone(),
            ..AdapterFacts::default()
        }
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        unimplemented!()
    }

    fn models<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        unimplemented!()
    }

    fn plan(&self, _: &LaunchRequest) -> Result<Planned, Error> {
        unimplemented!()
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        unimplemented!()
    }

    fn conversation(&self, _: &SessionFacts) -> Box<dyn Conversation> {
        unimplemented!()
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, _: RecoverPoint) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn released<'a>(&'a self, _: &'a str, _: attn_harness::harness::Released) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        unimplemented!()
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        unimplemented!()
    }

    fn transcript(&self) -> Option<&dyn Transcript> {
        ["claude", "codex"]
            .contains(&self.agent.as_str())
            .then_some(self)
    }

    fn folder_trust_reader(&self) -> Option<&dyn FolderTrustReader> {
        Some(self)
    }
}

impl FolderTrustReader for ReplayedAdapter {
    fn shows_folder_trust_question(&self, screen: &str) -> bool {
        screen.contains("trust")
    }
}

impl Transcript for ReplayedAdapter {
    fn format(&self) -> Format {
        match self.claude() {
            true => Format::Claude,
            false => Format::Codex,
        }
    }

    fn watcher(&self) -> Option<Box<dyn TranscriptWatcher>> {
        Some(Box::new(ReplayedWatcher {
            claude: self.claude(),
        }))
    }

    fn usage_sources(&self, root: &str) -> Option<Box<dyn UsageSourceResolver>> {
        match self.claude() {
            true => Some(Box::new(ClaudeUsageSourceResolver::new(root))),
            false => Some(Box::new(CodexUsageSourceResolver::new(root))),
        }
    }

    fn last_assistant<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        path: &'a str,
        max: usize,
        ask: &'a VerdictAsk,
    ) -> BoxFuture<'a, Result<AssistantReply, Error>> {
        Box::pin(async move {
            let turn =
                attn_rt::files::here(|fs| transcript::extract_last_assistant_turn(fs, path, max))?;
            if !turn.uuid.is_empty() && turn.uuid == ask.judged_turn {
                return Err(NoNewAssistantTurn.into());
            }
            Ok(AssistantReply {
                text: turn.content,
                turn: turn.uuid,
                at: turn.timestamp,
            })
        })
    }
}

struct ReplayedWatcher {
    claude: bool,
}

impl TranscriptWatcher for ReplayedWatcher {
    fn handle_line(&mut self, line: &[u8]) -> WatcherLine {
        let aborted = match self.claude {
            true => transcript::claude_turn_aborted(line),
            false => transcript::codex_turn_aborted(line).filter(|abort| abort.user_halt),
        };
        if let Some(title) = transcript::claude_custom_title(line).filter(|_| self.claude) {
            return WatcherLine {
                title,
                ..WatcherLine::default()
            };
        }
        aborted.map_or_else(WatcherLine::default, |abort| WatcherLine {
            aborted: true,
            abort_detail: abort.reason,
            abort_at: abort.at,
            ..WatcherLine::default()
        })
    }

    fn deduplicate_assistant_events(&self) -> bool {
        !self.claude
    }

    fn quiet_since(&self, last_assistant_at: Option<SystemTime>) -> Option<SystemTime> {
        last_assistant_at.filter(|_| self.claude)
    }

    fn skip_classification(&self, state: &str, _: &str, _: SystemTime) -> Option<String> {
        let skips = !self.claude || ["scheduled", "working"].contains(&state);
        skips.then(|| "skipped".into())
    }
}

impl Replayer {
    fn record_shown(&self, monitor: usize, view: &View) {
        let root = self.root.to_str().unwrap();
        let costs = view.cost.iter();
        let costs = costs.map(|(id, cost)| (id.replace(root, "$W"), json!(cost)));
        let core = &view.record.core;
        let (turn, settle) = (&core.turn, &core.auto_settle);
        self.shown(
            monitor,
            json!({ "state": core.state, "reason": core.state_reason, "cause": view.state_cause,
                "since": self.step(core.state_since), "quiet": core.quiet, "silent": core.silent,
                "touch": view.state_touch, "broadcast": view.state_broadcast,
                "turn": {
                    "opened": self.step(turn.opened_at), "settled": self.step(turn.settled_at),
                    "settled by": turn.settled_by.map_or("", Settler::as_str),
                    "snoozed until": self.step(turn.snoozed_until), "agent": self.step(turn.agent_at),
                    "requested": self.step(turn.requested_at), "capture": self.step(turn.capture_at),
                },
                "auto settle": [self.step(settle.fires_at), settle.held, settle.dismiss_armed],
                "titles": [core.harness_title, view.terminal_title],
                "cost": costs.collect::<BTreeMap<_, _>>(), "cost known": view.cost_initialized,
                "run": view.run, "user run": core.user_run, "user stop": core.user_stop,
                "notification": [view.notification_run, core.notification_stop],
                "overtime": self.step(view.overtime.since),
                "request": self.step(core.last_model_request_at),
                "judged": self.step(view.record.judged_through), "seen": self.step(core.last_seen),
                "conversation": view.record.conversation.native_id,
                "pending": view.pending_conversation.observation.native_id, "live": core.live,
                "awaiting": view.awaiting_harness, "prompt owed": view.initial_prompt_owed,
                "completion": 0, "background": view.record.background.tasks.len(),
                "branch": core.branch.branch,
            }),
        );
    }

    fn saved(&self, session: &str, save: Value) {
        let mut told = self.told.lock();
        let saves = told.answers.entry(format!("saves of {session}"));
        saves.or_default().push(save);
    }
}
