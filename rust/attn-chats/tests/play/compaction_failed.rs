//! A failed `/compact` on a chat that is too long leaves `context_full` standing with its original details and Compact
//! step and keeps waiting messages from going into the full chat, for every chat protocol (stream-json, attnx, ACP).
//! A `/compact` that fails with a failure that has a fix of its own (such as `signed_out`, `overloaded`, or `not_started`)
//! stands as the newest failure, and a failed `/compact` in a healthy chat leaves only the `compaction_failed` notice row.

use tokio::io::AsyncWriteExt;

use attn_harness::harness::Turn;
use serde_json::{Value, json};

use super::Stage;
use super::attnx::Attnx;
use super::given_up::{next, rows_of};
use super::silent::OPEN_TRIPWIRE;

const RUNNING: Option<u64> = Some(Turn::Running as u64);
const FAILED: Option<u64> = Some(Turn::Failed as u64);

const SESSION: &str = "e48f2c21-8eb1-4448-822d-dbe7f278f327";
const TOO_LONG: &str = "Prompt is too long";
const WHY: &str = "Not enough room to write a summary";
const WHY_AGAIN: &str = "Still not enough room to compact";
const SIGNED_OUT: &str = "Not logged in · Please run /login";
const OVERLOADED: &str = "503 upstream unavailable";
const NO_SESSION: &str = "could not open session";

async fn flush_attnx(agent: &mut Attnx, stage: &mut Stage) {
    let lines = agent.said_since();
    if !lines.is_empty()
        && let Some(program) = stage.running()
    {
        let said = format!("{}\n", json!({"write": lines}));
        program.says.write_all(said.as_bytes()).await.unwrap();
    }
}

async fn say(stage: &mut Stage, line: Value) {
    let text = format!("{}\n", json!({"write": format!("{line}\n")}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(text.as_bytes()).await.unwrap();
}

async fn say_batch(stage: &mut Stage, lines: &[Value]) {
    let mut joined = String::new();
    for line in lines {
        joined.push_str(&line.to_string());
        joined.push('\n');
    }
    let text = format!("{}\n", json!({"write": joined}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(text.as_bytes()).await.unwrap();
}

fn assert_waiting_never_sent(stage: &Stage) {
    assert!(
        !stage.programs.iter().any(|program| program
            .reads
            .iter()
            .any(|line| line.contains("waiting message") || line.contains("waiting person"))),
        "waiting message was sent to an agent"
    );
}

fn returned_words(stage: &Stage) -> Vec<String> {
    stage
        .step
        .said
        .iter()
        .filter_map(|said| serde_json::from_str::<Value>(said).ok())
        .filter(|said| said[0] == "unread")
        .flat_map(|said| said[2].as_array().cloned().unwrap_or_default())
        .filter_map(|message| message["text"].as_str().map(str::to_owned))
        .collect()
}

fn stored_count(stage: &Stage) -> i64 {
    stage
        .db()
        .query_row(
            "SELECT count(*) FROM input WHERE state = 'stored'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn last_turn(stage: &Stage) -> Option<u64> {
    stage
        .step
        .said
        .iter()
        .rev()
        .filter_map(|said| serde_json::from_str::<Value>(said).ok())
        .find(|said| said[0] == "turn")
        .and_then(|said| said[3].as_u64())
}

fn last_turn_failure(stage: &Stage) -> Option<String> {
    stage
        .step
        .said
        .iter()
        .rev()
        .filter_map(|said| serde_json::from_str::<Value>(said).ok())
        .find(|said| said[0] == "turn")
        .and_then(|said| said.get(13)?.as_str().map(str::to_owned))
}

fn claude_state(state: &str) -> Value {
    json!({
        "type": "system",
        "subtype": "session_state_changed",
        "state": state,
        "sdk_host_only": true,
        "session_id": SESSION,
    })
}

fn claude_error_result(why: &str) -> Value {
    json!({
        "type": "result",
        "subtype": "error_during_execution",
        "is_error": true,
        "errors": [why],
        "session_id": SESSION,
        "num_turns": 1,
        "duration_ms": 10,
        "duration_api_ms": 10,
        "total_cost_usd": 0.0,
        "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
        "modelUsage": {},
    })
}

async fn launch_claude_and_init(stage: &mut Stage, prompt_id: &str, prompt_text: &str) {
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": prompt_id,
            "text": prompt_text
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
                                "commands": [{"name": "compact", "builtin": true, "description": "Compact"}],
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
    say(stage, claude_state("running")).await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "init",
            "session_id": SESSION,
            "model": "claude-opus-5-6",
            "claude_code_version": "2.1.356",
            "slash_commands": ["compact"],
            "tools": [],
        }),
    )
    .await;
}

/// Runs a Claude Code turn that fails with `prompt_too_long` while a person's message and an attn message wait behind it.
async fn fail_too_long_with_waiting_message(stage: &mut Stage) {
    launch_claude_and_init(stage, "input-full", "too long").await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-person-wait",
            "text": "waiting person message",
            "afterTurn": true
        }))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-wait",
            "text": "waiting message",
            "voice": "attn",
            "from": {"kind": "session", "name": "Ada"},
            "afterTurn": true
        }))
        .await;
    while stored_count(stage) != 2 {
        next(stage, "the waiting messages were never stored").await;
    }
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "terminal_reason": "prompt_too_long",
            "result": TOO_LONG,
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
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") == 0 || returned_words(stage).is_empty() {
        next(
            stage,
            "the prompt_too_long run never ended or returned words",
        )
        .await;
    }
    let end = stage.newest("end");
    assert_eq!(end["outcome"], "failed", "{end}");
    assert_eq!(end["failure"]["kind"], "context_full", "{end}");
    assert_eq!(returned_words(stage), ["waiting person message"]);
    assert_eq!(stored_count(stage), 1, "only the attn message should wait");
}

async fn wait_for_run_end_report(stage: &mut Stage) {
    while last_turn(stage) == RUNNING || last_turn(stage).is_none() {
        next(stage, "daemon never reported run end").await;
    }
}

async fn assert_still_context_full(stage: &mut Stage, expected_why: &str) {
    wait_for_run_end_report(stage).await;
    assert_eq!(last_turn(stage), FAILED, "chat no longer marked failed");
    assert_eq!(
        last_turn_failure(stage).as_deref(),
        Some("context_full"),
        "standing failure changed: {:?}",
        stage.step.said
    );
    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    let wire_end = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "end")
        .expect("no projected end row");
    assert_eq!(wire_end["failure"]["kind"], "context_full", "{wire_end}");
    assert_eq!(
        wire_end["failure"]["steps"],
        json!(["compact"]),
        "{wire_end}"
    );
    assert!(
        wire_end["failure"]["details"]
            .as_str()
            .unwrap_or_default()
            .contains(TOO_LONG),
        "context_full details were overwritten: {wire_end}"
    );
    let notice = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "notice" && row["event"] == "compaction_failed")
        .expect("no compaction_failed notice row");
    assert!(
        notice["text"]
            .as_str()
            .unwrap_or_default()
            .contains(expected_why),
        "compaction_failed notice did not name why compact failed: {notice}"
    );
    assert_eq!(
        stored_count(stage),
        1,
        "waiting message was released after failed compact"
    );
}

async fn assert_own_fix_stands(stage: &mut Stage, kind: &str, steps: Value) {
    wait_for_run_end_report(stage).await;
    assert_eq!(last_turn(stage), FAILED, "chat not marked failed");
    assert_eq!(
        last_turn_failure(stage).as_deref(),
        Some(kind),
        "{kind} did not stand as newest failure: {:?}",
        stage.step.said
    );
    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    let wire_end = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "end")
        .expect("no projected end row");
    assert_eq!(wire_end["failure"]["kind"], kind, "{wire_end}");
    assert_eq!(wire_end["failure"]["steps"], steps, "{wire_end}");
    assert_eq!(
        stored_count(stage),
        1,
        "waiting message was released after {kind} compact"
    );
}

fn offers_attnx_models(stage: &mut Stage) {
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": super::attnx::offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
}

async fn switch_to_attnx(stage: &mut Stage) {
    stage
        .tell(json!({
            "do": "leave",
            "harness": "claude",
            "to": {"harness": "attnx", "model": "openai/gpt-6.1-terra"}
        }))
        .await;
    while !stage.step.said.iter().any(|said| said.contains("left")) {
        next(stage, "claude never left for attnx").await;
    }
    stage.change_world(&json!({"agent": "attnx"}));
    stage.harness = "attnx".into();
    stage.is_attnx = true;
    stage
        .tell(json!({"do": "model", "harness": "attnx", "model": "openai/gpt-6.1-terra"}))
        .await;
}

async fn switch_to_acp(stage: &mut Stage) {
    stage
        .tell(json!({
            "do": "leave",
            "harness": "claude",
            "to": {"harness": "opencode"}
        }))
        .await;
    while !stage.step.said.iter().any(|said| said.contains("left")) {
        next(stage, "claude never left for opencode").await;
    }
    stage.change_world(&json!({"agent": "opencode"}));
    stage.harness = "opencode".into();
    stage
        .tell(json!({"do": "model", "harness": "opencode"}))
        .await;
}

async fn run_claude_compact(stage: &mut Stage, input_id: &str, frames: &[Value]) {
    let ends = rows_of(stage, "end");
    let before = stage.running().unwrap().reads.len();
    stage
        .tell(json!({"do": "compact", "harness": "claude", "input": input_id}))
        .await;
    while !stage.running().unwrap().reads[before..]
        .iter()
        .any(|line| line.contains("/compact"))
    {
        next(stage, "claude never got /compact").await;
    }
    say(stage, claude_state("running")).await;
    for frame in frames {
        say(stage, frame.clone()).await;
    }
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") == ends {
        next(stage, "the failed compact run never ended").await;
    }
}

async fn run_attnx_compact(stage: &mut Stage, end_kind: Option<&str>, why: &str) {
    let ends = rows_of(stage, "end");
    let programs = stage.started();
    stage
        .tell(json!({"do": "compact", "harness": "attnx", "input": "compact-1"}))
        .await;
    while stage.started() == programs {
        next(stage, "attnx never started for compact").await;
    }
    let mut agent = Attnx::default();
    while !agent.works() {
        for line in stage.new_reads() {
            assert!(agent.hears(&line), "attnx ended at {line}");
        }
        flush_attnx(&mut agent, stage).await;
        if !agent.works() {
            next(stage, "attnx never received compact").await;
        }
    }
    agent.compaction_failed(why);
    match end_kind {
        Some(kind) => agent.end_failed(kind, why),
        None => agent.end_model_error(why),
    }
    flush_attnx(&mut agent, stage).await;
    while rows_of(stage, "end") == ends {
        for line in stage.new_reads() {
            assert!(agent.hears(&line), "attnx ended at {line}");
        }
        flush_attnx(&mut agent, stage).await;
        if rows_of(stage, "end") == ends {
            next(stage, "attnx failed compact never ended").await;
        }
    }
}

async fn run_acp_compact(
    stage: &mut Stage,
    fail_session_new: bool,
    error_code: i64,
    error_message: &str,
) {
    let ends = rows_of(stage, "end");
    let programs = stage.started();
    stage
        .tell(json!({"do": "compact", "harness": "opencode", "input": "compact-1"}))
        .await;
    while stage.started() == programs {
        next(stage, "opencode never started for compact").await;
    }
    let mut seen = 0;
    loop {
        let reads: Vec<String> = match stage.running() {
            Some(program) => program.reads[seen..].to_vec(),
            None => Vec::new(),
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
                "session/new" if fail_session_new => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": error_code, "message": error_message}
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
                            "result": {"sessionId": "acp-session-1"}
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
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": error_code, "message": error_message}
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
        if rows_of(stage, "end") > ends {
            break;
        }
        next(stage, "acp failed compact never ended").await;
    }
}

pub async fn claude(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    run_claude_compact(stage, "compact-1", &[claude_error_result(WHY)]).await;
    assert_still_context_full(stage, WHY).await;
    assert_waiting_never_sent(stage);
}

pub async fn claude_second_failed_compact(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    run_claude_compact(stage, "compact-1", &[claude_error_result(WHY)]).await;
    assert_still_context_full(stage, WHY).await;

    run_claude_compact(stage, "compact-2", &[claude_error_result(WHY_AGAIN)]).await;
    assert_still_context_full(stage, WHY_AGAIN).await;

    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    let failed_notices = rows
        .iter()
        .filter(|row| row["_tag"] == "notice" && row["event"] == "compaction_failed")
        .count();
    assert_eq!(
        failed_notices, 2,
        "expected two compaction_failed notices: {rows:?}"
    );
}

pub async fn claude_api_retry_during_failed_compact(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    run_claude_compact(
        stage,
        "compact-1",
        &[
            json!({
                "type": "system",
                "subtype": "status",
                "status": "compacting",
                "session_id": SESSION,
            }),
            json!({
                "type": "system",
                "subtype": "api_retry",
                "attempt": 1,
                "max_retries": 10,
                "retry_delay_ms": 607,
                "error_status": 429,
                "error": "rate_limit",
                "session_id": SESSION,
            }),
            claude_error_result(WHY),
        ],
    )
    .await;
    assert_still_context_full(stage, WHY).await;
}

pub async fn claude_same_batch_compact_and_fail(stage: &mut Stage) {
    launch_claude_and_init(stage, "input-1", "start").await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-person-wait",
            "text": "waiting person message",
            "afterTurn": true
        }))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-wait",
            "text": "waiting message",
            "voice": "attn",
            "from": {"kind": "session", "name": "Ada"},
            "afterTurn": true
        }))
        .await;
    while stored_count(stage) != 2 {
        next(stage, "waiting messages never stored").await;
    }
    say_batch(
        stage,
        &[
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "session_id": SESSION,
                "compact_metadata": {"trigger": "manual", "pre_tokens": 50000, "post_tokens": 12000}
            }),
            json!({
                "type": "assistant",
                "error": "authentication_failed",
                "message": {
                    "model": "claude-opus-5-6",
                    "id": "msg_auth",
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "text", "text": SIGNED_OUT}],
                    "stop_reason": "stop_sequence",
                },
                "session_id": SESSION,
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": SIGNED_OUT,
                "session_id": SESSION,
                "num_turns": 1,
                "duration_ms": 10,
                "duration_api_ms": 10,
                "total_cost_usd": 0.0,
                "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
                "modelUsage": {},
            }),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || returned_words(stage).is_empty() {
        next(
            stage,
            "same-batch compact+fail run never ended or returned words",
        )
        .await;
    }
    assert_eq!(returned_words(stage), ["waiting person message"]);
    assert_own_fix_stands(stage, "signed_out", json!(["sign_in"])).await;
    assert_waiting_never_sent(stage);
}

pub async fn claude_auto_compact_during_own_work(stage: &mut Stage) {
    stage.sees_rests = true;
    fail_too_long_with_waiting_message(stage).await;
    let ends = rows_of(stage, "end");
    say_batch(
        stage,
        &[
            claude_state("running"),
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "session_id": SESSION,
                "compact_metadata": {"trigger": "auto", "pre_tokens": 80000, "post_tokens": 20000}
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": false,
                "result": "",
                "session_id": SESSION,
                "num_turns": 1,
                "duration_ms": 10,
                "duration_api_ms": 10,
                "total_cost_usd": 0.0,
                "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
                "modelUsage": {},
            }),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == ends {
        next(stage, "own-work auto-compaction never ended").await;
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "the daemon ended");
    assert_eq!(
        stored_count(stage),
        1,
        "own-work auto-compaction released waiting message"
    );
    assert_waiting_never_sent(stage);
}

pub async fn claude_survives_restart(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    run_claude_compact(stage, "compact-1", &[claude_error_result(WHY)]).await;
    assert_still_context_full(stage, WHY).await;

    stage.kill().await;
    stage.again(None).await;
    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    let wire_end = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "end")
        .expect("no projected end row after restart");
    assert_eq!(wire_end["failure"]["kind"], "context_full", "{wire_end}");
    assert!(
        wire_end["failure"]["details"]
            .as_str()
            .unwrap_or_default()
            .contains(TOO_LONG),
        "context_full details lost after restart: {wire_end}"
    );
    assert_eq!(
        stored_count(stage),
        1,
        "waiting message released across daemon restart after failed compact"
    );
}

pub async fn claude_queued_compact_before_failure_waits(stage: &mut Stage) {
    stage.sees_rests = true;
    launch_claude_and_init(stage, "input-full", "too long").await;
    stage
        .tell(json!({
            "do": "compact",
            "harness": "claude",
            "input": "compact-before"
        }))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-wait",
            "text": "waiting message",
            "afterTurn": true
        }))
        .await;
    while stored_count(stage) != 2 {
        next(
            stage,
            "pre-queued compact and waiting message were never stored",
        )
        .await;
    }
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "terminal_reason": "prompt_too_long",
            "result": TOO_LONG,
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
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") == 0 || returned_words(stage).is_empty() {
        next(stage, "prompt_too_long run never ended or returned words").await;
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "the daemon ended");
    assert_eq!(
        stored_count(stage),
        0,
        "pre-queued compact and person message should leave stored on failure"
    );
    assert_eq!(
        returned_words(stage),
        ["waiting message"],
        "only the person's message should return, not /compact"
    );
    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    let notice_pos = rows
        .iter()
        .position(|row| {
            row["_tag"] == "notice"
                && row["event"] == "compaction_failed"
                && row["text"] == "Compaction failed"
        })
        .unwrap_or_else(|| {
            panic!("dropped compact left no bare Compaction failed notice: {rows:?}")
        });
    let end_pos = rows
        .iter()
        .position(|row| row["_tag"] == "end" && row["failure"]["kind"] == "context_full")
        .unwrap_or_else(|| panic!("no context_full end row: {rows:?}"));
    assert!(
        notice_pos < end_pos,
        "compaction_failed should precede the failure card: {rows:?}"
    );
    let compact_sends = |stage: &Stage| {
        stage
            .programs
            .iter()
            .flat_map(|program| program.reads.iter())
            .filter(|line| line.contains("/compact"))
            .count()
    };
    assert_eq!(
        compact_sends(stage),
        0,
        "pre-queued compact was sent to claude after failure"
    );

    stage.kill().await;
    stage.again(None).await;
    let position = stage.position();
    assert!(
        stage.rests(position).await,
        "the daemon ended after restart"
    );
    assert_eq!(
        stored_count(stage),
        0,
        "nothing should be stored after daemon restart"
    );
    assert_eq!(
        compact_sends(stage),
        0,
        "pre-queued compact was sent after daemon restart"
    );

    run_claude_compact(stage, "compact-after", &[claude_error_result(WHY)]).await;
    let position = stage.position();
    assert!(
        stage.rests(position).await,
        "the daemon ended after post-failure compact"
    );
    assert_eq!(stored_count(stage), 0);
    assert_eq!(
        compact_sends(stage),
        1,
        "pre-queued compact ran after post-failure compact failed"
    );
    assert_waiting_never_sent(stage);
}

async fn never_opens_for_a_compact(stage: &mut Stage, harness: &str) {
    let (ends, programs) = (rows_of(stage, "end"), stage.started());
    stage
        .tell(json!({"do": "compact", "harness": harness, "input": "compact-1"}))
        .await;
    while stage.started() == programs {
        next(stage, "no agent started for the compact").await;
    }
    while !stage
        .timers()
        .iter()
        .any(|timer| timer.starts_with("chat-answer"))
    {
        next(stage, "no answer is awaited").await;
    }
    stage.pass(OPEN_TRIPWIRE).await;
    while rows_of(stage, "end") == ends && rows_of(stage, "notice") == 0 || stage.runs() {
        next(stage, "the silent agent was never given up").await;
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "the daemon ended");
    assert_still_context_full(stage, "within 10 minutes").await;
    assert_waiting_never_sent(stage);
}

pub async fn attnx_that_never_opens(stage: &mut Stage) {
    stage.sees_rests = true;
    offers_attnx_models(stage);
    fail_too_long_with_waiting_message(stage).await;
    switch_to_attnx(stage).await;
    never_opens_for_a_compact(stage, "attnx").await;
}

pub async fn acp_that_never_opens(stage: &mut Stage) {
    stage.sees_rests = true;
    fail_too_long_with_waiting_message(stage).await;
    switch_to_acp(stage).await;
    never_opens_for_a_compact(stage, "opencode").await;
}

pub async fn attnx(stage: &mut Stage) {
    offers_attnx_models(stage);
    fail_too_long_with_waiting_message(stage).await;
    switch_to_attnx(stage).await;
    run_attnx_compact(stage, None, WHY).await;
    assert_still_context_full(stage, WHY).await;
    assert_waiting_never_sent(stage);
}

pub async fn acp(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    switch_to_acp(stage).await;
    run_acp_compact(stage, false, -32603, WHY).await;
    assert_still_context_full(stage, WHY).await;
    assert_waiting_never_sent(stage);
}

pub async fn claude_signed_out(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    run_claude_compact(
        stage,
        "compact-1",
        &[
            json!({
                "type": "assistant",
                "error": "authentication_failed",
                "message": {
                    "model": "claude-opus-5-6",
                    "id": "msg_auth",
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "text", "text": SIGNED_OUT}],
                    "stop_reason": "stop_sequence",
                },
                "session_id": SESSION,
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": SIGNED_OUT,
                "session_id": SESSION,
                "num_turns": 1,
                "duration_ms": 10,
                "duration_api_ms": 10,
                "total_cost_usd": 0.0,
                "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
                "modelUsage": {},
            }),
        ],
    )
    .await;
    assert_own_fix_stands(stage, "signed_out", json!(["sign_in"])).await;
}

pub async fn attnx_overloaded(stage: &mut Stage) {
    offers_attnx_models(stage);
    fail_too_long_with_waiting_message(stage).await;
    switch_to_attnx(stage).await;
    run_attnx_compact(stage, Some("unavailable"), OVERLOADED).await;
    assert_own_fix_stands(stage, "overloaded", json!(["choose_model", "retry"])).await;
}

pub async fn acp_not_started(stage: &mut Stage) {
    fail_too_long_with_waiting_message(stage).await;
    switch_to_acp(stage).await;
    run_acp_compact(stage, true, -32603, NO_SESSION).await;
    assert_own_fix_stands(stage, "not_started", json!(["install", "retry"])).await;
}

pub async fn healthy_chat_shows_only_compaction_row(stage: &mut Stage) {
    launch_claude_and_init(stage, "input-ok", "hello").await;
    say(
        stage,
        json!({
            "type": "assistant",
            "message": {
                "model": "claude-opus-5-6",
                "id": "msg_ok",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": "Hi."}],
                "stop_reason": "end_turn",
            },
            "session_id": SESSION,
        }),
    )
    .await;
    say(
        stage,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": "Hi.",
            "session_id": SESSION,
            "num_turns": 1,
            "duration_ms": 10,
            "duration_api_ms": 10,
            "total_cost_usd": 0.0,
            "usage": {"input_tokens": 10, "output_tokens": 5, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
            "modelUsage": {},
        }),
    )
    .await;
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "initial healthy run never ended").await;
    }
    run_claude_compact(stage, "compact-1", &[claude_error_result(WHY)]).await;
    wait_for_run_end_report(stage).await;
    assert_ne!(last_turn(stage), FAILED, "healthy chat marked failed");
    assert_eq!(last_turn_failure(stage), None);
    let page = stage.order(json!({"do": "rows"})).await;
    let rows = page["rows"].as_array().unwrap();
    assert!(
        !rows.iter().any(|row| row["_tag"] == "end"),
        "failed compact in a healthy chat emitted an end card: {rows:?}"
    );
    let notice = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "notice" && row["event"] == "compaction_failed")
        .expect("no compaction_failed notice row");
    assert!(
        notice["text"].as_str().unwrap_or_default().contains(WHY),
        "{notice}"
    );
}
