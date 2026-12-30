use attn_protocol::SessionState;
use attn_rt::bus::Event;
use attn_rt::gojson::is_default;
use attn_session_monitor::moment::Moment;
use attn_session_monitor::{Settler, View, moment};
use serde::{Deserialize, Serialize};

fn settler_name(settler: Option<Settler>) -> String {
    settler.map(Settler::as_str).unwrap_or_default().into()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnSnapshot {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub opened_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub settled_at: Moment,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub settled_by: String,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub agent_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub requested_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub capture_at: Moment,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSettleSnapshot {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub fires_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub held: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub dismiss_armed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchSnapshot {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub branch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub is_worktree: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_repo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub repository: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeSnapshot {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub epoch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub revision: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub live: bool,
    #[serde(skip_serializing_if = "SessionState::is_empty")]
    pub state: SessionState,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub state_since: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub state_updated: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub state_sequence: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state_reason: String,
    #[serde(skip_serializing_if = "is_default")]
    pub quiet: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub silent: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub failure: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pick_failure: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_settle: Option<AutoSettleSnapshot>,
    #[serde(skip_serializing_if = "is_default")]
    pub user_run: bool,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_user_run_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub user_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub notification_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub turn: TurnSnapshot,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub harness_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchSnapshot>,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_model_request_at: Moment,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub driver_run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub driver_path: String,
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
            failure: state.failure.clone(),
            pick_failure: state.pick_failure.clone(),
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
