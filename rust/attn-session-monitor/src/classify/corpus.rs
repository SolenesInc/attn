use std::collections::BTreeMap;

use attn_harness::Error;
use attn_harness::harness::{AssistantReply, NoNewAssistantTurn};
use attn_rt::golang::quote;

use super::{Decision, StopClassification, after_transcript, after_verdict, before_transcript};
use crate::lane::{Placement, allowed_for_phase};
use crate::{classify_from_marker, is_composer_keystroke};

type Answers = BTreeMap<String, String>;

fn decided(decision: Decision) -> String {
    let (action, state, reason) = match &decision {
        Decision::Apply { state, reason } => ("apply", state.as_str(), *reason),
        Decision::ReadTranscript => ("read", "", ""),
        Decision::RunClassifier => ("classify", "", ""),
        Decision::Skip { reason } => ("skip", "", *reason),
    };
    format!("{action} {state} {reason}")
}

fn stops() -> Answers {
    let failed = || Error::from("failed");
    let mut stops = Answers::new();
    for yielded in [false, true] {
        let stop = StopClassification {
            yielded,
            ..StopClassification::default()
        };
        for (reads, classifies) in [(false, false), (false, true), (true, false), (true, true)] {
            let decision = before_transcript(reads, classifies, &stop);
            let asked = format!("before {reads} {classifies} {yielded}");
            stops.insert(asked, decided(decision));
        }
        for text in ["", " \n\t", "Done."] {
            let said = AssistantReply {
                text: text.into(),
                ..AssistantReply::default()
            };
            let replies = [
                ("", Ok(said)),
                ("none", Err(NoNewAssistantTurn.into())),
                ("failed", Err(failed())),
            ];
            for (name, reply) in replies {
                let asked = format!("after {} {} {yielded}", quote(name), quote(text));
                stops.insert(asked, decided(after_transcript(&reply, &stop)));
            }
        }
        for verdict in ["idle", "waiting_input", "unknown", "parked", ""] {
            let decision = after_verdict(&Ok(verdict.into()), &stop);
            stops.insert(
                format!("verdict {} {yielded}", quote(verdict)),
                decided(decision),
            );
        }
        let decision = after_verdict(&Err(failed()), &stop);
        stops.insert(format!("verdict failed {yielded}"), decided(decision));
    }
    stops
}

fn phases() -> Answers {
    let placements = [
        Placement::WhenPromptReady,
        Placement::WhenWorkingOrPromptReady,
        Placement::AtTurnBoundary,
    ];
    let states = [
        "launching",
        "working",
        "pending_approval",
        "waiting_input",
        "idle",
        "unknown",
        "scheduled",
        "recoverable",
        "",
    ];
    let reasons = [
        "",
        "background_parked",
        "heartbeat_busy",
        "folder_trust_question",
        "classifier_verdict",
    ];
    let mut phases = Answers::new();
    for (number, placement) in placements.into_iter().enumerate() {
        for state in states {
            for reason in reasons {
                if let Err(err) = allowed_for_phase(
                    placement,
                    &attn_protocol::SessionState::from_wire(state),
                    reason,
                ) {
                    let asked = format!("{number} {} {}", quote(state), quote(reason));
                    phases.insert(asked, err.to_string());
                }
            }
        }
    }
    phases
}

fn keys() -> Answers {
    let sources = [
        "user",
        "",
        "agent",
        "automation",
        "attach_replay",
        "pointer",
        "response",
    ];
    let typed = [
        "",
        "x",
        "\r",
        "\x1b[M !!",
        "\x1b[<35;12;20M",
        "\x1b[<0;32;26M\x1b[<3;32;26m",
        "\x1b[<35;12",
        "\x1b[I",
        "\x1b[O",
        "\x1b[Ox",
        "\x1b[<35;12;20Mx",
        "\x1b[0n",
    ];
    let mut keys = Answers::new();
    for source in sources {
        for typed in typed {
            let edits = is_composer_keystroke(source, typed.as_bytes());
            keys.insert(
                format!("{} {}", quote(source), quote(typed)),
                edits.to_string(),
            );
        }
    }
    keys
}

fn markers() -> Answers {
    let texts = [
        "",
        "Which page?",
        "Done. <!-- attn:state=idle -->",
        "Which? <!-- attn:state=waiting_input -->",
        "<!-- attn:state=idle -->\nMore.",
        "<!-- attn:state=dreaming -->",
        "<!-- attn:state=idle --> <!-- attn:state=waiting_input -->",
    ];
    let judged = |text: &str| {
        let state = classify_from_marker(|_| {}, "session", text);
        (text.into(), state.unwrap_or_else(|err| err.to_string()))
    };
    texts.into_iter().map(judged).collect()
}

#[test]
fn the_monitors_rules_answer_as_go_printed() {
    let printed = include_str!("../../testdata/rules.json");
    let mut printed: BTreeMap<String, Answers> = serde_json::from_str(printed).unwrap();
    let mut answered = |group: &str| printed.remove(group).unwrap();
    assert_eq!(stops(), answered("stops"));
    assert_eq!(phases(), answered("phases"));
    assert_eq!(keys(), answered("keys"));
    assert_eq!(markers(), answered("markers"));
    assert!(printed.is_empty());
}
