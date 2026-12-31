use attn_foundation::who::Address;
use attn_garden::garden::events::{self, *};
use attn_garden::inbox::{self, *};
use attn_protocol::Attachment;
use attn_rt::golang::quote;
use serde::Deserialize;
use std::time::{Duration, SystemTime};

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EventAsked {
    name: String,
    seed: String,
    payload: String,
}

fn parties() -> Vec<String> {
    let resolved = [
        "one",
        " two ",
        "",
        "three",
        "one-inbox",
        "one",
        "member:trellis",
        "two",
    ];
    seed_parties(resolved.map(String::from))
}

fn occurred(name: &str, seed: &str) -> Result<Occurrence, String> {
    let (one, user) = (attn_protocol::SessionID::new("one"), "user".into());
    let cause = CausePayload {
        caused_by_session_id: one,
        caused_by: user,
    };
    let moved = LifecyclePayload {
        attention_requested: true,
        caused_by_session_id: attn_protocol::SessionID::new("one"),
        directly_notified: "member:trellis".into(),
        ..LifecyclePayload::default()
    };
    let edge = EdgePayload {
        edge_kind: "blocks".into(),
        target_seed_id: "s-aaaaab".into(),
        caused_by: "attn".into(),
        ..EdgePayload::default()
    };
    let pull = HarvestWhenPayload {
        pull_request_id: "github.com:o/r#1".into(),
        ..HarvestWhenPayload::default()
    };
    let note = NoteAddedPayload {
        note_id: "n-aaaaaa".into(),
        ..NoteAddedPayload::default()
    };
    let blocker = UnblockedPayload {
        blocker_seed_id: "s-aaaaab".into(),
        ..UnblockedPayload::default()
    };
    let run = WorkReadyPayload {
        automation_run_id: "r".into(),
        ..WorkReadyPayload::default()
    };
    match name {
        "planted" => PLANTED.occur(seed, &cause),
        "tended" => TENDED.occur(seed, &moved),
        "parked" => PARKED.occur(seed, &moved),
        "harvested" => HARVESTED.occur(seed, &moved),
        "withered" => WITHERED.occur(seed, &moved),
        "replanted" => REPLANTED.occur(seed, &moved),
        "body_edited" => BODY_EDITED.occur(seed, &cause),
        "note_added" => NOTE_ADDED.occur(seed, &note),
        "file_changed" => FILE_CHANGED.occur(seed, &cause),
        "edge_linked" => EDGE_LINKED.occur(seed, &edge),
        "edge_unlinked" => EDGE_UNLINKED.occur(seed, &edge),
        "harvest_when_configured" => HARVEST_WHEN_CONFIGURED.occur(seed, &pull),
        "harvest_when_cleared" => HARVEST_WHEN_CLEARED.occur(seed, &pull),
        "unblocked" => UNBLOCKED.occur(seed, &blocker),
        "work_ready" => WORK_READY.occur(seed, &run),
        name => panic!("{name}"),
    }
}

#[test]
fn seed_events_ring_and_are_logged_as_gos_are() {
    let mut go = Go::read("events.");
    go.agrees("events.interpret", |question| {
        let asked: EventAsked = read(question);
        let Ok(decision) = interpret(&asked.name, &asked.seed, asked.payload.as_bytes()) else {
            return "error".into();
        };
        let reads = |session: &str, address: &str| format!("{session}-inbox") == address;
        let rung = recipients(&decision, parties(), reads);
        format!(
            "{} {} {} {}",
            decision.bell_name.is_none(),
            quote(decision.bell_name.unwrap_or_default()),
            quote(&decision.caused_by_session_id),
            quoted(rung)
        )
    });
    go.agrees("events.occur", |question| {
        let (name, seed) = two(question);
        let happened = match occurred(name, seed) {
            Ok(happened) => happened,
            Err(err) => return format!("error: {err}"),
        };
        let mut told = format!(
            "{} {} {}",
            happened.event.name, happened.subject, happened.payload
        );
        for detail in ["", " by hand "] {
            let entries = happened.entries(detail).unwrap();
            let entries = entries.iter().map(|entry| {
                format!(
                    "{{{} {} {}}}",
                    quote(&entry.seed),
                    quote(entry.kind),
                    quote(&entry.body)
                )
            });
            told += &format!("\n{}", list(entries));
        }
        told
    });
    go.agrees("events.pending", |question| {
        let (bell, recipient) = two(question);
        let valid = validate_pending_bell(bell).map_or_else(|err| err, |()| "fine".into());
        format!(
            "{valid} {}",
            told(recipient_eligible(bell, recipient, &parties()))
        )
    });
    let changes = [
        "",
        "planted",
        "tended",
        "parked",
        "harvested",
        "withered",
        "replanted",
        "body.edited",
        "note.added",
        "file.changed",
        "edge.linked",
        "edge.unlinked",
        "harvest_when.configured",
        "harvest_when.cleared",
        "unblocked",
        "work.ready",
        "unknown",
    ];
    go.agrees("events.change", |change| {
        let stronger = changes
            .into_iter()
            .filter(|next| stronger_change(change, next));
        let named = format!("garden.seed.{change}");
        format!(
            "{} {} {} {} {}",
            events::change(&named),
            events::change(change),
            change_closes(change),
            change_unblocks(change),
            list(stronger)
        )
    });
    go.all_asked();
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RecordAsked {
    notified_at: String,
    read_at: String,
    held: bool,
}

#[test]
fn an_inbox_tells_its_items_apart_as_gos_does() {
    let mut go = Go::read("inbox.");
    let message = |as_user, turn: &str| Message {
        id: String::new(),
        sender: None,
        body: String::new(),
        created_at: String::new(),
        turn: attn_protocol::PeerTurn::from_wire(turn),
        as_user,
    };
    let peers = [
        None,
        Some(message(false, "")),
        Some(message(true, "")),
        Some(message(false, "steer")),
    ];
    go.agrees("inbox.kinds", |kind| {
        let peers = peers.iter().map(Option::as_ref);
        let told = peers.map(|peer| format!("{} {}", users_voice(kind, peer), typed(kind, peer)));
        told.collect::<Vec<_>>().join(" ")
    });
    go.agrees("inbox.state", |question| {
        let asked: RecordAsked = read(question);
        let record = PeerRecord {
            to: Address::tender_of("s-aaaaaa"),
            message: message(false, ""),
            read_by: Default::default(),
            notified_at: asked.notified_at,
            read_at: asked.read_at,
            delivered_as: Default::default(),
            turn_lapse: String::new(),
            held: asked.held,
        };
        record.state().as_str().into()
    });
    go.agrees("inbox.due", |seconds| {
        let now = seeds::now();
        let last = seconds.parse::<i64>().ok().map(|seconds| {
            let apart = Duration::from_secs(seconds.unsigned_abs());
            if seconds < 0 {
                now + apart
            } else {
                now - apart
            }
        });
        let since = due(last, now).duration_since(SystemTime::UNIX_EPOCH);
        since.unwrap().as_secs().to_string()
    });
    let attachments = [
        ("a \"b\".png", "image/png", 12, "at-1"),
        ("é\n.txt", "text/plain", 0, "at-2"),
    ];
    let attachments = attachments.map(|(name, media_type, bytes, id)| Attachment {
        bytes,
        id: id.into(),
        media_type: media_type.into(),
        name: name.into(),
    });
    go.agrees("inbox.quick_capture", |message| {
        [
            quick_capture_text(message, None, &[]),
            quick_capture_text(message, None, &attachments),
            inbox::file_lines(&attachments),
        ]
        .join("|")
    });
    go.all_asked();
}
