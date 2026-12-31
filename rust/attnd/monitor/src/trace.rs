//! Why a session is in the state it is in: what its monitor saw, as it is told and as it is added to.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{
    CODE_AMBIGUOUS_SESSION, CODE_SESSION_NOT_FOUND, Caller, HandlerError, StateExplainArgs, Then,
    refuse,
};
use attn_harness::Error;
use attn_harness::harness::{Reporter, Turn, TurnEvent};
use attn_machine::statetrace::{DEFAULT_CAPACITY, Observation, Outcome};
use attn_protocol::{
    HookCompactionMessage, HookNotificationMessage, HookStopFailureMessage, HookTurn,
    MonitorStateTraceMessage, MonitorStateTraceResult, Session, StateExplainEntry,
    StateExplainResult,
};
use attn_rt::receive::{Recovery, within_profile};
use attn_rt::{CancelCtx, golang};
use attn_session_monitor::{
    Origin, STATE_SOURCE_HOOK_COMPACTION, STATE_SOURCE_HOOK_NOTIFY, STATE_SOURCE_HOOK_STOP_FAILURE,
    STATE_SOURCE_PERMISSION_MODE, stamped,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_base::monitor::trace::origin;
use attnd_base::sessions::session_resolve::{NotOneSession, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

fn answered(done: Result<(), Error>) -> Value {
    match done {
        Ok(()) => json!({"ok": true}),
        Err(err) => super::model_calls::refused(err.to_string()),
    }
}

pub(super) fn register(f: &mut Features) {
    f.commands.socket(
        |d: Arc<Daemon>, _, m| async move { answered(d.hook_notification(m).await) },
        within_profile(|d: &Daemon, profile, m: &HookNotificationMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, _, m| async move { answered(d.hook_stop_failure(m).await) },
        within_profile(|d: &Daemon, profile, m: &HookStopFailureMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, _, m| async move { answered(d.hook_compaction(m).await) },
        within_profile(|d: &Daemon, profile, m: &HookCompactionMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Served,
    );
    f.catalog_legacy("state explain", Daemon::run_state_explain);
}

/// An observation as it goes from the machine that runs the session to the home.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(super) struct Traced {
    source: String,
    claim: String,
    detail: String,
    cause: String,
    outcome: String,
    reason: String,
    observed_at: String,
    recorded_at: String,
    repeats: usize,
}

impl From<Observation> for Traced {
    fn from(observed: Observation) -> Traced {
        let time = |at: Option<SystemTime>| {
            at.map_or_else(
                || golang::rfc3339_nano(golang::zero_time()),
                golang::rfc3339_nano_local,
            )
        };
        Traced {
            outcome: observed.outcome.as_str().into(),
            observed_at: time(observed.observed_at),
            recorded_at: time(observed.recorded_at),
            source: observed.source,
            claim: observed.claim,
            detail: observed.detail,
            cause: observed.cause,
            reason: observed.reason,
            repeats: observed.repeats,
        }
    }
}

fn said(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

impl From<Traced> for StateExplainEntry {
    fn from(traced: Traced) -> StateExplainEntry {
        StateExplainEntry {
            source: traced.source,
            claim: traced.claim,
            outcome: traced.outcome,
            observed_at: traced.observed_at,
            recorded_at: traced.recorded_at,
            detail: said(traced.detail),
            cause: said(traced.cause),
            reason: said(traced.reason),
            repeats: i64::try_from(traced.repeats)
                .ok()
                .filter(|times| *times > 0),
        }
    }
}

fn notification_turn(turn: &HookTurn, detail: &str) -> TurnEvent {
    let (turn, detail) = match turn {
        HookTurn::Approval => (Turn::Approval, detail),
        HookTurn::PromptIdle => (Turn::PromptIdle, ""),
        HookTurn::Unknown | HookTurn::Unrecognized(_) => (Turn::Unknown, ""),
    };
    TurnEvent {
        turn,
        detail: detail.into(),
        ..TurnEvent::default()
    }
}

pub(crate) fn stop_failure_detail(error: &str, message: &str) -> String {
    match (error.trim(), message.trim()) {
        (error, "") => error.into(),
        (error, message) => format!("{error}: {message}"),
    }
}

#[methods]
impl Daemon {
    pub(crate) fn record_state_observation(&self, session: &str, observed: Observation) {
        if session.trim().is_empty() {
            return;
        }
        if let Some(monitor) = self.session_monitor(session) {
            monitor.trace(observed);
            return;
        }
        let observed = stamped(observed, self.clock.wall());
        self.logf(&observed.log_line(session));
    }

    pub(crate) fn trace_state_veto(
        &self,
        session: &str,
        origin: Origin,
        claim: &str,
        reason: &str,
    ) {
        let vetoed = Observation {
            source: origin.source,
            claim: claim.into(),
            detail: origin.detail,
            outcome: Outcome::Vetoed,
            reason: reason.into(),
            observed_at: origin.observed_at,
            ..Observation::default()
        };
        self.record_state_observation(session, vetoed);
    }

    pub(crate) fn trace_state_evidence(&self, session: &str, origin: Origin, claim: &str) {
        let observed = Observation {
            source: origin.source,
            claim: claim.into(),
            detail: origin.detail,
            outcome: Outcome::Observed,
            observed_at: origin.observed_at,
            ..Observation::default()
        };
        self.record_state_observation(session, observed);
    }

    pub(crate) fn trace_permission_mode(&self, session: &str, mode: &str) {
        let mode = mode.trim();
        if !mode.is_empty() {
            self.trace_state_evidence(session, origin(STATE_SOURCE_PERMISSION_MODE, ""), mode);
        }
    }

    pub(crate) async fn state_explain_result(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
    ) -> Result<StateExplainResult, Error> {
        let ask = MonitorStateTraceMessage {
            cmd: "monitor_state_trace".into(),
            session_id: session.id.clone(),
        };
        let answer: MonitorStateTraceResult = self.call(ctx, ask).await?;
        let recorded: Option<Vec<Traced>> = serde_json::from_str(&answer.observations)?;
        let recorded = recorded.unwrap_or_default().into_iter();
        let view = self.session_runtime_view(session.id.as_str()).await;
        let core = view.as_ref().map(|view| &view.record.core);
        let stamp = |at: Option<SystemTime>, stored: &str| {
            let at = at.map(golang::rfc3339_nano);
            said(at.unwrap_or_else(|| stored.trim().into()))
        };
        let requested = session.last_model_request_at.as_deref().unwrap_or_default();
        let requested_at = core.and_then(|core| core.last_model_request_at);
        let now = self.clock.wall();
        let (facts, _) = self.attention_facts(ctx, session, view.as_ref(), now).await;
        Ok(StateExplainResult {
            session_id: session.id.clone(),
            agent: session.agent.clone(),
            state: core
                .map_or_else(|| session.state.as_str(), |core| core.state.as_str())
                .to_owned(),
            observations: recorded.map(StateExplainEntry::from).collect(),
            capacity: DEFAULT_CAPACITY as i64,
            state_since: stamp(core.and_then(|core| core.state_since), &session.state_since),
            last_model_request_at: stamp(requested_at, requested),
            facts: Some(serde_json::to_value(&facts)?),
            verdict: self.latest_attention_verdict(session.id.as_str()),
        })
    }

    /// The open session that the caller named, when it may see it.
    pub(super) async fn live_session_of_caller(
        &self,
        named: &str,
        caller: &Caller,
    ) -> Result<Session, HandlerError> {
        let quoted = golang::quote(named);
        let unknown = || no_session(named);
        let ambiguous = |message: String| Err(refuse(CODE_AMBIGUOUS_SESSION, message).into());
        let found = self
            .resolve_live_target_session(named, &caller.profile)
            .await;
        let found = match found {
            Ok(found) => found,
            Err(NotOneSession::NotFound) => return Err(unknown()),
            Err(NotOneSession::SeveralNamed(sessions)) => {
                return ambiguous(several_named(named, &sessions));
            }
            Err(NotOneSession::Ambiguous) => {
                return ambiguous(format!(
                    "{quoted} matches more than one session; give more of the full id"
                ));
            }
            Err(NotOneSession::Failed(err)) => return Err(err.into()),
        };
        let session = self
            .store
            .across_profiles("the next line drops a session that the caller does not see")
            .session(&found.id)
            .await;
        let session = session.filter(|session| caller.sees(session.profile_id.as_str()));
        session.ok_or_else(unknown)
    }

    async fn run_state_explain(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: StateExplainArgs,
    ) -> Result<Then, HandlerError> {
        let session = self.live_session_of_caller(&args.id, &caller).await?;
        Then::answer(&self.state_explain_result(&ctx, &session).await?)
    }

    // What an agent's hooks report.

    pub(crate) async fn hook_notification(
        self: &Arc<Self>,
        m: HookNotificationMessage,
    ) -> Result<(), Error> {
        let session = self.session_in_terminal(m.id.as_str()).await;
        if m.turn.is_empty() {
            return Err("missing turn".into());
        }
        let detail = m.detail.as_deref().unwrap_or_default().trim();
        self.trace_state_evidence(
            &session,
            origin(STATE_SOURCE_HOOK_NOTIFY, detail),
            m.turn.as_str(),
        );
        let turn = notification_turn(&m.turn, detail);
        self.turn_reported(&Reporter::Terminal(m.id), self.clock.wall(), turn)
            .await;
        Ok(())
    }

    pub(crate) async fn hook_stop_failure(
        self: &Arc<Self>,
        m: HookStopFailureMessage,
    ) -> Result<(), Error> {
        let session = self.session_in_terminal(m.id.as_str()).await;
        let error = m.error_type.trim();
        if error.is_empty() {
            return Err("missing error_type".into());
        }
        let message = m.error_message.as_deref().unwrap_or_default().trim();
        let from = origin(STATE_SOURCE_HOOK_STOP_FAILURE, message);
        self.trace_state_evidence(&session, from, error);
        let failed = TurnEvent {
            turn: Turn::Failed,
            detail: stop_failure_detail(error, message),
            ..TurnEvent::default()
        };
        self.turn_reported(&Reporter::Terminal(m.id), self.clock.wall(), failed)
            .await;
        Ok(())
    }

    pub(crate) async fn hook_compaction(
        self: &Arc<Self>,
        m: HookCompactionMessage,
    ) -> Result<(), Error> {
        let session = self.session_in_terminal(m.id.as_str()).await;
        let phase = if m.active { "started" } else { "finished" };
        let trigger = m.trigger.as_deref().unwrap_or_default().trim();
        let from = origin(STATE_SOURCE_HOOK_COMPACTION, trigger);
        self.trace_state_evidence(&session, from, phase);
        self.compacting_reported(&Reporter::Terminal(m.id), m.active, trigger)
            .await;
        Ok(())
    }
}

pub(super) fn no_session(named: &str) -> HandlerError {
    let named = golang::quote(named);
    let message = format!("no session {named}; pass a name, short id, full id or unique prefix");
    refuse(CODE_SESSION_NOT_FOUND, message).into()
}
