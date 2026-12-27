//! The daemon stops in order, not by a kill, while a chat's program starts. What the person sent waits for the next daemon.

use std::fs::OpenOptions;
use std::process::Command;

use serde_json::json;

use super::{STUCK, Stage, link_kept};

pub async fn play(stage: &mut Stage) {
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": super::attnx::offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    let (starting, held) = (
        format!("{}/starting", stage.root),
        format!("{}/held-host", stage.root),
    );
    assert!(
        Command::new("mkfifo")
            .arg(&starting)
            .status()
            .unwrap()
            .success()
    );
    link_kept(
        held.as_ref(),
        "#!/bin/sh\nread never < \"${0%/held-host}/starting\"\n",
    );
    let host = std::mem::replace(&mut stage.host, held);
    stage.start().await;
    if stage.is_attnx {
        stage
            .order(json!({"do":"model", "model":"openai/gpt-6.1-terra"}))
            .await;
    }
    let sends = stage
        .begin(json!({"do": "deliver", "input": "input-1", "text": "Say hello."}))
        .await;
    let opened = starting.clone();
    let opens = move || OpenOptions::new().write(true).open(opened).unwrap();
    let mut opens = tokio::task::spawn_blocking(opens);
    let Ok(_held) = tokio::time::timeout(STUCK, &mut opens).await else {
        let _releases = OpenOptions::new().read(true).open(starting).unwrap();
        opens.await.unwrap();
        panic!("no host started");
    };
    stage.stop();
    let sent = stage.answer_to(sends, &json!("the message")).await.unwrap();
    stage.step.gives = sent["gives"].to_string();
    stage.host = host;
    stage.restart().await;
}
