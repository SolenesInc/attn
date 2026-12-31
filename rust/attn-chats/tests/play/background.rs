//! Signal-driven plays for background command notices, live background labels, and bash descriptions.

use attn_harness::timeline::SUBJECT_WIDTH;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::attnx::{Attnx, offers};
use super::{STUCK, Stage};

fn rows_of(stage: &Stage, kind: &str) -> i64 {
    let count = "SELECT count(*) FROM entry WHERE kind = ?";
    (stage.db())
        .query_row(count, [kind], |row| row.get(0))
        .unwrap()
}

fn background_notice_rows(stage: &Stage) -> i64 {
    let count = "SELECT count(*) FROM entry WHERE kind = 'notice' AND json_extract(data, '$.event') = 'background'";
    (stage.db()).query_row(count, [], |row| row.get(0)).unwrap()
}

fn background_count(stage: &Stage) -> usize {
    let raw: String = (stage.db())
        .query_row("SELECT background FROM chat", [], |row| row.get(0))
        .unwrap();
    if raw.is_empty() {
        return 0;
    }
    serde_json::from_str::<Vec<Value>>(&raw).unwrap().len()
}

fn background_notices(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .filter(|row| row["_tag"] == "notice" && row["event"] == "background")
        .map(|row| row["text"].as_str().unwrap().to_string())
        .collect()
}

struct AttnxPlay<'a> {
    stage: &'a mut Stage,
    attnx: Attnx,
    inputs: usize,
}

impl AttnxPlay<'_> {
    async fn launched(stage: &mut Stage) -> AttnxPlay<'_> {
        stage.sees_rests = true;
        stage.change_world(&json!({
            "secrets": {"attnx.openai_key": "sk-openai"},
            "binaries": {
                "models --all": {"output": offers().to_string()},
                "account": {"output": r#"{"chatgpt":null}"#},
            },
        }));
        stage.again(None).await;
        let launch = json!({
            "do": "launch",
            "harness": "attnx",
            "reason": "start",
            "model": "openai/gpt-6.1-terra",
            "yolo": true,
        });
        stage.tell(launch).await;
        AttnxPlay {
            stage,
            attnx: Attnx::default(),
            inputs: 0,
        }
    }

    async fn deliver(&mut self) {
        self.inputs += 1;
        let deliver = json!({
            "do": "deliver",
            "harness": "attnx",
            "input": format!("input-{}", self.inputs),
            "text": "go on",
        });
        self.stage.tell(deliver).await;
    }

    async fn flush(&mut self) {
        let lines = self.attnx.said_since();
        if lines.is_empty() {
            return;
        }
        let said = format!("{}\n", json!({"write": lines}));
        let program = self.stage.running().expect("no attnx runs");
        program.says.write_all(said.as_bytes()).await.unwrap();
    }

    async fn until(&mut self, else_says: &str, is_there: impl Fn(&AttnxPlay) -> bool) {
        loop {
            for line in self.stage.new_reads() {
                assert!(self.attnx.hears(&line), "attnx ended at {line}");
            }
            self.flush().await;
            if is_there(self) {
                return;
            }
            let event = tokio::time::timeout(STUCK, self.stage.events.recv()).await;
            let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", self.stage.log));
            self.stage.take(event.unwrap()).await;
        }
    }

    async fn rows(&mut self) -> Vec<Value> {
        let answer = self
            .stage
            .tell(json!({"do": "rows", "harness": "attnx"}))
            .await
            .unwrap();
        answer["gives"]["rows"].as_array().unwrap().clone()
    }

    async fn timeline(&mut self) -> Value {
        let answer = self
            .stage
            .tell(json!({"do": "timeline", "harness": "attnx"}))
            .await
            .unwrap();
        answer["gives"][0][0]["timeline"].clone()
    }

    fn rows_of(&self, kind: &str) -> i64 {
        rows_of(self.stage, kind)
    }

    fn background_count(&self) -> usize {
        background_count(self.stage)
    }

    fn saved_after(&self) -> i64 {
        let raw: String = (self.stage.db())
            .query_row("SELECT agent_config FROM chat", [], |row| row.get(0))
            .unwrap();
        serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|config| config["after"].as_i64())
            .unwrap_or_default()
    }
}

pub async fn attnx(stage: &mut Stage) {
    let mut play = AttnxPlay::launched(stage).await;

    play.deliver().await;
    play.until("turn 1 never began", |play| {
        play.attnx.works() && play.rows_of("user") == 1
    })
    .await;

    let described_cmd = "set -e\ncargo test --locked\necho ok";
    let raw_cmd = "\n  \n  cat <<'EOF'\nline 2\nEOF";
    let id_described = play.attnx.run_in_background(json!({
        "command": described_cmd,
        "description": "Run targeted tests",
        "background": true,
    }));
    let id_raw = play.attnx.run_in_background(json!({
        "command": raw_cmd,
        "background": true,
    }));
    play.until(
        "turn 1 calls and background tasks never committed",
        |play| play.rows_of("call") == 2 && play.background_count() == 2,
    )
    .await;

    let timeline = play.timeline().await;
    let calls: Vec<_> = timeline["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["_tag"] == "call")
        .collect();
    assert_eq!(calls.len(), 2, "{timeline}");
    assert_eq!(calls[0]["summary"], "Run targeted tests", "{calls:?}");
    assert_eq!(calls[0]["subject"], "set -e", "{calls:?}");
    assert_eq!(calls[0]["command"]["text"], described_cmd, "{calls:?}");
    assert!(calls[1]["summary"].is_null(), "{calls:?}");
    assert_eq!(calls[1]["command"]["text"], raw_cmd, "{calls:?}");

    let tasks: Vec<_> = timeline["state"]["background"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["description"].as_str().unwrap())
        .collect();
    assert_eq!(tasks, ["Run targeted tests", "cat <<'EOF'"], "{timeline}");

    play.attnx.finish_background(&id_described, "done");
    play.attnx.finish_background(&id_raw, "failed");
    play.attnx.says_text("Mid-turn finished.");
    play.attnx.end("answered");
    play.until("turn 1 never ended", |play| {
        play.rows_of("end") == 1 && play.background_count() == 0
    })
    .await;
    let rows = play.rows().await;
    assert!(
        background_notices(&rows).is_empty(),
        "mid-turn completions emitted notices: {rows:?}"
    );

    play.deliver().await;
    play.until("turn 2 never began", |play| {
        play.attnx.works() && play.rows_of("user") == 2
    })
    .await;
    let long_prefix = "x".repeat(SUBJECT_WIDTH - 1);
    let long_cmd = format!("\n  {long_prefix}éé\nsecond line");
    let id_wake_described = play.attnx.run_in_background(json!({
        "command": "set -e\ncargo build --release",
        "description": "\n  Build release  \nextra details",
        "background": true,
    }));
    let id_wake_clipped = play.attnx.run_in_background(json!({
        "command": long_cmd,
        "background": true,
    }));
    play.attnx.says_text("Started.");
    play.attnx.end("answered");
    play.until("turn 2 never ended", |play| {
        play.rows_of("end") == 2 && play.background_count() == 2
    })
    .await;

    play.attnx.finish_background(&id_wake_described, "done");
    play.attnx.says_text("Handled release.");
    play.attnx.end("answered");
    play.until("wake-up 1 never ended", |play| play.rows_of("end") == 3)
        .await;

    play.attnx.finish_background(&id_wake_clipped, "failed");
    play.attnx.says_text("Handled failure.");
    play.attnx.end("answered");
    play.until("wake-up 2 never ended", |play| {
        play.rows_of("end") == 4 && play.background_count() == 0
    })
    .await;

    let want_clipped = format!("Failed in the background: {long_prefix}…");
    let rows = play.rows().await;
    assert_eq!(
        background_notices(&rows),
        ["Finished in the background: Build release", &want_clipped],
        "{rows:?}"
    );

    play.deliver().await;
    play.until("turn 3 never began", |play| {
        play.attnx.works() && play.rows_of("user") == 3
    })
    .await;
    play.attnx.run_in_background(json!({
        "command": "set -e\nnpm run dev",
        "description": "Watch dev server",
        "background": true,
    }));
    play.attnx.run_in_background(json!({
        "command": "\n  python3 -c '\nprint(1)\n'",
        "background": true,
    }));
    play.until("turn 3 background tasks never committed", |play| {
        play.rows_of("call") == 6 && play.background_count() == 2
    })
    .await;

    let started = play.stage.started();
    play.attnx.recover_after_exit();
    let died = format!("{}\n{}\n", json!({"stderr": "boom"}), json!({"exit": 1}));
    let program = play.stage.running().expect("no attnx runs");
    program.says.write_all(died.as_bytes()).await.unwrap();

    play.until(
        "crash exit never interrupted background tasks and replayed recovery",
        |play| {
            play.stage.started() > started
                && play.stage.ends == 0
                && background_notice_rows(play.stage) == 4
                && play.background_count() == 0
                && play.saved_after() == play.attnx.position()
        },
    )
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");

    let rows = play.rows().await;
    assert_eq!(
        background_notices(&rows),
        [
            "Finished in the background: Build release",
            &want_clipped,
            "Stopped in the background: Watch dev server",
            "Stopped in the background: python3 -c '",
        ],
        "{rows:?}"
    );
}

pub async fn attnx_restarted_mid_run(stage: &mut Stage) {
    let mut play = AttnxPlay::launched(stage).await;
    play.deliver().await;
    play.until("the turn never began", |play| {
        play.attnx.works() && play.rows_of("user") == 1
    })
    .await;
    let command = play.attnx.run_in_background(json!({
        "command": "cargo test",
        "background": true,
    }));
    play.until("the command never went to the background", |play| {
        play.background_count() == 1
    })
    .await;

    play.stage.again(None).await;
    play.attnx.finish_background(&command, "done");
    play.attnx.says_text("The tests pass.");
    play.attnx.end("answered");
    play.until("the turn never ended", |play| {
        play.rows_of("end") == 1 && play.background_count() == 0
    })
    .await;
    let rows = play.rows().await;
    assert!(background_notices(&rows).is_empty(), "{rows:?}");
}

pub async fn attnx_ended_before_run_starts(stage: &mut Stage) {
    let mut play = AttnxPlay::launched(stage).await;
    play.deliver().await;
    play.until("turn 1 never began", |play| {
        play.attnx.works() && play.rows_of("user") == 1
    })
    .await;
    let command = play.attnx.run_in_background(json!({
        "command": "cargo test",
        "description": "Run tests",
        "background": true,
    }));
    play.attnx.says_text("Started.");
    play.attnx.end("answered");
    play.until("turn 1 never ended with background running", |play| {
        play.rows_of("end") == 1 && play.background_count() == 1
    })
    .await;

    play.deliver().await;
    let mut pending_reads = Vec::new();
    loop {
        pending_reads.extend(play.stage.new_reads());
        let sent = pending_reads.iter().any(|line| line["type"] == "submit");
        if sent && play.rows_of("user") == 2 {
            break;
        }
        let event = tokio::time::timeout(STUCK, play.stage.events.recv()).await;
        let event =
            event.unwrap_or_else(|_| panic!("turn 2 submit never arrived: {:?}", play.stage.log));
        play.stage.take(event.unwrap()).await;
    }

    play.attnx.finish_background(&command, "done");
    play.attnx.says_text("The tests pass.");
    play.attnx.end("answered");
    for line in pending_reads {
        assert!(play.attnx.hears(&line), "attnx ended at {line}");
    }
    play.attnx.says_text("Answered.");
    play.attnx.end("answered");
    play.until("turn 2 never ended", |play| {
        play.rows_of("end") == 2 && play.background_count() == 0
    })
    .await;
    let rows = play.rows().await;
    assert_eq!(
        background_notices(&rows),
        ["Finished in the background: Run tests"],
        "{rows:?}"
    );
}

pub async fn claude_labels(stage: &mut Stage) {
    stage.sees_rests = true;
    stage.replies = Some(|line| match line["type"].as_str() {
        Some("control_request") => Some(json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": line["request_id"],
                "response": {
                    "mcp_servers_applied": true,
                    "session_state": "idle",
                },
            },
        })),
        _ => None,
    });
    stage.again(None).await;
    stage
        .tell(json!({"do": "launch", "harness": "claude", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "claude", "input": "first", "text": "run bg"}))
        .await;

    let wait_until = async |stage: &mut Stage, else_says: &str, is_there: fn(&Stage) -> bool| {
        while !is_there(stage) {
            let event = tokio::time::timeout(STUCK, stage.events.recv()).await;
            let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", stage.log));
            stage.take(event.unwrap()).await;
        }
    };

    wait_until(stage, "claude never read the prompt", |stage| {
        stage
            .step
            .read
            .iter()
            .any(|line| line.contains("\"type\":\"user\""))
    })
    .await;

    let write_lines = async |stage: &mut Stage, lines: &[Value]| {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let said = format!("{}\n", json!({"write": text}));
        let program = stage.running().expect("no claude runs");
        program.says.write_all(said.as_bytes()).await.unwrap();
    };

    let script = "cd ~/projects/shop\nland > /tmp/land.log 2>&1\ntail -30 /tmp/land.log";
    let turn_lines = [
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "running",
            "sdk_host_only": true,
            "session_id": "s1",
        }),
        json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-6"}),
        json!({
            "type": "assistant",
            "session_id": "s1",
            "message": {
                "id": "m1",
                "role": "assistant",
                "model": "claude-opus-5-6",
                "content": [
                    {
                        "type": "tool_use",
                        "id": "toolu_no_desc",
                        "name": "Bash",
                        "input": {
                            "command": "\n  set -euo pipefail\n  cargo test\n",
                            "run_in_background": true,
                        },
                    },
                    {
                        "type": "tool_use",
                        "id": "toolu_with_desc",
                        "name": "Bash",
                        "input": {
                            "command": "set -e\ncargo build",
                            "description": "\n  Build daemon  \nextra line",
                            "run_in_background": true,
                        },
                    },
                    {
                        "type": "tool_use",
                        "id": "toolu_script",
                        "name": "Bash",
                        "input": {"command": script, "run_in_background": true},
                    },
                ],
            },
        }),
        json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "session_id": "s1",
            "tasks": [
                {"task_id": "task_1", "task_type": "local_bash", "description": "", "start_time": 1},
                {"task_id": "task_2", "task_type": "local_bash", "description": "", "start_time": 2},
                {"task_id": "task_3", "task_type": "local_bash", "description": script, "start_time": 3},
            ],
        }),
        json!({
            "type": "system",
            "subtype": "task_started",
            "session_id": "s1",
            "task_id": "task_1",
            "tool_use_id": "toolu_no_desc",
            "description": "",
            "is_backgrounded": true,
            "task_type": "local_bash",
        }),
        json!({
            "type": "system",
            "subtype": "task_started",
            "session_id": "s1",
            "task_id": "task_2",
            "tool_use_id": "toolu_with_desc",
            "description": "",
            "is_backgrounded": true,
            "task_type": "local_bash",
        }),
        json!({
            "type": "system",
            "subtype": "task_started",
            "session_id": "s1",
            "task_id": "task_3",
            "tool_use_id": "toolu_script",
            "description": script,
            "is_backgrounded": true,
            "task_type": "local_bash",
        }),
        json!({
            "type": "user",
            "session_id": "s1",
            "message": {
                "role": "user",
                "content": [
                    {"type": "tool_result", "tool_use_id": "toolu_no_desc", "content": "running"},
                    {"type": "tool_result", "tool_use_id": "toolu_with_desc", "content": "running"},
                    {"type": "tool_result", "tool_use_id": "toolu_script", "content": "running"},
                ],
            },
        }),
        json!({
            "type": "assistant",
            "session_id": "s1",
            "message": {
                "id": "m2",
                "role": "assistant",
                "model": "claude-opus-5-6",
                "content": [{"type": "text", "text": "Started."}],
            },
        }),
        json!({
            "type": "result",
            "subtype": "success",
            "session_id": "s1",
            "is_error": false,
            "result": "Started.",
        }),
        json!({
            "type": "system",
            "subtype": "session_state_changed",
            "state": "idle",
            "sdk_host_only": true,
            "session_id": "s1",
        }),
    ];
    write_lines(stage, &turn_lines).await;
    wait_until(stage, "turn never ended", |stage| {
        rows_of(stage, "end") == 1 && background_count(stage) == 3
    })
    .await;

    let answer = stage
        .tell(json!({"do": "timeline", "harness": "claude"}))
        .await
        .unwrap();
    let state = &answer["gives"][0][0]["timeline"]["state"];
    assert_eq!(
        state["background"][2]["description"], "cd ~/projects/shop",
        "{state}"
    );

    let idle_lines = [
        json!({
            "type": "system",
            "subtype": "task_updated",
            "session_id": "s1",
            "task_id": "task_1",
            "patch": {"status": "completed", "end_time": 10},
        }),
        json!({
            "type": "system",
            "subtype": "task_notification",
            "session_id": "s1",
            "task_id": "task_1",
            "tool_use_id": "toolu_no_desc",
            "status": "completed",
            "summary": "raw fallback summary",
        }),
        json!({
            "type": "system",
            "subtype": "task_updated",
            "session_id": "s1",
            "task_id": "task_2",
            "patch": {"status": "failed", "end_time": 11},
        }),
        json!({
            "type": "system",
            "subtype": "task_notification",
            "session_id": "s1",
            "task_id": "task_2",
            "tool_use_id": "toolu_with_desc",
            "status": "failed",
            "summary": "raw fallback summary",
        }),
        json!({
            "type": "system",
            "subtype": "task_notification",
            "session_id": "s1",
            "task_id": "task_3",
            "tool_use_id": "toolu_script",
            "status": "stopped",
            "summary": "raw fallback summary",
        }),
        json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "session_id": "s1",
            "tasks": [],
        }),
    ];
    write_lines(stage, &idle_lines).await;
    wait_until(stage, "background notices never committed", |stage| {
        rows_of(stage, "notice") == 3 && background_count(stage) == 0
    })
    .await;

    let answer = stage
        .tell(json!({"do": "rows", "harness": "claude"}))
        .await
        .unwrap();
    let rows = answer["gives"]["rows"].as_array().unwrap();
    assert_eq!(
        background_notices(rows),
        [
            "Finished in the background: set -euo pipefail",
            "Failed in the background: Build daemon",
            "Stopped in the background: cd ~/projects/shop"
        ],
        "{rows:?}"
    );
}
