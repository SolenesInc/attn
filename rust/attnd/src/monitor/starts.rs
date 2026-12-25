use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::harness::SessionFacts;
use attn_protocol::Session;
use attn_rt::{golang, pausepoint};
use attn_session_monitor::{
    Conversation, ConversationObservation, Evidence, Exit, Launch, Monitor, PullRequest, Registry,
    RunRecord, Start, StateView, TurnStamps, View,
};
use attn_store::SessionRuntimeRecords;
use parking_lot::Mutex;

use super::host::MonitorHost;
use super::saver::{SavedFileReports, StoreSaver, decode_pending, decoded};
use crate::daemon::Daemon;
use crate::pausepoints;

fn time_of(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text).filter(|at| *at != golang::zero_time())
}

pub(crate) fn branch_from_session(session: &Session) -> BranchInfo {
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    BranchInfo {
        branch: text(&session.branch),
        is_worktree: session.is_worktree.unwrap_or_default(),
        main_repo: text(&session.main_repo),
        repository: text(&session.repository),
        origin: text(&session.repository_origin),
    }
}

fn with_seed(launch: Launch, seed: &Session) -> Launch {
    let updated = time_of(&seed.state_updated_at);
    let requested = seed.last_model_request_at.as_deref().and_then(time_of);
    Launch {
        branch: branch_from_session(seed),
        state: seed.state.clone(),
        state_since: time_of(&seed.state_since),
        state_updated: updated,
        last_model_request_at: requested.or(updated),
        last_seen: time_of(&seed.last_seen),
        ..launch
    }
}

impl Daemon {
    pub(crate) fn monitor_registry(self: &Arc<Self>) -> &Arc<Registry> {
        self.monitors.index.registry.get_or_init(|| {
            let daemon: Weak<Daemon> = Arc::downgrade(self);
            let host = MonitorHost {
                daemon: daemon.clone(),
                life: self.life.clone(),
                clock: self.clock.clone(),
                debug: self.debug_logging,
            };
            Registry::new(Arc::new(host), Some(Arc::new(StoreSaver(daemon))))
        })
    }

    pub(crate) async fn start_session_monitor(
        self: &Arc<Self>,
        session: &str,
    ) -> Option<Arc<Monitor>> {
        self.start_session_monitor_from(session, "", None).await
    }

    /// What the store knows of the session, with the state that the seed gives it.
    pub(crate) async fn monitor_launch_seeded(&self, seed: &Session) -> Launch {
        with_seed(self.monitor_launch(&seed.id).await, seed)
    }

    pub(crate) async fn start_session_monitor_seeded(
        self: &Arc<Self>,
        seed: &Session,
        fresh: Evidence,
    ) -> Option<Arc<Monitor>> {
        let monitor = self.start_session_monitor(&seed.id).await?;
        let launch = with_seed(self.monitor_launch(&seed.id).await, seed);
        monitor.restart(launch, fresh).await;
        Some(monitor)
    }

    /// Starts the session's monitor, or goes on with the one that it has. The previous session's monitor may be the same.
    pub(crate) async fn start_session_monitor_from(
        self: &Arc<Self>,
        session: &str,
        previous: &str,
        candidate: Option<&Arc<Monitor>>,
    ) -> Option<Arc<Monitor>> {
        loop {
            if !self.session_host(session).await.is_empty() {
                return None;
            }
            let anchor = self.monitor_anchor(session).await;
            let linked = anchor.is_some();
            let terminal = match anchor.filter(|anchor| !anchor.is_empty()) {
                Some(anchor) => anchor,
                None => self.primary_terminal(session).await,
            };
            if terminal.is_empty() {
                return None;
            }
            let starting = Starting {
                conversation: self.store.session_conversation(session).await.native_id,
                before: self.session_monitor(previous),
                session,
                previous,
                candidate,
                terminal,
                linked,
            };
            if let Some(monitor) = self.start_monitor(&starting).await {
                self.settle_started_monitor(&starting, &monitor).await;
                return Some(monitor);
            }
        }
    }

    /// None when the session got another monitor meanwhile.
    async fn start_monitor(self: &Arc<Self>, starting: &Starting<'_>) -> Option<Arc<Monitor>> {
        let Starting {
            session, candidate, ..
        } = *starting;
        let index = &self.monitors.index;
        let registry = self.monitor_registry();
        let bound = {
            let _policy = index.policy.lock().await;
            let bound = index.monitor(session);
            let start = self.monitor_start(starting).await;
            if registry.reuse(bound.as_ref(), start).await {
                return bound;
            }
            bound
        };
        if let Some(bound) = &bound {
            bound.stop().await;
        }
        let stored = match candidate {
            Some(_) => self.stored_monitor_view(session).await,
            None => None,
        };
        pausepoint::at(pausepoints::MONITOR_START_BINDING).await;
        let released = Arc::new(Mutex::new(Vec::new()));
        let monitor = {
            let _policy = index.policy.lock().await;
            let current = index.monitor(session);
            let same = match (&current, &bound) {
                (Some(current), Some(bound)) => Arc::ptr_eq(current, bound),
                (None, None) => true,
                _ => false,
            };
            if !same {
                return None;
            }
            let links = Arc::new(self.recorded_links(session).await);
            let copied = self.copied_session(session).await;
            let mut start = self.monitor_start(starting).await;
            start.saved = stored.clone().unwrap_or_default();
            let applied = candidate.map(|_| start.saved.clone());
            let (index, released) = (index.clone(), released.clone());
            let (id, previous) = (session.to_string(), starting.previous.to_string());
            start.on_start = Some(Box::new(move |monitor: &Arc<Monitor>, initial: View| {
                let applied = View {
                    pull_requests: links,
                    ..applied.unwrap_or(initial)
                };
                index.bind(&id, Some(monitor.clone()), applied, copied);
                if previous != id {
                    *released.lock() = index.unbind_moved(&previous, monitor);
                }
            }));
            registry.start(bound.as_ref(), start).await
        };
        let released = std::mem::take(&mut *released.lock());
        self.release_and_announce(released).await;
        if candidate.is_some() {
            pausepoint::at(pausepoints::CONVERSATION_CANDIDATE_START).await;
        }
        Some(monitor)
    }

    async fn monitor_start(self: &Arc<Self>, starting: &Starting<'_>) -> Start {
        let Starting {
            session, candidate, ..
        } = *starting;
        let goes_on = match (candidate, &starting.before) {
            (Some(candidate), Some(before)) => Arc::ptr_eq(candidate, before),
            _ => false,
        };
        let sources = self.monitor_policy_sources().await;
        let (d, id) = (self.clone(), session.to_string());
        Start {
            session: session.into(),
            terminal: starting.terminal.clone(),
            conversation: starting.conversation.clone(),
            linked: starting.linked,
            candidate: candidate.cloned(),
            saved: View::default(),
            fresh_cost: candidate.is_some() && !goes_on,
            launch: Box::pin(async move { d.monitor_launch(&id).await }),
            policy: self.monitor_policy_from(&sources, session).await,
            on_start: None,
        }
    }

    async fn settle_started_monitor(
        self: &Arc<Self>,
        starting: &Starting<'_>,
        monitor: &Arc<Monitor>,
    ) {
        let session = starting.session;
        monitor.set_terminals(session, self.terminals.of(session));
        self.report_terminal_title(session).await;
        let driver = monitor.run_record();
        if !driver.id.is_empty() && driver.route.is_empty() {
            let kind = self.kind_of(session).await;
            let facts = SessionFacts {
                run: driver.id.clone(),
                run_owner: driver.owner.clone(),
                ..SessionFacts::new(session, self.agent_of(session).await, kind)
            };
            if let Some(route) = self.run_route(&facts) {
                monitor
                    .resolve_route(&driver.owner, &driver.id, &route)
                    .await;
            }
        }
        monitor.arm().await;
        self.sync_monitor_conversation(session).await;
        let before = starting.before.as_ref();
        let before = before.filter(|before| !Arc::ptr_eq(before, monitor));
        if let Some(before) = before.filter(|_| starting.candidate.is_none()) {
            monitor.take_user_submit(before);
        }
    }

    pub(crate) async fn monitor_launch(&self, session: &str) -> Launch {
        let launch = self.monitor_launch_with_records(session).await;
        launch.map(|(launch, _)| launch).unwrap_or_default()
    }

    /// None for a session that the store does not know.
    pub(crate) async fn monitor_launch_with_records(
        &self,
        id: &str,
    ) -> Option<(Launch, SessionRuntimeRecords)> {
        let store = &self.store;
        let session = store.session(id).await?;
        self.monitors.index.note_kind(id, &session.kind);
        let conversation = store.session_conversation(id).await;
        let stamps = store.turn_stamps(id).await;
        let records = store.session_runtime_records(id).await;
        let files: SavedFileReports = decoded(&records.file_reports);
        let cost = store.session_cost_checkpoint(id).await;
        let cost = cost.unwrap_or_else(|err| {
            self.logf(&format!("monitor cost: session={id} load failed: {err}"));
            Default::default()
        });
        let exit = store.session_exit_screen(id).await;
        let launch = Launch {
            known: true,
            lifetime: Some(self.lifetime(id).await),
            started_at: store.session_launched_at(id).await,
            branch: branch_from_session(&session),
            harness_title: store.session_labels(id).await.harness_title,
            state_since: time_of(&session.state_since),
            state_updated: time_of(&session.state_updated_at),
            last_model_request_at: session.last_model_request_at.as_deref().and_then(time_of),
            turn: TurnStamps {
                opened_at: stamps.opened_at,
                settled_at: stamps.settled_at,
                snoozed_until: stamps.snoozed_until,
                agent_at: stamps.agent_at,
                requested_at: stamps.requested_at,
                capture_at: stamps.capture_at,
                ..TurnStamps::default()
            },
            run_record: self.driver_input_from_record(id).await,
            conversation: ConversationObservation {
                native_id: conversation.native_id,
                transcript_path: conversation.transcript_path,
                forked: false,
            },
            last_seen: time_of(&session.last_seen),
            pending_conversations: decode_pending(&records.pending_conversations),
            pull_requests: decoded(&records.pull_requests),
            sent_files: files.sent,
            edited_files: files.edited,
            server_completion: records.server_completion,
            background: decoded(&records.background),
            notification_stop: records.notification_stop,
            judged_through: records.judged_through,
            cost,
            exit: exit.map(|saved| Exit {
                at: time_of(&saved.exited_at),
                text: saved.text,
                cols: saved.cols,
                rows: saved.rows,
                code: saved.exit_code,
                signal: saved.exit_signal,
                ..Exit::default()
            }),
            agent: session.agent,
            profile: session.profile_id,
            directory: session.directory,
            state: session.state,
        };
        Some((launch, records))
    }

    pub(crate) async fn driver_input_from_record(&self, session: &str) -> RunRecord {
        let cursor = self.store.agent_driver_run(session).await;
        RunRecord {
            owner: cursor.plugin_name,
            id: cursor.run_id,
            sequence: cursor.seq,
            route: cursor.route,
            note: self.store.agent_metadata(session).await,
            path: self.store.agent_driver_transcript_path(session).await,
        }
    }

    pub(crate) async fn forget_monitor(&self, session: &str) {
        self.conversations.compactions.forget(session);
        let index = &self.monitors.index;
        let monitor = index.monitor(session);
        if let Some(monitor) = &monitor {
            monitor.forget().await;
        }
        let (binding, holds) = {
            let _policy = index.policy.lock().await;
            index.unbind(session)
        };
        self.release_and_announce(holds).await;
        let late = binding.and_then(|binding| binding.monitor.clone());
        let known = |late: &Arc<Monitor>| {
            monitor
                .as_ref()
                .is_some_and(|known| Arc::ptr_eq(known, late))
        };
        if let Some(late) = late.filter(|late| !known(late)) {
            late.forget().await;
        }
    }

    pub(crate) fn kick_monitor_terminals(self: &Arc<Self>) {
        let dirty = &self.monitors.terminals_dirty;
        if dirty.swap(true, Ordering::SeqCst) {
            return;
        }
        let d = self.clone();
        self.life.go("pushMonitorTerminals", async move {
            d.monitors.terminals_dirty.store(false, Ordering::SeqCst);
            for (session, monitor) in d.monitors.index.each() {
                let copied = d.monitors.index.copied(&session);
                if copied && d.store.session(&session).await.is_none() {
                    if monitor.pending_conversation().is_none() {
                        d.forget_monitor(&session).await;
                    }
                    continue;
                }
                monitor.set_terminals(&session, d.terminals.of(&session));
            }
        });
    }

    pub(crate) async fn recorded_links(&self, session: &str) -> BTreeMap<String, PullRequest> {
        let records = self.store.session_pull_requests(session).await;
        let links = records.into_iter().map(|record| {
            let link = PullRequest {
                repository: record.repository,
                number: record.number,
                url: record.url,
                ..PullRequest::default()
            };
            (record.pr_id, link)
        });
        links.collect()
    }
}

/// What a monitor is started from.
struct Starting<'a> {
    session: &'a str,
    /// The session that the candidate or the terminal was of.
    previous: &'a str,
    before: Option<Arc<Monitor>>,
    candidate: Option<&'a Arc<Monitor>>,
    terminal: String,
    conversation: String,
    linked: bool,
}

impl Daemon {
    pub async fn stored_monitor_view(&self, id: &str) -> Option<View> {
        let (launch, records) = self.monitor_launch_with_records(id).await?;
        Some(View {
            live: records.live,
            state: StateView {
                state: launch.state,
                since: launch.state_since,
                updated: launch.state_updated,
                ..StateView::default()
            },
            turn: launch.turn,
            branch: launch.branch,
            last_seen: launch.last_seen,
            last_model_request_at: launch.last_model_request_at,
            harness_title: launch.harness_title,
            run_record: launch.run_record,
            conversation: Conversation {
                observation: launch.conversation,
                ..Conversation::default()
            },
            pull_requests: Arc::new(self.recorded_links(id).await),
            sent_files: Arc::new(launch.sent_files),
            edited_files: Arc::new(launch.edited_files),
            cost_initialized: launch.cost.initialized,
            cost: Arc::new(launch.cost.source_totals()),
            exit: launch.exit.map(Arc::new),
            server_completion: launch.server_completion,
            background_reported: launch.background.reported,
            background_tasks: Arc::new(launch.background.tasks),
            notification_stop: launch.notification_stop,
            judged_through: launch.judged_through,
            ..View::default()
        })
    }
}
