//! The chat of a bot whose agent does not start. The person continues it until one does.

use serde_json::json;

use super::Stage;

pub async fn play(stage: &mut Stage) {
    let agent = stage.world["executable"].clone();
    stage.change_world(&json!({
        "executable": "",
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models": {"output": "[]"},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
        "settings": {"chat_agents_enabled": "false"},
    }));
    stage.start().await;
    let launch = json!({"do": "launch", "reason": "start", "text": "Say hello."});
    stage.order(launch.clone()).await;
    let mut kept = launch;
    kept["keepsFailedStart"] = true.into();
    stage.order(kept.clone()).await;
    stage.order(json!({"do": "continue"})).await;
    stage.set("chat_agents_enabled", "true").await;
    stage.order(json!({"do": "continue"})).await;
    stage.order(kept).await;
    stage.order(json!({"do": "rows"})).await;
    stage.put(json!({"executable": agent})).await;
    stage.order(json!({"do": "continue"})).await;
    stage.order(json!({"do": "continue"})).await;
    stage.order(json!({"do": "rows"})).await;
}
