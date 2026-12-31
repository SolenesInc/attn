use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

pub use attn_foundation::branch::BranchInfo;
use attn_protocol::{SavedPath, SessionState};
use attn_rt::bus::Event;
use attn_rt::gojson::is_default;
use attn_rt::golang;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::harness::TerminalID;
use crate::moment::{self, Moment};

pub mod arc {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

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

    pub fn map_is_empty<K, V>(value: &Arc<BTreeMap<K, V>>) -> bool {
        value.is_empty()
    }

    pub fn vec_is_empty<T>(value: &Arc<Vec<T>>) -> bool {
        value.is_empty()
    }
}

pub mod opt_arc {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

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
    #[serde(skip_serializing_if = "SavedPath::is_empty")]
    pub transcript_path: SavedPath,
    #[serde(skip_serializing_if = "is_default")]
    pub forked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exit {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lifecycle_id: String,
    #[serde(skip_serializing_if = "TerminalID::is_empty")]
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
    #[serde(with = "arc", skip_serializing_if = "arc::map_is_empty")]
    pub sent: Arc<BTreeMap<String, FileReport>>,
    #[serde(with = "arc", skip_serializing_if = "arc::map_is_empty")]
    pub edited: Arc<BTreeMap<String, FileReport>>,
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
    #[serde(with = "arc", skip_serializing_if = "arc::vec_is_empty")]
    pub tasks: Arc<Vec<BackgroundTask>>,
}

impl Background {
    pub fn is_empty(&self) -> bool {
        !self.reported && self.tasks.is_empty()
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictClaim {
    Waiting,
    Idle,
    Parked,
}

impl VerdictClaim {
    pub fn from_state(state: &str) -> Option<VerdictClaim> {
        match state {
            "waiting_input" => Some(VerdictClaim::Waiting),
            "idle" => Some(VerdictClaim::Idle),
            "parked" => Some(VerdictClaim::Parked),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingVerdict {
    pub claim: VerdictClaim,
    #[serde(with = "moment::required")]
    pub observed_at: SystemTime,
    #[serde(default, with = "moment", skip_serializing_if = "Option::is_none")]
    pub reply_at: Moment,
    #[serde(default, skip_serializing_if = "is_default")]
    pub turn_applied: bool,
    #[serde(default, with = "moment", skip_serializing_if = "Option::is_none")]
    pub applied_at: Moment,
}

impl StandingVerdict {
    pub fn record_applied(&mut self, at: Moment, overwrite: bool) {
        self.turn_applied = true;
        if overwrite || self.applied_at.is_none() {
            self.applied_at = at;
        }
    }

    pub fn preserve_waiting(
        standing: &mut Option<StandingVerdict>,
        state: &SessionState,
        state_since: Moment,
        failure: &str,
    ) -> bool {
        if *state != SessionState::WaitingInput
            || !failure.is_empty()
            || standing
                .as_ref()
                .is_some_and(|v| v.claim == VerdictClaim::Waiting)
        {
            return false;
        }
        let Some(since) = state_since else {
            return false;
        };
        *standing = Some(StandingVerdict {
            claim: VerdictClaim::Waiting,
            observed_at: since,
            reply_at: None,
            turn_applied: true,
            applied_at: Some(since),
        });
        true
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeRecord {
    pub core: RuntimeCore,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing_verdict: Option<StandingVerdict>,
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub judged_through: Moment,
    #[serde(skip_serializing_if = "is_default")]
    pub conversation: ConversationObservation,
    #[serde(skip_serializing_if = "is_default")]
    pub run_record_extra: RunRecordExtra,
    #[serde(with = "opt_arc", skip_serializing_if = "Option::is_none")]
    pub exit: Option<Arc<Exit>>,
    #[serde(with = "arc", skip_serializing_if = "arc::map_is_empty")]
    pub pull_requests: Arc<BTreeMap<String, PullRequest>>,
    #[serde(with = "arc", skip_serializing_if = "arc::map_is_empty")]
    pub sent_files: Arc<BTreeMap<String, FileReport>>,
    #[serde(with = "arc", skip_serializing_if = "arc::map_is_empty")]
    pub edited_files: Arc<BTreeMap<String, FileReport>>,
    #[serde(skip_serializing_if = "Background::is_empty")]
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
        if self.background.is_empty() {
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

    pub fn encode_standing_verdict(&self) -> String {
        match &self.standing_verdict {
            Some(verdict) => serde_json::to_string(verdict).unwrap_or_default(),
            None => String::new(),
        }
    }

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
            && self.standing_verdict == other.standing_verdict
            && a.failure == b.failure
            && a.pick_failure == b.pick_failure
            && self.encode_pull_requests() == other.encode_pull_requests()
            && self.encode_background() == other.encode_background()
    }
}

pub fn decode_standing_verdict(raw: &str) -> Option<StandingVerdict> {
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str(raw).ok()
}

fn causal_mark(record: &RuntimeRecord) -> Option<SystemTime> {
    let state_updated = (record.core.state != SessionState::Recoverable)
        .then_some(record.core.state_updated)
        .flatten();
    let verdict_at = record
        .standing_verdict
        .as_ref()
        .map(|verdict| verdict.applied_at.unwrap_or(verdict.observed_at));
    record
        .core
        .last_model_request_at
        .max(record.judged_through)
        .max(state_updated)
        .max(verdict_at)
}

pub fn merge_revival_record(home: RuntimeRecord, local: RuntimeRecord) -> RuntimeRecord {
    let local_newer = causal_mark(&local) > causal_mark(&home);
    let (mut winner, other) = match local_newer {
        true => (local, home),
        false => (home, local),
    };
    if winner.conversation.native_id.is_empty() {
        winner.conversation.native_id = other.conversation.native_id;
    }
    if winner.conversation.transcript_path.is_empty() {
        winner.conversation.transcript_path = other.conversation.transcript_path;
    }
    if local_newer && winner.core.turn.opened_at == other.core.turn.opened_at {
        if other.core.turn.settled_at > winner.core.turn.settled_at {
            winner.core.turn.settled_at = other.core.turn.settled_at;
            winner.core.turn.settled_by = other.core.turn.settled_by;
        }
        if other.core.turn.snoozed_until > winner.core.turn.snoozed_until {
            winner.core.turn.snoozed_until = other.core.turn.snoozed_until;
        }
    }
    winner
}

pub fn decode_stored_json<T: serde::de::DeserializeOwned + Default>(raw: &str) -> T {
    if raw.is_empty() {
        return T::default();
    }
    serde_json::from_str(raw).unwrap_or_default()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeFactPayload {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub settled_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core: Option<RuntimeCore>,
}

pub fn session_runtime_fact(
    name: &'static str,
    session: &str,
    core: RuntimeCore,
    settled_by: Option<Settler>,
) -> Event {
    let payload = RuntimeFactPayload {
        settled_by: settled_by.map(Settler::as_str).unwrap_or_default().into(),
        core: Some(core),
    };
    Event::with_payload(name, session, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_fact_payload_keeps_settled_by_and_falls_back_on_pre_upgrade_snapshot() {
        let core = RuntimeCore {
            state: SessionState::WaitingInput,
            user_stop: true,
            ..RuntimeCore::default()
        };
        let event = session_runtime_fact(
            "session.state.changed",
            "s-1",
            core.clone(),
            Some(Settler::User),
        );
        let raw: serde_json::Value = serde_json::from_str(&event.payload).unwrap();
        assert_eq!(raw["settled_by"], "user");
        assert!(raw.get("snapshot").is_none());
        let decoded: RuntimeFactPayload = event.decode().unwrap();
        assert_eq!(decoded.settled_by, "user");
        assert_eq!(decoded.core, Some(core));

        let pre_upgrade = Event {
            payload: r#"{"settled_by":"agent","snapshot":{"state":"waiting_input","live":true}}"#
                .into(),
            ..Event::new("session.state.changed", "s-1")
        };
        let old: RuntimeFactPayload = pre_upgrade.decode().unwrap();
        assert_eq!(old.settled_by, "agent");
        assert!(old.core.is_none());
    }

    fn t(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)
    }

    fn waiting_verdict(observed: u64, reply: Option<u64>, applied: Option<u64>) -> StandingVerdict {
        StandingVerdict {
            claim: VerdictClaim::Waiting,
            observed_at: t(observed),
            reply_at: reply.map(t),
            turn_applied: applied.is_some(),
            applied_at: applied.map(t),
        }
    }

    #[test]
    fn standing_verdict_round_trips_and_affects_same_persisted() {
        let verdict = waiting_verdict(100, Some(99), Some(101));
        let a = RuntimeRecord {
            standing_verdict: Some(verdict.clone()),
            ..RuntimeRecord::default()
        };
        let encoded = a.encode_standing_verdict();
        assert_eq!(decode_standing_verdict(&encoded), Some(verdict));
        assert_eq!(decode_standing_verdict(""), None);
        assert_eq!(decode_standing_verdict("not-json"), None);

        let b = RuntimeRecord::default();
        assert!(!a.same_persisted(&b));
        assert!(a.same_persisted(&a.clone()));
    }

    #[test]
    fn merge_revival_record_follows_causal_order_without_resurrecting_stale_verdicts() {
        let home_waiting = RuntimeRecord {
            core: RuntimeCore {
                state: SessionState::Recoverable,
                state_updated: Some(t(500)),
                last_model_request_at: Some(t(100)),
                turn: TurnStamps {
                    opened_at: Some(t(101)),
                    settled_at: Some(t(120)),
                    settled_by: Some(Settler::User),
                    ..TurnStamps::default()
                },
                ..RuntimeCore::default()
            },
            standing_verdict: Some(waiting_verdict(100, Some(99), Some(101))),
            judged_through: Some(t(99)),
            ..RuntimeRecord::default()
        };

        let merged_empty_local =
            merge_revival_record(home_waiting.clone(), RuntimeRecord::default());
        assert_eq!(
            merged_empty_local.standing_verdict,
            home_waiting.standing_verdict
        );
        assert_eq!(merged_empty_local.core.turn, home_waiting.core.turn);

        let local_older = RuntimeRecord {
            core: RuntimeCore {
                state: SessionState::Working,
                state_updated: Some(t(90)),
                last_model_request_at: Some(t(80)),
                ..RuntimeCore::default()
            },
            standing_verdict: None,
            judged_through: Some(t(70)),
            ..RuntimeRecord::default()
        };
        let home_wins = merge_revival_record(home_waiting.clone(), local_older);
        assert_eq!(home_wins.standing_verdict, home_waiting.standing_verdict);
        assert_eq!(home_wins.core.turn.settled_at, Some(t(120)));

        let local_newer_offline_turn = RuntimeRecord {
            core: RuntimeCore {
                state: SessionState::Working,
                state_updated: Some(t(200)),
                last_model_request_at: Some(t(190)),
                ..RuntimeCore::default()
            },
            standing_verdict: None,
            judged_through: Some(t(99)),
            ..RuntimeRecord::default()
        };
        let local_wins = merge_revival_record(home_waiting.clone(), local_newer_offline_turn);
        assert_eq!(
            local_wins.standing_verdict, None,
            "recoverable home state_updated (500) must not beat newer local offline work (200), and stale home verdict must not be resurrected"
        );
        assert_eq!(local_wins.core.last_model_request_at, Some(t(190)));

        let local_same_turn_unsettled = RuntimeRecord {
            core: RuntimeCore {
                state: SessionState::WaitingInput,
                state_updated: Some(t(101)),
                last_model_request_at: Some(t(100)),
                turn: TurnStamps {
                    opened_at: Some(t(101)),
                    settled_at: None,
                    ..TurnStamps::default()
                },
                ..RuntimeCore::default()
            },
            standing_verdict: Some(waiting_verdict(100, Some(99), Some(101))),
            judged_through: Some(t(99)),
            ..RuntimeRecord::default()
        };
        let tie_keeps_home_settle =
            merge_revival_record(home_waiting.clone(), local_same_turn_unsettled);
        assert_eq!(tie_keeps_home_settle.core.turn.settled_at, Some(t(120)));
        assert_eq!(
            tie_keeps_home_settle.core.turn.settled_by,
            Some(Settler::User)
        );
    }
}
