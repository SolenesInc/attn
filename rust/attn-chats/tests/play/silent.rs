//! The chat of an agent that reads the first request and never answers it. The person writes to the chat again.

use std::time::Duration;

use serde_json::json;

use super::Stage;
use super::given_up::{next, rows_of};

/// Claude Code's setup has a limit of its own, which the chat wakes for.
fn waits_for_an_answer(stage: &Stage) -> bool {
    let timers = stage.timers();
    let mut timers = timers.iter();
    timers.any(|timer| timer.starts_with("chat-answer") || timer.starts_with("chat-wake"))
}

pub async fn play(stage: &mut Stage) {
    let harness = stage.harness.clone();
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": super::attnx::offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    stage.start().await;
    let mut launch = json!({"do": "launch", "harness": harness, "reason": "start"});
    if stage.is_attnx {
        launch["model"] = "openai/gpt-6.1-terra".into();
    }
    stage.tell(launch).await;
    let deliver =
        |input: &str| json!({"do": "deliver", "harness": harness, "input": input, "text": "go on"});
    stage.tell(deliver("input-1")).await;
    while !waits_for_an_answer(stage) {
        next(stage, "no answer is awaited").await;
    }
    stage.pass(Duration::from_mins(2)).await;
    while rows_of(stage, "end") == 0 || stage.runs() {
        next(stage, "the run never ended").await;
    }
    let end = stage.newest("end");
    assert_eq!(end["outcome"], "failed", "{end}");
    assert_eq!(end["failure"]["kind"], "agent_silent", "{end}");
    stage.tell(deliver("input-2")).await;
    while stage.started() == 1 {
        next(stage, "the next message started no agent").await;
    }
}
