//! Go's own tables of the attention rules, and how the supervisor falls back from one model to the next.

use std::time::Duration;

use attn_harness::attention::{
    Age, Background, Cost, DECIDER_NONE, Delegate, DoneWorker, Facts, Failure, Kind, Label, Launch,
    Model, Recipient, RunStarter, Seed, Supervisor, Task, Tool, Undecided, Verdict, Wake, WakeKind,
    breaks_snooze, opens_turn, rule_names, rules,
};
use attn_harness::sessionstate::Reason;
use attn_protocol::SessionState;
use attn_rt::CancelCtx;

fn age(seconds: u64) -> Age {
    Age(Duration::from_secs(seconds))
}

fn idle(starter: RunStarter) -> Facts {
    Facts {
        state: SessionState::Idle,
        run_started_by: Some(starter),
        background: Background::Reported(Vec::new()),
        ..Facts::default()
    }
}

fn delegated(to: Recipient, seed: &str, checks: usize) -> Facts {
    Facts {
        launch: Launch::ByDelegation,
        result_goes_to: to,
        stake: Some(Seed {
            id: seed.into(),
            status: "harvested".into(),
            checks_done: checks,
            checks_total: checks,
            ..Seed::default()
        }),
        ..idle(RunStarter::Notification)
    }
}

fn task(kind: &str, agent_type: &str) -> Background {
    Background::Reported(vec![Task {
        kind: kind.into(),
        agent_type: agent_type.into(),
        wakes_agent: "exit".into(),
        age: age(3),
        ..Task::default()
    }])
}

struct Row {
    point: &'static str,
    rule: &'static str,
    kind: Kind,
    label: Option<Label>,
    facts: Facts,
}

/// Points of the facts eval (facts_dataset_v4.jsonl, by id), rewritten without transcript text.
fn rows() -> [Row; 13] {
    use Recipient::{Dispatcher, Nobody};
    [
        Row {
            point: "work-FnGhmPVYZg",
            rule: "tool_open",
            kind: Kind::Open,
            label: Some(Label::AsksYou),
            facts: Facts {
                state: SessionState::PendingApproval,
                turn_owed: true,
                open_tool: Some(Tool {
                    reason: "AskUserQuestion".into(),
                    open_for: age(20 * 60),
                }),
                stake: Some(Seed {
                    id: "s-5qqtaf".into(),
                    status: "growing".into(),
                    ..Seed::default()
                }),
                delegates: vec![Delegate {
                    session: attn_protocol::SessionID::new("8cd31fbd"),
                    stake: "s-2r078a".into(),
                    live: true,
                    reports_here: true,
                    ..Delegate::default()
                }],
                ..delegated(Dispatcher, "", 0)
            },
        },
        Row {
            point: "pos-71996cb6-r17",
            rule: "turn_owed",
            kind: Kind::Open,
            label: Some(Label::UnreadReport),
            facts: Facts {
                turn_owed: true,
                ..delegated(Dispatcher, "s-k62chx", 4)
            },
        },
        Row {
            point: "pos-7742f723-r2",
            rule: "ask_open",
            kind: Kind::Open,
            label: Some(Label::AsksYou),
            facts: Facts {
                background: task("subagent", "general-purpose"),
                wakes: vec![Wake {
                    subject: "a-cgfbb1".into(),
                    waited: Some(age(18)),
                    ..Wake::of(WakeKind::Ask)
                }],
                ..idle(RunStarter::User)
            },
        },
        Row {
            point: "pos-6d773479-r20",
            rule: "delegate_finished",
            kind: Kind::Finished,
            label: Some(Label::Finished),
            facts: Facts {
                wakes: vec![Wake {
                    seed: "s-cqxcw4".into(),
                    seed_status: "growing".into(),
                    ..Wake::of(WakeKind::WatchedSeed)
                }],
                ..delegated(Dispatcher, "s-mr3a3z", 0)
            },
        },
        Row {
            point: "pos-c8793d4c-r2",
            rule: "background_young",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                background: task("shell", ""),
                ..delegated(Nobody, "s-n6t5yj", 5)
            },
        },
        Row {
            point: "pos-14087774-r21",
            rule: "wake_registered",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                delegates: vec![Delegate {
                    session: attn_protocol::SessionID::new("968dbe2e"),
                    stake: "s-0gyggj".into(),
                    live: true,
                    state: SessionState::Working,
                    active: true,
                    reports_here: true,
                    ..Delegate::default()
                }],
                ..delegated(Nobody, "s-gt54ef", 0)
            },
        },
        Row {
            point: "a worker whose bot read its result 14 min ago",
            rule: "result_just_read",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                done_worker: Some(DoneWorker {
                    read_for: Some(age(14 * 60)),
                    ..DoneWorker::default()
                }),
                ..delegated(Dispatcher, "s-5de49a", 1)
            },
        },
        Row {
            point: "a worker whose bot read its result 15 min ago",
            rule: "delegate_finished",
            kind: Kind::Finished,
            label: Some(Label::Finished),
            facts: Facts {
                done_worker: Some(DoneWorker {
                    read_for: Some(age(15 * 60)),
                    ..DoneWorker::default()
                }),
                ..delegated(Dispatcher, "s-5de49a", 1)
            },
        },
        Row {
            point: "a worker that has mail to read",
            rule: "mail_waits",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                done_worker: Some(DoneWorker {
                    mail_waits: true,
                    ..DoneWorker::default()
                }),
                ..delegated(Dispatcher, "s-5de49a", 1)
            },
        },
        Row {
            point: "a worker whose bot has not read its result",
            rule: "result_unread",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                done_worker: Some(DoneWorker {
                    unread: true,
                    ..DoneWorker::default()
                }),
                ..delegated(Dispatcher, "s-5de49a", 1)
            },
        },
        Row {
            point: "a worker whose stake is done and whose question is open",
            rule: "wake_registered",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                wakes: vec![Wake {
                    subject: "Which spelling?".into(),
                    through_bot: true,
                    ..Wake::of(WakeKind::Ask)
                }],
                ..delegated(Dispatcher, "s-5de49a", 1)
            },
        },
        Row {
            point: "an agent that another agent started over their harness",
            rule: "reported_above",
            kind: Kind::Quiet,
            label: None,
            facts: Facts {
                result_goes_to: Dispatcher,
                ..idle(RunStarter::Notification)
            },
        },
        Row {
            point: "pos-c8793d4c-r1",
            rule: "",
            kind: Kind::Unsure,
            label: None,
            facts: delegated(Nobody, "s-n6t5yj", 5),
        },
    ]
}

fn decider(rule: &str) -> String {
    match rule {
        "" => DECIDER_NONE.into(),
        rule => format!("rule:{rule}"),
    }
}

#[test]
fn the_rules_decide_each_eval_point_from_facts_alone() {
    let rows = rows();
    for row in &rows {
        for message in [
            "",
            "Landed it. The fix is on main and the seed is harvested.",
        ] {
            let got = rules(&Facts {
                last_message: message.into(),
                ..row.facts.clone()
            });
            let got = (got.kind, got.decider, got.label);
            assert_eq!(
                got,
                (row.kind, decider(row.rule), row.label),
                "{} with {message:?}",
                row.point
            );
        }
    }
    for name in rule_names() {
        assert!(
            rows.iter().any(|row| row.rule == name),
            "no row covers rule {name}"
        );
    }
}

#[test]
fn the_rules_never_trust_an_unknown_background() {
    let [_, _, _, finished, young, ..] = rows();
    let unknown = |facts| {
        rules(&Facts {
            background: Background::Unknown,
            ..facts
        })
    };
    assert_ne!(unknown(finished.facts).kind, Kind::Finished);
    assert_ne!(unknown(young.facts).decider, "rule:background_young");
}

#[test]
fn a_wake_counts_only_with_an_active_delegate_or_tender() {
    let wake = || decider("wake_registered");
    for (active, want) in [
        (false, (Kind::Unsure, decider(""))),
        (true, (Kind::Quiet, wake())),
    ] {
        let delegate = Facts {
            delegates: vec![Delegate {
                session: attn_protocol::SessionID::new("d1"),
                stake: "s-1".into(),
                live: true,
                state: SessionState::Idle,
                active,
                reports_here: true,
                ..Delegate::default()
            }],
            ..idle(RunStarter::Notification)
        };
        let tender = Facts {
            wakes: vec![Wake {
                seed: "s-1".into(),
                seed_status: "growing".into(),
                tender_live: Some(true),
                tender_state: SessionState::Idle,
                tender_active: Some(active),
                ..Wake::of(WakeKind::WatchedSeed)
            }],
            ..idle(RunStarter::Notification)
        };
        for facts in [delegate, tender] {
            let got = rules(&facts);
            assert_eq!((got.kind, got.decider), want, "{facts:?}");
        }
    }
}

#[test]
fn only_what_the_daemon_cannot_mend_breaks_a_snooze() {
    for (name, state, reason, want) in [
        (
            "stuck is the daemon admitting it cannot tell",
            SessionState::Unknown,
            "stuck",
            true,
        ),
        (
            "no evidence, same admission",
            SessionState::Unknown,
            "no_evidence",
            true,
        ),
        (
            "unknown breaks through whatever the reason",
            SessionState::Unknown,
            "",
            true,
        ),
        (
            "the agent's process is gone",
            SessionState::Idle,
            "process_exited",
            true,
        ),
        (
            "a run that merely ended",
            SessionState::Idle,
            "classifier_verdict",
            false,
        ),
        (
            "a session sitting at its prompt",
            SessionState::Idle,
            "at_prompt",
            false,
        ),
        (
            "a question",
            SessionState::WaitingInput,
            "question_open",
            false,
        ),
        (
            "an approval",
            SessionState::PendingApproval,
            "approval_open",
            false,
        ),
        ("working", SessionState::Working, "heartbeat_busy", false),
        ("scheduled", SessionState::Scheduled, "cron_pending", false),
        (
            "recoverable, which the daemon revives unattended",
            SessionState::Recoverable,
            "",
            false,
        ),
        (
            "a waiting session carrying the exited reason",
            SessionState::WaitingInput,
            "process_exited",
            false,
        ),
    ] {
        let known = <Reason as attn_harness::Named>::read(reason).is_some();
        assert!(reason.is_empty() || known, "no reason is called {reason}");
        assert_eq!(breaks_snooze(&state, reason), want, "{name}");
    }
}

#[test]
fn a_session_that_waits_on_the_user_opens_a_turn() {
    for (state, want) in [
        (SessionState::WaitingInput, true),
        (SessionState::PendingApproval, true),
        (SessionState::Unknown, true),
        (SessionState::Launching, false),
        (SessionState::Working, false),
        (SessionState::Scheduled, false),
        (SessionState::Recoverable, false),
        (SessionState::Idle, true),
    ] {
        assert_eq!(opens_turn(&state), want, "{state}");
    }
}

fn answers(kind: Kind) -> Model {
    Box::new(move |_, _| {
        Box::pin(async move {
            Ok(Verdict {
                fallback: Some(Failure::Rejected),
                cost: priced(0.25),
                ..Verdict::new(kind, "a model", "it says so")
            })
        })
    })
}

fn fails(failure: Failure) -> Model {
    Box::new(move |_, _| {
        Box::pin(async move {
            Err(Undecided {
                failure: Some(failure),
                why: "no answer".into(),
                cost: priced(0.5),
            })
        })
    })
}

fn priced(usd: f64) -> Cost {
    Cost {
        usd: Some(usd),
        source: attn_protocol::ModelCallUsdSource::Priced,
        ..Cost::default()
    }
}

#[tokio::test]
async fn the_supervisor_asks_a_model_only_where_no_rule_decides() {
    let ctx = CancelCtx::background();
    let unsure = Facts::default();
    let supervisor = |rules_only, brout, headless| Supervisor {
        rules_only,
        brout,
        headless,
    };
    let told = |verdict: Verdict| {
        (
            verdict.kind,
            verdict.failure,
            verdict.fallback,
            verdict.fallback_reason,
            verdict.cost.usd,
        )
    };

    let ruled = supervisor(false, None, fails(Failure::Harness));
    let owed = Facts {
        turn_owed: true,
        ..Facts::default()
    };
    assert_eq!(ruled.judge(&ctx, &owed).await.decider, "rule:turn_owed");

    let off = supervisor(true, Some(answers(Kind::Open)), answers(Kind::Open))
        .judge(&ctx, &unsure)
        .await;
    assert_eq!(
        told(off),
        (
            Kind::Quiet,
            Some(Failure::SupervisorOff),
            None,
            String::new(),
            None
        )
    );

    let first = supervisor(false, Some(answers(Kind::Open)), fails(Failure::Harness))
        .judge(&ctx, &unsure)
        .await;
    assert_eq!(
        told(first),
        (
            Kind::Open,
            None,
            Some(Failure::Rejected),
            String::new(),
            Some(0.25)
        )
    );

    let second = supervisor(
        false,
        Some(fails(Failure::Unavailable)),
        answers(Kind::Open),
    )
    .judge(&ctx, &unsure)
    .await;
    assert_eq!(
        told(second),
        (
            Kind::Open,
            None,
            Some(Failure::Unavailable),
            "no answer".into(),
            Some(0.75)
        )
    );

    let neither = supervisor(
        false,
        Some(fails(Failure::Unavailable)),
        fails(Failure::Harness),
    )
    .judge(&ctx, &unsure)
    .await;
    assert_eq!(neither.reason, "no answer");
    assert_eq!(
        told(neither),
        (
            Kind::Quiet,
            Some(Failure::Harness),
            Some(Failure::Unavailable),
            "no answer".into(),
            Some(1.0)
        )
    );
}
