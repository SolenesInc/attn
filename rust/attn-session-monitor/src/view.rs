use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::harness::TerminalID;
use attn_harness::moment;
use attn_harness::runtime::{
    AutoSettleView, Background, ConversationObservation, RunRecordExtra, RuntimeCore,
    RuntimeRecord, StandingVerdict, arc,
};
use attn_harness::sessionstate::{self, Claim};
use attn_protocol::SessionState;
use attn_protocol::go_values::STATE_WORKING;
use attn_rt::gojson::is_default;
use attn_transcript::sessioncost::SourceTotals;
use serde::{Deserialize, Deserializer, Serialize};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateView {
    pub quiet: bool,
    pub origin: Origin,
    pub cause: CauseName,
    pub sequence: u64,
    pub touch: bool,
    pub broadcast: bool,
    pub state: SessionState,
    pub since: Option<SystemTime>,
    pub updated: Option<SystemTime>,
    pub reason: String,
    /// The run that ended said nothing to the person.
    pub silent: bool,
    /// The kind of the failure that the newest run ended with, or empty.
    pub failure: String,
    /// The kind of the newest model, harness, effort or mode pick failure, or empty.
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
    pub record: RuntimeRecord,
    #[serde(skip_serializing_if = "is_default")]
    pub state_origin: Origin,
    #[serde(deserialize_with = "cause_name", skip_serializing_if = "str::is_empty")]
    pub state_cause: CauseName,
    #[serde(skip_serializing_if = "is_default")]
    pub state_touch: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub state_broadcast: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub cost_initialized: bool,
    #[serde(with = "arc")]
    pub cost: Arc<BTreeMap<String, SourceTotals>>,
    #[serde(skip_serializing_if = "is_default")]
    pub run: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub notification_run: bool,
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
    #[serde(skip_serializing_if = "is_default")]
    pub succeeds: Key,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_step_at: Option<SystemTime>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub terminal_title: String,
    pub pending_conversation: Conversation,
    #[serde(skip_serializing_if = "is_default")]
    pub assistant_window: u64,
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

    pub(crate) fn standing_verdict_at(&self, busy: Option<SystemTime>) -> Option<&StandingVerdict> {
        self.evidence
            .standing_verdict
            .as_ref()
            .filter(|v| !sessionstate::superseded_by_busy(busy, v.observed_at))
    }

    pub(crate) fn standing_verdict(&self) -> Option<StandingVerdict> {
        let busy = self.watch.terminal.lock().last_busy_at;
        self.standing_verdict_at(busy).cloned()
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
        let (process_exited, standing_verdict) = {
            let terminal = self.watch.terminal.lock();
            let exited = terminal
                .process
                .as_ref()
                .is_some_and(|process| process.claim == Claim::Exited);
            (
                exited,
                self.standing_verdict_at(terminal.last_busy_at).cloned(),
            )
        };
        View {
            record: RuntimeRecord {
                core: RuntimeCore {
                    epoch: self.monitor.epoch.clone(),
                    revision: self.revision,
                    live: self.exit.is_none() && !process_exited,
                    state: self.state.state.clone(),
                    state_since: self.state.since,
                    state_updated: self.state.updated,
                    state_sequence: self.state.sequence,
                    state_reason: self.reason.clone(),
                    quiet: self.state.quiet,
                    silent: self.state.silent,
                    failure: self.state.failure.clone(),
                    pick_failure: self.state.pick_failure.clone(),
                    auto_settle,
                    user_run: self.input.current_user_run().is_some(),
                    last_user_run_at: self.input.last_user_run_at,
                    user_stop: self.runs.user_stop,
                    notification_stop: self.notification_stop(),
                    turn: self.turn,
                    harness_title: self.harness_title.clone(),
                    branch: self.branch.clone(),
                    last_model_request_at: self.last_model_request_at,
                    last_seen: self.touched_at,
                    driver_run_id: self.run_record.id.clone(),
                    driver_path: self.run_record.path.clone(),
                },
                standing_verdict,
                judged_through: self.judged_through,
                conversation: self.conversation_input.observation.clone(),
                run_record_extra: RunRecordExtra {
                    route: self.run_record.route.clone(),
                    owner: self.run_record.owner.clone(),
                    sequence: self.run_record.sequence,
                    note: self.run_record.note.clone(),
                },
                exit: self.exit.clone(),
                pull_requests: self.pull_requests.clone(),
                sent_files: self.sent_files.clone(),
                edited_files: self.edited_files.clone(),
                background: Background {
                    reported: self.background_reported,
                    tasks: self.background_tasks.clone(),
                },
            },
            state_origin: self.state.origin.clone(),
            state_cause: self.state.cause,
            state_touch: self.state.touch,
            state_broadcast: self.state.broadcast,
            cost_initialized: self.cost_initialized,
            cost: self.cost_totals.clone(),
            run: self.input.epoch,
            notification_run: self.quiet_notification_run(),
            overtime: self.runs.overtime,
            first_report_at: self.first_report_at,
            awaiting_harness: self.awaiting_harness,
            initial_prompt_owed: self.evidence.initial_prompt_owed,
            key: self.key(),
            succeeds: self.succeeds.clone(),
            last_step_at: self.last_step_at,
            terminal_title: self.terminal_title.clone(),
            pending_conversation: self.pending_head(),
            assistant_window: self.window_revision,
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
                self.evidence.link_parked_at = None;
                self.reason.clear();
            }
            if state == STATE_WORKING {
                self.evidence.standing_verdict = None;
                self.evidence.link_parked_at = None;
            }
            self.last_model_request_at = self.last_model_request_at.max(request);
            silent = driver.silent;
            self.state.failure.clone_from(&driver.failure);
        }
        if !cause.resolved() {
            self.fast_run_pending = None;
        }
        let effects = cause.effects();
        self.state = StateView {
            sequence: self.state.sequence + 1,
            touch: effects.touch,
            broadcast: effects.broadcast,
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
