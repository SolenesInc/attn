use attn_adapters::chatdef::ServerTool;
use attn_claude_sdk::claudesdk::User;
use attn_harness::chatlog::{Add, Call, CallInput, CallStatus, Change, Data, Diff, ToolKind};
use attn_rt::gojson::{Raw, from_json};

use super::effects::{Fx, read};
use super::text::Block;
use crate::chat::{bound, call_id, description, diff, subject};

fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" => ToolKind::EXECUTE,
        "Read" => ToolKind::READ,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ToolKind::EDIT,
        "Grep" | "Glob" | "LS" | "WebSearch" => ToolKind::SEARCH,
        "WebFetch" => ToolKind::FETCH,
        "Agent" | "Task" => ToolKind::AGENT,
        "TodoWrite" | "EnterPlanMode" | "ExitPlanMode" => ToolKind::PLAN,
        _ => ToolKind::OTHER,
    }
}

fn new_call(name: &str, started: i64, parent: &str) -> Call {
    let named = ServerTool::named(name);
    let (server, title) = named.map(|of| (of.server, of.tool)).unwrap_or_default();
    Call {
        tool: tool_kind(name),
        name: name.into(),
        server,
        title,
        status: CallStatus::RUNNING,
        started,
        parent: parent.into(),
        ..Call::default()
    }
}

from_json! {
    struct EditInput {
        old_string: String,
        new_string: String,
        content: String,
    }

    pub(super) struct Told {
        | pub(super) content,
    }

    struct ToolResult {
        #[serde(rename = "type")]
        kind: String,
        tool_use_id: String,
        is_error: bool,
        |
        content,
    }
}

fn diff_of(name: &str, input: &str) -> Option<Diff> {
    let input: EditInput = read(input)?;
    match name {
        "Edit" => Some(diff(&input.old_string, &input.new_string)),
        "Write" => Some(diff("", &input.content)),
        _ => None,
    }
}

/// The text of a file without the line numbers that Claude Code's Read puts before each line, and the first number. The
/// text as it is, and 0, when its lines are not all numbered in order.
fn strip_read_lines(raw: &str) -> (String, i64) {
    stripped(raw).unwrap_or_else(|| (raw.into(), 0))
}

fn stripped(raw: &str) -> Option<(String, i64)> {
    let text = raw.replace("\r\n", "\n");
    let (numbered, ends_line) = match text.strip_suffix('\n') {
        Some(numbered) => (numbered, true),
        None => (&text[..], false),
    };
    let mut lines = Vec::new();
    let (mut first, mut expected) = (0, 0);
    for line in numbered.split('\n') {
        let line = line.trim_start_matches(' ');
        let digits = line
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(line.len());
        let (number, rest) = line.split_at(digits);
        let number = number.parse::<i64>().ok().filter(|number| *number > 0)?;
        let code = rest.strip_prefix('→').or_else(|| rest.strip_prefix('\t'))?;
        if first == 0 {
            (first, expected) = (number, number);
        }
        if number != expected {
            return None;
        }
        expected = expected.checked_add(1)?;
        lines.push(code);
    }
    if ends_line {
        lines.push("");
    }
    Some((lines.join("\n"), first))
}

fn result_text(content: &Raw) -> String {
    if let Some(text) = content.read::<String>() {
        return text;
    }
    let blocks = content.list::<Block>().unwrap_or_default();
    let texts = blocks.iter().filter(|block| block.kind == "text");
    texts.map(|block| &block.text[..]).collect()
}

impl Fx<'_> {
    pub(super) async fn call_started(&mut self, id: &str, name: &str) {
        if !id.is_empty() && self.call(id).await.is_none() {
            let call = new_call(name, self.at(), "");
            self.put_call(id, call, false);
        }
    }

    pub(super) async fn call_input(&mut self, id: &str, name: &str, input: &str, parent: &str) {
        if id.is_empty() {
            return;
        }
        let known = self.call(id).await;
        let is_known = known.is_some();
        let mut call = known.unwrap_or_else(|| new_call(name, self.at(), parent));
        if !input.is_empty() && input != "{}" {
            call.diff = diff_of(name, input);
            call.subject = subject(input);
            if call.tool == ToolKind::EXECUTE {
                call.title = description(input);
            }
            call.input = CallInput::new(input);
        }
        self.put_call(id, call, is_known);
    }

    pub(super) async fn tool_results(&mut self, user: &User) {
        let message = user.message.as_ref().map_or("", |message| message.get());
        let told: Option<Told> = read(message);
        let results = told.and_then(|told| told.content.list::<ToolResult>());
        for result in results.unwrap_or_default() {
            if result.kind != "tool_result" {
                continue;
            }
            let Some(mut call) = self.call(&result.tool_use_id).await else {
                continue;
            };
            if !call.task.is_empty() {
                continue;
            }
            let was_running = call.status == CallStatus::RUNNING;
            call.ended = self.at();
            call.status = match result.is_error {
                true => CallStatus::FAILED,
                false => CallStatus::DONE,
            };
            let text = result_text(&result.content);
            let (text, first_line) = match call.tool == ToolKind::READ && !result.is_error {
                true => strip_read_lines(&text),
                false => (text, 0),
            };
            call.output = bound(&text, call.tool == ToolKind::EXECUTE);
            call.output.first_line = first_line;
            self.put_call(&result.tool_use_id, call.clone(), true);
            if was_running && !result.is_error {
                self.m.chat.report_tool(&call).await;
            }
        }
    }

    /// The call as the chat shows it. None also when the log cannot be read, which fails the step.
    pub(super) async fn call(&mut self, tool_use: &str) -> Option<Call> {
        let id = call_id(&self.m.agent, tool_use);
        let found = self.m.tail.call(&self.m.chat, &id).await;
        found.unwrap_or_else(|err| {
            self.fail(err);
            None
        })
    }

    pub(super) fn put_call(&mut self, tool_use: &str, call: Call, known: bool) {
        let id = call_id(&self.m.agent, tool_use);
        self.m.tail.put_call(&id, call.clone());
        let data = Data::Call(Box::new(call));
        self.st.change(match known {
            true => Change::Set { id, data },
            false => Change::Add(Add { id, data }),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::strip_read_lines;

    #[test]
    fn a_read_shows_the_file_without_its_line_numbers() {
        for (read, shown, first) in [
            ("     1→fn main() {\n     2→}\n", "fn main() {\n}\n", 1),
            ("7\ta\n8\t\n", "a\n\n", 7),
            ("7\ta", "a", 7),
            ("1\ta\r\n2\tb\r\n", "a\nb\n", 1),
            ("1\ta\n3\tb\n", "1\ta\n3\tb\n", 0),
            ("0\ta\n", "0\ta\n", 0),
            ("no number", "no number", 0),
            ("1 a", "1 a", 0),
            ("", "", 0),
            ("\n", "\n", 0),
            ("99999999999999999999\ta", "99999999999999999999\ta", 0),
        ] {
            assert_eq!(strip_read_lines(read), (shown.into(), first), "{read:?}");
        }
    }
}
