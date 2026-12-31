//! What a session's monitor starts from when its terminal outlived the daemon.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use attn_harness::harness::{Kind, Signals, StateAuthority};
use attn_harness::runtime::VerdictClaim;
use attn_harness::sessionstate::{Claim, Observation, Source};
use attn_protocol::{Session, SessionState};
use attn_rt::golang;
use attn_session_monitor::{
    Evidence, Monitor, RESOLVER_OWNED_STATES, program_status_claim, pty_evidence,
};
use attn_terminals::pty;
use attn_terminals::ptybackend::SessionInfo;

use crate::prelude::*;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const HEARTBEAT_SETTLED: &str = "not_busy";

type Seed = Box<dyn FnOnce(&mut Evidence) + Send>;

struct Recovered<'a> {
    state: &'a SessionState,
    since: Option<SystemTime>,
    reviewer_in_loop: Option<bool>,
    mark_turn_opened: bool,
}

fn state_since(session: &Session) -> Option<SystemTime> {
    golang::parse_rfc3339(&session.state_since)
}

/// The state that the running terminal itself says. None when it says nothing that counts.
pub fn recovered_state(info: &SessionInfo, signals: &Signals) -> Option<SessionState> {
    if !info.running {
        return Some(SessionState::Idle);
    }
    if signals.forgets_recovered_claim {
        return None;
    }
    [SessionState::WaitingInput, SessionState::PendingApproval]
        .into_iter()
        .find(|state| state.as_str() == info.state)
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

fn recovered_harness_edge(
    state: &SessionState,
    concluded_at: Option<SystemTime>,
    info: &SessionInfo,
) -> Option<(Seed, SystemTime)> {
    let claim = match state {
        SessionState::PendingApproval => Claim::ApprovalPending,
        SessionState::WaitingInput => Claim::NeedsInput,
        _ => return None,
    };
    let concluded_at = concluded_at?;
    if let Some(signal) = &info.last_signal
        && (record_claims(signal, claim) || (!at_rest(signal) && signal.at > concluded_at))
    {
        return None;
    }
    let edge = move |e: &mut Evidence| {
        if claim == Claim::NeedsInput
            && e.conversation
                .standing_verdict
                .as_ref()
                .is_some_and(|verdict| verdict.claim == VerdictClaim::Waiting)
        {
            return;
        }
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
        e.conversation.turn_ever_opened = true;
    };
    Some((Box::new(edge), concluded_at))
}

#[methods]
impl Daemon {
    /// Starts the monitor of a session whose terminal runs. True when that gave the session another state.
    pub async fn resume_monitor(self: &Arc<Self>, session: &Session, live: LiveTerminal) -> bool {
        let id = session.id.as_str();
        let monitor = self.start_session_monitor(id).await;
        self.touch_session(id).await;
        let Some(monitor) = monitor else {
            return false;
        };
        let state = &session.state;
        let asks_for_trust = *state == SessionState::WaitingInput
            && !session.conversation_started.unwrap_or_default();
        if asks_for_trust
            && monitor
                .resume_at_folder_trust_question(&session.agent, &live.terminal)
                .await
        {
            return false;
        }
        let Some(info) = live.info.filter(|_| *state != SessionState::Scheduled) else {
            return false;
        };
        let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
        let by_harness =
            self.signals_of(&session.agent, kind).state_authority == StateAuthority::ByHarness;
        let waits = matches!(
            state,
            SessionState::WaitingInput | SessionState::PendingApproval
        );
        if (by_harness || waits) && !self.store.agent_driver_run(id).await.run_id.is_empty() {
            return false;
        }
        let next = self.recovered_next_state(state, &info);
        let reviewer_in_loop = self
            .recovered_approval_route(id)
            .await
            .map(|route| route.reviewer_in_loop());
        let has_next = next.is_some();
        self.seed_monitor_recovered_evidence(
            &monitor,
            Recovered {
                state,
                since: state_since(session),
                reviewer_in_loop,
                mark_turn_opened: false,
            },
            &info,
            next,
        )
        .await;
        has_next
    }

    fn recovered_next_state(
        &self,
        state: &SessionState,
        info: &SessionInfo,
    ) -> Option<SessionState> {
        let signals = self.signals_of(&info.agent, Kind::Terminal);
        let mut next = recovered_state(info, &signals);
        if next.is_none() && !RESOLVER_OWNED_STATES.contains(state) {
            next = Some(SessionState::Launching);
        }
        next.filter(|next| next != state)
    }

    pub async fn seed_candidate_recovered_evidence(
        self: &Arc<Self>,
        monitor: &Arc<Monitor>,
        state: &SessionState,
        since: Option<SystemTime>,
        info: &SessionInfo,
    ) -> bool {
        let next = self.recovered_next_state(state, info);
        self.seed_monitor_recovered_evidence(
            monitor,
            Recovered {
                state,
                since,
                reviewer_in_loop: None,
                mark_turn_opened: *state == SessionState::Working,
            },
            info,
            next,
        )
        .await
    }

    async fn seed_monitor_recovered_evidence(
        self: &Arc<Self>,
        monitor: &Arc<Monitor>,
        recovered: Recovered<'_>,
        info: &SessionInfo,
        next: Option<SessionState>,
    ) -> bool {
        let mut seeds: Vec<Seed> = Vec::new();
        let mut at = None;
        if let Some(since) = recovered.since {
            let mark_turn_opened = recovered.mark_turn_opened;
            seeds.push(Box::new(move |e: &mut Evidence| {
                e.conversation.turn_since = e.conversation.turn_since.max(Some(since));
                if mark_turn_opened {
                    e.conversation.turn_ever_opened = true;
                }
            }));
        }
        if let Some(in_loop) = recovered.reviewer_in_loop {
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
        if let Some((edge, concluded_at)) =
            recovered_harness_edge(recovered.state, recovered.since, info)
        {
            seeds.push(edge);
            at = Some(concluded_at);
        }
        if next.is_none() && seeds.is_empty() {
            return false;
        }
        let seed = |e: &mut Evidence| {
            for seed in seeds {
                seed(e);
            }
        };
        monitor.recover_live(next, at, seed).await;
        true
    }
}
