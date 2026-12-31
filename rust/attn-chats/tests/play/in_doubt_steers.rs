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

fn all_returned_words(stage: &Stage) -> Vec<String> {
    stage
        .steps
        .iter()
        .chain(std::iter::once(&stage.step))
        .flat_map(|step| step.said.iter())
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
    claude_running_with_steer_voice(stage, with_background, None).await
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

async fn codex_two_turns_for_go_back(stage: &mut Stage) {
    stage.sees_rests = true;
    stage.again(None).await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "in-0", "text": "first"}))
        .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }

    let config_options = json!([
        {
            "category": "mode",
            "id": "mode",
            "name": "Mode",
            "currentValue": "workspace-write",
            "options": [
                {"value": "workspace-write", "name": "Workspace write"},
                {"value": "agent", "name": "Agent"}
            ]
        },
        {
            "category": "model",
            "id": "model",
            "name": "Model",
            "currentValue": "gpt-6",
            "options": [{"value": "gpt-6", "name": "GPT 6"}]
        }
    ]);
    let mut seen = 0;
    let mut first_done = false;
    while !first_done {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "codex first prompt never arrived").await;
            continue;
        }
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
                                "agentInfo": {"name": "codex", "version": "1"}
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
                            "result": {"sessionId": "codex-gb-1", "configOptions": config_options}
                        }),
                    )
                    .await;
                }
                "session/prompt" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "codex-gb-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": "reply one"}
                                }
                            }
                        }),
                    )
                    .await;
                    say(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    first_done = true;
                }
                _ => {}
            }
        }
    }
    while rows_of(stage, "end") < 1 {
        next(stage, "first codex turn never ended").await;
    }

    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "in-1", "text": "second"}))
        .await;
    let second_prompt_id = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "second codex prompt never arrived").await;
            continue;
        }
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| m["method"] == "session/prompt")
        {
            break msg["id"].clone();
        }
    };
    say_batch(
        stage,
        &[
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "codex-gb-1",
                    "update": {
                        "sessionUpdate": "cursor_update",
                        "cursorId": "cur-after-first",
                        "capabilities": {"rewind": {}}
                    }
                }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "codex-gb-1",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "reply two"}
                    }
                }
            }),
            json!({"jsonrpc": "2.0", "id": second_prompt_id, "result": {"stopReason": "end_turn"}}),
        ],
    )
    .await;
    while rows_of(stage, "end") < 2 {
        next(stage, "second codex turn never ended").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon died before go-back");
}

pub async fn failed_go_back_returns_waiting_messages_behind_it(stage: &mut Stage) {
    codex_two_turns_for_go_back(stage).await;

    let before_rewind = stage.started();
    stage.replies = Some(|line| match line["method"].as_str() {
        Some("session/rewind") => None,
        _ => super::accounts::ready(line),
    });
    let gb_order = json!({
        "do": "deliver",
        "harness": "codex",
        "input": "in-gb",
        "request": "req-gb",
        "place": "in-0",
        "text": "new branch",
        "later": true
    });
    let gb_id = stage.send(gb_order.clone()).await;

    let rewind_id = loop {
        if let Some(id) = stage.programs.iter().skip(before_rewind).find_map(|p| {
            p.reads.iter().find_map(|raw| {
                let msg: Value = serde_json::from_str(raw).ok()?;
                (msg["method"] == "session/rewind").then(|| msg["id"].clone())
            })
        }) {
            break id;
        }
        next(stage, "session/rewind request never arrived").await;
    };

    let pos_before_follow = stage.position();
    let follow_order = json!({
        "do": "deliver",
        "harness": "codex",
        "input": "in-after",
        "request": "req-after",
        "text": "follow-up on new branch",
        "later": true
    });
    let follow_id = stage.send(follow_order.clone()).await;
    let waited = stage
        .tell(json!({"do": "wait", "position": pos_before_follow}))
        .await
        .expect("daemon died waiting for follow-up commit");
    assert!(
        waited["err"].is_null(),
        "waiting for follow-up commit failed: {waited}"
    );

    let err_reply = format!(
        "{}\n",
        json!({
            "write": format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": rewind_id,
                    "error": {"code": -32603, "message": "rewind refused"},
                })
            )
        })
    );
    let helper = stage
        .programs
        .iter_mut()
        .skip(before_rewind)
        .find(|p| p.is_asked)
        .expect("rewind helper program");
    helper.says.write_all(err_reply.as_bytes()).await.unwrap();

    let gb_answer = stage
        .answer_to(gb_id, &gb_order)
        .await
        .expect("daemon died on go-back");
    assert_eq!(
        gb_answer["gives"][0], 1,
        "go-back must be admitted: {gb_answer}"
    );
    let follow_answer = stage
        .answer_to(follow_id, &follow_order)
        .await
        .expect("daemon died on follow-up message");
    assert_eq!(
        follow_answer["gives"][0], 1,
        "follow-up message behind go-back must be admitted: {follow_answer}"
    );

    while rows_of(stage, "notice") == 0 || returned_words(stage).is_empty() {
        next(
            stage,
            "stay/<id> notice and returned words never arrived after failed go-back",
        )
        .await;
    }
    stage.replies = None;
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after failed go-back"
    );

    assert_eq!(
        stage.started(),
        before_rewind + 1,
        "failed go-back must not start an agent on the old branch for messages queued behind it"
    );
    let follow_state: String = stage
        .db()
        .query_row("SELECT state FROM input WHERE id = 'in-after'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        follow_state, "unsent",
        "message queued behind failed go-back must be moved to unsent in the same commit"
    );
    assert_eq!(
        returned_words(stage),
        ["follow-up on new branch"],
        "message queued behind failed go-back must come back as returned words"
    );
    let stay = stage.newest("notice");
    assert!(
        stay["text"]
            .as_str()
            .unwrap_or_default()
            .contains("The chat did not go on from there"),
        "expected stay notice, got {stay}"
    );
    assert_eq!(
        stay["withdrawn"][0]["text"], "new branch",
        "go-back's own message must still come back in stay/<id>: {stay}"
    );
}

struct GatedRefusingHost {
    socket: String,
    serves: JoinHandle<()>,
}

impl GatedRefusingHost {
    fn instead_of(
        socket: String,
        mut release: tokio::sync::watch::Receiver<bool>,
    ) -> GatedRefusingHost {
        std::fs::rename(&socket, format!("{socket}.away")).unwrap();
        let host = UnixListener::bind(&socket).unwrap();
        let serves = tokio::spawn(async move {
            while let Ok((connection, _)) = host.accept().await {
                let mut wait = release.clone();
                tokio::spawn(async move {
                    use tokio::io::AsyncBufReadExt;
                    let (asks, mut answers) = connection.into_split();
                    let mut asks = tokio::io::BufReader::new(asks).lines();
                    while let Ok(Some(asked)) = asks.next_line().await {
                        let _ = wait.wait_for(|go| *go).await;
                        let asked: Value = serde_json::from_str(&asked).unwrap();
                        let why =
                            json!({"code": "io_error", "message": "the agent cannot be stopped"});
                        let refused =
                            json!({"type": "res", "id": asked["id"], "ok": false, "error": why});
                        if answers
                            .write_all(format!("{refused}\n").as_bytes())
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            }
            let _ = &mut release;
        });
        GatedRefusingHost { socket, serves }
    }
}

impl Drop for GatedRefusingHost {
    fn drop(&mut self) {
        self.serves.abort();
        std::fs::rename(format!("{}.away", self.socket), &self.socket).unwrap();
    }
}

pub async fn stop_soon_failure_returns_words_behind_go_back(stage: &mut Stage) {
    codex_two_turns_for_go_back(stage).await;

    let (release_tx, release_rx) = tokio::sync::watch::channel(false);
    let _refusing = GatedRefusingHost::instead_of(socket_of(stage), release_rx);

    let gb_answer = stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "in-gb",
            "request": "req-gb",
            "place": "in-0",
            "text": "new branch"
        }))
        .await
        .expect("daemon died on go-back");
    assert_eq!(gb_answer["gives"][0], 1, "{gb_answer}");

    let follow_answer = stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "in-after",
            "request": "req-after",
            "text": "stranded behind stop_soon"
        }))
        .await
        .expect("daemon died on follow-up");
    assert_eq!(follow_answer["gives"][0], 1, "{follow_answer}");

    let _ = release_tx.send(true);

    while rows_of(stage, "notice") == 0 {
        next(stage, "stay_after notice never arrived").await;
    }
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after stop_soon failure"
    );

    let follow_state: String = stage
        .db()
        .query_row("SELECT state FROM input WHERE id = 'in-after'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(follow_state, "unsent");
    assert_eq!(
        returned_words(stage),
        ["stranded behind stop_soon"],
        "stay_after must return queued person words after moving them to unsent"
    );
}

pub async fn keep_and_serve_racing_failed_go_back_starts_no_empty_agent(stage: &mut Stage) {
    codex_two_turns_for_go_back(stage).await;
    exit_agent(stage, 0).await;
    while stage.running().is_some() {
        next(stage, "resting codex never exited").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon died after idle exit");

    let before_rewind = stage.started();
    let journal_before_rewind = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position before rewind")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();
    stage.replies = Some(|line| match line["method"].as_str() {
        Some("session/rewind") => None,
        _ => super::accounts::ready(line),
    });

    let gb_order = json!({
        "do": "deliver",
        "harness": "codex",
        "input": "in-gb",
        "request": "req-gb",
        "place": "in-0",
        "text": "new branch",
        "later": true
    });
    let gb_id = stage.send(gb_order.clone()).await;

    let rewind_id = loop {
        if let Some(id) = stage.programs.iter().skip(before_rewind).find_map(|p| {
            p.reads.iter().find_map(|raw| {
                let msg: Value = serde_json::from_str(raw).ok()?;
                (msg["method"] == "session/rewind").then(|| msg["id"].clone())
            })
        }) {
            break id;
        }
        next(stage, "session/rewind request never arrived").await;
    };

    let pos_before_follow = stage.position();
    let follow_order = json!({
        "do": "deliver",
        "harness": "codex",
        "input": "in-after",
        "request": "req-after",
        "text": "follow-up racing failed go-back",
        "later": true
    });
    let follow_id = stage.send(follow_order.clone()).await;
    let waited = stage
        .tell(json!({"do": "wait", "position": pos_before_follow}))
        .await
        .expect("daemon died waiting for racing follow-up commit");
    assert!(
        waited["err"].is_null(),
        "waiting for racing follow-up commit failed: {waited}"
    );

    let err_reply = format!(
        "{}\n",
        json!({
            "write": format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": rewind_id,
                    "error": {"code": -32603, "message": "rewind refused"},
                })
            )
        })
    );
    let helper = stage
        .programs
        .iter_mut()
        .skip(before_rewind)
        .find(|p| p.is_asked)
        .expect("rewind helper program");
    helper.says.write_all(err_reply.as_bytes()).await.unwrap();

    let gb_answer = stage
        .answer_to(gb_id, &gb_order)
        .await
        .expect("daemon died on go-back");
    assert_eq!(gb_answer["gives"][0], 1, "{gb_answer}");
    let follow_answer = stage
        .answer_to(follow_id, &follow_order)
        .await
        .expect("daemon died on racing follow-up");
    assert_eq!(follow_answer["gives"][0], 1, "{follow_answer}");

    while rows_of(stage, "notice") == 0 || returned_words(stage).is_empty() {
        next(
            stage,
            "stay notice and returned words never arrived after racing go-back",
        )
        .await;
    }
    stage.replies = None;
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after racing go-back"
    );

    let journal_after = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position after racing go-back")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        journal_after, journal_before_rewind,
        "keep_and_serve racing a failed go-back must not start a new empty agent journal"
    );
    assert_eq!(
        stage.started(),
        before_rewind + 1,
        "keep_and_serve racing a failed go-back must not start an empty idle agent"
    );
    assert_eq!(returned_words(stage), ["follow-up racing failed go-back"]);
}

pub async fn undoes_recovery_after_given_up_go_back_starts_no_empty_agent(stage: &mut Stage) {
    codex_two_turns_for_go_back(stage).await;
    exit_agent(stage, 0).await;
    while stage.running().is_some() {
        next(stage, "resting codex never exited").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon died after idle exit");

    stage.replies = Some(|line| match line["method"].as_str() {
        Some("session/rewind") => Some(json!({
            "jsonrpc": "2.0",
            "id": line["id"],
            "error": {"code": -32603, "message": "rewind refused"},
        })),
        _ => super::accounts::ready(line),
    });
    stage.env.push(("ATTN_CRASH_AT", "chat-coming-back".into()));
    stage.again(None).await;

    let gb_answer = stage
        .tell(json!({
            "do": "deliver",
            "harness": "codex",
            "input": "in-gb",
            "request": "req-gb",
            "place": "in-0",
            "text": "new branch"
        }))
        .await;
    let _ = gb_answer;
    while !stage.gone {
        next(stage, "daemon never crashed at chat-coming-back (1)").await;
    }
    for attempt in 2..=5 {
        stage.again(None).await;
        while !stage.gone {
            next(
                stage,
                &format!("daemon never crashed at chat-coming-back ({attempt})"),
            )
            .await;
        }
    }

    stage.env.retain(|(k, _)| *k != "ATTN_CRASH_AT");
    stage.replies = Some(super::accounts::ready);
    let before_recovery = stage.started();
    stage.again(None).await;

    while rows_of(stage, "notice") == 0 {
        next(stage, "given-up go-back notice never appeared").await;
    }
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after undoes recovery"
    );
    let journal_before_reload = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position before reload")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();

    let reloaded = stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "reload"}))
        .await
        .expect("daemon died on reload after given-up go-back");
    assert!(reloaded["err"].is_null(), "reload failed: {reloaded}");
    stage.replies = None;
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after reload clears head.undoes"
    );
    let journal_after_reload = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position after reload")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        journal_after_reload, journal_before_reload,
        "clearing head.undoes in go_back must not start a new empty agent journal"
    );

    let agents_started_after_recovery = stage
        .programs
        .iter()
        .skip(before_recovery)
        .filter(|p| !p.is_asked)
        .count();
    assert_eq!(
        agents_started_after_recovery, 0,
        "finishing head.undoes on recovery must not start an empty idle agent"
    );
    let gb_state: String = stage
        .db()
        .query_row("SELECT state FROM input WHERE id = 'in-gb'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(gb_state, "withdrawn");
}

pub async fn come_to_rest_racing_failed_go_back_starts_no_empty_agent(stage: &mut Stage) {
    codex_two_turns_for_go_back(stage).await;
    let rested = stage.position();
    assert!(stage.rests(rested).await, "daemon died after two turns");
    stage.holds_ends = true;
    exit_agent(stage, 0).await;
    while stage.held_ends.is_empty() {
        next(stage, "agent_ended never paused at CHAT_AGENT_ENDED").await;
    }

    let before_rewind = stage.started();
    let journal_before_rewind = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position before rewind")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();
    stage.replies = Some(|line| match line["method"].as_str() {
        Some("session/rewind") => None,
        _ => super::accounts::ready(line),
    });

    let gb_order = json!({
        "do": "deliver",
        "harness": "codex",
        "input": "in-gb",
        "request": "req-gb",
        "place": "in-0",
        "text": "new branch",
        "later": true
    });
    let gb_id = stage.send(gb_order.clone()).await;

    let rewind_id = loop {
        if let Some(id) = stage.programs.iter().skip(before_rewind).find_map(|p| {
            p.reads.iter().find_map(|raw| {
                let msg: Value = serde_json::from_str(raw).ok()?;
                (msg["method"] == "session/rewind").then(|| msg["id"].clone())
            })
        }) {
            break id;
        }
        next(stage, "session/rewind request never arrived").await;
    };

    stage.holds_ends = false;
    for mut held in std::mem::take(&mut stage.held_ends) {
        held.write_all(b"go\n").await.unwrap();
    }
    for _ in 0..4 {
        stage.tell(json!({"do": "at"})).await;
    }

    let err_reply = format!(
        "{}\n",
        json!({
            "write": format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": rewind_id,
                    "error": {"code": -32603, "message": "rewind refused"},
                })
            )
        })
    );
    let helper = stage
        .programs
        .iter_mut()
        .skip(before_rewind)
        .find(|p| p.is_asked)
        .expect("rewind helper program");
    helper.says.write_all(err_reply.as_bytes()).await.unwrap();

    let gb_answer = stage
        .answer_to(gb_id, &gb_order)
        .await
        .expect("daemon died on go-back");
    assert_eq!(gb_answer["gives"][0], 1, "{gb_answer}");

    while rows_of(stage, "notice") == 0 || stage.ends > 0 {
        next(
            stage,
            "stay notice or agent_ended completion never arrived after racing go-back",
        )
        .await;
    }
    stage.replies = None;
    let settled = stage.position();
    assert!(
        stage.rests(settled).await,
        "daemon died before resting after racing go-back"
    );

    let journal_after = stage
        .tell(json!({"do": "at"}))
        .await
        .expect("daemon died reading position after racing go-back")["gives"][3]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        journal_after, journal_before_rewind,
        "come_to_rest racing a failed go-back must not start a new empty agent journal"
    );
    assert_eq!(
        stage.started(),
        before_rewind + 1,
        "come_to_rest racing a failed go-back must not start an empty idle agent"
    );
}

async fn claude_running_with_steer_voice(
    stage: &mut Stage,
    with_background: bool,
    voice: Option<&str>,
) -> String {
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
    let mut deliver = json!({
        "do": "deliver",
        "harness": "claude",
        "input": "input-2",
        "text": "in doubt steer",
        "turn": "steer"
    });
    if let Some(voice) = voice {
        deliver["voice"] = json!(voice);
    }
    stage.tell(deliver).await;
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

async fn fail_attnx_with_background(stage: &mut Stage, voice: Option<&str>) -> String {
    let steer_req = attnx_running_with_steer(stage, true, voice).await;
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
        all_returned_words(stage).is_empty(),
        "held steer must stay waiting while background work keeps attnx alive: {:?}",
        all_returned_words(stage)
    );
    steer_req
}

async fn fail_claude_with_background(stage: &mut Stage, voice: Option<&str>) -> String {
    let steer_uuid = claude_running_with_steer_voice(stage, true, voice).await;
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
        all_returned_words(stage).is_empty(),
        "held steer must stay waiting while background work keeps claude alive: {:?}",
        all_returned_words(stage)
    );
    steer_uuid
}

async fn initialize_fresh_claude(stage: &mut Stage, before_spawns: usize) {
    while stage.started() == before_spawns {
        next(stage, "fresh claude never spawned").await;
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
}

pub async fn attnx_failed_run_with_background_returns_steer_when_unanswered(
    stage: &mut Stage,
    restarts: bool,
) {
    let steer_req = fail_attnx_with_background(stage, None).await;
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "held steer must stay held across restart before unanswered: {:?}",
            all_returned_words(stage)
        );
    }
    let before = stage.position();
    say(
        stage,
        json!({"type": "submission", "request": steer_req, "status": "unanswered", "entry": 0}),
    )
    .await;
    while stage.position() == before {
        next(stage, "attnx unanswered submission was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        all_returned_words(stage),
        ["in doubt steer"],
        "attnx unanswered steer must return to the message box once"
    );
    if restarts {
        stage.restart().await;
        assert_eq!(
            all_returned_words(stage),
            ["in doubt steer"],
            "returned steer must not be returned again after restart"
        );
    }

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
    {
        next(stage, "new message never reached attnx").await;
    }
    let reads = &stage.running().unwrap().reads;
    let steer_submits = reads
        .iter()
        .filter(|l| {
            serde_json::from_str::<Value>(l)
                .is_ok_and(|v| v["type"] == "submit" && l.contains("in doubt steer"))
        })
        .count();
    assert_eq!(
        steer_submits, 1,
        "returned attnx steer must not be sent again behind the new message: {reads:?}"
    );
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
}

pub async fn attnx_failed_run_with_background_returns_steer_when_agent_exits(
    stage: &mut Stage,
    restarts: bool,
) {
    let _steer_req = fail_attnx_with_background(stage, None).await;
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "held steer must stay held across restart before exit: {:?}",
            all_returned_words(stage)
        );
    }
    let before = stage.position();
    exit_agent(stage, 1).await;
    while stage.position() == before {
        next(stage, "attnx exit was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        !stage.runs(),
        "exited attnx after failed run must not auto-restart"
    );
    assert_eq!(
        all_returned_words(stage),
        ["in doubt steer"],
        "exited attnx must return held person steer to the message box once"
    );
    if restarts {
        stage.restart().await;
        assert_eq!(
            all_returned_words(stage),
            ["in doubt steer"],
            "returned steer must not be returned again after restart"
        );
    }

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("fresh attnx must send stop on open after exited process held steer: {reads:?}")
        });
    let next_pos = reads
        .iter()
        .position(|l| l.contains("after failure"))
        .unwrap_or_else(|| panic!("new message never reached fresh attnx: {reads:?}"));
    assert!(stop_pos < next_pos, "{reads:?}");
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "returned steer must never reach fresh attnx: {reads:?}"
    );
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
}

pub async fn claude_failed_run_with_background_returns_steer_when_cancelled(
    stage: &mut Stage,
    restarts: bool,
) {
    let steer_uuid = fail_claude_with_background(stage, None).await;
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "held steer must stay held across restart before cancelled: {:?}",
            all_returned_words(stage)
        );
    }
    let before = stage.position();
    say(
        stage,
        json!({
            "type": "command_lifecycle",
            "command_uuid": steer_uuid,
            "state": "cancelled",
            "uuid": "life-cancel",
            "session_id": SESSION,
        }),
    )
    .await;
    while stage.position() == before {
        next(stage, "claude cancelled lifecycle was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        all_returned_words(stage),
        ["in doubt steer"],
        "claude cancelled steer must return to the message box once"
    );
    if restarts {
        stage.restart().await;
        assert_eq!(
            all_returned_words(stage),
            ["in doubt steer"],
            "returned steer must not be returned again after restart"
        );
    }

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
    {
        next(stage, "new message never reached claude").await;
    }
    let reads = &stage.running().unwrap().reads;
    let steer_sends = reads
        .iter()
        .filter(|l| l.contains("in doubt steer"))
        .count();
    assert_eq!(
        steer_sends, 1,
        "returned claude steer must not be sent again behind the new message: {reads:?}"
    );
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
}

pub async fn claude_failed_run_with_background_returns_steer_when_agent_exits(
    stage: &mut Stage,
    restarts: bool,
) {
    let _steer_uuid = fail_claude_with_background(stage, None).await;
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "held steer must stay held across restart before exit: {:?}",
            all_returned_words(stage)
        );
    }
    let before = stage.position();
    exit_agent(stage, 1).await;
    while stage.runs() || stage.position() == before {
        next(stage, "claude exit was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(
        all_returned_words(stage),
        ["in doubt steer"],
        "exited claude must return held person steer to the message box once"
    );
    if restarts {
        stage.restart().await;
        assert_eq!(
            all_returned_words(stage),
            ["in doubt steer"],
            "returned steer must not be returned again after restart"
        );
    }

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    initialize_fresh_claude(stage, before_spawns).await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
    {
        next(stage, "new message never reached fresh claude").await;
    }
    let reads = &stage.running().unwrap().reads;
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "returned steer must never reach fresh claude: {reads:?}"
    );
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
}

pub async fn claude_failed_run_background_ends_first_keeps_steer_held_until_taken(
    stage: &mut Stage,
    restarts: bool,
) {
    let steer_uuid = fail_claude_with_background(stage, None).await;
    let before = stage.position();
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "session_id": SESSION,
            "tasks": [],
        }),
    )
    .await;
    while stage.position() == before {
        next(stage, "claude background completion was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        stage.runs(),
        "claude with in-doubt steer must stay running when background ends first"
    );
    assert!(
        all_returned_words(stage).is_empty(),
        "in-doubt steer must stay held after background ends first: {:?}",
        all_returned_words(stage)
    );
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "in-doubt steer must stay held across restart after background ends: {:?}",
            all_returned_words(stage)
        );
    }

    say_batch(
        stage,
        &[
            json!({
                "type": "command_lifecycle",
                "command_uuid": steer_uuid,
                "state": "started",
                "uuid": "life-taken",
                "session_id": SESSION,
            }),
            claude_state("running"),
        ],
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(stage, "taken steer never wrote user row").await;
    }
    say_batch(stage, &[claude_answered(), claude_state("idle")]).await;
    while rows_of(stage, "end") < 2 {
        next(stage, "taken steer turn never ended").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        all_returned_words(stage).is_empty(),
        "taken steer must never be returned: {:?}",
        all_returned_words(stage)
    );
    assert_eq!(rows_of(stage, "user"), 2);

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
    assert_eq!(steer_sends, 1, "taken steer must never be sent again");
    assert!(all_returned_words(stage).is_empty());
}

pub async fn attnx_failed_run_background_ends_first_keeps_steer_held_until_taken(
    stage: &mut Stage,
    restarts: bool,
) {
    let steer_req = fail_attnx_with_background(stage, None).await;
    let before = stage.position();
    say_batch(
        stage,
        &[
            json!({"type": "item", "id": "3", "item": {"kind": "background", "call": "1/call0", "end": "done", "text": "The command has ended."}}),
            json!({"type": "background", "calls": []}),
            json!({"type": "position", "after": 3}),
        ],
    )
    .await;
    while stage.position() == before {
        next(stage, "attnx background completion was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        stage.runs(),
        "attnx with in-doubt steer must stay running when background ends first"
    );
    assert!(
        all_returned_words(stage).is_empty(),
        "in-doubt steer must stay held after background ends first: {:?}",
        all_returned_words(stage)
    );
    if restarts {
        stage.restart().await;
        assert!(
            all_returned_words(stage).is_empty(),
            "in-doubt steer must stay held across restart after background ends: {:?}",
            all_returned_words(stage)
        );
    }

    say_batch(
        stage,
        &[
            json!({"type": "submission", "request": steer_req, "status": "placed", "entry": 4}),
            json!({"type": "item", "id": "4", "item": {"kind": "user", "request": steer_req, "text": "in doubt steer"}}),
            json!({"type": "position", "after": 4}),
            json!({"type": "status", "working": true}),
        ],
    )
    .await;
    while rows_of(stage, "user") < 2 {
        next(stage, "taken attnx steer never wrote user row").await;
    }
    say_batch(
        stage,
        &[
            json!({"type": "item", "id": "5", "item": {"kind": "end", "end": "answered"}}),
            json!({"type": "position", "after": 5}),
            json!({"type": "status", "working": false}),
        ],
    )
    .await;
    while rows_of(stage, "end") < 2 {
        next(stage, "taken attnx steer turn never ended").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        all_returned_words(stage).is_empty(),
        "taken attnx steer must never be returned: {:?}",
        all_returned_words(stage)
    );
    assert_eq!(rows_of(stage, "user"), 2);
}

pub async fn claude_failed_run_with_background_keeps_bot_steer_stored_when_cancelled(
    stage: &mut Stage,
) {
    let steer_uuid = fail_claude_with_background(stage, Some("attn")).await;
    let before = stage.position();
    say(
        stage,
        json!({
            "type": "command_lifecycle",
            "command_uuid": steer_uuid,
            "state": "cancelled",
            "uuid": "life-cancel",
            "session_id": SESSION,
        }),
    )
    .await;
    while stage.position() == before {
        next(stage, "claude cancelled bot steer was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        all_returned_words(stage).is_empty(),
        "non-person steer must never return to the message box: {:?}",
        all_returned_words(stage)
    );

    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.running().is_none_or(|p| {
        p.reads
            .iter()
            .filter(|l| l.contains("in doubt steer"))
            .count()
            < 2
    }) {
        next(
            stage,
            "stored non-person steer never went out on next message",
        )
        .await;
    }
    assert!(all_returned_words(stage).is_empty());
}

pub async fn attnx_failed_run_with_background_keeps_bot_steer_stored_when_agent_exits(
    stage: &mut Stage,
) {
    let steer_req = fail_attnx_with_background(stage, Some("attn")).await;
    let before = stage.position();
    exit_agent(stage, 1).await;
    while stage.position() == before {
        next(stage, "attnx exit with bot steer was never processed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(!stage.runs());
    assert!(
        all_returned_words(stage).is_empty(),
        "non-person steer must never return to the message box: {:?}",
        all_returned_words(stage)
    );

    let before_spawns = stage.started();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| panic!("fresh attnx must send stop on open: {reads:?}"));
    let submit_pos = reads
        .iter()
        .position(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["type"] == "submit" && v["request"] == "input-2" && v["mode"] == "followUp"
            })
        })
        .unwrap_or_else(|| panic!("stored bot steer must resend as followUp: {reads:?}"));
    assert!(stop_pos < submit_pos, "{reads:?}");
    assert!(
        !reads.iter().any(|l| {
            serde_json::from_str::<Value>(l)
                .is_ok_and(|v| v["type"] == "submit" && v["request"] == steer_req)
        }),
        "old steer request id must not be replayed: {reads:?}"
    );
    assert!(all_returned_words(stage).is_empty());
}

pub async fn attnx_new_message_while_steer_in_doubt_returns_steer_when_unanswered(
    stage: &mut Stage,
) {
    let steer_req = fail_attnx_with_background(stage, None).await;
    let before_deliver = stage.position();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.position() == before_deliver {
        next(stage, "new message was never committed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        all_returned_words(stage).is_empty(),
        "steer still held by live attnx must not return before unanswered: {:?}",
        all_returned_words(stage)
    );
    assert!(
        !stage
            .running()
            .unwrap()
            .reads
            .iter()
            .any(|l| l.contains("after failure")),
        "new message must wait while steer is still in doubt"
    );

    say(
        stage,
        json!({"type": "submission", "request": steer_req, "status": "unanswered", "entry": 0}),
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
        || all_returned_words(stage).is_empty()
    {
        next(
            stage,
            "unanswered steer never returned or new message never went out",
        )
        .await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
    let reads = &stage.running().unwrap().reads;
    let steer_submits = reads
        .iter()
        .filter(|l| {
            serde_json::from_str::<Value>(l)
                .is_ok_and(|v| v["type"] == "submit" && l.contains("in doubt steer"))
        })
        .count();
    assert_eq!(
        steer_submits, 1,
        "old steer must not be sent again ahead of the new message: {reads:?}"
    );
}

pub async fn attnx_new_message_while_steer_in_doubt_returns_steer_when_agent_exits(
    stage: &mut Stage,
) {
    let _steer_req = fail_attnx_with_background(stage, None).await;
    let before_deliver = stage.position();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "attnx",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.position() == before_deliver {
        next(stage, "new message was never committed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(all_returned_words(stage).is_empty());

    let before_spawns = stage.started();
    exit_agent(stage, 1).await;
    await_fresh_attnx_open(stage, before_spawns).await;
    open_fresh_attnx_and_settle(stage).await;

    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
    let reads = &stage.running().unwrap().reads;
    let stop_pos = reads
        .iter()
        .position(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == "stop"))
        .unwrap_or_else(|| {
            panic!("fresh attnx must send stop on open after exited process held steer: {reads:?}")
        });
    let next_pos = reads
        .iter()
        .position(|l| l.contains("after failure"))
        .unwrap_or_else(|| panic!("new message never reached fresh attnx: {reads:?}"));
    assert!(stop_pos < next_pos, "{reads:?}");
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "returned steer must never reach fresh attnx: {reads:?}"
    );
}

pub async fn claude_new_message_while_steer_in_doubt_returns_steer_when_cancelled(
    stage: &mut Stage,
) {
    let steer_uuid = fail_claude_with_background(stage, None).await;
    let before_deliver = stage.position();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.position() == before_deliver {
        next(stage, "new message was never committed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(
        all_returned_words(stage).is_empty(),
        "steer still held by live claude must not return before cancelled: {:?}",
        all_returned_words(stage)
    );
    assert!(
        !stage
            .running()
            .unwrap()
            .reads
            .iter()
            .any(|l| l.contains("after failure")),
        "new message must wait while steer is still in doubt"
    );

    say(
        stage,
        json!({
            "type": "command_lifecycle",
            "command_uuid": steer_uuid,
            "state": "cancelled",
            "uuid": "life-cancel",
            "session_id": SESSION,
        }),
    )
    .await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
        || all_returned_words(stage).is_empty()
    {
        next(
            stage,
            "cancelled steer never returned or new message never went out",
        )
        .await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
    let reads = &stage.running().unwrap().reads;
    let steer_sends = reads
        .iter()
        .filter(|l| l.contains("in doubt steer"))
        .count();
    assert_eq!(
        steer_sends, 1,
        "old steer must not be sent again ahead of the new message: {reads:?}"
    );
}

pub async fn claude_new_message_while_steer_in_doubt_returns_steer_when_agent_exits(
    stage: &mut Stage,
) {
    let _steer_uuid = fail_claude_with_background(stage, None).await;
    let before_deliver = stage.position();
    stage
        .tell(json!({
            "do": "deliver",
            "harness": "claude",
            "input": "input-3",
            "text": "after failure"
        }))
        .await;
    while stage.position() == before_deliver {
        next(stage, "new message was never committed").await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert!(all_returned_words(stage).is_empty());

    let before_spawns = stage.started();
    exit_agent(stage, 1).await;
    initialize_fresh_claude(stage, before_spawns).await;
    while !stage
        .running()
        .is_some_and(|p| p.reads.iter().any(|l| l.contains("after failure")))
        || all_returned_words(stage).is_empty()
    {
        next(
            stage,
            "exited claude never returned steer or new message never reached fresh claude",
        )
        .await;
    }
    let settled = stage.position();
    assert!(stage.rests(settled).await, "daemon exited unexpectedly");
    assert_eq!(all_returned_words(stage), ["in doubt steer"]);
    let reads = &stage.running().unwrap().reads;
    assert!(
        !reads.iter().any(|l| l.contains("in doubt steer")),
        "returned steer must never reach fresh claude: {reads:?}"
    );
}
