//! Closes a session once its harness has compacted its conversation.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::setting::GARDEN_V2_ENABLED;
use attn_foundation::who::{Address, Party};
use attn_garden::garden::trim_reason;
use attn_garden::inbox::{Item, NOTICE};
use attn_harness::harness::{Compaction, CompactionResult};
use attn_protocol::{
    CompactingCloseBeginMessage, CompactingCloseCheckMessage, CompactingCloseFinishMessage,
    CompactingCloseVerdict, SessionID, SessionInputReopenedMessage,
};
use attn_rt::clock::FuncTimer;
use attn_rt::receive::PartError;
use attn_rt::{BoxFuture, CancelCtx, golang, pausepoint};
use attn_session_monitor::{Delivery, Monitor, Stage, prompt_ready};
use attn_store::SessionClose;
use parking_lot::Mutex;
use uuid::Uuid;

use super::agent_close::RULE_SELF;
use super::home_reports::Unanswered;
use crate::daemon::{Daemon, Features, Nothing};
use crate::pausepoints::{COMPACTING_CLOSE_FINISHING, COMPACTING_CLOSE_PLACING};

const COMPACT_OUTCOME_TRIPWIRE_TIMER: &str = "compact-outcome-tripwire";
const COMPACT_OUTCOME_TRIPWIRE: Duration = Duration::from_secs(10 * 60);

const SESSION_GONE: &str = "the session it was asked in is gone";

pub fn register(f: &mut Features) {
    let commands = &mut f.commands;
    commands.machine(false, |d: Arc<Daemon>, _, m| async move {
        d.begin_compacting_close(m).await?;
        Ok(Nothing {})
    });
    commands.machine(true, |d: Arc<Daemon>, ctx, m| async move {
        d.check_compacting_close(&ctx, m).await
    });
    commands.machine(false, |d: Arc<Daemon>, ctx, m| async move {
        d.finish_compacting_close(&ctx, m).await
    });
    commands.machine(
        false,
        |d: Arc<Daemon>, _, m: SessionInputReopenedMessage| async move {
            d.kick_session_inbox_addresses(m.session_id);
            Ok(Nothing {})
        },
    );
}

/// How a compact ended.
#[derive(Default)]
pub struct CompactOutcome {
    /// Why it did not run, or the empty string.
    pub failed: String,
    /// Whether the harness could not tell if the turn had ended.
    pub turn_unknown: bool,
}

/// The conversation of a plugin's run that a compact went to.
#[derive(Clone, PartialEq, Eq)]
pub struct PluginCompactTarget {
    pub plugin: String,
    pub run: String,
    pub conversation: String,
}

/// The sessions of this machine that close once they are compacted.
#[derive(Default)]
pub struct Compactions(Mutex<HashMap<SessionID, Pending>>);

/// What was asked. It is the identity of the close: a later one of the same session has its own.
struct Asked {
    session: SessionID,
    monitor: Arc<Monitor>,
    reason: String,
    waiting: Option<Vec<String>>,
    key: String,
}

struct Pending {
    asked: Arc<Asked>,
    /// Counts the returns to Waiting. It is a part of the compact's id, so a late report of an earlier one names another.
    retries: u32,
    state: State,
    /// The harness said that a turn runs, before the placing ended.
    busy: bool,
    outcome: Option<CompactOutcome>,
    plugin_target: Option<PluginCompactTarget>,
}

enum State {
    /// Until the session's turn changes.
    Waiting,
    Placing {
        /// The turn changed meanwhile.
        again: bool,
    },
    /// Until the harness reports, or the timer fires.
    Placed(#[expect(dead_code, reason = "dropping it stops the timer")] FuncTimer),
}

/// What follows when the harness has answered a placing.
enum Next {
    Nothing,
    PlaceAgain,
    Deferred,
    WaitForTurnEnd { failed: Option<String>, kick: bool },
    Close(CompactOutcome),
}

impl Pending {
    fn compact(&self) -> Delivery {
        Delivery::compacting(&format!("{}-{}", self.asked.key, self.retries))
    }

    fn wait_for_turn_end(&mut self) {
        self.state = State::Waiting;
        self.busy = false;
        self.outcome = None;
        self.plugin_target = None;
        self.retries += 1;
    }
}

impl Compactions {
    /// None when the session already closes after its compact.
    fn begin(&self, asked: Asked) -> Option<Arc<Asked>> {
        let mut all = self.0.lock();
        let current = all.get(&asked.session);
        if current.is_some_and(|current| Arc::ptr_eq(&current.asked.monitor, &asked.monitor)) {
            return None;
        }
        let asked = Arc::new(asked);
        let pending = Pending {
            asked: asked.clone(),
            retries: 0,
            state: State::Placing { again: false },
            busy: false,
            outcome: None,
            plugin_target: None,
        };
        all.insert(asked.session.clone(), pending);
        Some(asked)
    }

    fn of<R>(&self, asked: &Arc<Asked>, with: impl FnOnce(&mut Pending) -> R) -> Option<R> {
        let mut all = self.0.lock();
        let current = all.get_mut(&asked.session);
        current
            .filter(|current| Arc::ptr_eq(&current.asked, asked))
            .map(with)
    }

    /// Whoever takes it is the only one that closes the session.
    fn take(&self, asked: &Arc<Asked>) -> Option<Pending> {
        let mut all = self.0.lock();
        let current = all.get(&asked.session)?;
        Arc::ptr_eq(&current.asked, asked).then(|| all.remove(&asked.session))?
    }

    fn take_unreported(&self, asked: &Arc<Asked>) -> bool {
        let mut all = self.0.lock();
        let current = all.get(&asked.session);
        let current = current.filter(|current| Arc::ptr_eq(&current.asked, asked));
        let unreported = current.is_some_and(|current| current.outcome.is_none());
        if unreported {
            all.remove(&asked.session);
        }
        unreported
    }

    pub fn forget(&self, session: &str) {
        self.0.lock().remove(session);
    }

    /// Some when the caller has to place the compact.
    fn kick(&self, session: &str) -> Option<Arc<Asked>> {
        let mut all = self.0.lock();
        let pending = all.get_mut(session)?;
        match &mut pending.state {
            State::Placed(_) => None,
            State::Placing { again } => {
                *again = true;
                None
            }
            waiting => {
                *waiting = State::Placing { again: false };
                Some(pending.asked.clone())
            }
        }
    }

    fn placed(
        &self,
        asked: &Arc<Asked>,
        stage: Stage,
        why: &str,
        turn_ended: bool,
        tripwire: impl FnOnce() -> FuncTimer,
    ) -> Next {
        let mut all = self.0.lock();
        let current = all.get_mut(&asked.session);
        let Some(pending) = current.filter(|current| Arc::ptr_eq(&current.asked, asked)) else {
            return Next::Nothing;
        };
        let again = matches!(pending.state, State::Placing { again: true });
        match stage {
            Stage::Deferred if again => {
                pending.state = State::Placing { again: false };
                return Next::PlaceAgain;
            }
            Stage::Deferred => {
                pending.state = State::Waiting;
                return Next::Deferred;
            }
            Stage::Failed => {
                pending.outcome.get_or_insert_with(|| CompactOutcome {
                    failed: why.into(),
                    turn_unknown: true,
                });
            }
            Stage::Placed => {}
        }
        let outcome = pending.outcome.as_ref();
        let failed_mid_turn = outcome.filter(|outcome| outcome.turn_unknown && !turn_ended);
        if pending.busy || failed_mid_turn.is_some() {
            let failed = failed_mid_turn.map(|outcome| outcome.failed.clone());
            pending.wait_for_turn_end();
            return Next::WaitForTurnEnd {
                failed,
                kick: again,
            };
        }
        match pending.outcome.take() {
            Some(outcome) => {
                all.remove(&asked.session);
                Next::Close(outcome)
            }
            None => {
                pending.state = State::Placed(tripwire());
                Next::Nothing
            }
        }
    }

    fn with_input<'a>(
        all: &'a mut HashMap<SessionID, Pending>,
        session: &str,
        input: &str,
    ) -> Option<&'a mut Pending> {
        let pending = all.get_mut(session)?;
        (pending.compact().id.to_string() == input).then_some(pending)
    }

    /// The close to carry out, when the placing has ended.
    fn report(
        &self,
        session: &str,
        input: &str,
        outcome: CompactOutcome,
    ) -> Option<(Arc<Asked>, CompactOutcome)> {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input)?;
        if pending.outcome.is_some() {
            return None;
        }
        if !matches!(pending.state, State::Placed(_)) {
            pending.outcome = Some(outcome);
            return None;
        }
        let taken = all.remove(session)?;
        Some((taken.asked, outcome))
    }

    /// Whether a compact of this id waits for its outcome, and the close whose input opens again.
    fn busy(&self, session: &str, input: &str) -> (bool, Option<Arc<Asked>>) {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input);
        let Some(pending) = pending.filter(|pending| pending.outcome.is_none()) else {
            return (false, None);
        };
        if !matches!(pending.state, State::Placed(_)) {
            pending.busy = true;
            return (true, None);
        }
        pending.wait_for_turn_end();
        (true, Some(pending.asked.clone()))
    }

    pub fn bind_plugin(&self, session: &str, input: &str, target: &PluginCompactTarget) -> bool {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input);
        pending
            .map(|pending| pending.plugin_target = Some(target.clone()))
            .is_some()
    }

    pub fn unbind_plugin(&self, session: &str, input: &str, target: &PluginCompactTarget) {
        let mut all = self.0.lock();
        if let Some(pending) = Compactions::with_input(&mut all, session, input) {
            pending.plugin_target.take_if(|bound| bound == target);
        }
    }

    pub fn plugin_matches(&self, session: &str, input: &str, target: &PluginCompactTarget) -> bool {
        let mut all = self.0.lock();
        let pending = Compactions::with_input(&mut all, session, input);
        let bound = pending.and_then(|pending| pending.plugin_target.as_ref());
        bound == Some(target) && !target.run.is_empty()
    }
}

fn verdict(stays_open: Result<(), String>) -> CompactingCloseVerdict {
    CompactingCloseVerdict {
        stays_open: stays_open.err(),
    }
}

impl Daemon {
    async fn begin_compacting_close(
        self: &Arc<Self>,
        m: CompactingCloseBeginMessage,
    ) -> Result<(), PartError> {
        let session = m.session_id;
        let monitor = self
            .session_monitor(&session)
            .ok_or_else(|| format!("session {session}: no monitor runs it"))?;
        let asked = Asked {
            key: format!("{session}-{}", Uuid::new_v4()),
            session: session.clone(),
            monitor,
            reason: m.reason,
            waiting: m.waiting,
        };
        let Some(asked) = self.conversations.compactions.begin(asked) else {
            self.logf(&format!(
                "compacting close: session {session} already closes after its compact"
            ));
            return Ok(());
        };
        self.logf(&format!(
            "compacting close: session {session} closes after this turn, once its conversation is compacted: {}",
            asked.reason
        ));
        self.place_compacting_close(asked).await;
        Ok(())
    }

    /// Places the compact of a session that waits for the end of its turn.
    pub fn kick_compacting_close(self: &Arc<Self>, session: &str) {
        let Some(asked) = self.conversations.compactions.kick(session) else {
            return;
        };
        let (d, placed) = (self.clone(), asked.clone());
        let place = async move { d.place_compacting_close(placed).await };
        if !self.life.go("compactingClose", place) {
            let compactions = &self.conversations.compactions;
            compactions.of(&asked, |pending| pending.state = State::Waiting);
        }
    }

    /// Boxed, because it ends in a kick, which places again.
    fn place_compacting_close(self: &Arc<Self>, asked: Arc<Asked>) -> BoxFuture<()> {
        let d = self.clone();
        Box::pin(async move {
            let compactions = &d.conversations.compactions;
            let session = &asked.session;
            loop {
                if let Err(why) = d.compacting_close_holds(&asked).await {
                    compactions.take(&asked);
                    return d.logf(&format!(
                        "compacting close: session {session} stays open: {why}"
                    ));
                }
                pausepoint::at(COMPACTING_CLOSE_PLACING).await;
                let Some(compact) = compactions.of(&asked, |pending| pending.compact()) else {
                    return;
                };
                let placed = d
                    .place_delivery(&CancelCtx::background(), session, &compact)
                    .await;
                let stage = placed.stage;
                let why = placed.err.map(|err| err.to_string()).unwrap_or_default();
                let turn_ended = d.turn_has_ended(session).await;
                let next = compactions.placed(&asked, stage, &why, turn_ended, || {
                    d.compact_outcome_tripwire(&asked)
                });
                match next {
                    Next::PlaceAgain => continue,
                    Next::Nothing => {}
                    Next::Deferred => d.logf(&format!(
                        "compacting close: the compact of session {session} waits: {}",
                        why
                    )),
                    Next::WaitForTurnEnd { failed, kick } => {
                        if let Some(failed) = failed {
                            d.logf(&format!(
                                "compacting close: the compact of session {session} failed before its harness could tell whether the turn had ended, so it waits for the turn's end: {failed}"
                            ));
                        }
                        d.reopen_compacting_close_input(&asked);
                        if kick {
                            d.kick_compacting_close(session);
                        }
                    }
                    Next::Close(outcome) => d.close_after_compact(&asked, outcome).await,
                }
                return;
            }
        })
    }

    async fn turn_has_ended(self: &Arc<Self>, session: &str) -> bool {
        let view = self.session_runtime_view(session).await;
        view.is_some_and(|view| prompt_ready(&view.state.state, &view.state.reason))
    }

    fn compact_outcome_tripwire(self: &Arc<Self>, asked: &Arc<Asked>) -> FuncTimer {
        let (d, asked) = (self.clone(), asked.clone());
        let missing = move || -> BoxFuture<()> {
            Box::pin(async move { d.compact_outcome_missing(&asked).await })
        };
        self.life.after_func(
            &self.clock,
            COMPACT_OUTCOME_TRIPWIRE_TIMER,
            COMPACT_OUTCOME_TRIPWIRE,
            missing,
        )
    }

    async fn compact_outcome_missing(self: &Arc<Self>, asked: &Arc<Asked>) {
        if !self.conversations.compactions.take_unreported(asked) {
            return;
        }
        let limit = golang::duration_string(COMPACT_OUTCOME_TRIPWIRE);
        let outcome = CompactOutcome {
            failed: format!("compact_outcome_tripwire={limit} passed with no outcome"),
            turn_unknown: false,
        };
        self.close_after_compact(asked, outcome).await;
    }

    /// Takes what a harness says of a compact.
    pub fn compaction_reported(self: &Arc<Self>, session: &str, compaction: Compaction) {
        let Compaction {
            input,
            result,
            reason,
            turn_unknown,
        } = compaction;
        match result {
            CompactionResult::Ready => self.kick_compacting_close(session),
            CompactionResult::Busy => self.retry_compact_after_busy(session, &input, &reason),
            CompactionResult::Failed => {
                let failed = CompactOutcome {
                    failed: reason,
                    turn_unknown,
                };
                self.report_compact_outcome(session, &input, failed);
            }
            CompactionResult::Compacted => {
                self.report_compact_outcome(session, &input, CompactOutcome::default());
            }
        }
    }

    fn report_compact_outcome(
        self: &Arc<Self>,
        session: &str,
        input: &str,
        outcome: CompactOutcome,
    ) {
        let compactions = &self.conversations.compactions;
        if let Some((asked, outcome)) = compactions.report(session, input, outcome) {
            let d = self.clone();
            self.life.go("compactingClose", async move {
                d.close_after_compact(&asked, outcome).await;
            });
        }
    }

    /// Takes from a harness that a turn ran when the compact came.
    fn retry_compact_after_busy(self: &Arc<Self>, session: &str, input: &str, why: &str) {
        let (pending, reopens) = self.conversations.compactions.busy(session, input);
        if pending {
            self.logf(&format!(
                "compacting close: the compact of session {session} met a running turn and waits for its end: {why}"
            ));
        }
        if let Some(asked) = reopens {
            self.reopen_compacting_close_input(&asked);
        }
    }

    fn reopen_compacting_close_input(self: &Arc<Self>, asked: &Asked) {
        asked.monitor.reopen_input();
        let reopened = SessionInputReopenedMessage {
            session_id: asked.session.clone(),
            ..SessionInputReopenedMessage::default()
        };
        self.enqueue_home_report(reopened, None);
    }

    /// Whether the close still holds, at the home and here.
    async fn compacting_close_holds(self: &Arc<Self>, asked: &Asked) -> Result<(), String> {
        let check = CompactingCloseCheckMessage {
            session_id: asked.session.clone(),
            waiting: asked.waiting.clone(),
            ..CompactingCloseCheckMessage::default()
        };
        let verdict = self.call_home::<_, CompactingCloseVerdict>(self.life.ctx(), check);
        let verdict = verdict.await.map_err(|err| err.to_string())?;
        verdict
            .stays_open
            .filter(|why| !why.is_empty())
            .map_or(Ok(()), Err)?;
        self.compacting_close_holds_here(asked)
    }

    fn compacting_close_holds_here(&self, asked: &Asked) -> Result<(), String> {
        let current = self.session_monitor(&asked.session);
        match current.is_some_and(|current| Arc::ptr_eq(&current, &asked.monitor)) {
            true => Ok(()),
            false => Err(SESSION_GONE.into()),
        }
    }

    async fn compacting_close_holds_at_home(
        &self,
        session: &str,
        waiting: &[String],
    ) -> Result<(), String> {
        if self.store.session(session).await.is_none() {
            return Err(SESSION_GONE.into());
        }
        let tender = Some(Party::session(session));
        for seed in waiting {
            let wait = self.store.seed_wait(seed).await.ok().flatten();
            if !wait.is_some_and(|wait| wait.open() && wait.tender == tender) {
                return Err(format!(
                    "the wait of {seed} ended after the close was asked"
                ));
            }
        }
        Ok(())
    }

    async fn close_after_compact(self: &Arc<Self>, asked: &Asked, outcome: CompactOutcome) {
        if let Err(why) = self.ask_home_to_close(asked, outcome).await {
            self.logf(&format!(
                "compacting close: session {} stays open after its compact: {why}",
                asked.session
            ));
            self.reopen_compacting_close_input(asked);
        }
    }

    /// Why the session stays open. A daemon that stops leaves it as it is.
    async fn ask_home_to_close(
        self: &Arc<Self>,
        asked: &Asked,
        outcome: CompactOutcome,
    ) -> Result<(), String> {
        self.compacting_close_holds_here(asked)?;
        let reason = match outcome.failed.as_str() {
            "" => asked.reason.clone(),
            failed => trim_reason(&format!(
                "{} (the compact did not run: {failed})",
                asked.reason
            )),
        };
        let finish = CompactingCloseFinishMessage {
            session_id: asked.session.clone(),
            reason,
            waiting: asked.waiting.clone(),
            ..CompactingCloseFinishMessage::default()
        };
        let answered = self.call_home::<_, CompactingCloseVerdict>(self.life.ctx(), finish);
        match answered.await {
            Ok(verdict) => verdict
                .stays_open
                .filter(|why| !why.is_empty())
                .map_or(Ok(()), Err),
            Err(Unanswered::Stopping) => Ok(()),
            Err(Unanswered::Refused(err)) => Err(err.to_string()),
        }
    }

    /// Refuses another machine than the one that runs the session.
    async fn require_running_machine(
        &self,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<(), PartError> {
        match self.origin_of(ctx) {
            Some(from) if self.session_host(session).await != from.host => {
                Err(format!("session {session} does not run on {}", from.name).into())
            }
            _ => Ok(()),
        }
    }

    async fn check_compacting_close(
        &self,
        ctx: &CancelCtx,
        m: CompactingCloseCheckMessage,
    ) -> Result<CompactingCloseVerdict, PartError> {
        self.require_running_machine(ctx, &m.session_id).await?;
        let waiting = m.waiting.unwrap_or_default();
        let holds = self.compacting_close_holds_at_home(&m.session_id, &waiting);
        Ok(verdict(holds.await))
    }

    async fn finish_compacting_close(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: CompactingCloseFinishMessage,
    ) -> Result<CompactingCloseVerdict, PartError> {
        self.require_running_machine(ctx, &m.session_id).await?;
        Ok(verdict(self.close_compacted(m).await))
    }

    async fn close_compacted(
        self: &Arc<Self>,
        m: CompactingCloseFinishMessage,
    ) -> Result<(), String> {
        let waiting = m.waiting.unwrap_or_default();
        self.compacting_close_holds_at_home(&m.session_id, &waiting)
            .await?;
        let target = self.store.session(&m.session_id).await;
        let target = target.ok_or(SESSION_GONE)?;
        pausepoint::at(COMPACTING_CLOSE_FINISHING).await;
        let refused = async {
            if !waiting.is_empty() {
                let unread = self.refuse_unread_wakes(&target, None).await;
                unread.map_err(|err| err.to_string())?;
            }
            let stranding = self.refuse_stranding_self_close(&target.id).await;
            stranding.map_err(|err| err.to_string())?;
            if self.is_on(&GARDEN_V2_ENABLED) {
                let growing = self.refuse_growing_seeds_self_close(&target, "").await;
                growing.map_err(|err| err.to_string())?;
            }
            Ok::<_, String>(())
        };
        if let Err(refused) = refused.await {
            self.tell_deferred_close_stays_open(&target.id, &refused)
                .await;
            return Err(refused);
        }
        let closed = SessionClose {
            by: Some(Party::session(&target.id).actor()),
            reason: m.reason.clone(),
            ..SessionClose::default()
        };
        let running = |err| format!("it is still running: {err}");
        let teardown = self.prepare_session_teardown(&target.id).await;
        let teardown = teardown.map_err(running)?;
        let teardown = self.commit_session_close(teardown, closed, None).await;
        let teardown = teardown.map_err(running)?;
        self.logf(&format!(
            "agent close: session {} closes itself after its compact: {}",
            target.id, m.reason
        ));
        self.note_close_on_tended_seeds(&target, &target, RULE_SELF, &m.reason)
            .await;
        self.terminate_session_async(teardown, libc::SIGTERM).await;
        Ok(())
    }

    async fn tell_deferred_close_stays_open(self: &Arc<Self>, session: &str, refused: &str) {
        let told = Item {
            to: Address::session(session),
            kind: NOTICE.into(),
            text: format!(
                "The close that waited for your compact did not happen, so this session stays open: {refused}"
            ),
            id: Uuid::new_v4().to_string(),
            source: String::new(),
            key: String::new(),
            hint: String::new(),
            notice: None,
        };
        if let Err(err) = self.send_to_inbox(told).await {
            self.logf(&format!(
                "compacting close: telling {session} why it stays open: {err}"
            ));
        }
    }
}
