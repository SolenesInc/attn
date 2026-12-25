//! What a fact about a session's state carries, so that a client is told what was true when it happened.

use attn_git::git::BranchInfo;
use attn_protocol::SessionState;
use attn_rt::bus::Event;
use attn_rt::gojson::is_default;
use attn_session_monitor::{AutoSettleView, RunRecord, Settler, StateView, TurnStamps, View};
use serde::{Deserialize, Serialize};

use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_STATE_CHANGED;

type Moment = Option<std::time::SystemTime>;

/// A moment that the JSON leaves out when there is none.
mod moment {
    use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::Moment;

    pub fn serialize<S: Serializer>(at: &Moment, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&rfc3339_nano(at.unwrap_or_else(zero_time)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Moment, D::Error> {
        let Some(text) = Option::<String>::deserialize(from)? else {
            return Ok(None);
        };
        let at = parse_rfc3339(&text);
        let at = at.ok_or_else(|| D::Error::custom(format!("{text:?} is no time")))?;
        Ok(Some(at).filter(|at| *at != zero_time()))
    }
}

fn settler_name(settler: Option<Settler>) -> String {
    settler.map(Settler::as_str).unwrap_or_default().into()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct TurnSnapshot {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    opened_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    settled_at: Moment,
    #[serde(skip_serializing_if = "String::is_empty")]
    settled_by: String,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    snoozed_until: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    agent_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    requested_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    capture_at: Moment,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct AutoSettleSnapshot {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    fires_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    held: bool,
    #[serde(skip_serializing_if = "is_default")]
    dismiss_armed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct BranchSnapshot {
    #[serde(skip_serializing_if = "String::is_empty")]
    branch: String,
    #[serde(skip_serializing_if = "is_default")]
    is_worktree: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    main_repo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    repository: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    origin: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeSnapshot {
    #[serde(skip_serializing_if = "String::is_empty")]
    epoch: String,
    #[serde(skip_serializing_if = "is_default")]
    revision: u64,
    #[serde(skip_serializing_if = "is_default")]
    live: bool,
    #[serde(skip_serializing_if = "SessionState::is_empty")]
    state: SessionState,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    state_since: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    state_updated: Moment,
    #[serde(skip_serializing_if = "is_default")]
    state_sequence: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    state_reason: String,
    #[serde(skip_serializing_if = "is_default")]
    quiet: bool,
    #[serde(skip_serializing_if = "is_default")]
    silent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_settle: Option<AutoSettleSnapshot>,
    #[serde(skip_serializing_if = "is_default")]
    user_run: bool,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    last_user_run_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    user_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    notification_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    turn: TurnSnapshot,
    #[serde(skip_serializing_if = "String::is_empty")]
    harness_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<BranchSnapshot>,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    last_model_request_at: Moment,
    #[serde(skip_serializing_if = "String::is_empty")]
    driver_run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    driver_path: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeFactPayload {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub settled_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<RuntimeSnapshot>,
}

impl RuntimeSnapshot {
    pub fn of(view: &View) -> RuntimeSnapshot {
        let (state, turn, auto, branch) =
            (&view.state, &view.turn, &view.auto_settle, &view.branch);
        let auto_settle = AutoSettleSnapshot {
            fires_at: auto.fires_at,
            held: auto.held,
            dismiss_armed: auto.dismiss_armed,
        };
        let branch = BranchSnapshot {
            branch: branch.branch.clone(),
            is_worktree: branch.is_worktree,
            main_repo: branch.main_repo.clone(),
            repository: branch.repository.clone(),
            origin: branch.origin.clone(),
        };
        RuntimeSnapshot {
            epoch: view.epoch.clone(),
            revision: view.revision,
            live: view.live,
            state: state.state.clone(),
            state_since: state.since,
            state_updated: state.updated,
            state_sequence: state.sequence,
            state_reason: state.reason.clone(),
            quiet: state.quiet,
            silent: state.silent,
            auto_settle: (!is_default(&auto_settle)).then_some(auto_settle),
            user_run: view.user_run,
            last_user_run_at: view.last_user_run_at,
            user_stop: view.user_stop,
            notification_stop: view.notification_stop,
            turn: TurnSnapshot {
                opened_at: turn.opened_at,
                settled_at: turn.settled_at,
                settled_by: settler_name(turn.settled_by),
                snoozed_until: turn.snoozed_until,
                agent_at: turn.agent_at,
                requested_at: turn.requested_at,
                capture_at: turn.capture_at,
            },
            harness_title: view.harness_title.clone(),
            branch: (!is_default(&branch)).then_some(branch),
            last_model_request_at: view.last_model_request_at,
            driver_run_id: view.run_record.id.clone(),
            driver_path: view.run_record.path.clone(),
        }
    }

    pub fn into_view(self) -> View {
        let turn = self.turn;
        let auto_settle = self.auto_settle.unwrap_or_default();
        let branch = self.branch.unwrap_or_default();
        View {
            epoch: self.epoch,
            revision: self.revision,
            live: self.live,
            state: StateView {
                state: self.state,
                since: self.state_since,
                updated: self.state_updated,
                sequence: self.state_sequence,
                reason: self.state_reason,
                quiet: self.quiet,
                silent: self.silent,
                ..StateView::default()
            },
            user_run: self.user_run,
            last_user_run_at: self.last_user_run_at,
            user_stop: self.user_stop,
            notification_stop: self.notification_stop,
            turn: TurnStamps {
                opened_at: turn.opened_at,
                settled_at: turn.settled_at,
                settled_by: Settler::read(&turn.settled_by),
                snoozed_until: turn.snoozed_until,
                agent_at: turn.agent_at,
                requested_at: turn.requested_at,
                capture_at: turn.capture_at,
            },
            harness_title: self.harness_title,
            last_model_request_at: self.last_model_request_at,
            run_record: RunRecord {
                id: self.driver_run_id,
                path: self.driver_path,
                ..RunRecord::default()
            },
            auto_settle: AutoSettleView {
                fires_at: auto_settle.fires_at,
                held: auto_settle.held,
                dismiss_armed: auto_settle.dismiss_armed,
            },
            branch: BranchInfo {
                branch: branch.branch,
                is_worktree: branch.is_worktree,
                main_repo: branch.main_repo,
                repository: branch.repository,
                origin: branch.origin,
            },
            ..View::default()
        }
    }
}

pub fn session_runtime_fact(
    name: &'static str,
    session: &str,
    view: &View,
    settled_by: Option<Settler>,
) -> Event {
    let payload = RuntimeFactPayload {
        settled_by: settler_name(settled_by),
        snapshot: Some(RuntimeSnapshot::of(view)),
    };
    Event::with_payload(name, session, &payload)
}

impl Daemon {
    pub async fn session_state_changed_event(&self, session: &str) -> Event {
        match self.session_runtime_view(session).await {
            Some(view) => session_runtime_fact(SESSION_STATE_CHANGED, session, &view, None),
            None => Event::new(SESSION_STATE_CHANGED, session),
        }
    }

    pub async fn broadcast_session_state_changed(&self, session: &str) {
        let changed = self.session_state_changed_event(session).await;
        self.publish_facts(vec![changed]).await;
    }

    /// The view of a session that a fact tells of: the one it carries, or else the one of now.
    pub async fn session_event_view(&self, session: &str, event: &Event) -> Option<View> {
        let carried: Result<RuntimeFactPayload, _> = event.decode();
        match carried.ok().and_then(|carried| carried.snapshot) {
            Some(snapshot) => Some(snapshot.into_view()),
            None => self.session_runtime_view(session).await,
        }
    }
}
