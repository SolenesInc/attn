//! A chat is launched again under the same id while its close still ends the program. The daemon refuses that until the
//! close is through. attn itself never asks for it, as a closed chat cannot be opened again.

use serde_json::json;
use tokio::io::AsyncWriteExt;

use super::{STUCK, Stage};

pub async fn play(stage: &mut Stage) {
    stage.start().await;
    stage
        .order(json!({"do": "launch", "reason": "start"}))
        .await;
    stage.holds_ends = true;
    let harness = stage.harness.clone();
    stage.is_ending = true;
    stage.tell(json!({"do": "end", "harness": harness})).await;
    while stage.held_ends.is_empty() {
        let event = tokio::time::timeout(STUCK, stage.events.recv()).await;
        let event = event.expect("the daemon never saw the program end");
        stage.take(event.unwrap()).await;
    }
    let again = json!({"do": "launch", "harness": harness, "reason": "resume"});
    let refused = stage.tell(again).await.unwrap();
    stage.holds_ends = false;
    for mut held in std::mem::take(&mut stage.held_ends) {
        held.write_all(b"go\n").await.unwrap();
    }
    stage.step.err = refused["err"].as_str().unwrap_or_default().into();
    stage
        .settle("end, and launch before the end is through".into())
        .await;
    stage
        .order(json!({"do": "launch", "reason": "resume"}))
        .await;
}
