//! The rules with many cases, compared with what Go answers. rustvalues_test.go prints the values.

use std::sync::{Arc, LazyLock};

use attn_harness::chatlog::{Context, Data, End, Entry, FailureKind, Outcome};
use attn_harness::harness::Voice;
use attn_protocol::{ChatConnection, ChatLimit, HarnessModel};
use attn_transcript::sessioncost::Observation;
use serde::Deserialize;
use serde_json::Value;

use super::catchup::cut_output;
use super::connections::Snapshot;
use super::idle::{IdleFacts, idle_compaction};
use super::spent::spent_by;
use super::{JournalEvent, at_millis, parse_journal_line};

#[derive(Deserialize)]
struct Values {
    idle: Vec<Idle>,
    lines: Vec<Line>,
    spent: Vec<Spent>,
    cuts: Vec<Cut>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Idle {
    chat: usize,
    r#in: i64,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Line {
    raw: String,
    kind: String,
    at: i64,
    seq: i64,
    pid: i64,
    code: i64,
    text: String,
    error: String,
}

#[derive(Deserialize)]
struct Spent {
    ends: Vec<End>,
    spent: Option<Value>,
}

#[derive(Deserialize)]
struct Cut {
    part: String,
    times: usize,
    bytes: usize,
    end: String,
}

static GO: LazyLock<Values> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../testdata/chat.json")).unwrap());

const NOW: i64 = 1_798_100_000_000;

fn idle_chats(mut each: impl FnMut(IdleFacts)) {
    let expiries = [
        0,
        -1,
        -NOW - 5,
        1,
        60_000,
        119_999,
        120_000,
        120_001,
        3_600_000,
        -3_600_000,
    ];
    for outcome in [
        "answered",
        "no_reply",
        "failed",
        "interrupted",
        "cut_short",
        "",
    ] {
        for used in [-1, 0, 199_999, 200_000, 900_000] {
            for (idle, compacted) in [(true, false), (true, true), (false, false), (false, true)] {
                for (model, of_end) in [("a", "a"), ("a", "b"), ("", "b"), ("a", "")] {
                    for expires in expiries {
                        let context = Context {
                            used,
                            size: 1_000_000,
                        };
                        let end = End {
                            outcome: Outcome::from(outcome.to_string()),
                            model: of_end.into(),
                            cache_expires_at: NOW + expires,
                            context: (used >= 0).then_some(context),
                            ..End::default()
                        };
                        each(IdleFacts {
                            end,
                            compacted,
                            idle,
                            model: model.into(),
                        });
                    }
                }
            }
        }
    }
}

#[test]
fn a_chat_is_compacted_when_go_compacts_it() {
    let (now, mut chat, mut compacted) = (at_millis(NOW), 0, Vec::new());
    idle_chats(|facts| {
        if let Some(at) = idle_compaction(&facts, now) {
            let after = at.duration_since(now).unwrap().as_millis() as i64;
            compacted.push(Idle { chat, r#in: after });
        }
        chat += 1;
    });
    assert_eq!(compacted, GO.idle);
}

#[test]
fn a_line_of_the_journal_reads_as_in_go() {
    for go in &GO.lines {
        let raw = go.raw.clone();
        let read = match parse_journal_line(raw.as_bytes()) {
            Err(error) => Line {
                raw,
                error,
                ..Line::default()
            },
            Ok(line) => {
                let read = Line {
                    raw,
                    at: line.at,
                    ..Line::default()
                };
                let text = |text: Vec<u8>| String::from_utf8(text).unwrap();
                match line.event {
                    JournalEvent::Started { pid } => Line {
                        kind: "s".into(),
                        pid,
                        ..read
                    },
                    JournalEvent::Exited { code } => Line {
                        kind: "x".into(),
                        code,
                        ..read
                    },
                    JournalEvent::ToAgent { seq, text: sent } => Line {
                        kind: ">".into(),
                        seq,
                        text: text(sent),
                        ..read
                    },
                    JournalEvent::FromAgent {
                        text: said,
                        unterminated,
                    } => Line {
                        kind: if unterminated { "u" } else { "<" }.into(),
                        text: text(said),
                        ..read
                    },
                }
            }
        };
        assert_eq!(read, *go);
    }
}

#[test]
fn a_chat_costs_what_go_counts() {
    for go in &GO.spent {
        let entries: Vec<Entry> = go
            .ends
            .iter()
            .zip('a'..)
            .map(|(end, id)| Entry {
                seq: 0,
                id: id.into(),
                changed: 0,
                data: Arc::new(Data::End(end.clone())),
                versions: Vec::new(),
            })
            .collect();
        let spent: Vec<Observation> = spent_by(&entries);
        let spent = serde_json::to_value(spent).unwrap();
        assert_eq!(spent, go.spent.clone().unwrap_or(Value::Array(Vec::new())));
    }
}

#[test]
fn a_calls_output_is_cut_where_go_cuts_it() {
    for go in &GO.cuts {
        let cut = cut_output(&go.part.repeat(go.times));
        assert_eq!(cut.len(), go.bytes);
        assert!(cut.ends_with(&go.end), "{} times {}", go.times, go.part);
    }
}

#[test]
fn a_refusal_names_the_limit_as_every_harness_does_and_a_key_only_a_provider_can_refuse() {
    let refusal = |state: &str, limit: &str| {
        let connection = ChatConnection {
            name: "North".into(),
            serves: vec!["north".into()],
            state: state.into(),
            limits: Some(vec![ChatLimit {
                name: limit.into(),
                serves: vec!["north".into()],
                percent: 100,
                resets_at: 20,
                minutes: None,
            }]),
            ..ChatConnection::default()
        };
        let model = HarnessModel {
            id: "north/a".into(),
            provider: "north".into(),
            ..HarnessModel::default()
        };
        let snapshot = Snapshot {
            connections: vec![connection],
            models: vec![model],
        };
        let refused = snapshot.refusal("north/a", 10, false, Voice::User).unwrap();
        (refused.kind, refused.limit)
    };
    for (name, words) in [
        ("5-hour", "5-hour limit"),
        ("weekly", "Weekly limit"),
        ("monthly", "Monthly limit"),
        ("", ""),
    ] {
        let named = (FailureKind::RateLimited, words.to_owned());
        assert_eq!(refusal("connected", name), named);
    }
    assert_eq!(refusal("none", "").0, FailureKind::SignedOut);
    assert_eq!(refusal("ended", "").0, FailureKind::SignedOut);
    assert_eq!(refusal("refused", "").0, FailureKind::KeyRefused);
}
