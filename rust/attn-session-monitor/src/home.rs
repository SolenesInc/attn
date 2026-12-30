use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::harness::{Lifetime, Signals, TerminalID};
use attn_protocol::{SessionID, SessionState};
use attn_rt::CancelCtx;
use attn_transcript::sessioncost::Checkpoint;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::autosettle::AutoSettleSettings;
use crate::conversation::SavedConversation;
use crate::judged_replies::JudgedReplies;
use crate::registry::{Locked, Monitor};
use crate::view::{
    BackgroundTask, ConversationObservation, Exit, FileReport, PullRequest, RunRecord, TurnStamps,
    View,
};

/// What runs once the commit gate is open again.
pub type After = Option<attn_rt::BoxFuture<()>>;

/// Shows a session's committed views. The home holds its monitor weakly, because the monitor owns it.
pub trait Home: Send + Sync {
    /// Whether the view was applied, and what announces it. The commit gate is held until it returns.
    fn apply_view(&self, view: View) -> BoxFuture<'_, (bool, After)>;

    fn resolve_conversation(&self, view: View) -> BoxFuture<'_, ConversationOutcome>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationOutcomeKind {
    Bound,
    Opened,
    Shows,
    InPlace,
    Dropped,
}

impl ConversationOutcomeKind {
    /// None for an outcome that this build does not know.
    pub fn read(name: &str) -> Option<ConversationOutcomeKind> {
        use ConversationOutcomeKind::{Bound, Dropped, InPlace, Opened, Shows};
        let mut all = [Bound, Opened, Shows, InPlace, Dropped].into_iter();
        all.find(|kind| kind.as_str() == name)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ConversationOutcomeKind::Bound => "bound",
            ConversationOutcomeKind::Opened => "opened",
            ConversationOutcomeKind::Shows => "shows",
            ConversationOutcomeKind::InPlace => "in_place",
            ConversationOutcomeKind::Dropped => "dropped",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationOutcome {
    /// Empty when nothing was decided.
    pub conversation: String,
    pub kind: Option<ConversationOutcomeKind>,
    pub session: SessionID,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub chief_of_staff: bool,
    pub auto_settle: AutoSettleSettings,
    pub headless: bool,
    pub titles_allowed: bool,
    pub crew_bound: bool,
    pub bot: bool,
    pub routine: bool,
    pub worker: bool,
    pub quiet_notifications: bool,
    pub signals: Signals,
}

/// What the store knows of a session when its monitor starts.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Launch {
    pub known: bool,
    pub agent: String,
    pub profile: String,
    #[serde(with = "attn_harness::harness::named_lifetime")]
    pub lifetime: Option<Lifetime>,
    #[serde(with = "go_time")]
    pub started_at: Option<SystemTime>,
    pub directory: String,
    pub branch: BranchInfo,
    pub harness_title: String,
    pub state: SessionState,
    #[serde(with = "go_time")]
    pub state_since: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub state_updated: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub last_model_request_at: Option<SystemTime>,
    pub turn: TurnStamps,
    pub run_record: RunRecord,
    pub cost: Checkpoint,
    pub exit: Option<Exit>,
    pub conversation: ConversationObservation,
    #[serde(with = "go_time")]
    pub last_seen: Option<SystemTime>,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub pending_conversations: Vec<SavedConversation>,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub pull_requests: BTreeMap<String, PullRequest>,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub sent_files: BTreeMap<String, FileReport>,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub edited_files: BTreeMap<String, FileReport>,
    pub server_completion: i64,
    #[serde(with = "go_time")]
    pub judged_through: Option<SystemTime>,
    pub background: Background,
    pub notification_stop: bool,
    pub failure: String,
    pub pick_failure: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    pub reported: bool,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "attn_rt::golang::zero_if_null"
    )]
    pub tasks: Vec<BackgroundTask>,
}

/// Go's time.Time in JSON, whose zero is None.
pub(crate) mod go_time {
    use std::time::SystemTime;

    use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(at: &Option<SystemTime>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&rfc3339_nano(at.unwrap_or_else(zero_time)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<SystemTime>, D::Error> {
        let Some(text) = Option::<String>::deserialize(from)? else {
            return Ok(None);
        };
        let at = parse_rfc3339(&text);
        let at = at.ok_or_else(|| D::Error::custom(format!("{text:?} is no time")))?;
        Ok(Some(at).filter(|at| *at != zero_time()))
    }
}

#[derive(Clone, Default)]
pub(crate) struct TerminalViews {
    pub owner: String,
    pub terminals: Arc<Vec<TerminalID>>,
}

/// A session's primary terminal, or those among which only the live ones can tell.
pub(crate) enum Shown {
    One(TerminalID),
    FirstLive(Vec<TerminalID>),
}

impl Monitor {
    pub fn set_policy(self: &Arc<Self>, policy: Policy) {
        self.lock().policy = policy;
    }

    pub fn policy(self: &Arc<Self>) -> Policy {
        self.lock().policy.clone()
    }

    pub fn label(self: &Arc<Self>) -> String {
        self.lock().label.clone()
    }

    pub(crate) fn log(&self, line: String) {
        self.registry.host.log(line);
    }

    pub(crate) fn current(&self) -> bool {
        self.registry.known.lock().monitors.contains_key(&self.id)
    }

    pub fn launched(self: &Arc<Self>, at: SystemTime) {
        let mut locked = self.lock();
        locked.started_at = Some(at);
        if locked.judged.observed.is_none() {
            let watched_since = locked.judged.watched_since;
            locked.judged = JudgedReplies::through(Some(at), watched_since);
        }
    }

    pub async fn touch(self: &Arc<Self>, at: SystemTime) -> bool {
        let view = {
            let mut locked = self.lock();
            locked.touched_at = Some(at);
            locked.view()
        };
        self.publish(view).await
    }

    pub fn set_terminals(&self, owner: impl Into<String>, terminals: Vec<TerminalID>) {
        *self.views.lock() = TerminalViews {
            owner: owner.into(),
            terminals: Arc::new(terminals),
        };
    }

    pub(crate) fn terminal_views(&self) -> TerminalViews {
        self.views.lock().clone()
    }

    pub(crate) async fn primary_terminal(self: &Arc<Self>) -> TerminalID {
        let shown = self.lock().shown_terminal();
        self.pick(shown).await
    }

    pub(crate) async fn pick(&self, shown: Shown) -> TerminalID {
        let shown = match shown {
            Shown::One(terminal) => return terminal,
            Shown::FirstLive(shown) => shown,
        };
        let live = self
            .registry
            .host
            .live_terminals(&CancelCtx::background())
            .await;
        let first_live = shown.iter().find(|terminal| live.contains(*terminal));
        first_live.or(shown.first()).cloned().unwrap_or_default()
    }
}

impl Locked<'_> {
    /// Asks which terminal is live only outside the lock, because the terminals' hosts answer that.
    pub(crate) fn shown_terminal(&self) -> Shown {
        if self.session.is_empty() && !self.conversation_input.terminal.is_empty() {
            return Shown::One(self.conversation_input.terminal.clone());
        }
        let views = self.monitor.terminal_views();
        let own = [self.watch.terminal_id.clone()];
        let terminals = match views.terminals.is_empty() && !self.watch.linked {
            true => &own[..],
            false => &views.terminals[..],
        };
        let host = &self.monitor.registry.host;
        let shown = terminals.iter();
        let shown = shown.filter(|terminal| host.view_owner(terminal) == views.owner);
        let mut shown: Vec<TerminalID> = shown.cloned().collect();
        match shown.len() {
            0 | 1 => Shown::One(shown.pop().unwrap_or_default()),
            _ => Shown::FirstLive(shown),
        }
    }
}
