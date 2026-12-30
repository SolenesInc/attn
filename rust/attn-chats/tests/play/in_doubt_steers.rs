//! Steers held by an agent when a run fails (or stops) across Claude (`streamjson`), ACP, and Attnx:
//! - without background work: unanswered person steers return in the failure commit itself and the
//!   agent is ended; new words or Continue arriving while the dying agent exits (or hangs to
//!   `END_TRIPWIRE`) preserve the standing failure and go cleanly to the next agent;
//! - with background work (Claude, Attnx): the agent keeps running and the steer stays waiting; if
//!   the agent takes that stored steer while `waits_after_failure` is true, it is recorded once;
//! - Attnx: when an ended agent exits with steering requests left (or is given up), the next
//!   process opens with `stop_on_open` (`Command::Stop` clears any queued steers in `attnx`, and
//!   any still-`STORED` non-person message goes out under a new request id); on Stop before a
//!   crash or before `opened`, `state.stopping` sends `Command::Stop` and `sent_again` skips any
//!   steer whose input is no longer `STORED`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;

use super::Stage;
use super::given_up::{next, rows_of, socket_of};

const SESSION: &str = "c1a0de00-1111-4444-8888-000000000001";
const END_TRIPWIRE: Duration = Duration::from_mins(2);

struct HoldingHost {
    socket: String,
    serves: JoinHandle<()>,
    held: Arc<Mutex<Vec<UnixStream>>>,
}

impl HoldingHost {
    fn instead_of(socket: String) -> HoldingHost {
        std::fs::rename(&socket, format!("{socket}.away")).unwrap();
        let host = UnixListener::bind(&socket).unwrap();
        let held = Arc::new(Mutex::new(Vec::new()));
        let keep = held.clone();
        let serves = tokio::spawn(async move {
            while let Ok((connection, _)) = host.accept().await {
                keep.lock().unwrap().push(connection);
            }
        });
        HoldingHost {
            socket,
            serves,
            held,
        }
    }
}

impl Drop for HoldingHost {
    fn drop(&mut self) {
        self.serves.abort();
        self.held.lock().unwrap().clear();
        std::fs::rename(format!("{}.away", self.socket), &self.socket).unwrap();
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

async fn exit_agent(stage: &mut Stage, code: i32) {
    let text = format!("{}\n", json!({"exit": code}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(text.as_bytes()).await.unwrap();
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

fn waits_for_end(stage: &Stage) -> bool {
    stage
        .timers()
        .iter()
        .any(|timer| timer.starts_with("chat-end"))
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

fn claude_rate_limit_event() -> Value {
    json!({
        "type": "rate_limit_event",
        "rate_limit_info": {
            "status": "rejected",
            "rateLimitType": "seven_day",
            "resetsAt": 1900000000
        },
        "session_id": SESSION,
    })
}

fn claude_rate_limited() -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "result": "You've hit your weekly limit",
        "session_id": SESSION,
        "num_turns": 1,
        "duration_ms": 10,
        "duration_api_ms": 10,
        "total_cost_usd": 0.0,
        "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
        "modelUsage": {},
    })
}

fn claude_answered() -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "Done",
        "session_id": SESSION,
        "num_turns": 1,
        "duration_ms": 10,
        "duration_api_ms": 10,
        "total_cost_usd": 0.0,
        "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
        "modelUsage": {},
    })
}

async fn claude_running_with_steer(stage: &mut Stage, with_background: bool) -> String {
    stage.sees_rests = true;
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-1",
            "text": "first prompt"
        }))
        .await;
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("first prompt")))
    {
        next(stage, "claude never got first prompt").await;
    }
    say(stage, claude_state("running")).await;
    if with_background {
        say(
            stage,
            json!({
                "type": "system",
                "subtype": "background_tasks_changed",
                "session_id": SESSION,
                "tasks": [{
                    "task_id": "bg-task-1",
                    "task_type": "local_bash",
                    "description": "sleep 60",
                    "start_time": 1000,
                }],
            }),
        )
        .await;
    }
    while rows_of(stage, "user") == 0 {
        next(stage, "first user row never landed").await;
    }
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-2",
            "text": "in doubt steer",
            "turn": "steer"
        }))
        .await;
    loop {
        if let Some(uuid) = stage.running().and_then(|p| {
            p.reads.iter().find_map(|l| {
                let v: Value = serde_json::from_str(l).ok()?;
                l.contains("in doubt steer")
                    .then(|| v["uuid"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            return uuid;
        }
        next(stage, "claude never got steer").await;
    }
}

pub async fn claude_failed_run_ends_agent_and_returns_steer(stage: &mut Stage) {
    claude_running_with_steer(stage, false).await;
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while stage.runs() || returned_words(stage).is_empty() {
        next(stage, "claude never ended and returned steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);
    assert_eq!(rows_of(stage, "end"), 1);
    let end = stage.newest("end");
    assert_eq!(end["failure"]["kind"], "rate_limited", "{end}");

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.started() == before_spawns {
        next(stage, "next message never started a fresh claude").await;
    }
}

pub async fn claude_failed_run_with_background_keeps_agent_and_steer_waiting(stage: &mut Stage) {
    let steer_uuid = claude_running_with_steer(stage, true).await;
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "claude failed run never ended").await;
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "daemon exited unexpectedly");
    assert!(
        stage.runs(),
        "claude with active background work must stay running after failure"
    );
    assert!(
        !waits_for_end(stage),
        "claude with active background work must not be asked to stop"
    );
    assert!(
        returned_words(stage).is_empty(),
        "held steer must stay waiting while background work keeps claude alive: {:?}",
        returned_words(stage)
    );

    say_batch(
        stage,
        &[
            json!({
                "type": "command_lifecycle",
                "command_uuid": steer_uuid,
                "state": "started",
                "uuid": "life-1",
                "session_id": SESSION,
            }),
            claude_state("running"),
        ],
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(
            stage,
            "stored steer taken during waits_after_failure never wrote user row",
        )
        .await;
    }
    say_batch(stage, &[claude_answered(), claude_state("idle")]).await;
    while rows_of(stage, "end") < 2 {
        next(stage, "taken steer turn never ended").await;
    }
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after taken steer"
        }))
        .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after taken steer")))
    {
        next(stage, "next prompt never reached claude").await;
    }
    let steer_sends = stage
        .running()
        .unwrap()
        .reads
        .iter()
        .filter(|l| l.contains("in doubt steer"))
        .count();
    assert_eq!(
        steer_sends, 1,
        "taken steer must never be submitted a second time"
    );
}

pub async fn claude_continue_and_new_words_while_dying_agent_ends(stage: &mut Stage) {
    claude_running_with_steer(stage, false).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed end timer after failed stop").await;
    }
    assert_eq!(
        returned_words(stage),
        ["in doubt steer"],
        "person steer must return in the failure commit itself"
    );

    stage
        .tell(json!({"do": "continue", "harness": "claude"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after continue"
        }))
        .await;
    assert!(
        stage.runs(),
        "dying agent should still be running before exit"
    );
    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started after dying agent exited").await;
    }
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "fresh claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("Carry on")))
    {
        next(stage, "fresh claude never got continue prompt").await;
    }
    let reads = &stage.running().unwrap().reads;
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "returned steer must not be resubmitted to fresh claude: {reads:?}"
    );
}

pub async fn claude_silent_after_failed_stop_keeps_standing_failure(stage: &mut Stage) {
    claude_running_with_steer(stage, false).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let ends_before = rows_of(stage, "end");
    let before_spawns = stage.started();
    drop(holding);
    stage.pass(END_TRIPWIRE).await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started after END_TRIPWIRE").await;
    }
    assert_eq!(
        returned_words(stage),
        ["in doubt steer"],
        "new words arriving before END_TRIPWIRE must not be returned"
    );
    assert_eq!(
        rows_of(stage, "end"),
        ends_before,
        "END_TRIPWIRE with no open run must not write agent_silent"
    );
    let end = stage.newest("end");
    assert_eq!(end["failure"]["kind"], "rate_limited", "{end}");
}

async fn await_acp_rpc(stage: &mut Stage, method: &str) -> i64 {
    loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().rev().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["method"] == method)
                    .then(|| value["id"].as_i64())
                    .flatten()
            })
        }) {
            return id;
        }
        next(stage, &format!("acp never received {method}")).await;
    }
}

async fn acp_running_with_steer(stage: &mut Stage) -> i64 {
    stage.sees_rests = true;
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-1",
            "text": "first prompt"
        }))
        .await;
    let init_id = await_acp_rpc(stage, "initialize").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true, "promptCapabilities": {}},
                "_meta": {"steering": {"supported": true}}
            }
        }),
    )
    .await;
    let new_id = await_acp_rpc(stage, "session/new").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "result": {"sessionId": "acp-sess-1", "configOptions": []}
        }),
    )
    .await;
    let prompt_id = await_acp_rpc(stage, "session/prompt").await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-2",
            "text": "in doubt steer",
            "turn": "steer"
        }))
        .await;
    let _steer_id = await_acp_rpc(stage, "_session/steering").await;
    prompt_id
}

pub async fn acp_failed_run_ends_agent_and_returns_steer(stage: &mut Stage) {
    let prompt_id = acp_running_with_steer(stage).await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "error": {"code": -32000, "message": "503 upstream"}
        }),
    )
    .await;
    while stage.runs() || returned_words(stage).is_empty() {
        next(stage, "acp never ended and returned steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);
    assert_eq!(rows_of(stage, "end"), 1);

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.started() == before_spawns {
        next(stage, "next message never started a fresh acp agent").await;
    }
}

pub async fn acp_silent_after_failed_stop_keeps_standing_failure(stage: &mut Stage) {
    let prompt_id = acp_running_with_steer(stage).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "error": {"code": -32000, "message": "Authentication required"}
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "acp never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let ends_before = rows_of(stage, "end");
    let before_spawns = stage.started();
    drop(holding);
    stage.pass(END_TRIPWIRE).await;
    while stage.started() == before_spawns {
        next(stage, "fresh acp never started after END_TRIPWIRE").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);
    assert_eq!(
        rows_of(stage, "end"),
        ends_before,
        "END_TRIPWIRE with no open run must not write agent_silent"
    );
    let end = stage.newest("end");
    assert_eq!(end["failure"]["kind"], "signed_out", "{end}");
}

fn offers_attnx(stage: &mut Stage) {
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": super::attnx::offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
}

fn attnx_opened_line() -> Value {
    json!({
        "type": "opened",
        "protocol": 1,
        "conversation": 1,
        "models": [{"provider": "openai", "id": "gpt-6.1-terra", "window": 1050000}]
    })
}

async fn attnx_running_with_steer(
    stage: &mut Stage,
    with_background: bool,
    voice: Option<&str>,
) -> String {
    stage.sees_rests = true;
    offers_attnx(stage);
    stage.start().await;
    stage
        .tell(json!({
            "do": "launch",
            "harness": "attnx",
            "model": "openai/gpt-6.1-terra",
            "reason": "start"
        }))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-1",
            "text": "first prompt"
        }))
        .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains(r#""type":"open""#)))
    {
        next(stage, "attnx never got open").await;
    }
    say_batch(
        stage,
        &[
            attnx_opened_line(),
            json!({"type": "status", "working": false}),
            json!({"type": "background", "calls": []}),
        ],
    )
    .await;
    while !stage
        .running()
        .unwrap()
        .reads
        .iter()
        .any(|l| l.contains("first prompt"))
    {
        next(stage, "attnx never got first prompt").await;
    }
    let mut lines = vec![
        json!({"type": "submission", "request": "input-1", "status": "placed", "entry": 1}),
        json!({"type": "item", "id": "1", "item": {"kind": "user", "request": "input-1", "text": "first prompt"}}),
        json!({"type": "status", "working": true}),
    ];
    if with_background {
        lines.push(json!({"type": "background", "calls": ["1/call0"]}));
    }
    say_batch(stage, &lines).await;
    while rows_of(stage, "user") == 0 {
        next(stage, "attnx user row never landed").await;
    }
    let mut deliver = json!({
        "do": "deliver",
        "harness": "attnx",
        "input": "input-2",
        "text": "in doubt steer",
        "turn": "steer"
    });
    if let Some(voice) = voice {
        deliver["voice"] = json!(voice);
    }
    stage.tell(deliver).await;
    loop {
        if let Some(req) = stage.running().and_then(|p| {
            p.reads.iter().find_map(|l| {
                let v: Value = serde_json::from_str(l).ok()?;
                (v["type"] == "submit" && v["mode"] == "steer")
                    .then(|| v["request"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            return req;
        }
        next(stage, "attnx never got steer submit").await;
    }
}

async fn await_fresh_attnx_open(stage: &mut Stage, before_spawns: usize) {
    while stage.started() == before_spawns {
        next(stage, "fresh attnx never spawned").await;
    }
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains(r#""type":"open""#)))
    {
        next(stage, "fresh attnx never got open").await;
    }
}

async fn open_fresh_attnx_and_settle(stage: &mut Stage) {
    say_batch(
        stage,
        &[
            attnx_opened_line(),
            json!({"type": "status", "working": false}),
            json!({"type": "background", "calls": []}),
        ],
    )
    .await;
    let position = stage.position();
    while stage.position() == position {
        next(stage, "fresh attnx never processed opened").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
}

pub async fn attnx_failed_run_ends_agent_stops_on_next_open_before_new_words(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.runs() || returned_words(stage).is_empty() {
        next(stage, "attnx never ended and returned steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_second = stage.started();
    stage
        .tell(json!({
            "do": "launch",
            "harness": "attnx",
            "model": "openai/gpt-6.1-terra",
            "reason": "start"
        }))
        .await;
    await_fresh_attnx_open(stage, before_second).await;
    let position = stage.position();
    say(stage, attnx_opened_line()).await;
    exit_agent(stage, 1).await;
    while stage.runs() || stage.position() == position {
        next(
            stage,
            "second attnx exit right after opened never processed",
        )
        .await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");

    let before_third = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_third).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("process 3 must still send stop on open after process 2 crashed at opened: {reads:?}")
        });
    let next_pos = reads
        .iter()
        .position(|l| l.contains("next turn"))
        .unwrap_or_else(|| {
            panic!("new words never went out after stop_on_open settled: {reads:?}")
        });
    assert!(
        stop_pos < next_pos,
        "stop must precede next turn on the pipe: {reads:?}"
    );
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "fresh attnx replayed dropped steer: {reads:?}"
    );
}

pub async fn attnx_non_model_error_failure_with_steer_ends_agent(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "limit", "detail": "Weekly limit"}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.runs() || returned_words(stage).is_empty() {
        next(
            stage,
            "attnx non-modelError failure with steer never ended agent",
        )
        .await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);
    assert_eq!(stage.newest("end")["failure"]["kind"], "rate_limited");

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;
    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("fresh attnx must send stop on open after non-modelError failure: {reads:?}")
        });
    let next_pos = reads
        .iter()
        .position(|l| l.contains("next turn"))
        .unwrap_or_else(|| panic!("next turn never went out: {reads:?}"));
    assert!(stop_pos < next_pos, "{reads:?}");
}

pub async fn attnx_failed_run_with_background_keeps_agent_and_steer_waiting(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, true, None).await;
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 {
        next(stage, "attnx failed run never ended").await;
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "daemon exited unexpectedly");
    assert!(
        stage.runs(),
        "attnx with active background command must stay running after failure"
    );
    assert!(
        !waits_for_end(stage),
        "attnx with active background command must not be asked to stop"
    );
    assert!(
        returned_words(stage).is_empty(),
        "held steer must stay waiting while background work keeps attnx alive: {:?}",
        returned_words(stage)
    );

    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "placed", "entry": 3}),
            json!({"type": "item", "id": "3", "item": {"kind": "user", "request": steer_req, "text": "in doubt steer"}}),
            json!({"type": "position", "after": 3}),
            json!({"type": "status", "working": true}),
        ],
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(
            stage,
            "stored attnx steer taken during waits_after_failure never wrote user row",
        )
        .await;
    }
    say_batch(
        stage,
        &[
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") < 2 {
        next(stage, "taken attnx steer turn never ended").await;
    }
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after taken steer"
        }))
        .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after taken steer")))
    {
        next(stage, "next prompt never reached attnx").await;
    }
    let steer_submits = stage
        .running()
        .unwrap()
        .reads
        .iter()
        .filter(|l| l.contains("in doubt steer"))
        .count();
    assert_eq!(
        steer_submits, 1,
        "taken attnx steer must never be submitted a second time"
    );
}

pub async fn attnx_dead_process_that_took_steer_starts_no_run_and_sends_followup(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.runs() || returned_words(stage).is_empty() {
        next(stage, "attnx never ended and returned steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    say_batch(
        stage,
        &[
            attnx_opened_line(),
            json!({"type": "item", "id": "3", "item": {"kind": "user", "request": steer_req, "text": "in doubt steer"}}),
            json!({"type": "submission", "request": steer_req, "status": "placed", "entry": 3}),
            json!({"type": "position", "after": 3}),
            json!({"type": "status", "working": false}),
            json!({"type": "background", "calls": []}),
        ],
    )
    .await;
    while !stage
        .running()
        .unwrap()
        .reads
        .iter()
        .any(|l| l.contains("next turn"))
    {
        next(stage, "next turn never went out after placed withdraw").await;
    }
    let next_submit = stage
        .running()
        .unwrap()
        .reads
        .iter()
        .find_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            (v["type"] == "submit" && l.contains("next turn")).then_some(v)
        })
        .expect("missing submit for next turn");
    assert_eq!(
        next_submit["mode"], "followUp",
        "next turn after placed withdraw must go as followUp (no run started for placed steer): {next_submit}"
    );
    assert_eq!(
        rows_of(stage, "user"),
        2,
        "placed withdrawn steer adds no user row; only first prompt and next turn appear"
    );
}

pub async fn attnx_silent_after_failed_stop_stops_on_next_open(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "attnx never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    let ends_before = rows_of(stage, "end");
    let before_spawns = stage.started();
    drop(holding);
    stage.pass(END_TRIPWIRE).await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    assert_eq!(
        rows_of(stage, "end"),
        ends_before,
        "END_TRIPWIRE with no open run must keep standing failure"
    );
    assert_eq!(stage.newest("end")["failure"]["kind"], "overloaded");
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("fresh attnx after give-up must send stop on open before new words: {reads:?}")
        });
    let next_pos = reads
        .iter()
        .position(|l| l.contains("next turn"))
        .unwrap_or_else(|| panic!("next turn never went out after give-up stop: {reads:?}"));
    assert!(
        stop_pos < next_pos,
        "stop must precede next turn after give-up: {reads:?}"
    );
}

pub async fn attnx_stop_followed_by_exit_stops_on_next_open_without_replaying_steer(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    say(
        stage,
        json!({"type": "submission", "request": steer_req, "status": "queued"}),
    )
    .await;
    stage
        .tell(json!({
            "do": "interrupt",
            "harness": "attnx",
            "request": "stop-1"
        }))
        .await;
    while returned_words(stage).is_empty() {
        next(stage, "stop never returned waiting steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_spawns = stage.started();
    exit_agent(stage, 1).await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    assert!(
        reads
            .iter()
            .any(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop")),
        "next attnx after stop+exit must send stop on open: {reads:?}"
    );
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "next attnx after stop+exit must not replay the stopped steer: {reads:?}"
    );
}

pub async fn attnx_non_person_steer_stays_stored_and_resends_after_stop_on_open(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, false, Some("attn")).await;
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.runs() {
        next(stage, "attnx never ended after failure with bot steer").await;
    }
    assert!(
        returned_words(stage).is_empty(),
        "non-person steer must stay stored and not return to draft: {:?}",
        returned_words(stage)
    );

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("fresh attnx must send stop on open when ended process held steers: {reads:?}")
        });
    let submit_pos = reads
        .iter()
        .position(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["type"] == "submit" && v["request"] == "input-2" && v["mode"] == "followUp"
            })
        })
        .unwrap_or_else(|| {
            panic!("stored non-person steer must go out under new request id input-2: {reads:?}")
        });
    assert_ne!(steer_req, "input-2");
    assert!(
        stop_pos < submit_pos,
        "stop must precede new followUp submit of stored bot steer: {reads:?}"
    );
    assert!(
        !reads.iter().any(|l| {
            serde_json::from_str::<Value>(l)
                .is_ok_and(|v| v["type"] == "submit" && v["request"] == steer_req)
        }),
        "old steer request id must not be resubmitted after stop_on_open: {reads:?}"
    );

    let next_req = loop {
        if let Some(req) = stage.running().and_then(|p| {
            p.reads.iter().find_map(|l| {
                let v: Value = serde_json::from_str(l).ok()?;
                (v["type"] == "submit" && l.contains("next turn"))
                    .then(|| v["request"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break req;
        }
        next(stage, "next turn never went out after stored bot steer").await;
    };
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": "input-2", "status": "placed", "entry": 3}),
            json!({"type": "item", "id": "3", "item": {"kind": "user", "request": "input-2", "text": "in doubt steer"}}),
            json!({"type": "position", "after": 3}),
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "submission", "request": next_req, "status": "placed", "entry": 5}),
            json!({"type": "item", "id": "5", "item": {"kind": "user", "request": next_req, "text": "next turn"}}),
            json!({"type": "position", "after": 5}),
            json!({"type": "item", "id": "6", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 6}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "user") + rows_of(stage, "attn") < 3 {
        next(stage, "next turn user row never landed").await;
    }
    assert_eq!(rows_of(stage, "user") + rows_of(stage, "attn"), 3);
}

pub async fn claude_dying_agent_second_failure_spares_standing_failure_and_new_words(
    stage: &mut Stage,
) {
    claude_running_with_steer(stage, false).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let position = stage.position();
    say_batch(
        stage,
        &[
            claude_state("running"),
            json!({
                "type": "assistant",
                "session_id": SESSION,
                "message": {
                    "id": "msg-dying",
                    "model": "claude-opus-5-6",
                    "role": "assistant",
                    "content": [{"type": "text", "text": "dying chatter"}]
                }
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": "API Error: 503 overloaded",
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
    while stage.position() == position {
        next(stage, "dying claude messages were never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        rows_of(stage, "end"),
        1,
        "dying claude must not open or close a second run"
    );
    assert_eq!(
        rows_of(stage, "assistant"),
        0,
        "dying claude must not append assistant rows"
    );
    assert_eq!(stage.newest("end")["failure"]["kind"], "rate_limited");
    assert_eq!(
        returned_words(stage),
        ["in doubt steer"],
        "new words waiting for the next process must not be returned by dying claude"
    );

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started after dying agent exited").await;
    }
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "fresh claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
    {
        next(stage, "fresh claude never received waiting words").await;
    }
}

pub async fn claude_dying_agent_lifecycle_leaves_bot_steer_stored(stage: &mut Stage) {
    stage.sees_rests = true;
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-1",
            "text": "first prompt"
        }))
        .await;
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("first prompt")))
    {
        next(stage, "claude never got first prompt").await;
    }
    say(stage, claude_state("running")).await;
    while rows_of(stage, "user") == 0 {
        next(stage, "first user row never landed").await;
    }
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-2",
            "text": "bot steer",
            "voice": "attn",
            "turn": "steer"
        }))
        .await;
    let steer_uuid = loop {
        if let Some(uuid) = stage.running().and_then(|p| {
            p.reads.iter().find_map(|l| {
                let v: Value = serde_json::from_str(l).ok()?;
                l.contains("bot steer")
                    .then(|| v["uuid"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break uuid;
        }
        next(stage, "claude never got bot steer").await;
    };
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed chat-end timer").await;
    }
    let position = stage.position();
    say(
        stage,
        json!({
            "type": "command_lifecycle",
            "command_uuid": steer_uuid,
            "state": "started",
            "uuid": "life-dying",
            "session_id": SESSION,
        }),
    )
    .await;
    while stage.position() == position {
        next(stage, "dying claude lifecycle never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        rows_of(stage, "attn"),
        0,
        "dying claude must not take a stored bot steer"
    );

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.runs() {
        next(stage, "dying claude never exited").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    stage
        .tell(json!({"do": "continue", "harness": "claude"}))
        .await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started for stored bot steer").await;
    }
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "fresh claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("bot steer")))
    {
        next(stage, "fresh claude never received stored bot steer").await;
    }
}

pub async fn attnx_dying_agent_second_failure_spares_standing_failure_and_new_words(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "attnx never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    let position = stage.position();
    say_batch(
        stage,
        &[
            json!({"type": "status", "working": true}),
            json!({"type": "item", "id": "3.0", "item": {"kind": "text", "text": "dying chatter"}}),
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "signedOut", "detail": "signed out"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.position() == position {
        next(stage, "dying attnx messages were never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        rows_of(stage, "end"),
        1,
        "dying attnx must not open or close a second run"
    );
    assert_eq!(
        rows_of(stage, "assistant"),
        0,
        "dying attnx must not append assistant rows"
    );
    assert_eq!(stage.newest("end")["failure"]["kind"], "overloaded");
    assert_eq!(
        returned_words(stage),
        ["in doubt steer"],
        "new words waiting for the next process must not be returned by dying attnx"
    );

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| panic!("fresh attnx never got stop on open: {reads:?}"));
    let next_pos = reads
        .iter()
        .position(|l| l.contains("next turn"))
        .unwrap_or_else(|| panic!("fresh attnx never got next turn: {reads:?}"));
    assert!(stop_pos < next_pos, "{reads:?}");
}

pub async fn attnx_dying_agent_two_step_working_and_failure_spares_standing_failure(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "attnx never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    let position = stage.position();
    say(stage, json!({"type": "status", "working": true})).await;
    while stage.position() == position {
        next(stage, "dying attnx working line never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");

    let position = stage.position();
    say_batch(
        stage,
        &[
            json!({"type": "item", "id": "3.0", "item": {"kind": "text", "text": "dying chatter"}}),
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "signedOut", "detail": "signed out"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.position() == position {
        next(stage, "dying attnx second step never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(rows_of(stage, "end"), 1);
    assert_eq!(rows_of(stage, "assistant"), 0);
    assert_eq!(stage.newest("end")["failure"]["kind"], "overloaded");
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| panic!("fresh attnx never got stop on open: {reads:?}"));
    let next_pos = reads
        .iter()
        .position(|l| l.contains("next turn"))
        .unwrap_or_else(|| panic!("fresh attnx never got next turn: {reads:?}"));
    assert!(stop_pos < next_pos, "{reads:?}");
}

pub async fn claude_dying_agent_two_step_running_and_failure_spares_standing_failure(
    stage: &mut Stage,
) {
    claude_running_with_steer(stage, false).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let position = stage.position();
    say(stage, claude_state("running")).await;
    while stage.position() == position {
        next(stage, "dying claude running line was never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");

    let position = stage.position();
    say_batch(
        stage,
        &[
            json!({
                "type": "assistant",
                "session_id": SESSION,
                "message": {
                    "id": "msg-dying-2",
                    "model": "claude-opus-5-6",
                    "role": "assistant",
                    "content": [{"type": "text", "text": "dying chatter"}]
                }
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": "API Error: 503 overloaded",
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
    while stage.position() == position {
        next(stage, "dying claude second step was never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(rows_of(stage, "end"), 1);
    assert_eq!(rows_of(stage, "assistant"), 0);
    assert_eq!(stage.newest("end")["failure"]["kind"], "rate_limited");
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started after dying agent exited").await;
    }
    let init_id = loop {
        if let Some(id) = stage.running().and_then(|program| {
            program.reads.iter().find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                (value["type"] == "control_request" && value["request"]["subtype"] == "initialize")
                    .then(|| value["request_id"].as_str().map(str::to_owned))
                    .flatten()
            })
        }) {
            break id;
        }
        next(stage, "fresh claude never asked initialize").await;
    };
    say_batch(
        stage,
        &[
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": init_id,
                    "response": {
                        "claude_code_version": "2.1.356",
                        "mcp_servers_applied": true,
                        "models": [{"value": "claude-opus-5-6", "displayName": "Opus"}],
                        "commands": []
                    }
                }
            }),
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": SESSION,
                "model": "claude-opus-5-6",
                "claude_code_version": "2.1.356",
                "slash_commands": [],
                "tools": [],
            }),
        ],
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
    {
        next(stage, "fresh claude never received waiting words").await;
    }
}

pub async fn claude_dying_agent_two_step_running_then_exit_spares_standing_failure(
    stage: &mut Stage,
) {
    claude_running_with_steer(stage, false).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            claude_rate_limit_event(),
            claude_rate_limited(),
            claude_state("idle"),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "claude never armed chat-end timer after failed stop").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let position = stage.position();
    say(stage, claude_state("running")).await;
    while stage.position() == position {
        next(stage, "dying claude running line was never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.started() == before_spawns {
        next(stage, "fresh claude never started after dying exit").await;
    }
    assert_eq!(
        rows_of(stage, "end"),
        1,
        "dying claude exit after running line must not write cut_short"
    );
    assert_eq!(stage.newest("end")["failure"]["kind"], "rate_limited");
    assert_eq!(returned_words(stage), ["in doubt steer"]);
}

pub async fn acp_dying_agent_late_steering_injected_spares_standing_failure_and_bot_steer(
    stage: &mut Stage,
) {
    stage.sees_rests = true;
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-1",
            "text": "first prompt"
        }))
        .await;
    let init_id = await_acp_rpc(stage, "initialize").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true, "promptCapabilities": {}},
                "_meta": {"steering": {"supported": true}}
            }
        }),
    )
    .await;
    let new_id = await_acp_rpc(stage, "session/new").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "result": {"sessionId": "acp-sess-1", "configOptions": []}
        }),
    )
    .await;
    let prompt_id = await_acp_rpc(stage, "session/prompt").await;
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-2",
            "text": "bot steer",
            "voice": "attn",
            "turn": "steer"
        }))
        .await;
    let steer_id = await_acp_rpc(stage, "_session/steering").await;

    let holding = HoldingHost::instead_of(socket_of(stage));
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "error": {"code": -32000, "message": "Authentication required"}
        }),
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "acp never armed chat-end timer after failed stop").await;
    }

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    let position = stage.position();
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": steer_id,
            "result": {"outcome": "injected"}
        }),
    )
    .await;
    while stage.position() == position {
        next(stage, "dying acp steering reply was never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        rows_of(stage, "end"),
        1,
        "dying acp late STEERING_INJECTED must not overwrite standing failure"
    );
    assert_eq!(stage.newest("end")["failure"]["kind"], "signed_out");
    assert_eq!(
        rows_of(stage, "attn"),
        0,
        "dying acp must not take stored bot steer"
    );

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.started() == before_spawns {
        next(stage, "fresh acp never started after dying exit").await;
    }
    let init_id = await_acp_rpc(stage, "initialize").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": true, "promptCapabilities": {}},
                "_meta": {"steering": {"supported": true}}
            }
        }),
    )
    .await;
    let load_id = await_acp_rpc(stage, "session/load").await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": load_id,
            "result": {"configOptions": []}
        }),
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("bot steer")))
    {
        next(stage, "fresh acp never received stored bot steer").await;
    }
}

pub async fn attnx_dying_agent_taking_bot_steer_with_position_does_not_wedge_chat(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, Some("attn")).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "attnx never armed chat-end timer").await;
    }

    let position = stage.position();
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "placed", "entry": 3}),
            json!({"type": "item", "id": "3", "item": {"kind": "user", "request": steer_req, "text": "in doubt steer"}}),
            json!({"type": "position", "after": 3}),
            json!({"type": "status", "working": true}),
        ],
    )
    .await;
    while stage.position() == position {
        next(stage, "dying attnx step 1 never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");

    let position = stage.position();
    say_batch(
        stage,
        &[
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while stage.position() == position {
        next(stage, "dying attnx step 2 never read").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(rows_of(stage, "end"), 1);
    assert_eq!(rows_of(stage, "attn"), 0);

    let before_spawns = stage.started();
    drop(holding);
    exit_agent(stage, 0).await;
    while stage.runs() {
        next(stage, "dying attnx never exited").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let open = reads
        .iter()
        .find_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            (v["type"] == "open").then_some(v)
        })
        .expect("fresh attnx missing open");
    assert_eq!(
        open["after"], 2,
        "dying attnx position lines must not advance config.after: {open}"
    );
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| panic!("fresh attnx never got stop on open: {reads:?}"));
    let bot_pos = reads
        .iter()
        .position(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["type"] == "submit" && v["request"] == "input-2" && v["mode"] == "followUp"
            })
        })
        .unwrap_or_else(|| {
            panic!(
                "chat wedged instead of delivering stored bot steer under new request id: {reads:?}"
            )
        });
    assert!(stop_pos < bot_pos, "{reads:?}");

    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": "input-2", "status": "placed", "entry": 3}),
            json!({"type": "item", "id": "3", "item": {"kind": "user", "request": "input-2", "text": "in doubt steer"}}),
            json!({"type": "position", "after": 3}),
            json!({"type": "item", "id": "4", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while !stage
        .running()
        .unwrap()
        .reads
        .iter()
        .any(|l| l.contains("next turn"))
    {
        next(stage, "next turn never went out after stored bot steer").await;
    }
}

pub async fn attnx_stop_between_crash_spawn_and_opened_stops_and_never_replays_steer(
    stage: &mut Stage,
) {
    let steer_req = attnx_running_with_steer(stage, false, None).await;
    say(
        stage,
        json!({"type": "submission", "request": steer_req, "status": "queued"}),
    )
    .await;

    let before_second = stage.started();
    exit_agent(stage, 1).await;
    await_fresh_attnx_open(stage, before_second).await;
    while !stage.running().is_some_and(|p| {
        p.reads.iter().any(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["type"] == "submit" && v["request"] == steer_req && v["mode"] == "steer"
            })
        })
    }) {
        next(
            stage,
            "fresh attnx after mid-run crash never replayed stored steer at spawn",
        )
        .await;
    }

    stage
        .tell(json!({
            "do": "interrupt",
            "harness": "attnx",
            "request": "stop-1"
        }))
        .await;
    while returned_words(stage).is_empty() {
        next(stage, "stop before opened never returned steer").await;
    }
    assert_eq!(returned_words(stage), ["in doubt steer"]);

    let before_third = stage.started();
    say(stage, attnx_opened_line()).await;
    exit_agent(stage, 1).await;
    await_fresh_attnx_open(stage, before_third).await;

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    say_batch(
        stage,
        &[
            attnx_opened_line(),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "aborted"}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
            json!({"type": "background", "calls": []}),
        ],
    )
    .await;
    while !stage
        .running()
        .unwrap()
        .reads
        .iter()
        .any(|l| l.contains("next turn"))
    {
        next(stage, "next turn never went out on process 3").await;
    }
    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("process 3 must send stop on open after stop-before-opened crash: {reads:?}")
        });
    let next_pos = reads.iter().position(|l| l.contains("next turn")).unwrap();
    assert!(stop_pos < next_pos, "{reads:?}");
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "process 3 must not replay unstored steer: {reads:?}"
    );
}

pub async fn attnx_non_person_steer_give_up_stops_on_open_before_new_submit(stage: &mut Stage) {
    let steer_req = attnx_running_with_steer(stage, false, Some("attn")).await;
    let holding = HoldingHost::instead_of(socket_of(stage));
    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "queued"}),
            json!({"type": "item", "id": "2", "item": {"kind": "end", "end": "modelError", "detail": "upstream 503", "failure": {"kind": "unavailable"}}}),
            json!({"type": "position", "after": 2}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") == 0 || !waits_for_end(stage) {
        next(stage, "attnx never armed chat-end timer after failed stop").await;
    }
    assert!(
        returned_words(stage).is_empty(),
        "non-person steer must remain stored on failure"
    );

    let before_spawns = stage.started();
    drop(holding);
    stage.pass(END_TRIPWIRE).await;
    while waits_for_end(stage) {
        next(stage, "attnx give-up never completed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "next turn"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("give-up must send stop on open before submitting stored bot steer: {reads:?}")
        });
    let submit_pos = reads
        .iter()
        .position(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["type"] == "submit" && v["request"] == "input-2" && v["mode"] == "followUp"
            })
        })
        .unwrap_or_else(|| {
            panic!(
                "give-up must submit stored bot steer under its new request id input-2: {reads:?}"
            )
        });
    assert_ne!(steer_req, "input-2");
    assert!(
        stop_pos < submit_pos,
        "stop on open must precede submitting stored bot steer under new request id: {reads:?}"
    );
}
