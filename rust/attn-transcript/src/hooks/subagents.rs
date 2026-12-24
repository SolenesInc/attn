use attn_rt::golang;
use serde_json::json;

use super::{Hook, HookEntry, Hooks};

// Claude Code 2.1.354 passes on a hook's additionalContext whole up to 10,000 UTF-16 units, and swaps a longer one for a file path and a preview.
const ADDITIONAL_CONTEXT_UNITS: usize = 10_000;

const SUBAGENTS_WITHOUT_THE_PARENTS_PROMPT: &str = "^(?!fork$)";

const ESCAPED_DOLLAR: &str = concat!(r"\", "u0024");

/// Hooks that tell each subagent what the session was told at launch. None without anything to tell.
pub fn for_subagents(launch_map: &str) -> Hooks {
    if launch_map.is_empty() {
        return Hooks::new();
    }
    let blocks = blocks_of_whole_lines(launch_map, ADDITIONAL_CONTEXT_UNITS).into_iter();
    let hooks = blocks.map(|block| {
        let said = json!({"hookEventName": "SubagentStart", "additionalContext": block});
        let output = golang::json(&json!({ "hookSpecificOutput": said })).unwrap_or_default();
        Hook {
            kind: "command".into(),
            command: "printf".into(),
            args: vec!["%s".into(), without_placeholders(&output)],
        }
    });
    let entry = HookEntry {
        matcher: SUBAGENTS_WITHOUT_THE_PARENTS_PROMPT.into(),
        hooks: hooks.collect(),
    };
    Hooks::from([("SubagentStart".to_string(), vec![entry])])
}

// Claude Code 2.1.354 expands ${CLAUDE_PROJECT_DIR} in a hook's args, and drops a hook whose args name ${CLAUDE_PLUGIN_ROOT} or ${CLAUDE_PLUGIN_DATA}.
fn without_placeholders(output: &str) -> String {
    output.replace('$', ESCAPED_DOLLAR)
}

fn blocks_of_whole_lines(text: &str, limit: usize) -> Vec<&str> {
    let mut blocks = Vec::new();
    let (mut start, mut end, mut units) = (0, 0, 0);
    for line in text.split_inclusive('\n') {
        let size = line.encode_utf16().count();
        if end > start && units + size > limit {
            blocks.push(&text[start..end]);
            (start, units) = (end, 0);
        }
        end += line.len();
        units += size;
    }
    blocks.push(&text[start..end]);
    blocks
}
