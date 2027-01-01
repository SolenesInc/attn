//! What the harnesses report, given to the monitor of the session that the report is about.

use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::harness::{Prompt, Receipt, Reporter, Stop, ToolUse, Turn, TurnEvent};
use attn_protocol::SessionState;
use attn_session_monitor::{Cause, Change, LinkTurn, Monitor, Origin, StopClassification};
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity};
use attn_terminals::pty;

use crate::prelude::*;
use crate::stop_terminality::running_work;
use attnd_api::sessions::harness_events::HarnessEvents;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const STATE_SOURCE_LINK: &str = "link";

/// The state of a turn that a run reports under its own number. Empty for a turn that no run reports so.
fn fenced_state(turn: Turn) -> SessionState {
    match turn {
        Turn::Unknown => SessionState::Unknown,
        Turn::Running => SessionState::Working,
        Turn::Approval => SessionState::PendingApproval,
        Turn::Question => SessionState::WaitingInput,
        Turn::Ended | Turn::Failed => SessionState::Idle,
        Turn::PromptIdle | Turn::Aborted => SessionState::default(),
    }
}

/// What a program would say of the turn. Empty for a turn that no program shows.
fn program_status(turn: Turn) -> &'static str {
    match turn {
        Turn::Running => pty::PROGRAM_WORKING,
        Turn::Approval => pty::PROGRAM_BLOCKED_PERMISSION,
        Turn::Question => pty::PROGRAM_BLOCKED_QUESTION,
        Turn::Ended => pty::PROGRAM_IDLE,
        Turn::Unknown | Turn::PromptIdle | Turn::Aborted | Turn::Failed => "",
    }
}

#[methods]
impl HarnessEvents {
    pub fn new(daemon: Weak<Daemon>) -> HarnessEvents {
        HarnessEvents { daemon }
    }
}

#[methods]
impl Daemon {
    /// Takes what a harness reports of a session.
    pub fn harness_events(self: &Arc<Self>) -> HarnessEvents {
        HarnessEvents::new(Arc::downgrade(self))
    }

    pub async fn harness_reported(self: &Arc<Self>, session: &str) {
        match self.session_monitor(session) {
            Some(monitor) => monitor.reported().await,
            None => self.note_launch_started(session),
        }
    }

    async fn reporter(self: &Arc<Self>, from: &Reporter) -> (String, Option<Arc<Monitor>>) {
        match from {
            Reporter::Terminal(terminal) => {
                let session = self.session_in_terminal(terminal.as_str()).await;
                let monitor = self.monitor_in_terminal(terminal.as_str(), &session).await;
                (session, monitor)
            }
            Reporter::Session(session) => (
                session.as_str().to_owned(),
                self.session_monitor(session.as_str()),
            ),
        }
    }

    pub async fn compacting_reported(
        self: &Arc<Self>,
        from: &Reporter,
        active: bool,
        trigger: &str,
    ) {
        let (session, monitor) = self.reporter(from).await;
        self.harness_reported(&session).await;
        if let Some(monitor) = monitor {
            monitor.record_compaction(active, trigger).await;
        }
    }

    pub async fn turn_reported(
        self: &Arc<Self>,
        from: &Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) {
        let (session, monitor) = self.reporter(from).await;
        if !event.inferred {
            self.harness_reported(&session).await;
        }
        if !event.epoch.is_empty() {
            return self.fenced_turn(&session, at, event).await;
        }
        let Some(monitor) = monitor else { return };
        if let Some(said) = event.said.as_ref().filter(|_| !event.status) {
            monitor.record_run_answer(said);
        }
        let classifies = event.status && event.said.is_some();
        match event.turn {
            turn if event.status => {
                monitor
                    .record_server_status(program_status(turn), at, classifies)
                    .await;
            }
            Turn::Running => {
                monitor.record_bracket(&SessionState::Working).await;
                monitor.report_step(at).await;
            }
            Turn::Approval => monitor.record_approval(&event.detail).await,
            Turn::Question => monitor.record_bracket(&SessionState::WaitingInput).await,
            Turn::PromptIdle => monitor.record_prompt_idle().await,
            Turn::Aborted => {
                let aborted = monitor.record_turn_aborted(&event.detail, Some(at), Some(at));
                aborted.await;
            }
            Turn::Failed => monitor.record_stop_failure(&event.detail, "").await,
            Turn::Ended => match &event.stop {
                None => monitor.record_bracket(&SessionState::Idle).await,
                Some(stop) => {
                    let background =
                        stop.left
                            .as_ref()
                            .map(|left| attn_session_monitor::StopBackground {
                                running: !left.running.is_empty(),
                                pending_cron: left.pending_cron,
                            });
                    monitor
                        .record_stop(background, !stop.yielded, stop.classifies)
                        .await;
                }
            },
            Turn::Unknown => {}
        }
        if let Some(said) = event.said.filter(|_| event.status) {
            self.go_held("classifyServerAnswer", |_| async move {
                let stop = StopClassification::default();
                monitor.classify_message(&said, stop, at).await;
            });
        }
    }

    async fn fenced_turn(self: &Arc<Self>, session: &str, at: SystemTime, event: TurnEvent) {
        if let Some(monitor) = self.session_monitor(session) {
            let (daemon, id, replayed) = (Arc::downgrade(self), session.to_string(), event.clone());
            let replay = Box::pin(async move {
                if let Some(d) = daemon.upgrade() {
                    d.apply_fenced_turn(&id, at, replayed).await;
                }
            });
            if monitor.queue_during_launch("", &event.epoch, replay, || {}) {
                return;
            }
        }
        self.apply_fenced_turn(session, at, event).await;
    }

    async fn apply_fenced_turn(
        self: &Arc<Self>,
        session: &str,
        at: SystemTime,
        mut event: TurnEvent,
    ) {
        let reports_above = event.unprompted && self.starter_open(session).await.is_some();
        event.silent |= reports_above;
        match &event.stop {
            Some(stop) => self.apply_rest(session, &event, stop, reports_above).await,
            None => self.apply_link_turn(session, at, &event).await,
        }
    }

    async fn apply_link_turn(self: &Arc<Self>, session: &str, at: SystemTime, event: &TurnEvent) {
        let monitor = self.session_monitor(session);
        let bot = || monitor.is_some_and(|monitor| monitor.policy().bot);
        let state = match event.turn {
            Turn::Failed if bot() => SessionState::WaitingInput,
            turn => fenced_state(turn),
        };
        let epoch = &event.epoch;
        if event.restated {
            let row = self
                .store
                .across_profiles("check unknown session state before restating link turn")
                .session(session)
                .await;
            if row.is_none_or(|row| row.state != SessionState::Unknown) {
                return;
            }
            self.logf(&format!(
                "link restates session={session} run={epoch} as {state} after unknown"
            ));
        }
        let turn = LinkTurn {
            run: epoch.clone(),
            seq: event.seq,
            silent: event.silent,
            failure: failure_of(event),
        };
        let change = Change {
            request_started_at: (event.turn == Turn::Running).then_some(at),
            origin: Origin {
                source: STATE_SOURCE_LINK.into(),
                detail: epoch.clone(),
                observed_at: None,
            },
            ..Change::new(state.clone(), Cause::LinkTurn(turn))
        };
        if !self.apply_state(session, change).await {
            self.logf(&format!(
                "link turn discarded: session={session} run={epoch} seq={} state={state}",
                event.seq
            ));
        }
    }

    async fn apply_rest(
        self: &Arc<Self>,
        session: &str,
        event: &TurnEvent,
        stop: &Stop,
        reports_above: bool,
    ) {
        let monitor = self.session_monitor(session);
        let left = stop.left.as_ref();
        let running = left.map(|left| &left.running[..]).unwrap_or_default();
        let chief = |monitor: &Arc<Monitor>| monitor.policy().chief_of_staff;
        if !running.is_empty() && monitor.as_ref().is_some_and(chief) {
            let now = self.clock.wall();
            return self.apply_link_turn(session, now, event).await;
        }
        let turn = LinkTurn {
            run: event.epoch.clone(),
            seq: event.seq,
            silent: reports_above,
            failure: failure_of(event),
        };
        let rested = match &monitor {
            Some(monitor) => {
                let rest = monitor.rest_link(&turn, !running.is_empty(), stop.classifies);
                rest.await
            }
            None => false,
        };
        let Some(monitor) = monitor.filter(|_| rested) else {
            return self.logf(&format!(
                "link rest discarded: session={session} run={} seq={}",
                event.epoch, event.seq
            ));
        };
        if stop.classifies {
            let stop = StopClassification {
                yielded: stop.yielded,
                running_background_tasks: running_work(running),
            };
            let started = self.clock.wall();
            let said = event.said.clone().unwrap_or_default();
            self.go_held("classifyChatRest", |_| async move {
                monitor.classify_message(&said, stop, started).await;
            });
        }
    }

    pub async fn prompt_reported(
        self: &Arc<Self>,
        from: &Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) {
        let (session, monitor) = self.reporter(from).await;
        if prompt.live {
            self.harness_reported(&session).await;
        }
        let Some(monitor) = monitor else { return };
        let mut typed = false;
        if prompt.live {
            typed = monitor.observe_prompt_submitted(Some(at)).await;
            monitor.touch(at).await;
        }
        if prompt.titles {
            let user = typed || prompt.history;
            self.life
                .go("maybeGenerateSessionTitleFromPrompt", async move {
                    monitor.title_from_prompt(&prompt.text, user).await;
                });
        }
    }

    pub async fn tool_reported(
        self: &Arc<Self>,
        session: &str,
        used: ToolUse,
    ) -> Result<(), Error> {
        self.harness_reported(session).await;
        let mut failed: Vec<String> = Vec::new();
        if !self.record_edited_files(session, used.edited_files).await {
            failed.push("edited file monitor view was not applied".into());
        }
        let session = attn_protocol::SessionID::new(session);
        for url in &used.pull_requests {
            let named = self.session_pull_request_identity(&session, &session, url);
            let recorded = match named.await {
                Ok(pull_request) => self.record_session_pull_request(&pull_request).await,
                Err(err) => Err(err),
            };
            if let Err(err) = recorded {
                failed.push(err.to_string());
            }
        }
        match failed.is_empty() {
            true => Ok(()),
            false => Err(failed.join("\n").into()),
        }
    }

    /// Whether the files were taken.
    pub async fn record_edited_files(self: &Arc<Self>, session: &str, paths: Vec<String>) -> bool {
        if paths.is_empty() {
            return true;
        }
        let now = self.clock.wall();
        if let Some(monitor) = self.session_monitor(session) {
            let away = self.away_from_home(session);
            return monitor.report_edited_files(paths, now, away).await;
        }
        let profile = self.store.session_profile_id(session).await;
        let profile = profile.unwrap_or_default();
        let store = self.store.for_profile(profile.as_str());
        for path in paths {
            let edited = FileActivity {
                profile_id: profile.to_string(),
                host: self.store.machine_id().into(),
                path: path.clone(),
                source: FILE_ACTIVITY_EDITED.into(),
                session_id: attn_protocol::SessionID::new(session),
                at: now,
            };
            store.record_file_activity(edited).await;
            self.live_doc_edited(session, &path).await;
        }
        true
    }

    async fn resume_id_reported(
        self: &Arc<Self>,
        session: &str,
        conversation: &str,
    ) -> Result<Option<Receipt>, Error> {
        let Some(monitor) = self.session_monitor(session) else {
            let moved = self
                .store
                .transition_session_resume_id(session, conversation, Vec::new());
            moved.await?;
            return Ok(None);
        };
        match monitor.observe_resume_id(conversation).await {
            (_, false) => Err("resume conversation could not be saved".into()),
            (receipt, true) => Ok(receipt.map(|receipt| -> Receipt {
                Box::new(move |ctx| Box::pin(async move { receipt.wait(&ctx).await }))
            })),
        }
    }
}

fn failure_of(event: &TurnEvent) -> String {
    let kind = event.failure.map(|kind| kind.to_string());
    kind.unwrap_or_default()
}
