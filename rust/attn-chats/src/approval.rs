//! What a chat does with a call that its agent asks to make: attn's rules answer it, or the chat holds it for the person.

use attn_claude_sdk::approvaljudge::{self, Call, Rule, Verdict};
use attn_harness::RawJson;
use attn_harness::chatlog::{Answer, Approval, ApprovalChoice, ApprovalState, Hold};
use attn_protocol::ApprovalRule;

use attn_adapters::chatdef::permission_mode;

use crate::chat::{Step, first_text};

/// What the agent is told of a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    AllowOnce,
    Refused(String),
    Cancelled(String),
}

/// How a protocol answers its agent, and shows an approval on the call that it is about.
pub trait Port: Send {
    fn step(&mut self) -> &mut Step;

    fn answer(&mut self, request: &RawJson, decision: Decision) -> impl Future<Output = ()> + Send;

    fn show(&mut self, call: &str, approval: Approval) -> impl Future<Output = ()> + Send;
}

fn yolo(st: &Step) -> bool {
    st.permission_mode() == permission_mode::YOLO
}

/// Answers a request at once when the chat's mode or a rule in its scope allows the call, and holds it otherwise.
pub async fn ask(
    port: &mut impl Port,
    call: &str,
    subject: Option<Call>,
    reason: &str,
    request: RawJson,
) {
    if yolo(port.step()) {
        return port.answer(&request, Decision::AllowOnce).await;
    }
    let mut waiting = Approval {
        state: ApprovalState::WAITING,
        reason: reason.into(),
        ..Approval::default()
    };
    if let Some(subject) = subject {
        waiting.tool.clone_from(&subject.tool);
        let chat = port.step().chat().clone();
        match chat.host().approval_rules().in_scope(chat.id()).await {
            Ok(rules) => waiting = judge(&subject, rules, waiting),
            Err(err) => {
                let line = format!("approval: judging call {call} of {}: {err}", chat.id());
                chat.host().logf(&line);
            }
        }
        if waiting.state == ApprovalState::ALLOWED {
            port.answer(&request, Decision::AllowOnce).await;
            return port.show(call, waiting).await;
        }
    }
    port.step().hold(Hold {
        call: call.into(),
        request,
        answer: Answer::default(),
    });
    port.show(call, waiting).await;
}

fn judge(call: &Call, mut rules: Vec<ApprovalRule>, waiting: Approval) -> Approval {
    let judging = rules.iter().map(|rule| Rule {
        tool: rule.tool.clone(),
        pattern: rule.pattern.clone(),
    });
    match approvaljudge::judge(call, &judging.collect::<Vec<_>>()) {
        Verdict::Allowed { rule } => Approval {
            state: ApprovalState::ALLOWED,
            rule: Some(rules.swap_remove(rule)),
            ..Approval::default()
        },
        Verdict::Ask {
            commands,
            choices,
            pick,
        } => {
            let kept = |choice: Vec<u32>| Some(choice.into_iter().map(i64::from).collect());
            Approval {
                commands: commands.into_iter().map(Some).collect(),
                choices: choices.into_iter().map(kept).collect(),
                pick: pick as i64,
                ..waiting
            }
        }
    }
}

pub fn shell(input: &RawJson, command_keys: &[&str]) -> Call {
    Call {
        tool: approvaljudge::SHELL.into(),
        command: first_text(input, command_keys),
        url: String::new(),
    }
}

pub fn fetch(input: &RawJson) -> Call {
    Call {
        tool: approvaljudge::FETCH.into(),
        command: String::new(),
        url: first_text(input, &["url"]),
    }
}

pub fn tool(name: &str) -> Call {
    Call {
        tool: name.into(),
        command: String::new(),
        url: String::new(),
    }
}

/// Tells the agent what the person answered since, and in YOLO that it may make every call that the chat still holds.
pub async fn answer(port: &mut impl Port) {
    let st = port.step();
    let yolo = yolo(st);
    for mut hold in st.held.clone() {
        if hold.answer.choice.is_empty() && yolo {
            hold.answer = Answer {
                call: hold.call.clone(),
                choice: ApprovalChoice::NOW,
                ..Answer::default()
            };
        }
        if !hold.answer.choice.is_empty() {
            settle(port, hold).await;
        }
    }
}

pub async fn cancel(port: &mut impl Port) {
    for hold in port.step().holds() {
        cancel_hold(port, hold).await;
    }
}

pub async fn cancel_call(port: &mut impl Port, call: &str) {
    for hold in port.step().holds() {
        if hold.call == call {
            cancel_hold(port, hold).await;
        }
    }
}

async fn cancel_hold(port: &mut impl Port, mut hold: Hold) {
    if hold.answer.choice.is_empty() {
        hold.answer = Answer {
            call: hold.call.clone(),
            choice: ApprovalChoice::CANCELLED,
            ..Answer::default()
        };
    }
    settle(port, hold).await;
}

async fn settle(port: &mut impl Port, hold: Hold) {
    let st = port.step();
    if st.released(&hold.call) {
        return;
    }
    let person = st.person().await.name;
    let Answer {
        choice,
        words,
        rule,
        ..
    } = hold.answer;
    let (decision, state) = match () {
        () if choice == ApprovalChoice::NOW
            || choice == ApprovalChoice::SESSION
            || choice == ApprovalChoice::ALWAYS =>
        {
            (Decision::AllowOnce, ApprovalState::ALLOWED)
        }
        () if choice == ApprovalChoice::REFUSE => {
            let told = refusal(&person, &words);
            (Decision::Refused(told), ApprovalState::REFUSED)
        }
        () => {
            let told = format!("{person} stopped this run.");
            (Decision::Cancelled(told), ApprovalState::CANCELLED)
        }
    };
    port.answer(&hold.request, decision).await;
    let shown = Approval {
        state,
        choice,
        words,
        rule,
        ..Approval::default()
    };
    port.show(&hold.call, shown).await;
    port.step().release(&hold.call);
}

/// Lets go of every call that the chat holds, for an agent that is gone.
pub async fn drop_all(port: &mut impl Port) {
    for hold in port.step().holds() {
        withdraw(port, &hold.call).await;
    }
}

pub async fn withdraw(port: &mut impl Port, call: &str) {
    if port.step().released(call) {
        return;
    }
    let cancelled = Approval {
        state: ApprovalState::CANCELLED,
        ..Approval::default()
    };
    port.show(call, cancelled).await;
    port.step().release(call);
}

/// What the agent is told of a call that the person refused.
pub fn refusal(person: &str, words: &str) -> String {
    let wrote = match words.trim() {
        "" => String::new(),
        words => format!(" and wrote: {words}"),
    };
    format!(
        "{person} refused this call{wrote}. Do not try it again another way. If it is still needed, ask {person} first."
    )
}
