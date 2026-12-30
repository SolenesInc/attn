//! The chat of an agent that reads the first request and never answers it. The person writes to the chat again.

use std::time::Duration;

use serde_json::json;

use super::given_up::{next, rows_of};
use super::{Stage, recorded};

pub const OPEN_TRIPWIRE: Duration = Duration::from_mins(10);
const ANSWER_TRIPWIRE: Duration = Duration::from_mins(2);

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
    let deliver = json!({"do": "deliver", "harness": harness, "input": "input-1", "text": "go on"});
    stage.tell(deliver).await;
    is_given_up(stage, OPEN_TRIPWIRE).await;
}

/// A Claude Code that answered until it was to change its model.
pub async fn as_its_model_changes(stage: &mut Stage) {
    recorded::play(stage, &recorded::claude("text"), None).await;
    stage
        .tell(json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}))
        .await;
    let deliver =
        json!({"do": "deliver", "harness": "claude", "input": "input-next", "text": "go on"});
    stage.tell(deliver).await;
    is_given_up(stage, ANSWER_TRIPWIRE).await;
}

async fn is_given_up(stage: &mut Stage, time: Duration) {
    let harness = stage.harness.clone();
    let (ends, programs) = (rows_of(stage, "end"), stage.started().max(1));
    while !waits_for_an_answer(stage) {
        next(stage, "no answer is awaited").await;
    }
    stage.pass(time).await;
    while rows_of(stage, "end") == ends || stage.runs() {
        next(stage, "the run never ended").await;
    }
    let end = stage.newest("end");
    assert_eq!(end["outcome"], "failed", "{end}");
    assert_eq!(end["failure"]["kind"], "agent_silent", "{end}");
    let again =
        json!({"do": "deliver", "harness": harness, "input": "input-again", "text": "go on"});
    stage.tell(again).await;
    while stage.started() == programs {
        next(stage, "the next message started no agent").await;
    }
}
