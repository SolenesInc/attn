use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::harness::TerminalID;
use attn_harness::sessionstate::Claim;
use attn_protocol::SessionState;
use attn_transcript::sessioncost::SourceTotals;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::autosettle::{AutoSettlePhase, Dismissal};
use crate::home::go_time;
use crate::registry::Locked;
use crate::runs::Overtime;
use crate::state::{Cause, Origin};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Key {
    pub terminal: TerminalID,
    pub conversation: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FileReport {
    pub sequence: u64,
    #[serde(with = "go_time")]
    pub at: Option<SystemTime>,
    #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
    pub away_from_home: bool,
}

impl FileReport {
    pub fn same(&self, other: &FileReport) -> bool {
        self.sequence == other.sequence && self.at == other.at
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PullRequest {
    pub repository: String,
    pub number: i64,
    #[serde(rename = "URL")]
    pub url: String,
    pub sequence: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateView {
    pub quiet: bool,
    pub origin: Origin,
    pub cause: &'static str,
    pub sequence: u64,
    pub touch: bool,
    pub broadcast: bool,
    pub resolve: bool,
    pub state: SessionState,
    pub since: Option<SystemTime>,
    pub updated: Option<SystemTime>,
    pub reason: String,
    /// The run that ended said nothing to the person.
    pub silent: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TurnStamps {
    #[serde(with = "go_time")]
    pub opened_at: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub settled_at: Option<SystemTime>,
    #[serde(with = "settler")]
    pub settled_by: Option<Settler>,
    #[serde(with = "go_time")]
    pub snoozed_until: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub agent_at: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub requested_at: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub capture_at: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settler {
    User,
    Agent,
    Attn,
}

impl Settler {
    pub fn as_str(self) -> &'static str {
        match self {
            Settler::User => "user",
            Settler::Agent => "agent",
            Settler::Attn => "attn",
        }
    }

    pub fn read(name: &str) -> Option<Settler> {
        let mut all = [Settler::User, Settler::Agent, Settler::Attn].into_iter();
        all.find(|settler| settler.as_str() == name)
    }
}

mod settler {
    use super::{Deserialize, Deserializer, Serializer, Settler};

    pub fn serialize<S: Serializer>(settler: &Option<Settler>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(settler.map_or("", Settler::as_str))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Settler>, D::Error> {
        let name = Option::<String>::deserialize(from)?;
        Ok(name.and_then(|name| Settler::read(&name)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoSettleView {
    pub fires_at: Option<SystemTime>,
    pub held: bool,
    pub dismiss_armed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RunRecord {
    pub route: String,
    pub owner: String,
    #[serde(rename = "ID")]
    pub id: String,
    pub sequence: u64,
    pub note: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ConversationObservation {
    #[serde(rename = "NativeID")]
    pub native_id: String,
    pub transcript_path: String,
    #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
    pub forked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationProposal {
    #[default]
    Observed,
    Reported,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conversation {
    pub observation: ConversationObservation,
    pub proposal: ConversationProposal,
    pub terminal: TerminalID,
    pub run: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Exit {
    #[serde(rename = "LifecycleID")]
    pub lifecycle_id: String,
    pub terminal: TerminalID,
    pub stopped: bool,
    pub held: bool,
    pub text: String,
    pub cols: i64,
    pub rows: i64,
    pub code: i64,
    pub signal: String,
    #[serde(with = "go_time")]
    pub at: Option<SystemTime>,
}

/// Everything the home shows and saves of a session, at one revision of its monitor.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub conversation: Conversation,
    pub cost_initialized: bool,
    pub cost: Arc<BTreeMap<String, SourceTotals>>,
    pub run: u64,
    pub user_run: bool,
    pub last_user_run_at: Option<SystemTime>,
    pub notification_run: bool,
    pub notification_stop: bool,
    pub user_stop: bool,
    pub overtime: Overtime,
    pub first_report_at: Option<SystemTime>,
    pub awaiting_harness: bool,
    pub initial_prompt_owed: bool,
    pub key: Key,
    /// Empty for no view.
    pub epoch: String,
    pub revision: u64,
    pub succeeds: Key,
    pub state: StateView,
    pub turn: TurnStamps,
    pub auto_settle: AutoSettleView,
    pub last_model_request_at: Option<SystemTime>,
    pub last_step_at: Option<SystemTime>,
    pub run_record: RunRecord,
    pub branch: BranchInfo,
    pub pull_requests: Arc<BTreeMap<String, PullRequest>>,
    pub sent_files: Arc<BTreeMap<String, FileReport>>,
    pub edited_files: Arc<BTreeMap<String, FileReport>>,
    pub harness_title: String,
    pub terminal_title: String,
    pub last_seen: Option<SystemTime>,
    pub pending_conversation: Conversation,
    pub exit: Option<Arc<Exit>>,
    pub live: bool,
    pub assistant_window: u64,
    pub server_completion: i64,
    pub judged_through: Option<SystemTime>,
    pub background_tasks: Arc<Vec<BackgroundTask>>,
    pub background_reported: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundTask {
    #[serde(flatten)]
    pub task: attn_protocol::BackgroundTask,
    #[serde(rename = "StartedAt", with = "go_time")]
    pub started_at: Option<SystemTime>,
}

impl Locked<'_> {
    pub(crate) fn view(&mut self) -> View {
        self.revision += 1;
        self.snapshot()
    }

    pub(crate) fn snapshot(&self) -> View {
        let mut auto_settle = AutoSettleView {
            dismiss_armed: self.dismissal != Dismissal::Off,
            ..AutoSettleView::default()
        };
        if let Some(timer) = &self.auto_settle {
            match timer.phase {
                AutoSettlePhase::Counting => auto_settle.fires_at = Some(timer.fires_at),
                _ => auto_settle.held = timer.visible(),
            }
        }
        let process_exited = {
            let terminal = self.watch.terminal.lock();
            let process = terminal.process.as_ref();
            process.is_some_and(|process| process.claim == Claim::Exited)
        };
        View {
            conversation: self.conversation_input.clone(),
            succeeds: self.succeeds.clone(),
            cost_initialized: self.cost_initialized,
            cost: self.cost_totals.clone(),
            key: self.key(),
            epoch: self.monitor.epoch.clone(),
            revision: self.revision,
            state: StateView {
                reason: self.reason.clone(),
                ..self.state.clone()
            },
            turn: self.turn.clone(),
            auto_settle,
            last_model_request_at: self.last_model_request_at,
            last_step_at: self.last_step_at,
            run_record: self.run_record.clone(),
            first_report_at: self.first_report_at,
            awaiting_harness: self.awaiting_harness,
            initial_prompt_owed: self.evidence.initial_prompt_owed,
            run: self.input.epoch,
            user_run: self.input.current_user_run().is_some(),
            last_user_run_at: self.input.last_user_run_at,
            notification_run: self.quiet_notification_run(),
            notification_stop: self.notification_stop(),
            user_stop: self.runs.user_stop,
            overtime: self.runs.overtime,
            branch: self.branch.clone(),
            pull_requests: self.pull_requests.clone(),
            sent_files: self.sent_files.clone(),
            edited_files: self.edited_files.clone(),
            harness_title: self.harness_title.clone(),
            terminal_title: self.terminal_title.clone(),
            last_seen: self.touched_at,
            pending_conversation: self.pending_head(),
            exit: self.exit.clone(),
            live: self.exit.is_none() && !process_exited,
            assistant_window: self.window_revision,
            server_completion: self.completions.applied,
            judged_through: self.judged.applied,
            background_tasks: self.background_tasks.clone(),
            background_reported: self.background_reported,
        }
    }

    pub(crate) fn key(&self) -> Key {
        let conversation = match self.conversation.is_empty() {
            true => &self.local_conversation,
            false => &self.conversation,
        };
        Key {
            terminal: self.watch.terminal_id.clone(),
            conversation: conversation.clone(),
        }
    }

    pub(crate) fn change_state(
        &mut self,
        state: &str,
        cause: &Cause,
        request: Option<SystemTime>,
        now: SystemTime,
    ) -> bool {
        let mut silent = false;
        if let Cause::LinkTurn(driver) = cause {
            if !self.take_link_turn(driver) {
                return false;
            }
            if self.link_rests {
                self.link_rests = false;
                self.reason.clear();
            }
            self.last_model_request_at = self.last_model_request_at.max(request);
            silent = driver.silent;
        }
        if !cause.resolved() {
            self.unseen_run = None;
        }
        let effects = cause.effects();
        self.state = StateView {
            sequence: self.state.sequence + 1,
            touch: effects.touch,
            broadcast: effects.broadcast,
            resolve: !cause.resolved(),
            state: state.into(),
            since: Some(now),
            updated: Some(now),
            reason: self.reason.clone(),
            silent,
            ..StateView::default()
        };
        true
    }
}
