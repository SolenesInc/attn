//! Runtime state shared across `attn-store`, `attn-session-monitor`, and `attnd`.

use std::collections::BTreeMap;
use std::time::SystemTime;

pub use attn_foundation::branch::BranchInfo;
use attn_protocol::SessionState;
use attn_rt::gojson::is_default;
use attn_rt::golang;
use attn_transcript::sessioncost::Checkpoint;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::harness::TerminalID;
use crate::moment::{self, Moment};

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnStamps {
    #[serde(
        alias = "OpenedAt",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub opened_at: Moment,
    #[serde(
        alias = "SettledAt",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub settled_at: Moment,
    #[serde(
        alias = "SettledBy",
        with = "settler",
        skip_serializing_if = "Option::is_none"
    )]
    pub settled_by: Option<Settler>,
    #[serde(
        alias = "SnoozedUntil",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub snoozed_until: Moment,
    #[serde(
        alias = "AgentAt",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub agent_at: Moment,
    #[serde(
        alias = "RequestedAt",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub requested_at: Moment,
    #[serde(
        alias = "CaptureAt",
        with = "moment",
        skip_serializing_if = "Option::is_none"
    )]
    pub capture_at: Moment,
}

impl TurnStamps {
    pub fn same_persisted(&self, other: &TurnStamps) -> bool {
        self.opened_at == other.opened_at
            && self.settled_at == other.settled_at
            && self.snoozed_until == other.snoozed_until
            && self.agent_at == other.agent_at
            && self.requested_at == other.requested_at
            && self.capture_at == other.capture_at
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSettleView {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub fires_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub held: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub dismiss_armed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub route: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub sequence: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecordExtra {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub route: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(skip_serializing_if = "is_default")]
    pub sequence: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationObservation {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub native_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcript_path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub forked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exit {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lifecycle_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub terminal: TerminalID,
    #[serde(skip_serializing_if = "is_default")]
    pub stopped: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub held: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub cols: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub rows: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub code: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub signal: String,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub at: Moment,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FileReport {
    pub sequence: u64,
    #[serde(with = "moment")]
    pub at: Option<SystemTime>,
    #[serde(skip_serializing_if = "is_default")]
    pub away_from_home: bool,
}

impl FileReport {
    pub fn same(&self, other: &FileReport) -> bool {
        self.sequence == other.sequence && self.at == other.at
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct SavedFileReports {
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub sent: BTreeMap<String, FileReport>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub edited: BTreeMap<String, FileReport>,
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundTask {
    #[serde(flatten)]
    pub task: attn_protocol::BackgroundTask,
    #[serde(rename = "StartedAt", with = "moment")]
    pub started_at: Option<SystemTime>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    pub reported: bool,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub tasks: Vec<BackgroundTask>,
}

/// Compact runtime state embedded in `RuntimeRecord` and carried directly in `bus_events`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeCore {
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
    #[serde(skip_serializing_if = "is_default")]
    pub auto_settle: AutoSettleView,
    #[serde(skip_serializing_if = "is_default")]
    pub user_run: bool,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_user_run_at: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub user_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub notification_stop: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub turn: TurnStamps,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub harness_title: String,
    #[serde(skip_serializing_if = "is_default")]
    pub branch: BranchInfo,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_model_request_at: Moment,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub last_seen: Moment,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub driver_run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub driver_path: String,
}

/// Full runtime state of one session, shared by `attn-store`, `attn-session-monitor`, and `attnd`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeRecord {
    pub core: RuntimeCore,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub judged_through: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub conversation: ConversationObservation,
    #[serde(skip_serializing_if = "is_default")]
    pub run_record_extra: RunRecordExtra,
    pub cost: Checkpoint,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit: Option<Exit>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub pull_requests: BTreeMap<String, PullRequest>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub sent_files: BTreeMap<String, FileReport>,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    pub edited_files: BTreeMap<String, FileReport>,
    pub background: Background,
}

impl RuntimeRecord {
    pub fn run_record(&self) -> RunRecord {
        RunRecord {
            route: self.run_record_extra.route.clone(),
            owner: self.run_record_extra.owner.clone(),
            id: self.core.driver_run_id.clone(),
            sequence: self.run_record_extra.sequence,
            note: self.run_record_extra.note.clone(),
            path: self.core.driver_path.clone(),
        }
    }

    pub fn set_run_record(&mut self, run: RunRecord) {
        self.core.driver_run_id = run.id;
        self.core.driver_path = run.path;
        self.run_record_extra = RunRecordExtra {
            route: run.route,
            owner: run.owner,
            sequence: run.sequence,
            note: run.note,
        };
    }

    pub fn encode_pull_requests(&self) -> String {
        if self.pull_requests.is_empty() {
            return String::new();
        }
        let unsequenced = |link: &PullRequest| PullRequest {
            sequence: 0,
            ..link.clone()
        };
        let saved: BTreeMap<&String, PullRequest> = self
            .pull_requests
            .iter()
            .map(|(id, link)| (id, unsequenced(link)))
            .collect();
        golang::json(&saved).unwrap_or_default()
    }

    pub fn encode_background(&self) -> String {
        if !self.background.reported && self.background.tasks.is_empty() {
            return String::new();
        }
        golang::json(&self.background).unwrap_or_default()
    }

    pub fn encode_file_reports(&self) -> String {
        if self.sent_files.is_empty() && self.edited_files.is_empty() {
            return String::new();
        }
        let reports = SavedFileReports {
            sent: self.sent_files.clone(),
            edited: self.edited_files.clone(),
        };
        golang::json(&reports).unwrap_or_default()
    }

    /// Whether every column written by `UPSERT_SESSION_RUNTIME` matches `other`.
    pub fn same_persisted(&self, other: &RuntimeRecord) -> bool {
        let (a, b) = (&self.core, &other.core);
        a.live == b.live
            && a.state == b.state
            && a.state_since == b.state_since
            && a.state_updated == b.state_updated
            && a.turn.same_persisted(&b.turn)
            && a.last_model_request_at == b.last_model_request_at
            && a.driver_run_id == b.driver_run_id
            && a.driver_path == b.driver_path
            && self.run_record_extra == other.run_record_extra
            && a.branch == b.branch
            && a.harness_title == b.harness_title
            && a.last_seen == b.last_seen
            && self.conversation.native_id == other.conversation.native_id
            && self.conversation.transcript_path == other.conversation.transcript_path
            && a.notification_stop == b.notification_stop
            && self.judged_through == other.judged_through
            && a.failure == b.failure
            && a.pick_failure == b.pick_failure
            && self.encode_pull_requests() == other.encode_pull_requests()
            && self.encode_background() == other.encode_background()
    }
}

/// Text that does not read is as good as none.
pub fn decode_stored_json<T: serde::de::DeserializeOwned + Default>(raw: &str) -> T {
    if raw.is_empty() {
        return T::default();
    }
    serde_json::from_str(raw).unwrap_or_default()
}
