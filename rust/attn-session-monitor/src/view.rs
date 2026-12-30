use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::harness::TerminalID;
use attn_harness::moment;
use attn_harness::runtime::{
    AutoSettleView, Background, BackgroundTask, ConversationObservation, Exit, FileReport,
    PullRequest, RunRecord, RunRecordExtra, RuntimeCore, RuntimeRecord, TurnStamps,
};
use attn_harness::sessionstate::Claim;
use attn_protocol::SessionState;
use attn_rt::gojson::is_default;
use attn_transcript::sessioncost::{Checkpoint, SourceTotals};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::autosettle::{AutoSettlePhase, Dismissal};
use crate::conversation::SavedConversation;
use crate::registry::Locked;
use crate::runs::Overtime;
use crate::state::{Cause, Origin};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub terminal: TerminalID,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub conversation: String,
}

/// One that `Cause::name` answers. Empty for none.
pub type CauseName = &'static str;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateView {
    #[serde(skip_serializing_if = "is_default")]
    pub quiet: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub origin: Origin,
    #[serde(deserialize_with = "cause_name", skip_serializing_if = "str::is_empty")]
    pub cause: CauseName,
    #[serde(skip_serializing_if = "is_default")]
    pub sequence: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub touch: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub broadcast: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub resolve: bool,
    #[serde(skip_serializing_if = "SessionState::is_empty")]
    pub state: SessionState,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub since: Option<SystemTime>,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub updated: Option<SystemTime>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The run that ended said nothing to the person.
    #[serde(skip_serializing_if = "is_default")]
    pub silent: bool,
    /// The kind of the failure that the newest run ended with, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub failure: String,
    /// The kind of the newest model, harness, effort or mode pick failure, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pick_failure: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationProposal {
    #[default]
    Observed,
    Reported,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedConversation", into = "SavedConversation")]
pub struct Conversation {
    pub observation: ConversationObservation,
    pub proposal: ConversationProposal,
    pub terminal: TerminalID,
    pub run: String,
}

/// Everything the home shows and saves of a session, at one revision of its monitor.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub conversation: Conversation,
    #[serde(skip_serializing_if = "is_default")]
    pub cost_initialized: bool,
    #[serde(with = "arc")]
    pub cost: Arc<BTreeMap<String, SourceTotals>>,
    #[serde(skip_serializing_if = "is_default")]
    pub run: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub user_run: bool,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_user_run_at: Option<SystemTime>,
    #[serde(skip_serializing_if = "is_default")]
    pub notification_run: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub notification_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub user_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub overtime: Overtime,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub first_report_at: Option<SystemTime>,
    #[serde(skip_serializing_if = "is_default")]
    pub awaiting_harness: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub initial_prompt_owed: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub key: Key,
    /// Empty for no view.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub epoch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub revision: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub succeeds: Key,
    #[serde(skip_serializing_if = "is_default")]
    pub state: StateView,
    #[serde(skip_serializing_if = "is_default")]
    pub turn: TurnStamps,
    #[serde(skip_serializing_if = "is_default")]
    pub auto_settle: AutoSettleView,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_model_request_at: Option<SystemTime>,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_step_at: Option<SystemTime>,
    #[serde(skip_serializing_if = "is_default")]
    pub run_record: RunRecord,
    #[serde(skip_serializing_if = "is_default")]
    pub branch: BranchInfo,
    #[serde(with = "arc")]
    pub pull_requests: Arc<BTreeMap<String, PullRequest>>,
    #[serde(with = "arc")]
    pub sent_files: Arc<BTreeMap<String, FileReport>>,
    #[serde(with = "arc")]
    pub edited_files: Arc<BTreeMap<String, FileReport>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub harness_title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub terminal_title: String,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<SystemTime>,
    pub pending_conversation: Conversation,
    #[serde(with = "opt_arc", skip_serializing_if = "Option::is_none")]
    pub exit: Option<Arc<Exit>>,
    #[serde(skip_serializing_if = "is_default")]
    pub live: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub assistant_window: u64,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub judged_through: Option<SystemTime>,
    #[serde(with = "arc")]
    pub background_tasks: Arc<Vec<BackgroundTask>>,
    #[serde(skip_serializing_if = "is_default")]
    pub background_reported: bool,
}

impl View {
    pub fn core(&self) -> RuntimeCore {
        RuntimeCore {
            epoch: self.epoch.clone(),
            revision: self.revision,
            live: self.live,
            state: self.state.state.clone(),
            state_since: self.state.since,
            state_updated: self.state.updated,
            state_sequence: self.state.sequence,
            state_reason: self.state.reason.clone(),
            quiet: self.state.quiet,
            silent: self.state.silent,
            failure: self.state.failure.clone(),
            pick_failure: self.state.pick_failure.clone(),
            auto_settle: self.auto_settle.clone(),
            user_run: self.user_run,
            last_user_run_at: self.last_user_run_at,
            user_stop: self.user_stop,
            notification_stop: self.notification_stop,
            turn: self.turn,
            harness_title: self.harness_title.clone(),
            branch: self.branch.clone(),
            last_model_request_at: self.last_model_request_at,
            last_seen: self.last_seen,
            driver_run_id: self.run_record.id.clone(),
            driver_path: self.run_record.path.clone(),
        }
    }

    pub fn to_runtime_record(&self) -> RuntimeRecord {
        RuntimeRecord {
            core: self.core(),
            judged_through: self.judged_through,
            conversation: self.conversation.observation.clone(),
            run_record_extra: RunRecordExtra {
                route: self.run_record.route.clone(),
                owner: self.run_record.owner.clone(),
                sequence: self.run_record.sequence,
                note: self.run_record.note.clone(),
            },
            cost: Checkpoint::default(),
            exit: self.exit.as_deref().cloned(),
            pull_requests: (*self.pull_requests).clone(),
            sent_files: (*self.sent_files).clone(),
            edited_files: (*self.edited_files).clone(),
            background: Background {
                reported: self.background_reported,
                tasks: (*self.background_tasks).clone(),
            },
        }
    }

    pub fn from_runtime_record(record: RuntimeRecord) -> View {
        let run_record = record.run_record();
        let cost_initialized = record.cost.initialized;
        let cost = Arc::new(record.cost.source_totals());
        let core = record.core;
        View {
            epoch: core.epoch,
            revision: core.revision,
            live: core.live,
            state: StateView {
                state: core.state,
                since: core.state_since,
                updated: core.state_updated,
                sequence: core.state_sequence,
                reason: core.state_reason,
                quiet: core.quiet,
                silent: core.silent,
                failure: core.failure,
                pick_failure: core.pick_failure,
                ..StateView::default()
            },
            turn: core.turn,
            auto_settle: core.auto_settle,
            user_run: core.user_run,
            last_user_run_at: core.last_user_run_at,
            user_stop: core.user_stop,
            notification_stop: core.notification_stop,
            branch: core.branch,
            last_seen: core.last_seen,
            last_model_request_at: core.last_model_request_at,
            harness_title: core.harness_title,
            run_record,
            conversation: Conversation {
                observation: record.conversation,
                ..Conversation::default()
            },
            pull_requests: Arc::new(record.pull_requests),
            sent_files: Arc::new(record.sent_files),
            edited_files: Arc::new(record.edited_files),
            cost_initialized,
            cost,
            exit: record.exit.map(Arc::new),
            background_reported: record.background.reported,
            background_tasks: Arc::new(record.background.tasks),
            judged_through: record.judged_through,
            ..View::default()
        }
    }
}

mod arc {
    use super::{Arc, Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Arc<T>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        (**value).serialize(to)
    }

    pub fn deserialize<'de, T: Deserialize<'de> + Default, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Arc<T>, D::Error> {
        Ok(Arc::new(
            Option::<T>::deserialize(from)?.unwrap_or_default(),
        ))
    }
}

mod opt_arc {
    use super::{Arc, Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<Arc<T>>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        value.as_deref().serialize(to)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Option<Arc<T>>, D::Error> {
        Option::<T>::deserialize(from).map(|value| value.map(Arc::new))
    }
}

fn cause_name<'de, D: Deserializer<'de>>(from: D) -> Result<CauseName, D::Error> {
    let name = String::deserialize(from)?;
    Ok(Cause::named(&name))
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
            turn: self.turn,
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
            self.state.failure.clone_from(&driver.failure);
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
            failure: std::mem::take(&mut self.state.failure),
            pick_failure: std::mem::take(&mut self.state.pick_failure),
            ..StateView::default()
        };
        true
    }
}
