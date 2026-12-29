//! What a session's monitor starts from when its terminal outlived the daemon.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use attn_harness::harness::{Kind, Signals, StateAuthority};
use attn_harness::sessionstate::{Claim, Observation, Source};
use attn_protocol::Session;
use attn_protocol::go_values::{
    STATE_IDLE, STATE_LAUNCHING, STATE_PENDING_APPROVAL, STATE_WAITING_INPUT,
};
use attn_rt::golang;
use attn_session_monitor::{
    Cause, Change, Evidence, RESOLVER_OWNED_STATES, classifier_verdict, program_status_claim,
    pty_evidence,
};
use attn_terminals::pty;
use attn_terminals::ptybackend::SessionInfo;

use crate::prelude::*;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const HEARTBEAT_SETTLED: &str = "not_busy";

const STATE_SCHEDULED: &str = "scheduled";

type Seed = Box<dyn FnOnce(&mut Evidence) + Send>;

fn state_since(session: &Session) -> Option<SystemTime> {
    golang::parse_rfc3339(&session.state_since)
}

/// The state that the running terminal itself says. None when it says nothing that counts.
pub fn recovered_state(info: &SessionInfo, signals: &Signals) -> Option<&'static str> {
    if !info.running {
        return Some(STATE_IDLE);
    }
    if signals.forgets_recovered_claim {
        return None;
    }
    [STATE_WAITING_INPUT, STATE_PENDING_APPROVAL]
        .into_iter()
        .find(|state| *state == info.state)
}

fn at_rest(signal: &pty::Observation) -> bool {
    match &*signal.source {
        pty::SOURCE_HEARTBEAT => signal.claim == HEARTBEAT_SETTLED,
        pty::SOURCE_PROGRAM_STATUS => program_status_claim(&signal.claim) == Some(Claim::Settled),
        _ => false,
    }
}

fn record_claims(signal: &pty::Observation, wait: Claim) -> bool {
    if signal.source != pty::SOURCE_PROGRAM_STATUS {
        return false;
    }
    let Some(recorded) = program_status_claim(&signal.claim) else {
        return false;
    };
    recorded == wait
        || matches!(
            (recorded, wait),
            (Claim::StopFailed, Claim::NeedsInput) | (Claim::NeedsInput, Claim::ApprovalPending)
        )
}

/// The question that the session was left with, unless its terminal says something newer. A question in the agent's last
/// reply is still open once the terminal is at rest, so it stands as the verdict on that reply too.
fn recovered_harness_edge(session: &Session, info: &SessionInfo) -> Option<(Seed, SystemTime)> {
    let claim = match &*session.state {
        STATE_PENDING_APPROVAL => Claim::ApprovalPending,
        STATE_WAITING_INPUT => Claim::NeedsInput,
        _ => return None,
    };
    let concluded_at = state_since(session)?;
    if let Some(signal) = &info.last_signal
        && (record_claims(signal, claim) || (!at_rest(signal) && signal.at > concluded_at))
    {
        return None;
    }
    let replied = session.conversation_started.unwrap_or_default();
    let verdict = classifier_verdict(&session.state, concluded_at).filter(|_| replied);
    let edge = move |e: &mut Evidence| {
        let event = e.conversation.last_harness_event.as_ref();
        let newest = e
            .conversation
            .turn_since
            .max(event.map(|event| event.observed_at));
        if newest > Some(concluded_at) {
            return;
        }
        e.conversation.last_harness_event = Some(Observation {
            source: Source::HarnessEvent,
            claim,
            detail: "recovered from persisted state".into(),
            observed_at: concluded_at,
        });
        e.conversation.last_classifier = verdict;
        e.conversation.turn_ever_opened = true;
    };
    Some((Box::new(edge), concluded_at))
}

#[methods]
impl Daemon {
    /// Starts the monitor of a session whose terminal runs. True when that gave the session another state.
    pub async fn resume_monitor(self: &Arc<Self>, session: &Session, live: LiveTerminal) -> bool {
        let id = &*session.id;
        let monitor = self.start_session_monitor(id).await;
        self.touch_session(id).await;
        let Some(monitor) = monitor else {
            return false;
        };
        let state = &*session.state;
        let asks_for_trust =
            state == STATE_WAITING_INPUT && !session.conversation_started.unwrap_or_default();
        if asks_for_trust
            && monitor
                .resume_at_folder_trust_question(&session.agent, &live.terminal)
                .await
        {
            return false;
        }
        let Some(info) = live.info.filter(|_| state != STATE_SCHEDULED) else {
            return false;
        };
        let kind = Kind::read(&session.kind).unwrap_or(Kind::Terminal);
        let by_harness =
            self.signals_of(&session.agent, kind).state_authority == StateAuthority::ByHarness;
        let waits = [STATE_WAITING_INPUT, STATE_PENDING_APPROVAL].contains(&state);
        if (by_harness || waits) && !self.store.agent_driver_run(id).await.run_id.is_empty() {
            return false;
        }
        let signals = self.signals_of(&info.agent, Kind::Terminal);
        let mut next = recovered_state(&info, &signals);
        if next.is_none() && !RESOLVER_OWNED_STATES.contains(&state) {
            next = Some(STATE_LAUNCHING);
        }
        let next = next.filter(|next| *next != state);
        if let Some(next) = next {
            self.apply_state(id, Change::new(next, Cause::StartupRecovery))
                .await;
        }
        self.seed_recovered_evidence(session, &info).await;
        next.is_some()
    }

    async fn seed_recovered_evidence(self: &Arc<Self>, session: &Session, info: &SessionInfo) {
        let id = &*session.id;
        let Some(monitor) = self.session_monitor(id) else {
            return;
        };
        if let Some(since) = state_since(session) {
            let turn_since = |e: &mut Evidence| {
                e.conversation.turn_since = e.conversation.turn_since.max(Some(since));
            };
            monitor.update_evidence(|_| false, turn_since).await;
        }
        let mut seeds: Vec<Seed> = Vec::new();
        let mut at = None;
        if let Some(route) = self.recovered_approval_route(id).await {
            let in_loop = route.reviewer_in_loop();
            seeds.push(Box::new(move |e| e.terminal.reviewer_in_loop = in_loop));
            at = Some(self.clock.wall());
        }
        if let Some(mut signal) = info.last_signal.clone() {
            if signal.at == UNIX_EPOCH {
                signal.at = self.clock.wall();
            }
            if let Some(evidence) = pty_evidence(&signal) {
                seeds.push(Box::new(evidence));
                at = Some(signal.at);
            }
        }
        if let Some((edge, concluded_at)) = recovered_harness_edge(session, info) {
            seeds.push(edge);
            at = Some(concluded_at);
        }
        let Some(at) = at else { return };
        let seed = |e: &mut Evidence| {
            for seed in seeds {
                seed(e);
            }
        };
        monitor.record_evidence(at, seed).await;
    }
}
