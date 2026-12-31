use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::Stage;
use super::given_up::{next, rows_of};

const SESSION: &str = "late-press-session-1";

async fn start(stage: &mut Stage) {
    stage.sees_rests = true;
    stage.again(None).await;
}

async fn tell(stage: &mut Stage, mut order: Value) {
    if order.get("harness").is_none() {
        order["harness"] = stage.harness.clone().into();
    }
    let answer = stage.tell(order).await.expect("daemon died on order");
    assert!(answer["err"].is_null(), "unexpected order error: {answer}");
}

async fn say_step(stage: &mut Stage, line: Value) {
    let before = stage.at().await.expect("daemon died before say");
    say(stage, line).await;
    loop {
        let now = stage.at().await.expect("daemon died waiting for line");
        if now.1 > before.1 {
            break;
        }
        next(stage, "daemon never read agent line").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
}

async fn read_mapper_state(stage: &Stage) -> String {
    let log = attn_rt::files::here(|fs| {
        attn_harness::chatlog::Log::open(fs, &stage.root, std::sync::Arc::new(|_| {}))
    })
    .unwrap();
    let raw = log.chat(super::SESSION).state().await.unwrap();
    String::from_utf8(raw).unwrap()
}

async fn rewrite_acp_waits_legacy(stage: &Stage) {
    let log = attn_rt::files::here(|fs| {
        attn_harness::chatlog::Log::open(fs, &stage.root, std::sync::Arc::new(|_| {}))
    })
    .unwrap();
    let waits = log.chat(super::SESSION).waiting().await.unwrap();
    let mut map = std::collections::BTreeMap::new();
    for mut wait in waits {
        if wait.input.starts_with("model/") {
            wait.input = "model".into();
        } else if let Some(rest) = wait.input.strip_prefix("mode/")
            && let Some((_, mode)) = rest.rsplit_once('/')
        {
            wait.input = format!("mode/{mode}");
        }
        map.insert(wait.rpc, wait);
    }
    let kept = json!({"kept": map}).to_string().replace('\'', "''");
    let of = "document = (SELECT id FROM documents WHERE kind = 'chat.waits')";
    let sql = format!(
        "DELETE FROM document_contents WHERE {of} AND is_base = 0;
         UPDATE document_contents SET content = '{kept}' WHERE {of}"
    );
    stage.on_store(&sql);
}

async fn say(stage: &mut Stage, line: Value) {
    let text = format!("{}\n", json!({"write": format!("{line}\n")}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(text.as_bytes()).await.unwrap();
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

fn claude_ok_result(text: &str) -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": text,
        "session_id": SESSION,
        "num_turns": 1,
        "duration_ms": 10,
        "duration_api_ms": 10,
        "total_cost_usd": 0.0,
        "usage": {"input_tokens": 10, "output_tokens": 5, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
        "modelUsage": {},
    })
}

fn claude_assistant(model: &str, id: &str, text: &str) -> Value {
    json!({
        "type": "assistant",
        "message": {
            "model": model,
            "id": id,
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": text}],
            "stop_reason": "end_turn",
        },
        "session_id": SESSION,
    })
}

async fn timeline(stage: &mut Stage) -> Value {
    let harness = stage.harness.clone();
    let got = stage
        .tell(json!({"do": "timeline", "harness": harness}))
        .await
        .expect("daemon died on timeline");
    got["gives"][0][0]["timeline"].clone()
}

fn pick_failure_events(stage: &Stage) -> Vec<Option<String>> {
    stage
        .steps
        .iter()
        .flat_map(|step| step.said.iter())
        .chain(stage.step.said.iter())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| v[0] == "pick_failure")
        .map(|v| v[2].as_str().map(str::to_owned))
        .collect()
}

fn control_response_ok(request_id: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": {}
        }
    })
}

fn control_response_err(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": request_id,
            "error": error
        }
    })
}

async fn await_control(stage: &mut Stage, seen: &mut usize, subtype: &str) -> (String, Value) {
    loop {
        let reads: Vec<String> = stage.running().expect("agent exited").reads[*seen..].to_vec();
        *seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if msg["type"] == "control_request" && msg["request"]["subtype"] == subtype {
                let id = msg["request_id"].as_str().unwrap_or_default().to_owned();
                return (id, msg["request"].clone());
            }
        }
        next(stage, &format!("never saw control_request {subtype}")).await;
    }
}

async fn await_claude_ready(stage: &mut Stage, seen: &mut usize, init_model: &str) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "claude never started").await;
    }
    let mut got_prompt = false;
    while !got_prompt {
        let reads: Vec<String> = stage.running().expect("agent exited").reads[*seen..].to_vec();
        *seen += reads.len();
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
                                "models": [
                                    {"value": "opus", "displayName": "Opus", "resolvedModel": "claude-opus-5-6"},
                                    {"value": "sonnet", "displayName": "Sonnet", "resolvedModel": "claude-sonnet-5-5"},
                                    {"value": "haiku", "displayName": "Haiku", "resolvedModel": "claude-haiku-5-5"}
                                ],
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
            next(stage, "claude never got initial prompt").await;
        }
    }
    say(stage, claude_state("running")).await;
    say(
        stage,
        json!({
            "type": "system",
            "subtype": "init",
            "session_id": SESSION,
            "model": init_model,
            "claude_code_version": "2.1.356",
            "slash_commands": [],
            "tools": [],
        }),
    )
    .await;
    say(stage, claude_assistant(init_model, "m-0", "hi")).await;
    say(stage, claude_ok_result("hi")).await;
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "initial run never ended").await;
    }
}

fn claude_command_output(text: &str, command: &str, args: &str) -> Value {
    json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": format!("<local-command-stdout>{text}</local-command-stdout>"),
        },
        "session_id": SESSION,
        "parent_tool_use_id": null,
        "isReplay": true,
        "local_command_run": {"command": command, "args": args},
    })
}

async fn deliver_and_run(stage: &mut Stage, input: &str) -> Value {
    let users = rows_of(stage, "user");
    tell(
        stage,
        json!({"do": "deliver", "input": input, "text": "go on"}),
    )
    .await;
    while rows_of(stage, "user") == users {
        next(stage, "the message never began a run").await;
    }
    say_step(stage, claude_state("running")).await;
    let tl = timeline(stage).await;
    let rows = tl["rows"].as_array().unwrap();
    let prompt = rows.iter().rfind(|row| row["_tag"] == "user").unwrap();
    assert_eq!(tl["state"]["status"], "working", "{tl}");
    assert!(prompt["at"].is_i64(), "{prompt}");
    assert_eq!(tl["state"]["since"], prompt["at"], "{tl}");
    tl
}

fn says(tl: &Value, text: &str) -> bool {
    let rows = tl["rows"].as_array().unwrap();
    let mut said = rows.iter().filter(|row| row["_tag"] == "assistant");
    said.any(|row| row["text"].as_str().unwrap_or_default().contains(text))
}

pub async fn claude_model_pick_during_a_run_leaves_the_chat_idle_after_it(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;
    deliver_and_run(stage, "in-1").await;
    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-sonnet-5-5"}),
    )
    .await;
    say_step(stage, claude_ok_result("done")).await;
    say_step(stage, claude_state("idle")).await;
    let (switch, _) = await_control(stage, &mut seen, "set_model").await;
    let echo = "Set model to `claude-sonnet-5-5`";
    say_step(
        stage,
        claude_command_output(echo, "model", "claude-sonnet-5-5"),
    )
    .await;
    say_step(stage, control_response_ok(&switch)).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["status"], "idle", "{tl}");
    assert!(tl["state"]["since"].is_null(), "{tl}");
    assert_eq!(tl["state"]["model"]["model"], "claude-sonnet-5-5", "{tl}");
    assert!(!says(&tl, echo), "{tl}");

    deliver_and_run(stage, "in-2").await;
    let typed = "Set model to `claude-haiku-5-5`";
    say_step(
        stage,
        claude_command_output(typed, "model", "claude-haiku-5-5"),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(says(&tl, typed), "{tl}");
    say_step(stage, claude_ok_result("done")).await;
    say_step(stage, claude_state("idle")).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["status"], "idle", "{tl}");
}

pub async fn claude_late_model_refusal_replaces_line_sets_pick_failure_and_clears(
    stage: &mut Stage,
) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "startup without open pick must not set pick_failure: {tl}"
    );

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    let (req_id, req) = await_control(stage, &mut seen, "set_model").await;
    assert_eq!(req["model"], "claude-haiku-5-5");
    say_step(stage, control_response_err(&req_id, "unknown model haiku")).await;
    let tl = timeline(stage).await;
    assert_eq!(
        tl["state"]["pick_failure"]["kind"], "switch_failed",
        "switch_failed missing: {tl}"
    );
    let notices: Vec<&Value> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "model")
        .collect();
    assert_eq!(
        notices.len(),
        1,
        "refusal must replace pick line in place: {notices:?}"
    );
    let text = notices[0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("could not switch the model:") && text.contains("unknown model haiku"),
        "{notices:?}"
    );
    assert!(
        notices[0].get("author").is_none() || notices[0]["author"].is_null(),
        "refusal line must drop pick author: {notices:?}"
    );
    assert_eq!(tl["state"]["model"]["model"], "claude-opus-5-6");
    assert_eq!(
        pick_failure_events(stage).last(),
        Some(&Some("switch_failed".to_owned()))
    );

    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "dismiss(target=pick) must clear pick_failure: {tl}"
    );
    assert_eq!(pick_failure_events(stage).last(), Some(&None));

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    let (stale_id, _) = await_control(stage, &mut seen, "set_model").await;
    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-sonnet-5-5"}),
    )
    .await;
    say_step(stage, control_response_err(&stale_id, "stale haiku err")).await;
    let (sonnet_id, req) = await_control(stage, &mut seen, "set_model").await;
    assert_eq!(req["model"], "claude-sonnet-5-5");
    say_step(stage, control_response_ok(&sonnet_id)).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["model"]["model"], "claude-sonnet-5-5", "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "stale model refusal must not set pick_failure: {tl}"
    );
    let before_cancel_model_notices = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "model")
        .count();

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    let (cancel_id, _) = await_control(stage, &mut seen, "set_model").await;
    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-sonnet-5-5"}),
    )
    .await;
    say_step(
        stage,
        control_response_err(&cancel_id, "cancelled haiku err"),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "refusal after cancel-back must not set pick_failure: {tl}"
    );
    let model_notices: Vec<&Value> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "model")
        .collect();
    assert_eq!(
        model_notices.len(),
        before_cancel_model_notices,
        "cancel-back must hide the optimistic pick notice without adding a replacement: {model_notices:?}"
    );
    assert!(
        !model_notices.iter().any(|n| n["text"]
            .as_str()
            .unwrap_or_default()
            .contains("cancelled haiku err")),
        "stale refusal after cancel-back must not write a notice: {model_notices:?}"
    );
    assert!(
        !model_notices
            .iter()
            .any(|n| n["model"]["id"].as_str() == Some("claude-haiku-5-5")),
        "cancel-back must hide the optimistic haiku pick notice: {model_notices:?}"
    );

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    let (legacy_model_id, _) = await_control(stage, &mut seen, "set_model").await;
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (legacy_mode_id, _) = await_control(stage, &mut seen, "set_permission_mode").await;
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
    let saved = read_mapper_state(stage).await;
    let mut state: Value = serde_json::from_str(&saved).unwrap();
    for call in state["core"]["calls"].as_array_mut().unwrap() {
        let r = call["ref"].as_str().unwrap_or_default().to_owned();
        if r.starts_with("switch/") {
            call["ref"] = json!("switch");
        } else if let Some(rest) = r.strip_prefix("mode/") {
            let mut parts = rest.splitn(3, '/');
            if let (Some(pos), Some(_gen), Some(mode)) = (parts.next(), parts.next(), parts.next())
            {
                call["ref"] = json!(format!("mode/{pos}/{mode}"));
            }
        }
    }
    stage.again(Some(&state.to_string())).await;
    say_step(
        stage,
        control_response_err(&legacy_model_id, "legacy switch err"),
    )
    .await;
    say_step(
        stage,
        control_response_err(&legacy_mode_id, "legacy mode err"),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["status"], "idle", "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "legacy pick refs must be ignored without touching pick_failure: {tl}"
    );
    let (retry_model_id, _) = await_control(stage, &mut seen, "set_model").await;
    say_step(stage, control_response_ok(&retry_model_id)).await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "claude", "input": "after-legacy", "text": "still alive"}),
    )
    .await;
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if reads.iter().any(|l| l.contains("\"still alive\"")) {
            break;
        }
        next(stage, "legacy switch ref wedged claude switching state").await;
    }
}

pub async fn claude_two_step_mode_refusal_restores_once_and_mid_turn_mode_bar_survives_end(
    stage: &mut Stage,
) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (step1_id, step1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(
        step1_req["mode"], "acceptEdits",
        "yolo -> auto must send step 1 acceptEdits first"
    );
    let extra_sent = stage.running().unwrap().reads[seen..]
        .iter()
        .any(|line| line.contains("set_permission_mode"));
    assert!(
        !extra_sent,
        "must not send step 2 auto before step 1 acceptEdits completes"
    );

    say(stage, control_response_ok(&step1_id)).await;
    let (step2_id, step2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(step2_req["mode"], "auto");

    let before_restore = seen;
    say(
        stage,
        control_response_err(&step2_id, "auto mode unavailable"),
    )
    .await;
    let (restore_id, restore_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(
        restore_req["mode"], "bypassPermissions",
        "failed step 2 must restore original yolo mode"
    );
    say_step(stage, control_response_ok(&restore_id)).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    let mode_notices: Vec<&Value> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "info")
        .collect();
    assert_eq!(
        mode_notices.len(),
        1,
        "refusal must replace mode switch line in place: {mode_notices:?}"
    );
    let text = mode_notices[0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("Claude Code did not switch to Auto:")
            && text.contains("auto mode unavailable"),
        "{mode_notices:?}"
    );
    let bypass_count = stage.running().unwrap().reads[before_restore..]
        .iter()
        .filter(|line| line.contains("set_permission_mode") && line.contains("bypassPermissions"))
        .count();
    assert_eq!(
        bypass_count, 1,
        "must send bypassPermissions restore exactly once"
    );

    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;

    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-turn", "text": "work"}))
        .await;
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if reads.iter().any(|l| l.contains("\"work\"")) {
            break;
        }
        next(stage, "claude never got turn prompt").await;
    }
    say(stage, claude_state("running")).await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (mid_id, _) = await_control(stage, &mut seen, "set_permission_mode").await;
    say_step(stage, control_response_err(&mid_id, "denied mid-turn")).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(tl["state"]["status"], "working", "{tl}");

    say(stage, claude_assistant("claude-opus-5-6", "m-1", "done")).await;
    say(stage, claude_ok_result("done")).await;
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") < 2 {
        next(stage, "turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(
        tl["state"]["pick_failure"]["kind"], "mode_failed",
        "mid-turn mode_failed must survive End(ANSWERED): {tl}"
    );

    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-turn-2", "text": "work 2"}))
        .await;
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if reads.iter().any(|l| l.contains("\"work 2\"")) {
            break;
        }
        next(stage, "claude never got second turn prompt").await;
    }
    say(stage, claude_state("running")).await;
    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "dismiss(target=pick) must work while working: {tl}"
    );
    let before_cancel_info_notices = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "info")
        .count();

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (stale_mode_id, _) = await_control(stage, &mut seen, "set_permission_mode").await;
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    say(
        stage,
        control_response_err(&stale_mode_id, "stale mode err"),
    )
    .await;
    say(stage, claude_assistant("claude-opus-5-6", "m-2", "done 2")).await;
    say(stage, claude_ok_result("done 2")).await;
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") < 3 {
        next(stage, "second turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "stale mode refusal after cancel-back must not set mode_failed: {tl}"
    );
    let info_texts: Vec<&str> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "info")
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert_eq!(
        info_texts.len(),
        before_cancel_info_notices,
        "cancel-back must hide the optimistic mode pick notice without adding a replacement: {info_texts:?}"
    );
    assert!(
        !info_texts
            .iter()
            .any(|t| t.contains("switched from YOLO to Accept edits")),
        "cancel-back must hide the optimistic mode pick notice: {info_texts:?}"
    );
    assert!(
        !info_texts.iter().any(|t| t.contains("stale mode err")),
        "stale mode refusal after cancel-back must not add a grey notice: {info_texts:?}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    say(stage, control_response_ok(&ae_id)).await;
    let (stale_bypass_id, stale_bypass_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(stale_bypass_req["mode"], "bypassPermissions");

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    say(
        stage,
        control_response_err(&stale_bypass_id, "stale bypass err"),
    )
    .await;
    let (auto_id, auto_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto_req["mode"], "auto");
    let before_auto_err = seen;
    say_step(
        stage,
        control_response_err(&auto_id, "auto denied after stale bypass"),
    )
    .await;
    let restore_count = stage.running().unwrap().reads[before_auto_err..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(
        restore_count,
        0,
        "confirmed accept_edits before refused auto must stay on accept_edits without a restore request: {:?}",
        &stage.running().unwrap().reads[before_auto_err..]
    );
    seen = stage.running().unwrap().reads.len();
    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "dismiss after refusal must clear pick_failure: {tl}"
    );
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");
    assert!(
        !tl["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["text"].as_str())
            .any(|t| t.contains("stale bypass err")),
        "stale bypass refusal must not add a notice: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    let (back_yolo_id, back_yolo_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(back_yolo_req["mode"], "bypassPermissions");
    say_step(stage, control_response_ok(&back_yolo_id)).await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (step1_id, step1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(step1_req["mode"], "acceptEdits");
    say(stage, control_response_ok(&step1_id)).await;
    let (step2_id, step2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(step2_req["mode"], "auto");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    say(stage, control_response_err(&step2_id, "stale step2 err")).await;
    let (stale_bypass2_id, stale_bypass2_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(stale_bypass2_req["mode"], "bypassPermissions");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    say(
        stage,
        control_response_err(&stale_bypass2_id, "stale bypass2 err"),
    )
    .await;
    let (auto2_id, auto2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto2_req["mode"], "auto");
    let before_auto2_err = seen;
    say_step(
        stage,
        control_response_err(&auto2_id, "auto2 denied after stale bypass"),
    )
    .await;
    let restore_line = stage.running().unwrap().reads[before_auto2_err..]
        .iter()
        .filter_map(|raw| serde_json::from_str::<Value>(raw).ok())
        .find(|msg| {
            msg["type"] == "control_request"
                && msg["request"]["subtype"] == "set_permission_mode"
                && msg["request"]["mode"] == "bypassPermissions"
        })
        .unwrap_or_else(|| {
            panic!(
                "stale bypass refusal must not poison mode_tried and block restoring bypassPermissions: {:?}",
                &stage.running().unwrap().reads[before_auto2_err..]
            )
        });
    seen = stage.running().unwrap().reads.len();
    let restore_id = restore_line["request_id"].as_str().unwrap().to_owned();
    say_step(stage, control_response_ok(&restore_id)).await;
    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "dismiss after restore must clear pick_failure: {tl}"
    );
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    assert!(
        !tl["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["text"].as_str())
            .any(|t| t.contains("stale bypass2 err")),
        "stale bypass refusal must not add a notice: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (s1_id, s1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s1_req["mode"], "acceptEdits");
    say(stage, control_response_ok(&s1_id)).await;
    let (s2_id, s2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s2_req["mode"], "auto");
    let before_refused_restore = seen;
    say(stage, control_response_err(&s2_id, "auto denied again")).await;
    let (restore2_id, restore2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(restore2_req["mode"], "bypassPermissions");
    say_step(
        stage,
        control_response_err(&restore2_id, "cannot restore bypass"),
    )
    .await;
    let retry_count = stage.running().unwrap().reads[before_refused_restore..]
        .iter()
        .filter(|line| line.contains("set_permission_mode") && line.contains("bypassPermissions"))
        .count();
    assert_eq!(
        retry_count, 1,
        "refused restore RPC must record mode_tried and not retry in a loop"
    );
}

pub async fn claude_overlapping_model_and_mode_and_run_failure_independence(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (mut model_req, mut mode_req) = (None, None);
    while model_req.is_none() || mode_req.is_none() {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if msg["type"] == "control_request" {
                let id = msg["request_id"].as_str().unwrap_or_default().to_owned();
                match msg["request"]["subtype"].as_str() {
                    Some("set_model") => model_req = Some(id),
                    Some("set_permission_mode") => mode_req = Some(id),
                    _ => {}
                }
            }
        }
        if model_req.is_none() || mode_req.is_none() {
            next(stage, "missing overlapping model/mode RPCs").await;
        }
    }
    say_step(stage, control_response_ok(&mode_req.unwrap())).await;
    say_step(
        stage,
        control_response_err(&model_req.unwrap(), "haiku rejected"),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "switch_failed", "{tl}");
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");
    assert_eq!(tl["state"]["model"]["model"], "claude-opus-5-6", "{tl}");

    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-full", "text": "too long"}))
        .await;
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if reads.iter().any(|l| l.contains("\"too long\"")) {
            break;
        }
        next(stage, "claude never got full prompt").await;
    }
    say(stage, claude_state("running")).await;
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
    say(stage, claude_state("idle")).await;
    while rows_of(stage, "end") < 2 {
        next(stage, "context_full run never ended").await;
    }
    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;

    tell(
        stage,
        json!({"do": "model", "harness": "claude", "model": "claude-haiku-5-5"}),
    )
    .await;
    let (fail_id, _) = await_control(stage, &mut seen, "set_model").await;
    say_step(stage, control_response_err(&fail_id, "no haiku")).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "switch_failed", "{tl}");
    let last_end = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|r| r["_tag"] == "end")
        .expect("context_full end missing");
    assert_eq!(
        last_end["failure"]["kind"], "context_full",
        "switch_failed must leave context_full end untouched: {tl}"
    );

    tell(
        stage,
        json!({"do": "dismiss", "harness": "claude", "dismissTarget": "pick"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert!(tl["state"]["pick_failure"].is_null());
    let last_end = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|r| r["_tag"] == "end")
        .expect("context_full end must remain after pick dismiss");
    assert_eq!(last_end["failure"]["kind"], "context_full");
}

pub async fn acp_mode_ok_stale_refusal_unoffered_startup_and_submodel_after_hold(
    stage: &mut Stage,
) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "opencode", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "opencode", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "acp never started").await;
    }
    let mut seen = 0;
    let mut current_mode = "build".to_owned();
    let current_model = "m1".to_owned();
    let current_effort = "low".to_owned();
    let config_options = |mode: &str, model: &str, effort: &str| {
        json!([
            {
                "category": "mode",
                "id": "mode",
                "name": "Mode",
                "currentValue": mode,
                "options": [
                    {"value": "build", "name": "Build"},
                    {"value": "accept-edits", "name": "Accept edits"}
                ]
            },
            {
                "category": "model",
                "id": "model",
                "name": "Model",
                "currentValue": model,
                "options": [
                    {"value": "m1", "name": "M1"},
                    {"value": "m2", "name": "M2"},
                    {"value": "m3", "name": "M3"}
                ]
            },
            {
                "category": "thought_level",
                "id": "thought_level",
                "name": "Effort",
                "currentValue": effort,
                "options": [
                    {"value": "low", "name": "Low"},
                    {"value": "high", "name": "High"}
                ]
            }
        ])
    };

    let mut prompt_done = false;
    while !prompt_done {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {
                                "sessionId": "acp-1",
                                "configOptions": config_options(&current_mode, &current_model, &current_effort)
                            }
                        }),
                    )
                    .await;
                }
                "session/prompt" => {
                    say(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    prompt_done = true;
                }
                _ => {}
            }
        }
        if !prompt_done {
            next(stage, "acp initial prompt never finished").await;
        }
    }
    while rows_of(stage, "end") == 0 {
        next(stage, "acp initial end never written").await;
    }

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    let first_mode_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            assert_eq!(msg["params"]["value"], "accept-edits");
            break msg["id"].clone();
        }
        next(stage, "never saw first ACP mode RPC").await;
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    let extra_sent = stage.running().unwrap().reads[seen..]
        .iter()
        .any(|line| line.contains("session/set_config_option"));
    assert!(
        !extra_sent,
        "waiting_mode must hold back second ACP mode RPC while first is in flight"
    );
    current_mode = "accept-edits".into();
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": first_mode_rpc,
            "result": {"configOptions": config_options(&current_mode, &current_model, &current_effort)}
        }),
    )
    .await;

    let second_mode_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            assert_eq!(msg["params"]["value"], "build");
            break msg["id"].clone();
        }
        next(stage, "never saw second ACP mode RPC after stale Ok").await;
    };
    let before_err = seen;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": second_mode_rpc,
            "error": {"code": -32602, "message": "build mode denied"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "older gen1 accept_edits Ok updates revert target to accept_edits before gen2 yolo Err: {tl}"
    );
    let retried = stage.running().unwrap().reads[before_err..]
        .iter()
        .any(|line| line.contains("session/set_config_option"));
    assert!(
        !retried,
        "refused ACP mode must not loop/retry on next step: {:?}",
        &stage.running().unwrap().reads[before_err..]
    );

    tell(
        stage,
        json!({"do": "dismiss", "harness": "opencode", "dismissTarget": "pick"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");
    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    let retry_build_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == "mode"
                    && m["params"]["value"] == "build"
            })
        {
            break msg["id"].clone();
        }
        next(
            stage,
            "OpenMode must clear mode_tried so yolo retries build",
        )
        .await;
    };
    current_mode = "build".into();
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": retry_build_rpc,
            "result": {"configOptions": config_options(&current_mode, &current_model, &current_effort)}
        }),
    )
    .await;

    tell(
        stage,
        json!({"do": "model", "harness": "opencode", "model": "m3"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "opencode", "input": "in-m3", "text": "go m3"}))
        .await;
    let stale_m3_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == "model"
                    && m["params"]["value"] == "m3"
            })
        {
            break msg["id"].clone();
        }
        next(stage, "never saw ACP m3 RPC").await;
    };
    tell(
        stage,
        json!({"do": "model", "harness": "opencode", "model": "m2"}),
    )
    .await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": stale_m3_rpc,
            "error": {"code": -32602, "message": "stale m3 rejected"}
        }),
    )
    .await;
    let m2_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "never saw ACP m2 RPC after stale m3 Err").await;
            continue;
        }
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == "model"
                    && m["params"]["value"] == "m2"
            })
        {
            break msg["id"].clone();
        }
    };
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": m2_rpc,
            "result": {"configOptions": config_options(&current_mode, "m2", &current_effort)}
        }),
    )
    .await;
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "never saw ACP prompt after m2").await;
            continue;
        }
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| m["method"] == "session/prompt")
        {
            say_step(
                stage,
                json!({"jsonrpc": "2.0", "id": msg["id"], "result": {"stopReason": "end_turn"}}),
            )
            .await;
            break;
        }
    }
    while rows_of(stage, "end") < 2 {
        next(stage, "m2 turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["model"]["model"], "m2", "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "stale m3 refusal while m2 is in flight must not set pick_failure: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    let legacy_mode_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "never saw legacy opencode mode RPC").await;
            continue;
        }
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            break msg["id"].clone();
        }
    };
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
    stage.kill().await;
    rewrite_acp_waits_legacy(stage).await;
    stage.again(None).await;
    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": legacy_mode_rpc,
            "error": {"code": -32602, "message": "legacy acp mode err"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["status"], "idle", "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "legacy ACP mode wait ref must be ignored without touching pick_failure: {tl}"
    );
    tell(
        stage,
        json!({"do": "model", "harness": "opencode", "model": "m1"}),
    )
    .await;
    let legacy_model_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "never saw legacy opencode model RPC").await;
            continue;
        }
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "model"
            })
        {
            break msg["id"].clone();
        }
    };
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
    stage.kill().await;
    rewrite_acp_waits_legacy(stage).await;
    stage.again(None).await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": legacy_model_rpc,
            "error": {"code": -32602, "message": "legacy acp model err"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["status"], "idle", "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "legacy ACP model wait ref must be ignored without touching pick_failure: {tl}"
    );

    stage
        .order(json!({
            "do": "leave",
            "harness": "opencode",
            "to": {"harness": "pi", "model": "no-such-model", "effort": ""}
        }))
        .await;
    stage.exit(0, "").await;
    let prev_programs = stage.programs.len();
    stage.follow().await;
    stage
        .tell(json!({"do": "deliver", "harness": "pi", "input": "in-pi", "text": "after hold"}))
        .await;
    while stage.programs.len() <= prev_programs || stage.running().is_none() {
        next(stage, "pi never started after switch").await;
    }
    let mut pi_seen = 0;
    let mut pi_model = "m1".to_owned();
    let mut pi_prompt_done = false;
    while !pi_prompt_done {
        let reads: Vec<String> = stage.running().unwrap().reads[pi_seen..].to_vec();
        pi_seen += reads.len();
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
                                "agentInfo": {"name": "pi", "version": "1"}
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
                            "result": {
                                "sessionId": "pi-1",
                                "configOptions": config_options("build", &pi_model, "low")
                            }
                        }),
                    )
                    .await;
                }
                "session/prompt" => {
                    say_step(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    pi_prompt_done = true;
                }
                _ => {}
            }
        }
        if !pi_prompt_done {
            next(stage, "post-hold pi prompt never finished").await;
        }
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "switch_failed", "{tl}");
    assert_eq!(tl["state"]["model"]["harness"], "pi", "{tl}");
    let notices: Vec<String> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["_tag"] == "notice" && r["event"] == "model")
        .map(|r| r["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(
        notices
            .iter()
            .any(|t| t.contains("switched from") && t.contains("Pi")),
        "hold() must keep the switch line untouched: {notices:?}"
    );
    assert!(
        notices
            .iter()
            .any(|t| t.contains("offers no model no-such-model")),
        "sub-model refusal after hold() must add refusal line after switch line: {notices:?}"
    );

    tell(
        stage,
        json!({"do": "dismiss", "harness": "pi", "dismissTarget": "pick"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "model", "harness": "pi", "model": "m2", "effort": "high"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "pi", "input": "in-pi-m2", "text": "go m2"}))
        .await;
    let m2_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[pi_seen..].to_vec();
        pi_seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "model"
            })
        {
            assert_eq!(msg["params"]["value"], "m2");
            break msg["id"].clone();
        }
        next(stage, "never saw Pi m2 RPC").await;
    };
    pi_model = "m2".into();
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": m2_rpc,
            "result": {"configOptions": config_options("build", &pi_model, "low")}
        }),
    )
    .await;
    let effort_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[pi_seen..].to_vec();
        pi_seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == "thought_level"
            })
        {
            assert_eq!(msg["params"]["value"], "high");
            break msg["id"].clone();
        }
        next(stage, "never saw Pi effort RPC").await;
    };
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": effort_rpc,
            "error": {"code": -32602, "message": "high effort rejected"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "switch_failed", "{tl}");
    assert_eq!(tl["state"]["model"]["model"], "m2", "{tl}");
    assert_eq!(tl["state"]["model"]["effort"], "low", "{tl}");
}

pub async fn codex_shared_agent_mode_refusal_reverts_to_current_not_stale_applied(
    stage: &mut Stage,
) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }
    let mut seen = 0;
    let config_options = |mode: &str| {
        json!([
            {
                "category": "mode",
                "id": "mode",
                "name": "Mode",
                "currentValue": mode,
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
        ])
    };
    let mut prompt_done = false;
    while !prompt_done {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {
                                "sessionId": "codex-s1",
                                "configOptions": config_options("workspace-write")
                            }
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
                                "sessionId": "codex-s1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": "ok"}
                                }
                            }
                        }),
                    )
                    .await;
                    say_step(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    prompt_done = true;
                }
                _ => {}
            }
        }
        if !prompt_done {
            next(stage, "codex prompt never arrived").await;
        }
    }

    let await_mode_rpc = async |stage: &mut Stage, seen: &mut usize, expected: &str| -> Value {
        loop {
            let reads: Vec<String> = stage.running().unwrap().reads[*seen..].to_vec();
            *seen += reads.len();
            if let Some(msg) = reads
                .iter()
                .filter_map(|r| serde_json::from_str::<Value>(r).ok())
                .find(|m| {
                    m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
                })
            {
                assert_eq!(msg["params"]["value"], expected, "{msg}");
                return msg["id"].clone();
            }
            next(stage, "codex mode RPC never arrived").await;
        }
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let auto_id = await_mode_rpc(stage, &mut seen, "agent").await;
    say_step(
        stage,
        json!({"jsonrpc": "2.0", "id": auto_id, "result": {"configOptions": config_options("agent")}}),
    )
    .await;

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "yolo"}),
    )
    .await;
    let yolo_id = await_mode_rpc(stage, &mut seen, "workspace-write").await;
    say_step(
        stage,
        json!({"jsonrpc": "2.0", "id": yolo_id, "result": {"configOptions": config_options("workspace-write")}}),
    )
    .await;

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "accept_edits"}),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let auto2_id = await_mode_rpc(stage, &mut seen, "agent").await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": auto2_id,
            "error": {"code": -32602, "message": "agent mode denied"}
        }),
    )
    .await;

    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "shared agent mode refusal must revert to accept_edits, not stale yolo: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let gen1_auto = await_mode_rpc(stage, &mut seen, "agent").await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "yolo"}),
    )
    .await;
    say_step(
        stage,
        json!({"jsonrpc": "2.0", "id": gen1_auto, "result": {"configOptions": config_options("agent")}}),
    )
    .await;
    let gen2_yolo = await_mode_rpc(stage, &mut seen, "workspace-write").await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": gen2_yolo,
            "error": {"code": -32602, "message": "workspace-write denied"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "auto",
        "older gen1 auto Ok updates revert target to auto before gen2 yolo Err: {tl}"
    );
}

pub async fn acp_idle_mode_pick_rpc_err_reverts(stage: &mut Stage) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }
    let mut seen = 0;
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
    let mut mode_refused = false;
    let mut prompt_done = false;
    while !(mode_refused && prompt_done) {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "waiting for idle ACP mode refusal and prompt").await;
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
                            "result": {"sessionId": "codex-idle-1", "configOptions": config_options}
                        }),
                    )
                    .await;
                }
                "session/set_config_option" if msg["params"]["configId"] == "mode" => {
                    assert_eq!(msg["params"]["value"], "agent", "{msg}");
                    say_step(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32602, "message": "denied at start"}
                        }),
                    )
                    .await;
                    mode_refused = true;
                }
                "session/prompt" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "codex-idle-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": "ok"}
                                }
                            }
                        }),
                    )
                    .await;
                    say_step(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    prompt_done = true;
                }
                _ => {}
            }
        }
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "idle ACP mode pick refused via RPC must revert to accept_edits, not default yolo: {tl}"
    );
}

pub async fn codex_shared_agent_mode_refusal_during_held_reconcile(stage: &mut Stage) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }
    let mut seen = 0;
    let config_options = |mode: &str| {
        json!([
            {
                "category": "mode",
                "id": "mode",
                "name": "Mode",
                "currentValue": mode,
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
        ])
    };
    let mut prompt_done = false;
    while !prompt_done {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {
                                "sessionId": "codex-held-1",
                                "configOptions": config_options("workspace-write")
                            }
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
                                "sessionId": "codex-held-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": "ok"}
                                }
                            }
                        }),
                    )
                    .await;
                    say_step(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    prompt_done = true;
                }
                _ => {}
            }
        }
        if !prompt_done {
            next(stage, "codex prompt never arrived").await;
        }
    }

    let await_mode_rpc = async |stage: &mut Stage, seen: &mut usize, expected: &str| -> Value {
        loop {
            let reads: Vec<String> = stage.running().unwrap().reads[*seen..].to_vec();
            *seen += reads.len();
            if let Some(msg) = reads
                .iter()
                .filter_map(|r| serde_json::from_str::<Value>(r).ok())
                .find(|m| {
                    m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
                })
            {
                assert_eq!(msg["params"]["value"], expected, "{msg}");
                return msg["id"].clone();
            }
            next(stage, "codex mode RPC never arrived").await;
        }
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let auto_id = await_mode_rpc(stage, &mut seen, "agent").await;
    say_step(
        stage,
        json!({"jsonrpc": "2.0", "id": auto_id, "result": {"configOptions": config_options("agent")}}),
    )
    .await;

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "yolo"}),
    )
    .await;
    let yolo_id = await_mode_rpc(stage, &mut seen, "workspace-write").await;
    say_step(
        stage,
        json!({"jsonrpc": "2.0", "id": yolo_id, "result": {"configOptions": config_options("workspace-write")}}),
    )
    .await;

    stage.holds_steps = true;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "accept_edits"}),
    )
    .await;
    while stage.held_steps.is_empty() {
        next(stage, "reconcile step never paused before committing").await;
    }

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    stage.lets_steps_go().await;

    let auto2_id = await_mode_rpc(stage, &mut seen, "agent").await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": auto2_id,
            "error": {"code": -32602, "message": "agent mode denied"}
        }),
    )
    .await;

    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "held reconcile step must not overwrite confirmed accept_edits with stale yolo: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let first_auto = await_mode_rpc(stage, &mut seen, "agent").await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "yolo"}),
    )
    .await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": first_auto,
            "error": {"code": -32602, "message": "auto denied"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "accept_edits"}),
    )
    .await;
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    let restart_auto = await_mode_rpc(stage, &mut seen, "agent").await;
    stage.kill().await;
    stage.again(None).await;
    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": restart_auto,
            "error": {"code": -32602, "message": "auto denied after restart"}
        }),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "mode_pick.before must survive daemon restart and revert to accept_edits: {tl}"
    );
}

pub async fn claude_mode_pick_older_confirm_newer_refusal_and_restart(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");
    say_step(stage, control_response_ok(&ae_id)).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (auto1_id, auto1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto1_req["mode"], "auto");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    say(stage, control_response_err(&auto1_id, "auto denied")).await;
    let (yolo1_id, yolo1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(yolo1_req["mode"], "bypassPermissions");
    say_step(stage, control_response_err(&yolo1_id, "yolo denied")).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "two unanswered refused picks must revert to original accept_edits: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (auto2_id, auto2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto2_req["mode"], "auto");
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");

    stage.holds_steps = true;
    say(stage, control_response_ok(&auto2_id)).await;
    while stage.held_steps.is_empty() {
        next(stage, "gen1 confirm step never paused at committing").await;
    }
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    stage.lets_steps_go().await;

    let (yolo2_id, yolo2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(yolo2_req["mode"], "bypassPermissions");
    let before_yolo2_err = seen;
    say_step(stage, control_response_err(&yolo2_id, "yolo denied")).await;

    let extra_mode_rpcs = stage.running().unwrap().reads[before_yolo2_err..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(
        extra_mode_rpcs,
        0,
        "after older auto confirm + newer yolo refusal, agent already runs auto so no restore RPC must be sent: {:?}",
        &stage.running().unwrap().reads[before_yolo2_err..]
    );
    seen = stage.running().unwrap().reads.len();
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "auto",
        "older auto confirm + newer yolo refusal must leave chat and agent on auto: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    let (to_yolo_id, to_yolo_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(to_yolo_req["mode"], "bypassPermissions");
    say_step(stage, control_response_ok(&to_yolo_id)).await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae_wide_id, ae_wide_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_wide_req["mode"], "acceptEdits");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    say(stage, control_response_ok(&ae_wide_id)).await;
    let (auto_after_ae_id, auto_after_ae_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto_after_ae_req["mode"], "auto");
    let before_auto_after_ae_err = seen;
    say_step(
        stage,
        control_response_err(&auto_after_ae_id, "auto denied after accept_edits ok"),
    )
    .await;
    let bypass_sent = stage.running().unwrap().reads[before_auto_after_ae_err..]
        .iter()
        .any(|line| line.contains("bypassPermissions"));
    assert!(
        !bypass_sent,
        "yolo -> accept_edits (ok) -> auto (refused) must not send bypassPermissions: {:?}",
        &stage.running().unwrap().reads[before_auto_after_ae_err..]
    );
    seen = stage.running().unwrap().reads.len();
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "yolo -> accept_edits (ok) -> auto (refused) must land on accept_edits: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    let (narrow_yolo_id, narrow_yolo_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(narrow_yolo_req["mode"], "bypassPermissions");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    say(stage, control_response_ok(&narrow_yolo_id)).await;
    let (back_ae_id, back_ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(back_ae_req["mode"], "acceptEdits");
    let before_back_ae_err = seen;
    say_step(
        stage,
        control_response_err(&back_ae_id, "accept_edits denied after yolo ok"),
    )
    .await;
    let extra_after_back_ae = stage.running().unwrap().reads[before_back_ae_err..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(extra_after_back_ae, 0);
    seen = stage.running().unwrap().reads.len();
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "yolo",
        "accept_edits -> yolo (ok) -> accept_edits (refused) must show yolo matching agent: {tl}"
    );
    assert!(
        tl["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["text"].as_str())
            .any(|t| t.contains("accept_edits denied after yolo ok")),
        "accept_edits -> yolo (ok) -> accept_edits (refused) must show refusal notice: {tl}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae_reset_id, ae_reset_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_reset_req["mode"], "acceptEdits");
    say_step(stage, control_response_ok(&ae_reset_id)).await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (restart_id, restart_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(restart_req["mode"], "auto");
    stage.kill().await;
    stage.again(None).await;
    say_step(
        stage,
        control_response_err(&restart_id, "auto denied after restart"),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "Claude mode_pick.before must survive daemon restart and revert to accept_edits: {tl}"
    );
}

pub async fn attnx_mode_pick_survives_spawn_and_restart(stage: &mut Stage) {
    let models = super::attnx::offers();
    stage.change_world(&json!({
        "secrets": {"attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": models.to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    start(stage).await;
    stage
        .tell(json!({
            "do": "launch",
            "harness": "attnx",
            "reason": "start",
            "model": "anthropic/claude-opus-5-6"
        }))
        .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "attnx", "mode": "accept_edits"}),
    )
    .await;
    let tl_before = timeline(stage).await;
    assert_eq!(
        tl_before["state"]["permission"]["mode"], "accept_edits",
        "before kill: {tl_before}"
    );

    stage.kill().await;
    stage.again(None).await;
    let tl_after = timeline(stage).await;
    assert_eq!(
        tl_after["state"]["permission"]["mode"], "accept_edits",
        "after restart: {tl_after}"
    );

    stage
        .tell(json!({"do": "deliver", "harness": "attnx", "input": "in-0", "text": "hello"}))
        .await;
    fn running_agent(stage: &mut Stage) -> Option<&mut super::Program> {
        stage
            .programs
            .iter_mut()
            .rev()
            .find(|p| !p.is_asked && p.alive && !p.eof)
    }
    while running_agent(stage).is_none() {
        next(stage, "attnx never started").await;
    }
    let mut seen = 0;
    let open_line = loop {
        let reads: Vec<String> = running_agent(stage).unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| m["type"] == "open")
        {
            break msg;
        }
        next(stage, "attnx open never arrived").await;
    };
    let open_free = open_line["setup"]["freeTools"].as_array().unwrap();
    assert!(
        open_free.iter().any(|v| v == "*"),
        "attnx initially spawned in default yolo before mode pick: {open_line}"
    );
    let say_attnx = async |stage: &mut Stage, line: Value| {
        let text = format!("{}\n", json!({"write": format!("{line}\n")}));
        let prog = running_agent(stage).expect("no attnx agent runs");
        prog.says.write_all(text.as_bytes()).await.unwrap();
    };
    say_attnx(
        stage,
        json!({
            "type": "opened",
            "protocol": 1,
            "conversation": 1,
            "models": models
        }),
    )
    .await;
    let first_count = stage.programs.iter().filter(|p| !p.is_asked).count();
    running_agent(stage).unwrap().seen = seen;
    let mut got_accept_edits = false;
    let mut got_submit = false;
    while !got_accept_edits || !got_submit {
        while running_agent(stage).is_none() {
            next(stage, "attnx never restarted").await;
        }
        let is_new = stage.programs.iter().filter(|p| !p.is_asked).count() > first_count;
        let prog = running_agent(stage).unwrap();
        let reads: Vec<String> = prog.reads[prog.seen..].to_vec();
        prog.seen = prog.reads.len();
        for msg in reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
        {
            if is_new && msg["type"] == "open" {
                let free = msg["setup"]["freeTools"].as_array().unwrap();
                assert!(
                    !free.iter().any(|v| v == "*"),
                    "restarted attnx open must carry open accept_edits pick: {msg}"
                );
                got_accept_edits = true;
                say_attnx(
                    stage,
                    json!({
                        "type": "opened",
                        "protocol": 1,
                        "conversation": 1,
                        "models": models
                    }),
                )
                .await;
            }
            if msg["type"] == "configure" {
                let free = msg["setup"]["freeTools"].as_array().unwrap();
                assert!(
                    !free.iter().any(|v| v == "*"),
                    "configure after restart must apply open accept_edits pick: {msg}"
                );
                got_accept_edits = true;
            }
            if msg["type"] == "submit" {
                got_submit = true;
            }
        }
        if !got_accept_edits || !got_submit {
            next(stage, "attnx configure/open and submit never arrived").await;
        }
    }
    say_attnx(
        stage,
        json!({"type": "submission", "request": "in-0", "status": "placed", "entry": 1}),
    )
    .await;
    say_attnx(
        stage,
        json!({"type": "item", "id": "1", "item": {"kind": "user", "request": "in-0", "text": "hello", "images": 0}}),
    )
    .await;
    say_attnx(stage, json!({"type": "position", "after": 1})).await;
    say_attnx(stage, json!({"type": "status", "working": true})).await;
    say_attnx(
        stage,
        json!({"type": "item", "id": "2", "item": {"kind": "assistant", "text": "ok"}}),
    )
    .await;
    say_attnx(
        stage,
        json!({
            "type": "item",
            "id": "3",
            "item": {
                "kind": "end",
                "end": "answered",
                "rounds": 1,
                "milliseconds": 8,
                "usage": {"input": 100, "output": 10},
                "context": {"input": 100, "output": 10}
            }
        }),
    )
    .await;
    say_attnx(stage, json!({"type": "position", "after": 3})).await;
    let before = stage.at().await.expect("daemon died before status");
    say_attnx(stage, json!({"type": "status", "working": false})).await;
    loop {
        let now = stage.at().await.expect("daemon died waiting for status");
        if now.1 > before.1 {
            break;
        }
        next(stage, "daemon never read attnx status").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");

    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "accept_edits", "{tl}");
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");

    tell(
        stage,
        json!({"do": "mode", "harness": "attnx", "mode": "yolo"}),
    )
    .await;
    let cfg_line = loop {
        let prog = running_agent(stage).unwrap();
        let reads: Vec<String> = prog.reads[prog.seen..].to_vec();
        prog.seen = prog.reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| m["type"] == "configure")
        {
            break msg;
        }
        next(stage, "attnx configure never arrived").await;
    };
    assert_eq!(
        cfg_line["setup"]["freeTools"],
        json!(["*"]),
        "yolo configure must enable wildcard freeTools: {cfg_line}"
    );
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");
}

pub async fn claude_two_step_restore_first_step_refusal_stops_retrying(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (s1_id, s1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s1_req["mode"], "acceptEdits");
    say(stage, control_response_ok(&s1_id)).await;
    let (s2_id, s2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s2_req["mode"], "auto");
    say_step(stage, control_response_ok(&s2_id)).await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "auto", "{tl}");

    let prog = stage.running().expect("claude exited early");
    prog.says.write_all(b"{\"exit\":0}\n").await.unwrap();
    while stage.running().is_some() {
        next(stage, "claude never exited").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died after claude exited");

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-1", "text": "again"}))
        .await;
    while stage.running().is_none() {
        next(stage, "claude never restarted").await;
    }
    let mut seen = 0;
    let (init_id, _) = await_control(stage, &mut seen, "initialize").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;

    say(
        stage,
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": init_id,
                "response": {
                    "claude_code_version": "2.1.356",
                    "mcp_servers_applied": true,
                    "commands": [],
                    "models": [
                        {"value": "opus", "displayName": "Opus", "resolvedModel": "claude-opus-5-6"}
                    ],
                    "capabilities": []
                }
            }
        }),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");
    say(stage, control_response_err(&ae_id, "accept_edits denied")).await;

    let (restore_s1_id, restore_s1_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(
        restore_s1_req["mode"], "acceptEdits",
        "closed-pick two-step restore toward auto must start with acceptEdits"
    );
    let after_restore_s1 = seen;
    say_step(
        stage,
        control_response_err(&restore_s1_id, "restore step 1 denied"),
    )
    .await;
    let retries = stage.running().unwrap().reads[after_restore_s1..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(
        retries,
        0,
        "refused first step of a closed-pick two-step restore must record mode_tried and stop retrying: {:?}",
        &stage.running().unwrap().reads[after_restore_s1..]
    );
}

pub async fn claude_mode_pick_conflict_retries_on_confirm_and_before_change(stage: &mut Stage) {
    stage.sees_mode_picks = true;
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");

    stage.holds_mode_picks = true;
    let auto_order = json!({"do": "mode", "harness": "claude", "mode": "auto"});
    let auto_order_id = stage.send(auto_order.clone()).await;
    while stage.held_mode_picks.is_empty() {
        next(stage, "permission_mode(auto) never paused before commit").await;
    }

    let pos_before = stage.position();
    say(stage, control_response_ok(&ae_id)).await;
    while stage.position() <= pos_before {
        next(stage, "ConfirmMode close never committed").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
    stage.lets_mode_picks_go().await;
    let answer = stage
        .answer_to(auto_order_id, &auto_order)
        .await
        .expect("daemon died answering auto pick");
    assert!(answer["err"].is_null(), "unexpected order error: {answer}");

    let (auto_id, auto_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto_req["mode"], "auto");
    let before_auto_err = seen;
    say_step(
        stage,
        control_response_err(&auto_id, "auto denied after confirm race"),
    )
    .await;
    let bypass_sent = stage.running().unwrap().reads[before_auto_err..]
        .iter()
        .any(|line| line.contains("bypassPermissions"));
    assert!(
        !bypass_sent,
        "Conflict retry after ConfirmMode close must not revert to stale yolo: {:?}",
        &stage.running().unwrap().reads[before_auto_err..]
    );
    seen = stage.running().unwrap().reads.len();
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "Conflict retry after ConfirmMode close must revert to accept_edits: {tl}"
    );
    let notices: Vec<&str> = tl["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert!(
        notices
            .iter()
            .any(|t| t.contains("switched from YOLO to Accept edits")),
        "Conflict retry must preserve confirmed YOLO->Accept edits notice instead of overwriting it: {notices:?}"
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    let (yolo_id, yolo_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(yolo_req["mode"], "bypassPermissions");
    say_step(stage, control_response_ok(&yolo_id)).await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    let (ae2_id, ae2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae2_req["mode"], "acceptEdits");
    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;

    stage.holds_mode_picks = true;
    let yolo_order = json!({"do": "mode", "harness": "claude", "mode": "yolo"});
    let yolo_order_id = stage.send(yolo_order.clone()).await;
    while stage.held_mode_picks.is_empty() {
        next(stage, "permission_mode(yolo) never paused before commit").await;
    }

    let pos_before = stage.position();
    say(stage, control_response_ok(&ae2_id)).await;
    while stage.position() <= pos_before {
        next(stage, "older ConfirmMode before update never committed").await;
    }
    let (auto2_id, auto2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(auto2_req["mode"], "auto");
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");

    stage.lets_mode_picks_go().await;
    let answer = stage
        .answer_to(yolo_order_id, &yolo_order)
        .await
        .expect("daemon died answering yolo pick");
    assert!(answer["err"].is_null(), "unexpected order error: {answer}");
    let tl_mid = timeline(stage).await;
    assert!(
        tl_mid["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["text"].as_str())
            .any(|t| t.contains("switched from Accept edits to YOLO")),
        "Conflict retry after Rule 1 updated before must write Accept edits->YOLO instead of cancel-back hiding: {tl_mid}"
    );

    say(stage, control_response_err(&auto2_id, "stale auto2 err")).await;
    let (yolo2_id, yolo2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(yolo2_req["mode"], "bypassPermissions");
    say_step(
        stage,
        control_response_err(&yolo2_id, "yolo denied after before update race"),
    )
    .await;
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "Conflict retry after Rule 1 updated before must revert to accept_edits: {tl}"
    );
}

pub async fn acp_older_confirm_then_unoffered_newer_mode_in_same_step(stage: &mut Stage) {
    start(stage).await;
    stage
        .tell(json!({"do": "launch", "harness": "opencode", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "opencode", "input": "in-0", "text": "hello"}))
        .await;
    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }
    let mut seen = 0;
    let config_options = |mode: &str, offer_build: bool| {
        let mut opts = vec![json!({"value": "accept-edits", "name": "Accept edits"})];
        if offer_build {
            opts.push(json!({"value": "build", "name": "Build"}));
        }
        json!([
            {
                "category": "mode",
                "id": "mode",
                "name": "Mode",
                "currentValue": mode,
                "options": opts
            },
            {
                "category": "model",
                "id": "model",
                "name": "Model",
                "currentValue": "m1",
                "options": [{"value": "m1", "name": "M1"}]
            }
        ])
    };
    let mut prompt_done = false;
    while !prompt_done {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {
                                "sessionId": "oc-same-step-1",
                                "configOptions": config_options("build", true)
                            }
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
                                "sessionId": "oc-same-step-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": "ok"}
                                }
                            }
                        }),
                    )
                    .await;
                    say_step(
                        stage,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                    )
                    .await;
                    prompt_done = true;
                }
                _ => {}
            }
        }
        if !prompt_done {
            next(stage, "opencode initial prompt never arrived").await;
        }
    }

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    let first_mode_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            assert_eq!(msg["params"]["value"], "accept-edits");
            break msg["id"].clone();
        }
        next(stage, "never saw accept-edits mode RPC").await;
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;

    say_step(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": first_mode_rpc,
            "result": {"configOptions": config_options("accept-edits", false)}
        }),
    )
    .await;

    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "older accept_edits confirm + same-step unoffered yolo refusal must revert to accept_edits, not stale yolo: {tl}"
    );
}

pub async fn claude_closed_pick_restore_step1_confirm_races_new_pick(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (s1_id, s1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s1_req["mode"], "acceptEdits");
    say(stage, control_response_ok(&s1_id)).await;
    let (s2_id, s2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s2_req["mode"], "auto");
    say_step(stage, control_response_ok(&s2_id)).await;

    let prog = stage.running().expect("claude exited early");
    prog.says.write_all(b"{\"exit\":0}\n").await.unwrap();
    while stage.running().is_some() {
        next(stage, "claude never exited").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died after claude exited");

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-1", "text": "again"}))
        .await;
    while stage.running().is_none() {
        next(stage, "claude never restarted").await;
    }
    let mut seen = 0;
    let (init_id, _) = await_control(stage, &mut seen, "initialize").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;

    say(
        stage,
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": init_id,
                "response": {
                    "claude_code_version": "2.1.356",
                    "mcp_servers_applied": true,
                    "commands": [],
                    "models": [
                        {"value": "opus", "displayName": "Opus", "resolvedModel": "claude-opus-5-6"}
                    ],
                    "capabilities": []
                }
            }
        }),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");
    say(stage, control_response_err(&ae_id, "accept_edits denied")).await;

    let (restore_s1_id, restore_s1_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(restore_s1_req["mode"], "acceptEdits");
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");

    stage.holds_steps = true;
    say(stage, control_response_ok(&restore_s1_id)).await;
    while stage.held_steps.is_empty() {
        next(
            stage,
            "closed-pick step 1 confirm never paused at committing",
        )
        .await;
    }

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    stage.lets_steps_go().await;

    let (auto_step2_or_yolo_id, next_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    let yolo_id = if next_req["mode"] == "auto" {
        say(
            stage,
            control_response_err(&auto_step2_or_yolo_id, "stale restore step 2"),
        )
        .await;
        let (id, req) = await_control(stage, &mut seen, "set_permission_mode").await;
        assert_eq!(req["mode"], "bypassPermissions");
        id
    } else {
        assert_eq!(next_req["mode"], "bypassPermissions");
        auto_step2_or_yolo_id
    };

    let before_yolo_err = seen;
    say_step(
        stage,
        control_response_err(&yolo_id, "yolo denied after closed-pick step1 race"),
    )
    .await;
    let extra_rpcs = stage.running().unwrap().reads[before_yolo_err..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(
        extra_rpcs,
        0,
        "after closed-pick step 1 accept_edits confirmed + yolo refused, agent already runs acceptEdits: {:?}",
        &stage.running().unwrap().reads[before_yolo_err..]
    );
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["pick_failure"]["kind"], "mode_failed", "{tl}");
    assert_eq!(
        tl["state"]["permission"]["mode"], "accept_edits",
        "closed-pick step 1 accept_edits confirm racing new yolo pick must update before to accept_edits, not auto: {tl}"
    );
}

fn unread_texts(stage: &Stage) -> Vec<String> {
    stage
        .steps
        .iter()
        .flat_map(|step| step.said.iter())
        .chain(stage.step.said.iter())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| v[0] == "unread")
        .flat_map(|v| v[2].as_array().cloned().unwrap_or_default())
        .filter_map(|m| m["text"].as_str().map(str::to_owned))
        .collect()
}

fn acp_config_options(mode: &str, offered_modes: &[(&str, &str)]) -> Value {
    let mut options = Vec::new();
    if !offered_modes.is_empty() {
        let mode_opts: Vec<Value> = offered_modes
            .iter()
            .map(|(value, name)| json!({"value": value, "name": name}))
            .collect();
        options.push(json!({
            "category": "mode",
            "id": "mode",
            "name": "Mode",
            "currentValue": mode,
            "options": mode_opts
        }));
    }
    options.push(json!({
        "category": "model",
        "id": "model",
        "name": "Model",
        "currentValue": "m1",
        "options": [{"value": "m1", "name": "M1"}]
    }));
    Value::Array(options)
}

async fn drive_acp_until_mode_rpc(
    stage: &mut Stage,
    seen: &mut usize,
    session_id: &str,
    config_options: Value,
) -> Value {
    loop {
        let reads: Vec<String> = stage.running().unwrap().reads[*seen..].to_vec();
        *seen += reads.len();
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
                                "agentInfo": {"name": stage.harness, "version": "1"}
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
                            "result": {
                                "sessionId": session_id,
                                "configOptions": config_options
                            }
                        }),
                    )
                    .await;
                }
                "session/load" | "session/resume" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"configOptions": config_options}
                        }),
                    )
                    .await;
                }
                "session/set_config_option" if msg["params"]["configId"] == "mode" => {
                    return msg;
                }
                "session/prompt" | "session/steering" => {
                    panic!("prompt reached agent before startup mode settled: {msg}");
                }
                _ => {}
            }
        }
        next(stage, "never saw startup ACP mode RPC").await;
    }
}

async fn wait_agent_stopped_and_rested(stage: &mut Stage) {
    let pos_before_exit = stage.position();
    while stage.running().is_some() || stage.position() <= pos_before_exit {
        next(stage, "agent never exited after startup mode failure").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
}

fn assert_no_prompts_sent(reads: &[String]) {
    let prompts: Vec<&String> = reads
        .iter()
        .filter(|line| line.contains("session/prompt") || line.contains("session/steering"))
        .collect();
    assert!(
        prompts.is_empty(),
        "agent must read no prompt or steer in wider mode: {prompts:?}"
    );
}

fn assert_single_not_started(
    stage: &Stage,
    tl: &Value,
    expected_mode: &str,
    expected_detail: &str,
) {
    assert_eq!(tl["state"]["permission"]["mode"], expected_mode, "{tl}");
    assert!(
        tl["state"]["pick_failure"].is_null(),
        "startup wider-mode failure must not set pick_failure beside NotStarted: {tl}"
    );
    let rows = tl["rows"].as_array().expect("timeline rows");
    let mode_notices: Vec<&Value> = rows
        .iter()
        .filter(|row| {
            row["_tag"] == "notice"
                && row["event"] == "info"
                && row["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("did not switch"))
        })
        .collect();
    assert!(
        mode_notices.is_empty(),
        "startup wider-mode failure must add no mode notice beside NotStarted: {mode_notices:?}"
    );
    let end = rows
        .iter()
        .rev()
        .find(|row| row["_tag"] == "end")
        .expect("missing end row");
    assert_eq!(end["failure"]["kind"], "not_started", "{end}");
    assert_eq!(end["failure"]["text"], "The agent did not start.", "{end}");
    assert_eq!(end["failure"]["details"], expected_detail, "{end}");
    let raw_end = stage.newest("end");
    assert_eq!(raw_end["outcome"], "failed", "{raw_end}");
    assert_eq!(raw_end["not_started"], true, "{raw_end}");
}

async fn drive_acp_startup_refusal(
    stage: &mut Stage,
    prev_programs: usize,
    session_id: &str,
    config_options: Value,
    expected_mode_value: &str,
    error_message: &str,
) {
    while stage.programs.len() <= prev_programs || stage.running().is_none() {
        next(stage, "acp agent never started").await;
    }
    let mut seen = 0;
    let mode_msg = drive_acp_until_mode_rpc(stage, &mut seen, session_id, config_options).await;
    assert_eq!(
        mode_msg["params"]["value"], expected_mode_value,
        "{mode_msg}"
    );
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": mode_msg["id"],
            "error": {"code": -32602, "message": error_message}
        }),
    )
    .await;
    wait_agent_stopped_and_rested(stage).await;
    assert_no_prompts_sent(&stage.programs[prev_programs].reads);
}

async fn drive_acp_immediate_answer(
    stage: &mut Stage,
    prev_programs: usize,
    session_id: &str,
    config_options: Value,
    expected_prompt_substring: &str,
    expect_no_mode_rpc: bool,
) {
    while stage.programs.len() <= prev_programs || stage.running().is_none() {
        next(stage, "acp agent never started").await;
    }
    let mut seen = 0;
    let mut answered = false;
    while !answered {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                                "agentInfo": {"name": stage.harness, "version": "1"}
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
                            "result": {
                                "sessionId": session_id,
                                "configOptions": config_options
                            }
                        }),
                    )
                    .await;
                }
                "session/load" | "session/resume" => {
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"configOptions": config_options}
                        }),
                    )
                    .await;
                }
                "session/set_config_option" if msg["params"]["configId"] == "mode" => {
                    if expect_no_mode_rpc {
                        panic!("unexpected mode RPC: {msg}");
                    }
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32602, "message": "mode refused"}
                        }),
                    )
                    .await;
                }
                "session/prompt" => {
                    let prompt_text = msg["params"]["prompt"].to_string();
                    assert!(
                        prompt_text.contains(expected_prompt_substring),
                        "expected {expected_prompt_substring:?} in prompt: {msg}"
                    );
                    say(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": session_id,
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "messageId": format!("msg_{id}"),
                                    "content": {"type": "text", "text": "done"}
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
                    answered = true;
                }
                _ => {}
            }
        }
        if !answered {
            next(stage, "acp prompt never arrived").await;
        }
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died before resting");
}

pub async fn acp_opencode_wider_mode_refusal_fails_start_and_recovers_on_yolo(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "do work"}),
    )
    .await;
    tell(
        stage,
        json!({
            "do": "deliver",
            "harness": "opencode",
            "input": "in-attn-1",
            "voice": "attn",
            "from": {"id": "ag-1", "name": "Agent"},
            "text": "waiting attn"
        }),
    )
    .await;

    let opts = acp_config_options(
        "build",
        &[("build", "Build"), ("accept-edits", "Accept edits")],
    );
    drive_acp_startup_refusal(
        stage,
        0,
        "oc-1",
        opts.clone(),
        "accept-edits",
        "accept_edits denied",
    )
    .await;

    assert_eq!(
        stage.programs.len(),
        1,
        "failed start with waiting attn message must not retry by itself"
    );
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: acp: error -32602: accept_edits denied",
    );
    assert_eq!(
        unread_texts(stage),
        vec!["do work".to_string()],
        "only the person's unread words come back to the message box"
    );

    let b2 = stage
        .tell(json!({
            "do": "deliver",
            "harness": "opencode",
            "input": "in-attn-b2",
            "voice": "attn",
            "from": {"id": "ag-1", "name": "Agent"},
            "text": "b2 follow up"
        }))
        .await
        .expect("daemon died on b2 deliver");
    assert_eq!(
        b2["gives"][0], 0,
        "B2: attn message after failed start must be deferred, not run wider: {b2}"
    );
    assert_eq!(stage.programs.len(), 1, "B2 must not start an agent");

    stage.kill().await;
    stage.again(None).await;
    tell(
        stage,
        json!({
            "do": "deliver",
            "harness": "opencode",
            "input": "in-attn-b2-restart",
            "voice": "attn",
            "from": {"id": "ag-1", "name": "Agent"},
            "text": "b2 after restart"
        }),
    )
    .await;
    drive_acp_startup_refusal(
        stage,
        1,
        "oc-2",
        opts.clone(),
        "accept-edits",
        "still denied",
    )
    .await;
    assert_eq!(stage.programs.len(), 2);

    tell(
        stage,
        json!({"do": "compact", "harness": "opencode", "input": "in-compact"}),
    )
    .await;
    drive_acp_startup_refusal(
        stage,
        2,
        "oc-3",
        opts.clone(),
        "accept-edits",
        "compact denied",
    )
    .await;
    assert_eq!(stage.programs.len(), 3);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: acp: error -32602: compact denied",
    );

    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-2", "text": "try again"}),
    )
    .await;
    drive_acp_startup_refusal(
        stage,
        3,
        "oc-4",
        opts.clone(),
        "accept-edits",
        "denied again",
    )
    .await;
    assert_eq!(stage.programs.len(), 4);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: acp: error -32602: denied again",
    );
    assert_eq!(
        unread_texts(stage),
        vec!["do work".to_string(), "try again".to_string()]
    );

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-3", "text": "run in yolo"}),
    )
    .await;
    let ends_before = rows_of(stage, "end");
    drive_acp_immediate_answer(stage, 4, "oc-5", opts, "run in yolo", true).await;
    while rows_of(stage, "end") <= ends_before {
        next(stage, "yolo turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
}

pub async fn acp_codex_wider_mode_refusal_fails_start_and_recovers_on_auto(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "codex", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-1", "text": "edit file"}),
    )
    .await;

    let opts = acp_config_options(
        "agent",
        &[("workspace-write", "Workspace write"), ("agent", "Agent")],
    );
    drive_acp_startup_refusal(
        stage,
        0,
        "cx-1",
        opts.clone(),
        "workspace-write",
        "sandbox denied",
    )
    .await;
    assert_eq!(stage.programs.len(), 1);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "Codex did not switch to Accept edits: acp: error -32602: sandbox denied",
    );
    assert_eq!(unread_texts(stage), vec!["edit file".to_string()]);

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-2", "text": "ok auto"}),
    )
    .await;
    let ends_before = rows_of(stage, "end");
    drive_acp_immediate_answer(stage, 1, "cx-2", opts, "ok auto", true).await;
    while rows_of(stage, "end") <= ends_before {
        next(stage, "codex auto turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "auto", "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
}

pub async fn acp_opencode_unoffered_mode_at_start_fails_start(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "try unoffered"}),
    )
    .await;

    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }
    let opts = acp_config_options("build", &[("build", "Build")]);
    let mut seen = 0;
    let mut sent_session = false;
    while !sent_session {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {"sessionId": "oc-unoff", "configOptions": opts}
                        }),
                    )
                    .await;
                    sent_session = true;
                }
                _ => {}
            }
        }
        if !sent_session {
            next(stage, "never saw session/new").await;
        }
    }
    wait_agent_stopped_and_rested(stage).await;
    assert_eq!(stage.programs.len(), 1);
    assert_no_prompts_sent(&stage.programs[0].reads);
    assert!(
        !stage.programs[0]
            .reads
            .iter()
            .any(|line| line.contains("session/set_config_option")),
        "unoffered mode must not send set_config_option: {:?}",
        stage.programs[0].reads
    );
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: it offers no such mode",
    );
    assert_eq!(unread_texts(stage), vec!["try unoffered".to_string()]);
}

pub async fn acp_mode_picked_twice_during_start_still_fails_wider_start(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "b5 work"}),
    )
    .await;
    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }
    let opts = acp_config_options(
        "build",
        &[("build", "Build"), ("accept-edits", "Accept edits")],
    );
    let mut seen = 0;
    let first_rpc = drive_acp_until_mode_rpc(stage, &mut seen, "oc-b5", opts).await;
    assert_eq!(first_rpc["params"]["value"], "accept-edits");

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;

    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": first_rpc["id"],
            "error": {"code": -32602, "message": "stale denied"}
        }),
    )
    .await;

    let second_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            break msg;
        }
        next(stage, "never saw second startup mode RPC after cancel-back").await;
    };
    assert_eq!(second_rpc["params"]["value"], "accept-edits");

    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": second_rpc["id"],
            "error": {"code": -32602, "message": "still denied"}
        }),
    )
    .await;
    wait_agent_stopped_and_rested(stage).await;
    assert_eq!(stage.programs.len(), 1);
    assert_no_prompts_sent(&stage.programs[0].reads);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: acp: error -32602: still denied",
    );
    assert_eq!(unread_texts(stage), vec!["b5 work".to_string()]);
}

pub async fn acp_beside_note_cannot_run_in_wider_mode(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-0", "text": "first turn"}),
    )
    .await;

    let opts_ok = acp_config_options(
        "accept-edits",
        &[("build", "Build"), ("accept-edits", "Accept edits")],
    );
    drive_acp_immediate_answer(stage, 0, "oc-note", opts_ok, "first turn", true).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "first turn never ended").await;
    }
    let mut seen = stage.running().unwrap().reads.len();
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-0b", "text": "second turn"}),
    )
    .await;
    let prompt_id = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| m["method"] == "session/prompt")
        {
            break msg["id"].clone();
        }
        next(stage, "second turn prompt never arrived").await;
    };
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "oc-note",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": format!("msg_{prompt_id}"),
                    "content": {"type": "text", "text": "done 2"}
                }
            }
        }),
    )
    .await;
    say(
        stage,
        json!({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "end_turn"}}),
    )
    .await;
    while rows_of(stage, "end") < 2 {
        next(stage, "second turn never ended").await;
    }
    let pos_before_exit = stage.position();
    stage.exit(0, "").await;
    while stage.running().is_some() || stage.position() <= pos_before_exit {
        next(stage, "first agent never exited").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died after first agent exit");

    let opts_wider = acp_config_options(
        "build",
        &[("build", "Build"), ("accept-edits", "Accept edits")],
    );
    let note_a = stage.begin(json!({"do": "note", "place": "in-0"})).await;
    drive_acp_startup_refusal(
        stage,
        1,
        "oc-note",
        opts_wider.clone(),
        "accept-edits",
        "denied for note",
    )
    .await;
    let ans_a = stage
        .answer_to(note_a, &json!("note B1a"))
        .await
        .expect("daemon died on note B1a");
    assert!(
        ans_a["err"].as_str().is_some_and(|e| {
            e.contains(
                "OpenCode did not switch to Accept edits: acp: error -32602: denied for note",
            )
        }),
        "B1a note must fail with startup mode refusal: {ans_a}"
    );
    assert_eq!(stage.programs.len(), 2);

    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "blocked"}),
    )
    .await;
    drive_acp_startup_refusal(
        stage,
        2,
        "oc-note",
        opts_wider.clone(),
        "accept-edits",
        "denied for msg",
    )
    .await;

    let note_b = stage.begin(json!({"do": "note", "place": "in-0"})).await;
    drive_acp_startup_refusal(
        stage,
        3,
        "oc-note",
        opts_wider,
        "accept-edits",
        "denied after failure",
    )
    .await;
    let ans_b = stage
        .answer_to(note_b, &json!("note B1b"))
        .await
        .expect("daemon died on note B1b");
    assert!(
        ans_b["err"].as_str().is_some_and(|e| {
            e.contains(
                "OpenCode did not switch to Accept edits: acp: error -32602: denied after failure",
            )
        }),
        "B1b note must fail with startup mode refusal: {ans_b}"
    );
    assert_eq!(stage.programs.len(), 4);
}

pub async fn acp_agy_unknown_default_mode_starts_immediately(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "agy", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "agy", "input": "in-1", "text": "hello agy"}),
    )
    .await;
    let opts = acp_config_options(
        "default",
        &[("default", "Default"), ("accept-edits", "Accept edits")],
    );
    drive_acp_immediate_answer(stage, 0, "agy-1", opts, "hello agy", false).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "agy turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
    assert!(unread_texts(stage).is_empty());
}

pub async fn acp_opencode_without_mode_option_starts_immediately(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "hello no mode"}),
    )
    .await;
    let opts = acp_config_options("", &[]);
    drive_acp_immediate_answer(stage, 0, "oc-nomode", opts, "hello no mode", true).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "opencode turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
    assert!(unread_texts(stage).is_empty());
}

pub async fn acp_codex_narrower_mode_under_auto_starts_immediately(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "codex", "reason": "start", "mode": "auto"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-1", "text": "hello narrow"}),
    )
    .await;
    let opts = acp_config_options(
        "workspace-write",
        &[("workspace-write", "Workspace write"), ("agent", "Agent")],
    );
    drive_acp_immediate_answer(stage, 0, "cx-narrow", opts, "hello narrow", false).await;
    while rows_of(stage, "end") == 0 {
        next(stage, "codex turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert!(tl["state"]["pick_failure"].is_null(), "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
    assert!(unread_texts(stage).is_empty());
}

pub async fn claude_closed_pick_wider_refusal_keeps_open_turn_and_steer(stage: &mut Stage) {
    let mut seen = 0;
    await_claude_ready(stage, &mut seen, "claude-opus-5-6").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "auto"}),
    )
    .await;
    let (s1_id, s1_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s1_req["mode"], "acceptEdits");
    say(stage, control_response_ok(&s1_id)).await;
    let (s2_id, s2_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(s2_req["mode"], "auto");
    say_step(stage, control_response_ok(&s2_id)).await;

    let prog = stage.running().expect("claude exited early");
    prog.says.write_all(b"{\"exit\":0}\n").await.unwrap();
    while stage.running().is_some() {
        next(stage, "claude never exited").await;
    }
    let pos = stage.position();
    assert!(stage.rests(pos).await, "daemon died after claude exited");

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "yolo"}),
    )
    .await;
    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "in-1", "text": "open turn"}))
        .await;
    while stage.running().is_none() {
        next(stage, "claude never restarted").await;
    }
    let mut seen = 0;
    let (init_id, _) = await_control(stage, &mut seen, "initialize").await;

    tell(
        stage,
        json!({"do": "mode", "harness": "claude", "mode": "accept_edits"}),
    )
    .await;
    say(
        stage,
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": init_id,
                "response": {
                    "claude_code_version": "2.1.356",
                    "mcp_servers_applied": true,
                    "commands": [],
                    "models": [
                        {"value": "opus", "displayName": "Opus", "resolvedModel": "claude-opus-5-6"}
                    ],
                    "capabilities": []
                }
            }
        }),
    )
    .await;
    let (ae_id, ae_req) = await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(ae_req["mode"], "acceptEdits");
    say(stage, control_response_err(&ae_id, "accept_edits denied")).await;

    let (restore_s1_id, restore_s1_req) =
        await_control(stage, &mut seen, "set_permission_mode").await;
    assert_eq!(restore_s1_req["mode"], "acceptEdits");

    loop {
        let reads = &stage.running().unwrap().reads;
        if reads.iter().any(|line| line.contains("open turn")) {
            break;
        }
        next(stage, "claude never read open turn").await;
    }
    say(stage, claude_state("running")).await;
    tell(
        stage,
        json!({
            "do": "deliver",
            "harness": "claude",
            "input": "in-steer",
            "turn": "steer",
            "text": "keep steering"
        }),
    )
    .await;
    loop {
        let reads = &stage.running().unwrap().reads;
        if reads.iter().any(|line| line.contains("keep steering")) {
            break;
        }
        next(stage, "claude never read steer").await;
    }

    let after_restore = stage.running().unwrap().reads.len();
    say_step(
        stage,
        control_response_err(&restore_s1_id, "restore step 1 denied"),
    )
    .await;

    assert!(
        stage.running().is_some(),
        "B4: running Claude must not be ended on closed-pick restore refusal"
    );
    let retries = stage.running().unwrap().reads[after_restore..]
        .iter()
        .filter(|line| line.contains("set_permission_mode"))
        .count();
    assert_eq!(retries, 0, "must not retry after closed-pick refusal");
    let tl = timeline(stage).await;
    assert_eq!(
        tl["state"]["permission"]["mode"], "yolo",
        "B4: chat must show last confirmed mode (yolo): {tl}"
    );
    assert_eq!(
        tl["state"]["pick_failure"]["kind"], "mode_failed",
        "B4: chat must show mode_failed: {tl}"
    );
    assert!(
        unread_texts(stage).is_empty(),
        "B4: closed-pick refusal during open turn must hold and return nothing: {:?}",
        unread_texts(stage)
    );

    say(stage, claude_assistant("claude-opus-5-6", "m-b4", "ok")).await;
    say_step(stage, claude_ok_result("ok")).await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "claude", "input": "in-after", "text": "next turn"}),
    )
    .await;
    loop {
        let reads = &stage.running().unwrap().reads;
        if reads.iter().any(|line| line.contains("next turn")) {
            break;
        }
        next(stage, "B4: follow-up message must not be held").await;
    }
}

pub async fn acp_idle_narrower_pick_fails_wider_start_and_stays_narrower(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "yolo"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "delete temp files"}),
    )
    .await;

    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }
    let opts = acp_config_options("build", &[("build", "Build")]);
    let mut seen = 0;
    let mut sent_session = false;
    while !sent_session {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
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
                            "result": {"sessionId": "oc-r1a", "configOptions": opts}
                        }),
                    )
                    .await;
                    sent_session = true;
                }
                _ => {}
            }
        }
        if !sent_session {
            next(stage, "never saw session/new").await;
        }
    }
    wait_agent_stopped_and_rested(stage).await;
    assert_eq!(stage.programs.len(), 1);
    assert_no_prompts_sent(&stage.programs[0].reads);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: it offers no such mode",
    );
    assert!(
        tl["rows"].as_array().unwrap().iter().any(|row| {
            row["_tag"] == "notice"
                && row["event"] == "info"
                && row["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("switched from YOLO to Accept edits"))
        }),
        "switch notice must remain visible when keeping Accept edits: {tl}"
    );
    assert_eq!(unread_texts(stage), vec!["delete temp files".to_string()]);

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "yolo"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-2", "text": "run in yolo"}),
    )
    .await;
    let ends_before = rows_of(stage, "end");
    drive_acp_immediate_answer(stage, 1, "oc-r1a-2", opts, "run in yolo", true).await;
    while rows_of(stage, "end") <= ends_before {
        next(stage, "yolo recovery turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "yolo", "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
}

pub async fn acp_codex_idle_narrower_pick_fails_wider_start_and_stays_narrower(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "codex", "reason": "start", "mode": "auto"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-1", "text": "edit main.rs"}),
    )
    .await;

    let opts = acp_config_options(
        "agent",
        &[("workspace-write", "Workspace write"), ("agent", "Agent")],
    );
    drive_acp_startup_refusal(
        stage,
        0,
        "cx-r1c",
        opts.clone(),
        "workspace-write",
        "sandbox denied",
    )
    .await;
    assert_eq!(stage.programs.len(), 1);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "Codex did not switch to Accept edits: acp: error -32602: sandbox denied",
    );
    assert_eq!(unread_texts(stage), vec!["edit main.rs".to_string()]);

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-2", "text": "ok auto"}),
    )
    .await;
    let ends_before = rows_of(stage, "end");
    drive_acp_immediate_answer(stage, 1, "cx-r1c-2", opts, "ok auto", true).await;
    while rows_of(stage, "end") <= ends_before {
        next(stage, "codex auto recovery turn never ended").await;
    }
    let tl = timeline(stage).await;
    assert_eq!(tl["state"]["permission"]["mode"], "auto", "{tl}");
    assert_eq!(
        stage.newest("end")["outcome"],
        "answered",
        "{}",
        stage.newest("end")
    );
}

pub async fn acp_mid_start_narrower_pick_fails_wider_start_and_stays_narrower(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "opencode", "reason": "start", "mode": "yolo"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "opencode", "input": "in-1", "text": "run ls"}),
    )
    .await;
    while stage.running().is_none() {
        next(stage, "opencode never started").await;
    }

    let opts = acp_config_options("build", &[("build", "Build")]);
    let mut seen = 0;
    let session_new_id = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        let mut found = None;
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
                    found = Some(id);
                }
                _ => {}
            }
        }
        if let Some(id) = found {
            break id;
        }
        next(stage, "never saw session/new").await;
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "opencode", "mode": "accept_edits"}),
    )
    .await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": session_new_id,
            "result": {"sessionId": "oc-r1d", "configOptions": opts}
        }),
    )
    .await;

    wait_agent_stopped_and_rested(stage).await;
    assert_eq!(stage.programs.len(), 1);
    assert_no_prompts_sent(&stage.programs[0].reads);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "accept_edits",
        "OpenCode did not switch to Accept edits: it offers no such mode",
    );
    assert_eq!(unread_texts(stage), vec!["run ls".to_string()]);
}

pub async fn acp_codex_open_pick_to_yolo_fails_when_agent_starts_in_auto(stage: &mut Stage) {
    start(stage).await;
    tell(
        stage,
        json!({"do": "launch", "harness": "codex", "reason": "start", "mode": "accept_edits"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "deliver", "harness": "codex", "input": "in-1", "text": "codex work"}),
    )
    .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }

    let opts = acp_config_options(
        "agent",
        &[("workspace-write", "Workspace write"), ("agent", "Agent")],
    );
    let mut seen = 0;
    let session_new_id = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        let mut found = None;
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
                    found = Some(id);
                }
                _ => {}
            }
        }
        if let Some(id) = found {
            break id;
        }
        next(stage, "never saw codex session/new").await;
    };

    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "auto"}),
    )
    .await;
    tell(
        stage,
        json!({"do": "mode", "harness": "codex", "mode": "yolo"}),
    )
    .await;
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": session_new_id,
            "result": {"sessionId": "cx-p3", "configOptions": opts}
        }),
    )
    .await;

    let mode_rpc = loop {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        seen += reads.len();
        if let Some(msg) = reads
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|m| {
                m["method"] == "session/set_config_option" && m["params"]["configId"] == "mode"
            })
        {
            break msg;
        }
        next(stage, "never saw codex workspace-write RPC").await;
    };
    assert_eq!(mode_rpc["params"]["value"], "workspace-write", "{mode_rpc}");
    say(
        stage,
        json!({
            "jsonrpc": "2.0",
            "id": mode_rpc["id"],
            "error": {"code": -32602, "message": "sandbox denied"}
        }),
    )
    .await;

    wait_agent_stopped_and_rested(stage).await;
    assert_eq!(stage.programs.len(), 1);
    assert_no_prompts_sent(&stage.programs[0].reads);
    let tl = timeline(stage).await;
    assert_single_not_started(
        stage,
        &tl,
        "yolo",
        "Codex did not switch to YOLO: acp: error -32602: sandbox denied",
    );
    assert_eq!(unread_texts(stage), vec!["codex work".to_string()]);
}
