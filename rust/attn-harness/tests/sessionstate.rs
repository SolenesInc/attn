//! Go's own tables of what a session's evidence says of its state.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::time::{Duration, SystemTime};

use attn_harness::sessionstate::{
    Claim, ConversationEvidence, Observation, Policy, Reason, Resolution, Source, TerminalEvidence,
    resolve,
};
use attn_protocol::go_values::{
    STATE_IDLE, STATE_PENDING_APPROVAL, STATE_UNKNOWN, STATE_WAITING_INPUT, STATE_WORKING,
};

struct Case {
    name: &'static str,
    terminal: TerminalEvidence,
    conversation: ConversationEvidence,
    /// None where the session keeps the state it has.
    state: Option<&'static str>,
    reason: Reason,
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn mins(n: u64) -> Duration {
    Duration::from_mins(n)
}

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + s(1_784_980_800)
}

fn ago(age: Duration) -> Option<SystemTime> {
    Some(now() - age)
}

fn seen(source: Source, claim: Claim, age: Duration) -> Option<Observation> {
    Some(Observation {
        source,
        claim,
        detail: String::new(),
        observed_at: now() - age,
    })
}

const POLICY: Policy = Policy {
    heartbeat_ttl: Duration::from_secs(1),
    heartbeat_settle_after: Duration::from_secs(3),
    stale_after: Duration::from_secs(4),
    stuck_after: Duration::from_secs(90),
    reviewer_dwell: Duration::from_mins(1),
    settle_grace: Duration::from_secs(4),
    classifier_timeout: Duration::from_secs(30),
    parked_after: Duration::from_mins(30),
};

fn check(cases: Vec<Case>) {
    for case in cases {
        let got = resolve(&case.terminal, &case.conversation, &POLICY, now());
        assert_eq!(
            (got.state, got.reason),
            (case.state, case.reason),
            "{}",
            case.name
        );
    }
}

#[test]
fn evidence_resolves_as_gos_table_says() {
    check(vec![
        Case {
            name: "a fresh heartbeat works without any bracket",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(200)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_WORKING),
            reason: Reason::HeartbeatBusy,
        },
        Case {
            name: "an open bracket goes stale when the heartbeat goes silent",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(10)),
                last_busy_at: ago(s(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::BracketStale,
        },
        Case {
            name: "a stale bracket takes the classifier's verdict when there is one",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(5)),
                last_busy_at: ago(s(5)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "a not-busy blip inside the window does not settle an open turn",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, ms(10)),
                last_busy_at: ago(ms(500)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "a prompt-idle confirmation closes a bracket whose hook never came",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(90)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                prompt_idle_at: ago(s(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::PromptIdle,
        },
        Case {
            name: "a busy frame after the confirmation spends it",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(2)),
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                prompt_idle_at: ago(s(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "an open approval outranks a prompt-idle confirmation",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(90)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                prompt_idle_at: ago(s(30)),
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(40)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "a prompt-idle confirmation defers to the classifier verdict",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(90)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                prompt_idle_at: ago(s(30)),
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(25)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "busy resuming after a blip keeps the turn working",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(50)),
                last_busy_at: ago(ms(50)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "a not-busy level past the window settles the turn",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, ms(10)),
                last_busy_at: ago(s(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::BracketStale,
        },
        Case {
            name: "a bracket with no heartbeat at all stays open",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                tool_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "a mid-tool heartbeat gap inside StaleAfter keeps the bracket open",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(3500)),
                last_busy_at: ago(ms(3500)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                tool_open: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "closed brackets and a quiet heartbeat settle with no verdict at all",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(2)),
                last_busy_at: ago(s(30)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::HeartbeatSettled,
        },
        Case {
            name: "a bracket that just went stale holds instead of asserting idle",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(5)),
                last_busy_at: ago(s(5)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                ..ConversationEvidence::default()
            },
            state: None,
            reason: Reason::SettleGrace,
        },
        Case {
            name: "a settle waits for a classification that is in flight",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(30)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                classifying_since: ago(s(2)),
                ..ConversationEvidence::default()
            },
            state: None,
            reason: Reason::AwaitingVerdict,
        },
        Case {
            name: "a classification past its timeout stops holding the settle",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(90)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                classifying_since: ago(s(31)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::HeartbeatSettled,
        },
        Case {
            name: "a verdict the agent has gone busy past is not this turn's answer",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(6)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(20)),
                classifying_since: ago(s(2)),
                ..ConversationEvidence::default()
            },
            state: None,
            reason: Reason::AwaitingVerdict,
        },
        Case {
            name: "a session that has never opened a turn is at its prompt, not settled",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(3)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_IDLE),
            reason: Reason::AtPrompt,
        },
        Case {
            name: "a stale busy frame before the first turn is not a prompt",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, mins(60)),
                last_busy_at: ago(mins(60)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_UNKNOWN),
            reason: Reason::NoEvidence,
        },
        Case {
            name: "an approval the agent has gone busy past was answered",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(30)),
                last_classifier: seen(Source::Classifier, Claim::Idle, s(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "an approval still newer than the last busy frame is live",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(20)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(5)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "an exited process beats every live signal",
            terminal: TerminalEvidence {
                process: seen(Source::Process, Claim::Exited, s(1)),
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ProcessExited,
        },
        Case {
            name: "a fresh heartbeat beats a stale approval edge",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(100)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::HeartbeatBusy,
        },
        Case {
            name: "an approval survives an expired heartbeat",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(3)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "a reviewer in the loop does not hide an approval",
            terminal: TerminalEvidence {
                reviewer_in_loop: true,
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "a pending cron does not rename what the turn settled to",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                pending_cron: true,
                last_classifier: seen(Source::Classifier, Claim::Idle, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "a pending cron names the settle without suppressing it",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(30)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                pending_cron: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::CronPending,
        },
        Case {
            name: "a parked session that starts running again is working",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(100)),
                last_busy_at: ago(ms(100)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                pending_cron: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::HeartbeatBusy,
        },
        Case {
            name: "a judged yield settles on its verdict: the running process is a leftover",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                background_work: true,
                last_classifier: seen(Source::Classifier, Claim::Idle, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "a parked verdict holds a yielded turn working without decaying to unknown",
            terminal: TerminalEvidence {
                last_movement: ago(mins(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundParked,
        },
        Case {
            name: "a parked verdict past the tripwire settles on the prompt-idle confirmation",
            terminal: TerminalEvidence {
                last_busy_at: ago(mins(32)),
                last_movement: ago(mins(31)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(31)),
                prompt_idle_at: ago(mins(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ParkedExpired,
        },
        Case {
            name: "a parked verdict past the tripwire with no prompt confirmation is stuck",
            terminal: TerminalEvidence {
                last_movement: ago(mins(31)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(31)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_UNKNOWN),
            reason: Reason::Stuck,
        },
        Case {
            name: "a program that says what its ended turn left running holds a parked verdict",
            terminal: TerminalEvidence {
                program_status: left_running(mins(1)),
                last_busy_at: ago(mins(3)),
                last_movement: ago(mins(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundParked,
        },
        Case {
            name: "a finished verdict waits while the program still says what its turn left running",
            terminal: TerminalEvidence {
                program_status: left_running(mins(2)),
                last_busy_at: ago(mins(3)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Idle, mins(2)),
                prompt_idle_at: ago(mins(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundParked,
        },
        Case {
            name: "and stands once the parked window is over",
            terminal: TerminalEvidence {
                program_status: left_running(mins(31)),
                last_busy_at: ago(mins(32)),
                last_movement: ago(mins(31)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Idle, mins(31)),
                prompt_idle_at: ago(mins(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "a parked verdict expires while the program says what still runs, without a notice that the prompt waits",
            terminal: TerminalEvidence {
                program_status: left_running(mins(31)),
                last_busy_at: ago(mins(32)),
                last_movement: ago(mins(31)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(31)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ParkedExpired,
        },
        Case {
            name: "a program that says no more than that it works has begun a turn, before its hook says so",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Busy, ms(20)),
                last_busy_at: ago(ms(20)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, mins(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::ProgramWorking,
        },
        Case {
            name: "and the words that it works with in a turn are the turn's own",
            terminal: TerminalEvidence {
                program_status: left_running(s(1)),
                last_busy_at: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::ProgramWorking,
        },
        Case {
            name: "a busy frame spends a parked verdict",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(10)),
                last_movement: ago(s(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, s(30)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundWork,
        },
        Case {
            name: "a waiting verdict on a yield asks the user",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                background_work: true,
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "outstanding work outranks a parked wakeup",
            terminal: TerminalEvidence {
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                pending_cron: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundWork,
        },
        Case {
            name: "a yield that resumed nothing and went quiet is stuck",
            terminal: TerminalEvidence {
                last_movement: ago(s(91)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_UNKNOWN),
            reason: Reason::Stuck,
        },
        Case {
            name: "a judged turn is not a fresh prompt, whatever the brackets say",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(5)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "a turn being judged right now is not a fresh prompt either",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(5)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                classifying_since: ago(s(1)),
                ..ConversationEvidence::default()
            },
            state: None,
            reason: Reason::AwaitingVerdict,
        },
        Case {
            name: "an announced question waits on the user",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(3)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::NeedsInput, s(2)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::QuestionOpen,
        },
        Case {
            name: "a question the agent has gone busy past was answered",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::NeedsInput, s(10)),
                last_classifier: seen(Source::Classifier, Claim::Idle, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "the classifier settles a finished turn to idle",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                last_classifier: seen(Source::Classifier, Claim::Idle, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "the classifier settles a question to waiting_input",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence {
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "evidence that stopped moving is stuck",
            terminal: TerminalEvidence {
                last_movement: ago(s(91)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_UNKNOWN),
            reason: Reason::Stuck,
        },
        Case {
            name: "a session that never took a turn is quiet, not stuck",
            terminal: TerminalEvidence {
                last_movement: ago(mins(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_UNKNOWN),
            reason: Reason::NoEvidence,
        },
        Case {
            name: "an open bracket stops outranking stuck once everything goes quiet",
            terminal: TerminalEvidence {
                last_movement: ago(s(91)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_UNKNOWN),
            reason: Reason::Stuck,
        },
        Case {
            name: "an open bracket still outranks stuck while evidence keeps arriving",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(1)),
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "recent silence is not yet stuck",
            terminal: TerminalEvidence {
                last_movement: ago(s(30)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_UNKNOWN),
            reason: Reason::NoEvidence,
        },
        Case {
            name: "an empty evidence table reports no evidence",
            terminal: TerminalEvidence::default(),
            conversation: ConversationEvidence::default(),
            state: Some(STATE_UNKNOWN),
            reason: Reason::NoEvidence,
        },
        Case {
            name: "an aborted turn settles immediately, with its bracket still open",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, ms(200)),
                last_busy_at: ago(ms(300)),
                last_movement: ago(ms(200)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::TurnAborted, ms(200)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::TurnAborted,
        },
        Case {
            name: "an aborted turn does not wait for a verdict",
            terminal: TerminalEvidence {
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::TurnAborted, s(1)),
                classifying_since: ago(s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::TurnAborted,
        },
        Case {
            name: "an aborted turn outranks compaction",
            terminal: TerminalEvidence {
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                compacting: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::TurnAborted, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::TurnAborted,
        },
        Case {
            name: "a busy frame after an abort retires it",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(100)),
                last_busy_at: ago(ms(100)),
                last_movement: ago(ms(100)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::TurnAborted, s(3)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "an aborted turn is not read as an outstanding approval",
            terminal: TerminalEvidence {
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::TurnAborted, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::TurnAborted,
        },
    ]);
}

#[test]
fn a_stronger_clause_wins_over_a_weaker_one() {
    check(vec![
        Case {
            name: "an exited process outranks everything: no amount of live-looking evidence should color a dead session as alive, and the evidence cannot refresh again to correct itself",
            terminal: TerminalEvidence {
                process: seen(Source::Process, Claim::Exited, s(1)),
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(100)),
                last_busy_at: ago(ms(100)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ProcessExited,
        },
        Case {
            name: "a failed turn outranks a later report from the terminal that it only settled: a program that draws the failure as a quiet prompt has not dealt with it, and only new work does",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Settled, ms(100)),
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                last_harness_event: seen(Source::HarnessEvent, Claim::StopFailed, s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::StopFailed,
        },
        Case {
            name: "a running agent outranks its own approval request: it cannot be blocked on the user while visibly working, so the request was answered and its closing edge was lost",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, ms(100)),
                last_busy_at: ago(ms(100)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(5)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::HeartbeatBusy,
        },
        Case {
            name: "an unanswered approval outranks a parked wakeup and an open bracket alike: both describe a turn that will continue, and this one says it will not continue until a person acts",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                pending_cron: true,
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "a question the classifier read out of the transcript outranks a parked wakeup: the wakeup will resume the session, but not with the answer the turn stopped for",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_classifier: seen(Source::Classifier, Claim::NeedsInput, s(1)),
                pending_cron: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::ClassifierVerdict,
        },
        Case {
            name: "an announced question outranks the classifier's guess about how the turn ended: the harness said what it is waiting for, and the classifier is inferring it from a transcript",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::NeedsInput, s(1)),
                last_classifier: seen(Source::Classifier, Claim::Idle, s(1)),
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WAITING_INPUT),
            reason: Reason::QuestionOpen,
        },
        Case {
            name: "a parked verdict outranks the prompt-idle confirmation: the judge read the yield, the flat timer read a clock",
            terminal: TerminalEvidence {
                last_busy_at: ago(mins(1)),
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                last_classifier: seen(Source::Classifier, Claim::Parked, s(55)),
                prompt_idle_at: ago(s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundParked,
        },
        Case {
            name: "the harness saying the agent is parked at its prompt outranks an outstanding background task: the task is a guess about whether anyone is waited on, and this is the harness answering it directly",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(30)),
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                prompt_idle_at: ago(s(1)),
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::PromptIdle,
        },
        Case {
            name: "an outstanding background task still outranks everything below while the harness has said nothing: without a confirmation the task is the best account of why the session went quiet",
            terminal: TerminalEvidence {
                last_busy_at: ago(s(30)),
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                background_work: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BackgroundWork,
        },
        Case {
            name: "background work that just ended outranks the prompt-idle confirmation: Claude starts a turn of its own on that end, so settling at once shows a stop between the two",
            terminal: TerminalEvidence {
                last_busy_at: ago(mins(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                prompt_idle_at: ago(s(30)),
                background_ended_at: ago(s(1)),
                ..ConversationEvidence::default()
            },
            state: None,
            reason: Reason::SettleGrace,
        },
        Case {
            name: "the harness's confirmation that the agent sits at its prompt outranks an open bracket: a bracket closes on a hook that may never arrive, and this is a second hook, on a different trigger, saying the same turn is over",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Busy, s(2)),
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                prompt_idle_at: ago(s(1)),
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::PromptIdle,
        },
        Case {
            name: "an open bracket outranks a settled heartbeat: claude paints a not-busy glyph between tool calls and while a foreground tool is still running, and settling on one of those frames reports a finished turn that is still going",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, ms(500)),
                last_busy_at: ago(s(1)),
                last_movement: ago(ms(500)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "total silence outranks an open bracket: the bracket is the one level with no expiry of its own, so an agent with hooks and no heartbeat would otherwise pin itself green for good",
            terminal: TerminalEvidence {
                last_movement: ago(s(91)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_UNKNOWN),
            reason: Reason::Stuck,
        },
        Case {
            name: "and it does not outrank a first turn that has not happened: an agent launched and left alone is quiet because there is nothing to report, not because it stopped reporting",
            terminal: TerminalEvidence {
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(91)),
                last_movement: ago(s(91)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence::default(),
            state: Some(STATE_IDLE),
            reason: Reason::AtPrompt,
        },
        Case {
            name: "a program status report outranks the title heartbeat and has no expiry: the agent states what it is doing and repeats nothing while it keeps doing it",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Busy, mins(10)),
                heartbeat: seen(Source::Heartbeat, Claim::Settled, s(1)),
                last_busy_at: ago(mins(10)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::ProgramWorking,
        },
        Case {
            name: "a blocked report with a permission kind is an approval the agent announced itself, no hook needed",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::ApprovalPending, s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ProgramBlocked,
        },
        Case {
            name: "a harness edge newer than the program status record outranks it: two signals about the same moment, and the later one is news",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Busy, s(2)),
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_PENDING_APPROVAL),
            reason: Reason::ApprovalOpen,
        },
        Case {
            name: "but with a reviewer in the loop, an approval request reaches the user only when the agent's own status says blocked: the reviewer clears most requests without a word, and a long command it let through sends no all-clear until it ends",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Busy, s(2)),
                reviewer_in_loop: true,
                last_busy_at: ago(s(2)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(1)),
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::ProgramWorking,
        },
        Case {
            name: "and a newer program status record outranks an older harness edge: an approval a hook settled without a dialog never sends its own all-clear, and the agent reporting done is the answer",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Settled, s(1)),
                last_busy_at: ago(mins(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                last_harness_event: seen(Source::HarnessEvent, Claim::ApprovalPending, s(2)),
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ProgramSettled,
        },
        Case {
            name: "an open bracket measures its silence from the moment the agent stopped working, not from when it started: a long turn reports working once, and its stop hook still lands after its done report",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Settled, s(1)),
                last_busy_at: ago(mins(10)),
                last_movement: ago(s(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_open: true,
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_WORKING),
            reason: Reason::BracketOpen,
        },
        Case {
            name: "a settled report after a turn defers to the classifier, as a settled heartbeat does",
            terminal: TerminalEvidence {
                program_status: seen(Source::ProgramStatus, Claim::Settled, s(1)),
                last_busy_at: ago(mins(1)),
                ..TerminalEvidence::default()
            },
            conversation: ConversationEvidence {
                turn_ever_opened: true,
                ..ConversationEvidence::default()
            },
            state: Some(STATE_IDLE),
            reason: Reason::ProgramSettled,
        },
    ]);
}

fn left_running(age: Duration) -> Option<Observation> {
    let status = seen(Source::ProgramStatus, Claim::Busy, age);
    status.map(|status| Observation {
        detail: "1 shell still running".into(),
        ..status
    })
}

fn busy(age: Duration) -> TerminalEvidence {
    TerminalEvidence {
        heartbeat: seen(Source::Heartbeat, Claim::Busy, age),
        last_busy_at: ago(age),
        last_movement: ago(age),
        ..TerminalEvidence::default()
    }
}

fn turn(open: bool) -> ConversationEvidence {
    ConversationEvidence {
        turn_open: open,
        turn_ever_opened: true,
        ..ConversationEvidence::default()
    }
}

#[test]
fn a_heartbeat_counts_until_the_end_of_its_settle_window() {
    let Policy {
        heartbeat_ttl,
        heartbeat_settle_after,
        ..
    } = POLICY;
    for (age, want) in [
        (heartbeat_ttl - ms(1), STATE_WORKING),
        (heartbeat_ttl, STATE_WORKING),
        (heartbeat_ttl + ms(1), STATE_WORKING),
        (heartbeat_settle_after, STATE_WORKING),
        (heartbeat_settle_after + ms(1), STATE_IDLE),
    ] {
        let terminal = TerminalEvidence {
            last_movement: None,
            ..busy(age)
        };
        let got = resolve(&terminal, &turn(false), &POLICY, now());
        assert_eq!(got.state, Some(want), "a heartbeat aged {age:?}");
    }
}

#[test]
fn an_open_bracket_goes_stale_after_its_window_and_the_grace() {
    let Policy {
        stale_after,
        settle_grace,
        ..
    } = POLICY;
    for (age, want) in [
        (stale_after, Reason::BracketOpen),
        (stale_after + ms(1), Reason::SettleGrace),
        (stale_after + settle_grace, Reason::SettleGrace),
        (stale_after + settle_grace + ms(1), Reason::BracketStale),
    ] {
        let terminal = TerminalEvidence {
            last_movement: None,
            ..busy(age)
        };
        let conversation = ConversationEvidence {
            turn_ever_opened: false,
            ..turn(true)
        };
        let got = resolve(&terminal, &conversation, &POLICY, now());
        assert_eq!(got.reason, want, "a bracket with {age:?} of silence");
    }
}

#[test]
fn a_running_turn_keeps_one_answer_while_it_keeps_painting() {
    for (open, believed) in [
        (true, POLICY.stale_after),
        (false, POLICY.heartbeat_settle_after),
    ] {
        let want = resolve(&busy(Duration::ZERO), &turn(open), &POLICY, now());
        assert_eq!(want.state, Some(STATE_WORKING));
        for age in (0..=believed.as_millis() as u64).map(ms) {
            let got = resolve(&busy(age), &turn(open), &POLICY, now());
            assert_eq!(got, want, "a busy frame aged {age:?}, turn open {open}");
        }
    }
}

#[test]
fn a_prompt_idle_confirmation_retires_an_outstanding_background_task() {
    let yielded = now();
    let resolved = |after: Duration| -> Resolution {
        let confirmed = (after >= mins(1)).then_some(yielded + mins(1));
        let terminal = TerminalEvidence {
            heartbeat: seen(Source::Heartbeat, Claim::Settled, Duration::ZERO),
            last_busy_at: ago(s(1)),
            last_movement: confirmed.or(Some(yielded)),
            ..TerminalEvidence::default()
        };
        let conversation = ConversationEvidence {
            background_work: true,
            prompt_idle_at: confirmed,
            ..turn(false)
        };
        resolve(&terminal, &conversation, &POLICY, yielded + after)
    };
    assert_eq!(resolved(s(30)).state, Some(STATE_WORKING));
    let stuck = POLICY.stuck_after;
    for after in [
        mins(1),
        s(90),
        mins(1) + stuck,
        mins(1) + stuck + s(1),
        mins(10),
    ] {
        let got = resolved(after);
        assert_eq!(
            (got.state, got.reason),
            (Some(STATE_IDLE), Reason::PromptIdle),
            "{after:?} in"
        );
    }
}

#[test]
fn halting_a_turn_settles_it_without_waiting_out_the_stale_window() {
    let aborted = now();
    let words = "[Request interrupted by user]";
    let terminal = TerminalEvidence {
        last_busy_at: ago(ms(300)),
        heartbeat: Some(Observation {
            source: Source::Heartbeat,
            claim: Claim::Settled,
            detail: String::new(),
            observed_at: aborted + ms(70),
        }),
        last_movement: Some(aborted + ms(70)),
        ..TerminalEvidence::default()
    };
    let conversation = ConversationEvidence {
        last_harness_event: Some(Observation {
            source: Source::HarnessEvent,
            claim: Claim::TurnAborted,
            detail: words.into(),
            observed_at: aborted,
        }),
        ..turn(true)
    };
    let Policy {
        stale_after,
        settle_grace,
        stuck_after,
        ..
    } = POLICY;
    for age in [
        s(1),
        stale_after,
        stale_after + settle_grace + s(1),
        stuck_after + s(1),
    ] {
        let got = resolve(&terminal, &conversation, &POLICY, aborted + age);
        let got = (got.state, got.reason, &got.detail[..]);
        assert_eq!(
            got,
            (Some(STATE_IDLE), Reason::TurnAborted, words),
            "{age:?} after the halt"
        );
    }
}
