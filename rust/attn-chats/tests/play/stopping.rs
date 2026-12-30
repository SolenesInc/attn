//! Pressing Stop holds the chat in its Stopping state (`stoppingSince` on `ChatState`) across daemon restarts and keeps
//! the `interrupted` notice out of the timeline until the agent actually stops — and hides it permanently if the run
//! instead ends as failed — across all three chat protocols (stream-json, ACP, attnx).

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::Stage;
use super::attnx::Attnx;
use super::given_up::{next, rows_of};

const SESSION: &str = "a1b2c3d4-0000-4000-8000-000000000001";

async fn say(stage: &mut Stage, line: Value) {
    let text = format!("{}\n", json!({"write": format!("{line}\n")}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(text.as_bytes()).await.unwrap();
}

async fn flush_attnx(agent: &mut Attnx, stage: &mut Stage) {
    let lines = agent.said_since();
    if !lines.is_empty()
        && let Some(program) = stage.running()
    {
        let said = format!("{}\n", json!({"write": lines}));
        program.says.write_all(said.as_bytes()).await.unwrap();
    }
}

async fn timeline_of(stage: &mut Stage) -> Value {
    let loads = stage.order(json!({"do": "timeline"})).await;
    loads[0][0]["timeline"].clone()
}

async fn assert_stopping_across_restart(stage: &mut Stage) -> i64 {
    while rows_of(stage, "notice") == 0 {
        next(stage, "stop notice never committed").await;
    }
    let before_restart = timeline_of(stage).await;
    assert_eq!(
        before_restart["state"]["status"], "working",
        "{before_restart}"
    );
    let stopping_since = before_restart["state"]["stoppingSince"]
        .as_i64()
        .expect("stoppingSince missing while stopping");
    assert!(stopping_since > 0);

    stage.restart().await;
    let after_restart = timeline_of(stage).await;
    assert_eq!(
        after_restart["state"]["stoppingSince"].as_i64(),
        Some(stopping_since),
        "stoppingSince must survive restart: {after_restart}"
    );
    stopping_since
}

async fn assert_stopped_shows_interrupted(stage: &mut Stage) {
    let stopped = timeline_of(stage).await;
    assert_eq!(stopped["state"]["status"], "idle", "{stopped}");
    assert!(stopped["state"].get("stoppingSince").is_none(), "{stopped}");
    assert!(
        stopped["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["_tag"] == "notice" && row["event"] == "interrupted"),
        "interrupted notice must appear once stopped: {stopped}"
    );
}

async fn assert_failed_clears_stopping(stage: &mut Stage) {
    let ended = timeline_of(stage).await;
    assert_eq!(ended["state"]["status"], "idle", "{ended}");
    assert!(ended["state"].get("stoppingSince").is_none(), "{ended}");
    let rows = ended["rows"].as_array().unwrap();
    let end_row = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "end")
        .expect("missing failed end row");
    assert_eq!(end_row["outcome"], "failed", "{end_row}");
}

async fn start_claude_working(stage: &mut Stage) {
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-1",
            "text": "work on this"
        }))
        .await;
    while stage.running().is_none() {
        next(stage, "claude never started").await;
    }
    let mut seen = 0;
    let mut got_prompt = false;
    while !got_prompt {
        let reads: Vec<String> = match stage.running() {
            Some(program) => program.reads[seen..].to_vec(),
            None => panic!("agent exited: {:?}", stage.log),
        };
        seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if msg["type"] == "control_request" && msg["request"]["subtype"] == "initialize" {
                let req_id = msg["request_id"].as_str().unwrap_or_default();
                say(
                    stage,
                    json!({
                        "type": "control_response",
                        "response": {
                            "subtype": "success",
                            "request_id": req_id,
                            "response": {
                                "claude_code_version": "2.1.356",
                                "mcp_servers_applied": true,
                                "commands": [],
                                "models": [{"value": "opus", "displayName": "Opus", "resolvedModel": "claude-opus-5-6"}],
                                "capabilities": []
                            }
                        }
                    }),
                )
                .await;
            } else if msg["type"] == "user" {
                got_prompt = true;
            }
        }
        if !got_prompt {
            next(stage, "claude never got the initial prompt").await;
        }
    }
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "init",
            "session_id": SESSION,
            "model": "claude-opus-5-6",
            "claude_code_version": "2.1.356",
            "slash_commands": [],
            "tools": [],
        }),
    )
    .await;
    while rows_of(stage, "user") == 0 {
        next(stage, "user row never committed").await;
    }
}

pub async fn claude_survives_restart_and_shows_interrupted(stage: &mut Stage) {
    start_claude_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-1"}))
        .await;
    let stopping_since = assert_stopping_across_restart(stage).await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "steer-while-stopping",
            "text": "also check the logs"
        }))
        .await;
    let after_steer = timeline_of(stage).await;
    assert_eq!(
        after_steer["state"]["stoppingSince"].as_i64(),
        Some(stopping_since),
        "steering while stopping must not clear stoppingSince: {after_steer}"
    );
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "stop_reason": null,
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "interrupted run never ended").await;
    }
    let after_first_end = timeline_of(stage).await;
    assert!(
        after_first_end["state"].get("stoppingSince").is_none(),
        "stoppingSince must clear once the stopped run ends: {after_first_end}"
    );
    assert!(
        after_first_end["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["_tag"] == "notice" && row["event"] == "interrupted"),
        "interrupted notice must appear once stopped: {after_first_end}"
    );
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "stop_reason": null,
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") < 2 {
        next(stage, "follow-up run never ended").await;
    }
    assert_stopped_shows_interrupted(stage).await;
}

pub async fn claude_hides_interrupted_when_failed(stage: &mut Stage) {
    start_claude_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-1"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "stop notice never committed").await;
    }
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "errors": ["agent failed before stopping"],
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "failed run after stop never ended").await;
    }
    assert_failed_clears_stopping(stage).await;
}

async fn start_acp_working(stage: &mut Stage) -> Value {
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "opencode", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "opencode",
            "input": "input-1",
            "text": "work on this"
        }))
        .await;
    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }
    let mut seen = 0;
    let mut prompt_id = None;
    while prompt_id.is_none() {
        let reads: Vec<String> = match stage.running() {
            Some(program) => program.reads[seen..].to_vec(),
            None => panic!("opencode exited: {:?}", stage.log),
        };
        seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(method) = msg["method"].as_str() else {
                continue;
            };
            let id = msg["id"].clone();
            match method {
                "initialize" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": {"loadSession": true},
                                "agentInfo": {"name": "opencode", "version": "1"}
                            }
                        }),
                    )
                    .await;
                }
                "session/new" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"sessionId": "acp-stop-1"}
                        }),
                    )
                    .await;
                }
                "session/set_config_option" => {
                    say(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": []}}),
                    )
                    .await;
                }
                "session/prompt" => {
                    prompt_id = Some(id);
                }
                _ => {}
            }
        }
        if prompt_id.is_none() {
            next(stage, "opencode never received session/prompt").await;
        }
    }
    while rows_of(stage, "user") == 0 {
        next(stage, "acp user row never committed").await;
    }
    prompt_id.unwrap()
}

pub async fn acp_survives_restart_and_shows_interrupted(stage: &mut Stage) {
    let prompt_id = start_acp_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "opencode", "request": "stop-1"}))
        .await;
    assert_stopping_across_restart(stage).await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "result": {"stopReason": "cancelled"}
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "acp interrupted run never ended").await;
    }
    assert_stopped_shows_interrupted(stage).await;
}

pub async fn acp_hides_interrupted_when_failed(stage: &mut Stage) {
    let prompt_id = start_acp_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "opencode", "request": "stop-1"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "acp stop notice never committed").await;
    }
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "error": {"code": -32603, "message": "agent failed before stopping"}
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "acp failed run after stop never ended").await;
    }
    assert_failed_clears_stopping(stage).await;
}

async fn start_attnx_working(stage: &mut Stage) -> Attnx {
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": super::attnx::offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "attnx", "reason": "start", "model": "openai/gpt-6.1-terra"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-1",
            "text": "work on this"
        }))
        .await;
    while stage.running().is_none() {
        next(stage, "attnx never started").await;
    }
    let mut agent = Attnx::default();
    while !agent.works() {
        for line in stage.new_reads() {
            assert!(agent.hears(&line), "attnx ended at {line}");
        }
        flush_attnx(&mut agent, stage).await;
        if !agent.works() {
            next(stage, "attnx never started working").await;
        }
    }
    while rows_of(stage, "user") == 0 {
        next(stage, "attnx user row never committed").await;
    }
    agent
}

pub async fn attnx_survives_restart_and_shows_interrupted(stage: &mut Stage) {
    let mut agent = start_attnx_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "attnx", "request": "stop-1"}))
        .await;
    assert_stopping_across_restart(stage).await;
    agent.end("aborted");
    flush_attnx(&mut agent, stage).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "attnx interrupted run never ended").await;
    }
    assert_stopped_shows_interrupted(stage).await;
}

pub async fn attnx_hides_interrupted_when_failed(stage: &mut Stage) {
    let mut agent = start_attnx_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "attnx", "request": "stop-1"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "attnx stop notice never committed").await;
    }
    agent.end_model_error("agent failed before stopping");
    flush_attnx(&mut agent, stage).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "attnx failed run after stop never ended").await;
    }
    assert_failed_clears_stopping(stage).await;
}

pub async fn two_stops_keep_first_timestamp(stage: &mut Stage) {
    start_claude_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-1"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "first stop notice never committed").await;
    }
    let first_since = timeline_of(stage).await["state"]["stoppingSince"]
        .as_i64()
        .expect("stoppingSince missing after first stop");
    stage.advance(std::time::Duration::from_secs(5)).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-2"}))
        .await;
    while rows_of(stage, "notice") < 2 {
        next(stage, "second stop notice never committed").await;
    }
    let after_second = timeline_of(stage).await;
    assert_eq!(
        after_second["state"]["stoppingSince"].as_i64(),
        Some(first_since),
        "second stop must not reset stoppingSince: {after_second}"
    );
}

async fn wait_for_claude_input(stage: &mut Stage, needle: &str) {
    let mut seen = 0;
    loop {
        let reads: Vec<String> = match stage.running() {
            Some(program) => program.reads[seen..].to_vec(),
            None => panic!("claude exited while waiting for {needle}"),
        };
        seen += reads.len();
        if reads.iter().any(|raw| raw.contains(needle)) {
            return;
        }
        next(stage, "claude never received follow-up input").await;
    }
}

pub async fn stop_after_end_starts_no_stopping_on_next_run(stage: &mut Stage) {
    start_claude_working(stage).await;
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "stop_reason": null,
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "first run never ended").await;
    }
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-after-end"}))
        .await;
    let idle = timeline_of(stage).await;
    assert_eq!(idle["state"]["status"], "idle", "{idle}");
    assert!(idle["state"].get("stoppingSince").is_none(), "{idle}");

    stage.advance(std::time::Duration::from_secs(60)).await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-2",
            "voice": "attn",
            "from": {"id": "s-peer", "kind": "session", "name": "Lead", "session": "s-peer"},
            "text": "next run"
        }))
        .await;
    wait_for_claude_input(stage, "next run").await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "attn") == 0 {
        next(stage, "second run never started").await;
    }
    let next_run = timeline_of(stage).await;
    assert_eq!(next_run["state"]["status"], "working", "{next_run}");
    assert!(
        next_run["state"].get("stoppingSince").is_none(),
        "post-End stop must not leak stoppingSince onto the next run: {next_run}"
    );
}

pub async fn stop_withdrawing_idle_compact_starts_no_stopping(stage: &mut Stage) {
    start_claude_working(stage).await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "attn-before",
            "text": "waiting from attn",
            "voice": "attn",
            "from": {"kind": "session", "name": "Ada"},
            "afterTurn": true
        }))
        .await;
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "terminal_reason": "prompt_too_long",
            "result": "Prompt is too long",
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "prompt_too_long run never ended").await;
    }
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-idle-compact"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "idle compact stop notice never committed").await;
    }
    let idle = timeline_of(stage).await;
    assert_eq!(idle["state"]["status"], "idle", "{idle}");
    assert!(idle["state"].get("stoppingSince").is_none(), "{idle}");
    assert!(
        idle["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["_tag"] == "notice" && row["event"] == "interrupted"),
        "idle compact stop notice must show immediately: {idle}"
    );

    stage.advance(std::time::Duration::from_secs(60)).await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-after-idle-stop",
            "text": "next run after idle compact stop"
        }))
        .await;
    wait_for_claude_input(stage, "next run after idle compact stop").await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(stage, "follow-up run after idle compact stop never started").await;
    }
    let next_run = timeline_of(stage).await;
    assert_eq!(next_run["state"]["status"], "working", "{next_run}");
    assert!(
        next_run["state"].get("stoppingSince").is_none(),
        "idle compact stop must not leak stoppingSince onto the next run: {next_run}"
    );
}

pub async fn peer_interrupt_uses_own_timestamp(stage: &mut Stage) {
    start_claude_working(stage).await;
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-run-1"}))
        .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "run 1 stop notice never committed").await;
    }
    let run1_since = timeline_of(stage).await["state"]["stoppingSince"]
        .as_i64()
        .expect("run 1 stoppingSince missing");
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "stop_reason": null,
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "run 1 never ended").await;
    }

    stage.advance(std::time::Duration::from_secs(60)).await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "run-2-start",
            "text": "start run 2"
        }))
        .await;
    wait_for_claude_input(stage, "start run 2").await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(stage, "run 2 user row never committed").await;
    }
    let before_peer = timeline_of(stage).await;
    assert!(
        before_peer["state"].get("stoppingSince").is_none(),
        "run 2 must not inherit run 1 stoppingSince: {before_peer}"
    );

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "peer-stop-2",
            "voice": "attn",
            "turn": "interrupt",
            "from": {"id": "s-peer", "kind": "session", "name": "Lead", "session": "s-peer"},
            "text": "urgent change"
        }))
        .await;
    while rows_of(stage, "notice") < 2 {
        next(stage, "peer interrupt stop notice never committed").await;
    }
    let during_peer_stop = timeline_of(stage).await;
    let peer_since = during_peer_stop["state"]["stoppingSince"]
        .as_i64()
        .expect("peer interrupt must set stoppingSince");
    assert!(
        peer_since > run1_since,
        "peer interrupt must use its own stop timestamp ({peer_since}), not run 1's ({run1_since})"
    );
}

pub async fn stopped_compact_keeps_stopping_when_agent_writes_before_exit(stage: &mut Stage) {
    start_claude_working(stage).await;
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "stop_reason": null,
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "initial run never ended").await;
    }

    stage
        .tell(json!({"do": "compact", "harness": "claude", "input": "compact-1"}))
        .await;
    wait_for_claude_input(stage, "/compact").await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": SESSION,
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "status",
            "status": "compacting",
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "notice") == 0 {
        next(stage, "compacting notice never committed").await;
    }
    stage
        .tell(json!({"do": "interrupt", "harness": "claude", "request": "stop-compact"}))
        .await;
    while rows_of(stage, "notice") < 2 {
        next(stage, "compact stop notice never committed").await;
    }
    let before_flush = timeline_of(stage).await;
    let compact_since = before_flush["state"]["stoppingSince"]
        .as_i64()
        .expect("stoppingSince missing during stopped compact");

    say(
        stage,
        json!({
            "type": "assistant",
            "message": {
                "model": "claude-opus-5-6",
                "id": "msg_flush",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": "flushing before exit"}],
                "stop_reason": null,
            },
            "session_id": SESSION,
        }),
    )
    .await;
    while rows_of(stage, "assistant") == 0 {
        next(stage, "flushed assistant row never committed").await;
    }
    let after_flush = timeline_of(stage).await;
    assert_eq!(
        after_flush["state"]["stoppingSince"].as_i64(),
        Some(compact_since),
        "flushed row during stopped compact must not drop stoppingSince: {after_flush}"
    );
}
