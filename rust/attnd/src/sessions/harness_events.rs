//! What the harnesses report, given to the monitor of the session that the report is about.

use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::harness::{
    Adoption, Choice, Compaction, Events, ModelCall, Move, Prompt, Reach, Receipt, Reporter, Stop,
    ToolUse, Turn, TurnEvent, TurnUse,
};
use attn_protocol::{
    ClaudeModReachReportMessage, InboxRingRecord, InboxRingSettleMessage, PeerTurn,
};
use attn_rt::bus::Event;
use attn_session_monitor::{Cause, Change, LinkTurn, Monitor, Origin, StopClassification};
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity};
use attn_terminals::pty;
use attn_transcript::sessioncost::Observation;
use futures_util::future::BoxFuture;

use super::hooks::FIRST_POLL_MISSED;
use super::stop_terminality::running_work;
use crate::agents::PLACED;
use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_ASSISTANT_WINDOW_CHANGED;

const RETURNED: &str = "returned";
const CHANGED: &str = "changed";

const STATE_SOURCE_LINK: &str = "link";

const WORKING: &str = "working";
const WAITING_INPUT: &str = "waiting_input";
const IDLE: &str = "idle";
const UNKNOWN: &str = "unknown";
const PENDING_APPROVAL: &str = "pending_approval";

/// The state of a turn that a run reports under its own number. Empty for a turn that no run reports so.
fn fenced_state(turn: Turn) -> &'static str {
    match turn {
        Turn::Unknown => UNKNOWN,
        Turn::Running => WORKING,
        Turn::Approval => PENDING_APPROVAL,
        Turn::Question => WAITING_INPUT,
        Turn::Ended | Turn::Failed => IDLE,
        Turn::PromptIdle | Turn::Aborted => "",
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

pub struct HarnessEvents {
    daemon: Weak<Daemon>,
}

impl HarnessEvents {
    pub fn new(daemon: Weak<Daemon>) -> HarnessEvents {
        HarnessEvents { daemon }
    }

    fn d(&self) -> Arc<Daemon> {
        let daemon = self.daemon.upgrade();
        daemon.expect("a harness reports while its daemon runs")
    }
}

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
                let session = self.session_in_terminal(terminal).await;
                let monitor = self.monitor_in_terminal(terminal, &session).await;
                (session, monitor)
            }
            Reporter::Session(session) => (session.clone(), self.session_monitor(session)),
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
        match event.turn {
            turn if event.status => {
                monitor.record_server_status(program_status(turn), at).await;
            }
            Turn::Running => {
                monitor.record_bracket(WORKING).await;
                monitor.report_step(at).await;
            }
            Turn::Approval => monitor.record_approval(&event.detail).await,
            Turn::Question => monitor.record_bracket(WAITING_INPUT).await,
            Turn::PromptIdle => monitor.record_prompt_idle().await,
            Turn::Aborted => {
                let aborted = monitor.record_turn_aborted(&event.detail, Some(at), Some(at));
                aborted.await;
            }
            Turn::Failed => monitor.record_stop_failure(&event.detail, "").await,
            Turn::Ended => match &event.stop {
                None => monitor.record_bracket(IDLE).await,
                Some(stop) => {
                    if let Some(left) = &stop.left {
                        monitor.record_background_reported().await;
                        let running = !left.running.is_empty();
                        monitor.record_stop_facts(running, left.pending_cron).await;
                    }
                    if !stop.yielded {
                        monitor.record_turn_ended(stop.classifies).await;
                    }
                }
            },
            Turn::Unknown => {}
        }
        if event.completion != 0 {
            monitor.record_server_completion(event.completion);
        }
        if let Some(said) = event.said.filter(|_| event.status) {
            self.go_held("classifyServerAnswer", |_| async move {
                let stop = StopClassification::default();
                monitor.classify_message(&said, stop).await;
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

    async fn apply_fenced_turn(self: &Arc<Self>, session: &str, at: SystemTime, event: TurnEvent) {
        match event.stop {
            Some(ref stop) => self.apply_rest(session, &event, stop).await,
            None => self.apply_link_turn(session, at, &event).await,
        }
    }

    async fn apply_link_turn(self: &Arc<Self>, session: &str, at: SystemTime, event: &TurnEvent) {
        let monitor = self.session_monitor(session);
        let bot = || monitor.is_some_and(|monitor| monitor.policy().bot);
        let state = match event.turn {
            Turn::Failed if bot() => WAITING_INPUT,
            turn => fenced_state(turn),
        };
        let epoch = &event.epoch;
        if event.restated {
            let row = self.store.session(session).await;
            if row.is_none_or(|row| row.state != UNKNOWN) {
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
        };
        let change = Change {
            request_started_at: (event.turn == Turn::Running).then_some(at),
            origin: Origin {
                source: STATE_SOURCE_LINK.into(),
                detail: epoch.clone(),
                observed_at: None,
            },
            ..Change::new(state, Cause::LinkTurn(turn))
        };
        if !self.apply_state(session, change).await {
            self.logf(&format!(
                "link turn discarded: session={session} run={epoch} seq={} state={state}",
                event.seq
            ));
        }
    }

    async fn apply_rest(self: &Arc<Self>, session: &str, event: &TurnEvent, stop: &Stop) {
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
            silent: false,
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
            let said = event.said.clone().unwrap_or_default();
            self.go_held("classifyChatRest", |_| async move {
                monitor.classify_message(&said, stop).await;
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
        let session = session.to_string();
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
        for path in paths {
            let edited = FileActivity {
                profile_id: profile.clone(),
                host: self.store.machine_id().into(),
                path: path.clone(),
                source: FILE_ACTIVITY_EDITED.into(),
                session_id: session.into(),
                at: now,
            };
            self.store.record_file_activity(edited).await;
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

/// A receipt of something that was refused.
pub fn refused(err: Error) -> Receipt {
    Box::new(move |_| Box::pin(async move { Err(err) }))
}

impl Events for HarnessEvents {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().turn_reported(from, at, event).await })
    }

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().compacting_reported(from, active, trigger).await })
    }

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().prompt_reported(from, at, prompt).await })
    }

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.d().tool_reported(session, used).await })
    }

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(session) {
                monitor
                    .report_server_usage(source, root, observations)
                    .await;
            }
        })
    }

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().report_linked_files(session, text).await })
    }

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            d.harness_reported(session).await;
            let replied = Event::new(SESSION_ASSISTANT_WINDOW_CHANGED, session);
            #[expect(
                clippy::disallowed_methods,
                reason = "it tells of a reply, not of a store write"
            )]
            d.publish_facts(vec![replied]).await;
        })
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(monitor) = self.d().session_monitor(session) {
                monitor.report_harness_title(title).await;
            }
        })
    }

    fn moved<'a>(&'a self, from: &'a Reporter, to: Move) -> BoxFuture<'a, Option<Receipt>> {
        Box::pin(async move {
            let d = self.d();
            let moved = match from {
                Reporter::Terminal(terminal) => d.conversation_moved(terminal, to).await,
                Reporter::Session(session) => d.resume_id_reported(session, &to.conversation).await,
            };
            moved.unwrap_or_else(|err| Some(refused(err)))
        })
    }

    fn adopted(&self, adoption: Adoption) -> BoxFuture<'_, Option<Receipt>> {
        Box::pin(async move { self.d().adopt_server_conversation(adoption).await })
    }

    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().compaction_reported(session, compaction) })
    }

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().model_called(session, at, call).await })
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().return_input(session, id, text, turn) })
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            let settled = InboxRingSettleMessage {
                delivery_id: delivery.into(),
                outcome: if placed { PLACED } else { RETURNED }.into(),
                ring,
                taken_as,
                ..InboxRingSettleMessage::default()
            };
            d.enqueue_home_report(settled, Some(done));
        })
    }

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let d = self.d();
            let missed_poll = !reach.up && !reach.reason.is_empty();
            let mut report = ClaudeModReachReportMessage {
                session_id: session.into(),
                change: CHANGED.into(),
                ..ClaudeModReachReportMessage::default()
            };
            if missed_poll {
                report.change = FIRST_POLL_MISSED.into();
                report.reason = Some(reach.reason);
            }
            d.enqueue_home_report(report, None);
            if missed_poll {
                return;
            }
            d.place_returned(session);
            if !reach.up {
                d.kick_compacting_close(session);
            }
        })
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().place_returned(session) })
    }

    fn left<'a>(&'a self, session: &'a str, to: Choice) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.d().chat_left(session, to) })
    }
}
