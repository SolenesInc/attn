//! The attention supervisor: whether an agent that stopped quietly still needs the user, or somebody else first.

pub(crate) mod actions;
pub(crate) mod checkpoints;
pub(crate) mod decider;
pub(crate) mod facts;
pub(crate) mod finished;
pub(crate) mod ledger;
pub(crate) mod log;
pub(crate) mod outposts;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting;
use attn_harness::Named;
use attn_harness::attention::{Checkpoint, DECISION_LOG_FILE, LogEntry, LogKind, Verdict};
use attn_machine::analytics::Stream;
use attn_protocol::SessionID;
use attn_rt::{CancelCtx, files};
use serde::Serialize;

use crate::attention::ledger::Replayed;
use crate::prelude::*;
use attnd_base::daemon::facts::{SEED_WAIT_VIEW_CHANGED, SESSION_CLOSED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::monitor::attention::ledger::DispatcherNotice;

// D12 and Q6 on s-4kr3bn set both: an agent or a dispatcher has 5 min to answer a supervisor notice, and
// an agent a restart wakes gets no notice in the same 5 min.
const NOTICE_ANSWER_WINDOW: Duration = Duration::from_mins(5);

const NOTICE_HOLD_AT_START: Duration = Duration::from_mins(5);

#[derive(Serialize)]
struct VerdictProps<'a> {
    checkpoint: &'a str,
    verdict: &'a str,
    decider: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    label: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    failure: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    fallback: &'a str,
    latency_ms: i64,
    follow_up: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens_in: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens_out: Option<i64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::write_usd"
    )]
    usd: Option<f64>,
    #[serde(skip_serializing_if = "str::is_empty")]
    usd_source: &'a str,
}

fn name<T: Named>(name: Option<T>) -> &'static str {
    name.map_or("", Named::as_str)
}

pub(super) fn register(f: &mut Features) {
    f.step(Step::StartAttentionCheckpoints, |d, _| async move {
        if let Some(home) = d.role.context() {
            d.start_attention_checkpoints(home).await;
        }
        Ok(())
    });
    f.step(Step::PauseAttentionCheckpoints, |d, _| async move {
        d.pause_attention();
        Ok(())
    });
    let changes = [
        "garden.seed.harvested",
        "garden.seed.withered",
        "garden.seed.parked",
        "garden.seed.replanted",
        "garden.seed.tended",
        SEED_WAIT_VIEW_CHANGED,
        SESSION_CLOSED,
    ];
    f.reactions.on(changes, |d, event| async move {
        d.attention_fact_changed(&event).await;
    });
    f.setting_changed([&setting::ATTENTION_SUPERVISOR], |d, change| async move {
        let enabled = setting::parse_bool(&change.value);
        d.attention_supervisor_setting_changed(enabled).await;
    });
}

#[methods]
impl Daemon {
    fn attention_log_path(&self) -> PathBuf {
        self.data_root.join(DECISION_LOG_FILE)
    }

    async fn append_attention_log(&self, entry: &LogEntry) {
        let _order = self.monitors.attention.log.lock().await;
        let (path, entry) = (self.attention_log_path(), entry.clone());
        let appended = files::run(move |fs| log::append(fs, &path, &entry)).await;
        if let Err(err) = appended {
            self.logf(&format!("attention: decision log: {err}"));
        }
    }

    /// Takes up what the last daemon wrote down. False once the home is no longer active.
    async fn load_attention_log(self: &Arc<Self>, home: &CancelCtx) -> bool {
        if home.err().is_some() {
            return false;
        }
        let path = self.attention_log_path();
        let (entries, told) = files::run(move |fs| log::read(fs, &path)).await;
        for line in told {
            self.logf(&line);
        }
        let open = self
            .store
            .across_profiles(
                "attention log replay filters entries to open sessions across profiles",
            )
            .sessions("")
            .await;
        let open: std::collections::HashSet<SessionID> =
            open.into_iter().map(|session| session.id).collect();
        let replayed = Replayed::of(entries, |session| open.contains(session));
        let Replayed {
            judged,
            surfaced,
            mut waits,
            dispatcher_notices,
            mut finished,
            unfollowed,
        } = replayed;
        let marked: Vec<SessionID> = {
            let mut kept = self.monitors.attention.kept.lock();
            if home.err().is_some() {
                return false;
            }
            for wait in waits.values_mut() {
                wait.id = kept.next_id();
            }
            for agent in finished.values_mut() {
                agent.id = kept.next_id();
            }
            for entry in surfaced.values() {
                kept.surface(entry);
            }
            let mut marked: Vec<SessionID> = surfaced.into_keys().collect();
            let agents = finished.iter().filter(|(_, agent)| agent.mark.is_some());
            marked.extend(agents.map(|(session, _)| session.clone()));
            kept.dispatcher_asks.clear();
            for (session, notice) in dispatcher_notices {
                let id = kept.next_id();
                let timer = None;
                let pending = DispatcherNotice { id, notice, timer };
                kept.dispatcher_asks.insert(session, pending);
            }
            (kept.judged, kept.waits, kept.finished) = (judged, waits, finished);
            marked
        };
        self.announce_sessions(marked).await;
        for (session, verdict_at) in unfollowed {
            if home.err().is_some() {
                return false;
            }
            let entry = LogEntry {
                verdict_at,
                follow_up: checkpoints::UNKNOWN.into(),
                ..self.ended(LogKind::FollowUp, session.as_str())
            };
            self.append_attention_log(&entry).await;
        }
        home.err().is_none()
    }

    async fn record_follow_up(
        &self,
        session: &str,
        verdict_at: Option<SystemTime>,
        checkpoint: Option<Checkpoint>,
        verdict: &Verdict,
        outcome: &str,
    ) {
        let entry = LogEntry {
            verdict_at,
            follow_up: outcome.into(),
            ..self.ended(LogKind::FollowUp, session)
        };
        self.append_attention_log(&entry).await;
        let Some(at) = verdict_at else { return };
        if !self.analytics_captured_since(Some(at)) {
            return;
        }
        let cost = Some(&verdict.cost).filter(|cost| !cost.source.is_empty());
        let props = VerdictProps {
            checkpoint: name(checkpoint),
            verdict: verdict.kind.as_str(),
            decider: &verdict.decider,
            label: name(verdict.label),
            failure: name(verdict.failure),
            fallback: name(verdict.fallback),
            latency_ms: i64::try_from(verdict.latency.as_millis()).unwrap_or(i64::MAX),
            follow_up: outcome,
            tokens_in: cost.map(|cost| cost.tokens_in),
            tokens_out: cost.map(|cost| cost.tokens_out),
            usd: cost.and_then(|cost| cost.usd),
            usd_source: cost.map(|cost| cost.source.as_str()).unwrap_or_default(),
        };
        let appended = self
            .append_analytics_at(Stream::RUN, "attention_verdict", session, at, &props)
            .await;
        if let Err(err) = appended {
            self.logf(&format!("analytics: {err}"));
        }
    }
}
