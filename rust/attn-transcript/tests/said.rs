#![expect(clippy::unwrap_used, reason = "integration test helpers")]
#![expect(
    clippy::disallowed_methods,
    reason = "test code writes the transcripts it reads"
)]

use attn_rt::files::here;
use attn_transcript::transcript::{Event, EventKind, Format, PageOptions, read_page};
use serde_json::{Value, json};

const SECRET: &str = "hunter2hunter2";

fn claude(role: &str, content: Value, marks: Value) -> Value {
    let mut line = json!({
        "type": role,
        "timestamp": "2026-12-31T12:00:00Z",
        "message": {"role": role, "content": content},
    });
    let marks = marks.as_object().unwrap().clone();
    line.as_object_mut().unwrap().extend(marks);
    line
}

fn queued(mode: &str, origin: &str, prompt: &str) -> Value {
    json!({
        "type": "attachment",
        "timestamp": "2026-12-31T12:00:00Z",
        "attachment": {
            "type": "queued_command",
            "commandMode": mode,
            "origin": {"kind": origin},
            "prompt": prompt,
        },
    })
}

fn codex(kind: &str, payload: Value) -> Value {
    json!({"timestamp": "2026-12-31T12:00:00Z", "type": kind, "payload": payload})
}

fn read(lines: &[Value], format: Format, forward: bool, limit: usize) -> Vec<Event> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("transcript.jsonl");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&path, text).unwrap();
    let (mut events, mut cursor) = (Vec::new(), String::new());
    loop {
        let options = PageOptions {
            forward,
            cursor: &cursor,
            limit,
            said: true,
            ..PageOptions::default()
        };
        let page = here(|fs| read_page(fs, path.to_str().unwrap(), format, options)).unwrap();
        events.extend(page.events);
        let (next, ends) = match forward {
            true => (page.next_cursor, page.at_end),
            false => (page.before_cursor, page.at_start),
        };
        if ends {
            break;
        }
        cursor = next;
    }
    if !forward {
        events.reverse();
    }
    events
}

fn says(lines: &[Value], format: Format, expected: &[(EventKind, &str)]) {
    for forward in [true, false] {
        for limit in [1, 2, 200] {
            let events = read(lines, format, forward, limit);
            let said: Vec<_> = events.iter().map(|e| (e.kind, e.text.as_str())).collect();
            assert_eq!(said, expected, "forward {forward}, pages of {limit}");
        }
    }
}

#[test]
fn a_claude_transcript_says_the_words_of_the_user_and_the_agent_alone() {
    let none = || json!({});
    let text = |text: &str| json!([{"type": "text", "text": text}]);
    let lines = [
        claude(
            "user",
            json!(format!("log in with password={SECRET}")),
            none(),
        ),
        claude(
            "assistant",
            json!([{"type": "thinking", "thinking": "hm"}]),
            none(),
        ),
        claude(
            "assistant",
            json!([
                {"type": "text", "text": "on it"},
                {"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "ls"}},
            ]),
            none(),
        ),
        claude(
            "user",
            json!([{"type": "tool_result", "tool_use_id": "t", "content": "printed"}]),
            none(),
        ),
        queued("prompt", "human", "also the tests"),
        queued("prompt", "peer", "from another agent"),
        queued("task-notification", "task-notification", "a task ended"),
        claude("user", json!("a reminder"), json!({"isMeta": true})),
        claude(
            "assistant",
            text("a subagent"),
            json!({"isSidechain": true}),
        ),
        claude(
            "user",
            json!("a summary"),
            json!({"isCompactSummary": true}),
        ),
        claude(
            "user",
            json!("<local-command-stdout>shown</local-command-stdout>"),
            none(),
        ),
        claude("user", text("[Request interrupted by user]"), none()),
        claude(
            "user",
            text("[Request interrupted by user for tool use]"),
            none(),
        ),
        claude("assistant", text("done"), none()),
    ];
    says(
        &lines,
        Format::Claude,
        &[
            (EventKind::User, "log in with password=[REDACTED]"),
            (EventKind::Assistant, "on it"),
            (EventKind::User, "also the tests"),
            (EventKind::Assistant, "done"),
        ],
    );
}

#[test]
fn a_codex_transcript_says_the_words_of_the_user_and_the_agent_alone() {
    let message = |role: &str, kind: &str, text: &str| {
        let content = json!([{"type": kind, "text": text}]);
        codex(
            "response_item",
            json!({"type": "message", "role": role, "content": content}),
        )
    };
    let lines = [
        codex("session_meta", json!({"id": "c"})),
        message("user", "input_text", &format!("token={SECRET}")),
        codex(
            "event_msg",
            json!({"type": "user_message", "message": format!("token={SECRET}")}),
        ),
        codex(
            "event_msg",
            json!({"type": "agent_reasoning", "text": "hm"}),
        ),
        codex(
            "response_item",
            json!({"type": "function_call", "name": "shell", "arguments": "{}", "call_id": "t"}),
        ),
        codex(
            "response_item",
            json!({"type": "function_call_output", "call_id": "t", "output": "printed"}),
        ),
        codex("compacted", json!({"message": "a summary"})),
        codex(
            "event_msg",
            json!({"type": "agent_message", "message": "done"}),
        ),
        message("assistant", "output_text", "done"),
    ];
    says(
        &lines,
        Format::Codex,
        &[
            (EventKind::User, "token=[REDACTED]"),
            (EventKind::Assistant, "done"),
        ],
    );
}
