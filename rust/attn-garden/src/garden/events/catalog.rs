use attn_protocol::SessionID;
use attn_rt::gojson::is_default;
use serde::Serialize;

use super::{Definition, EntryRule, Event, Payload, PayloadFields, Policy, Shape};

const PREFIX: &str = "garden.seed.";

pub const BELL_SEED_ACTIVITY: &str = "seed activity";

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CausePayload {
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for CausePayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LifecyclePayload {
    pub attention_requested: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
    #[serde(skip_serializing_if = "is_default")]
    pub directly_notified_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub directly_notified: String,
}

impl Payload for LifecyclePayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("attention_requested", Shape::RequiredBool),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
        ("directly_notified_session_id", Shape::Text),
        ("directly_notified", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NoteAddedPayload {
    pub note_id: String,
    pub attention_requested: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for NoteAddedPayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("note_id", Shape::RequiredText),
        ("attention_requested", Shape::RequiredBool),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EdgePayload {
    pub edge_kind: String,
    pub target_seed_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for EdgePayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("edge_kind", Shape::RequiredText),
        ("target_seed_id", Shape::RequiredText),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HarvestWhenPayload {
    pub pull_request_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for HarvestWhenPayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("pull_request_id", Shape::RequiredText),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UnblockedPayload {
    pub blocker_seed_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for UnblockedPayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("blocker_seed_id", Shape::RequiredText),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WorkReadyPayload {
    pub automation_run_id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by_session_id: SessionID,
    #[serde(skip_serializing_if = "is_default")]
    pub caused_by: String,
}

impl Payload for WorkReadyPayload {
    const FIELDS: PayloadFields = PayloadFields(&[
        ("automation_run_id", Shape::RequiredText),
        ("caused_by_session_id", Shape::Text),
        ("caused_by", Shape::Text),
    ]);
}

/// A new seed's log starts with its first change. The edges it is planted with log on their other ends.
pub const PLANTED: Event<CausePayload> =
    Event::new("garden.seed.planted", Policy::Quiet, EntryRule::None);
pub const TENDED: Event<LifecyclePayload> = Event::new(
    "garden.seed.tended",
    Policy::RingWhenAsked,
    EntryRule::Move("tended"),
);
pub const PARKED: Event<LifecyclePayload> = Event::new(
    "garden.seed.parked",
    Policy::RingWhenAsked,
    EntryRule::Move("parked"),
);
pub const HARVESTED: Event<LifecyclePayload> = Event::new(
    "garden.seed.harvested",
    Policy::RingWhenAsked,
    EntryRule::Move("harvested"),
);
pub const WITHERED: Event<LifecyclePayload> = Event::new(
    "garden.seed.withered",
    Policy::RingWhenAsked,
    EntryRule::Move("withered"),
);
pub const REPLANTED: Event<LifecyclePayload> = Event::new(
    "garden.seed.replanted",
    Policy::RingWhenAsked,
    EntryRule::Move("replanted"),
);
pub const BODY_EDITED: Event<CausePayload> =
    Event::new("garden.seed.body.edited", Policy::Quiet, EntryRule::Edit);
/// The note it names is the entry.
pub const NOTE_ADDED: Event<NoteAddedPayload> = Event::new(
    "garden.seed.note.added",
    Policy::RingWhenAsked,
    EntryRule::None,
);
/// The watcher of the seed's folder fires it for every change of a file. Attach and detach write their own entries.
pub const FILE_CHANGED: Event<CausePayload> =
    Event::new("garden.seed.file.changed", Policy::Quiet, EntryRule::None);
pub const EDGE_LINKED: Event<EdgePayload> = Event::new(
    "garden.seed.edge.linked",
    Policy::Quiet,
    EntryRule::Link { linked: true },
);
pub const EDGE_UNLINKED: Event<EdgePayload> = Event::new(
    "garden.seed.edge.unlinked",
    Policy::Quiet,
    EntryRule::Link { linked: false },
);
pub const HARVEST_WHEN_CONFIGURED: Event<HarvestWhenPayload> = Event::new(
    "garden.seed.harvest_when.configured",
    Policy::Ring,
    EntryRule::Move(""),
);
pub const HARVEST_WHEN_CLEARED: Event<HarvestWhenPayload> = Event::new(
    "garden.seed.harvest_when.cleared",
    Policy::Ring,
    EntryRule::Move(""),
);
pub const UNBLOCKED: Event<UnblockedPayload> = Event::new(
    "garden.seed.unblocked",
    Policy::Ring,
    EntryRule::Move("ready"),
);
/// An automation run started work and the seed did not change. The run's outcome note records what it did.
pub const WORK_READY: Event<WorkReadyPayload> =
    Event::new("garden.seed.work.ready", Policy::Ring, EntryRule::None);

pub const CATALOG: [Definition; 15] = [
    PLANTED.definition,
    TENDED.definition,
    PARKED.definition,
    HARVESTED.definition,
    WITHERED.definition,
    REPLANTED.definition,
    BODY_EDITED.definition,
    NOTE_ADDED.definition,
    FILE_CHANGED.definition,
    EDGE_LINKED.definition,
    EDGE_UNLINKED.definition,
    HARVEST_WHEN_CONFIGURED.definition,
    HARVEST_WHEN_CLEARED.definition,
    UNBLOCKED.definition,
    WORK_READY.definition,
];

pub fn change(name: &str) -> &str {
    name.strip_prefix(PREFIX).unwrap_or(name)
}

const WEAKEST_FIRST: [Definition; 10] = [
    NOTE_ADDED.definition,
    WORK_READY.definition,
    HARVEST_WHEN_CLEARED.definition,
    HARVEST_WHEN_CONFIGURED.definition,
    TENDED.definition,
    REPLANTED.definition,
    PARKED.definition,
    UNBLOCKED.definition,
    WITHERED.definition,
    HARVESTED.definition,
];

/// Whether the next change says more about a seed than the one held for its reader.
pub fn stronger_change(held: &str, next: &str) -> bool {
    let strength = |of: &str| {
        WEAKEST_FIRST
            .iter()
            .position(|event| change(event.name) == of)
    };
    strength(next) > strength(held)
}

pub fn change_closes(of: &str) -> bool {
    of == change(HARVESTED.definition.name) || of == change(WITHERED.definition.name)
}

pub fn change_unblocks(of: &str) -> bool {
    of == change(UNBLOCKED.definition.name)
}
