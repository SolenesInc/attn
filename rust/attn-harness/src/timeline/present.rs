use attn_protocol::{ChatCallCommand, ChatCallDiff, ChatCallOutput};

use super::nonzero;
use crate::chatlog::{CallStatus, Diff, Output, ToolKind};

// Of 132,956 calls in 400 Claude Code sessions, 83% of commands, paths and patterns are this long or shorter; a row draws one
// line of it either way.
/// The characters of a subject or summary a row carries.
pub const SUBJECT_WIDTH: usize = 240;
// Of 7,387 edits in those sessions the largest changed 375 lines and 99% changed 62 or fewer.
/// The lines of a diff a row carries.
pub const DIFF_LINES: usize = 200;
// Of 2,741 errors in those sessions 95% fit.
/// What a failed call shows at least.
pub const ERROR_CHARS: usize = 4096;
// 81 of the 88 commands one Claude Code chat ran on 2026-12-22 are this long or shorter.
/// The characters of a command a row carries when its subject cuts it.
pub const COMMAND_CHARS: usize = 4096;

/// The characters of a call's output a row carries, by kind. An edit shows its diff and a plan nothing.
// Of 58,656 commands in those sessions 94.6% print 4,096 characters or fewer; of 71,538 other results 80.5% fit 1,024.
pub fn output_chars(kind: &ToolKind) -> usize {
    match kind.as_str() {
        "execute" => 4096,
        "read" | "search" | "fetch" | "agent" | "other" => 1024,
        _ => 0,
    }
}

pub(super) fn one_line(text: &str) -> String {
    let line = text.split('\n').next().unwrap_or_default();
    match line.chars().nth(SUBJECT_WIDTH) {
        Some(_) => line.chars().take(SUBJECT_WIDTH - 1).chain(['…']).collect(),
        None => line.into(),
    }
}

pub(super) fn optional(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

pub(super) fn truthy(yes: bool) -> Option<bool> {
    yes.then_some(true)
}

pub(super) fn present_command(
    kind: &ToolKind,
    whole: &str,
    subject: &str,
) -> Option<ChatCallCommand> {
    if *kind != ToolKind::EXECUTE || whole == subject {
        return None;
    }
    Some(ChatCallCommand {
        text: whole[..whole.floor_char_boundary(COMMAND_CHARS)].into(),
        truncated: truthy(whole.len() > COMMAND_CHARS),
    })
}

pub(super) fn present_output(
    kind: &ToolKind,
    output: &Output,
    status: &CallStatus,
) -> Option<ChatCallOutput> {
    let mut limit = output_chars(kind);
    if *status == CallStatus::RUNNING && limit == 0 {
        limit = output_chars(&ToolKind::OTHER);
    }
    if *status == CallStatus::FAILED {
        limit = limit.max(ERROR_CHARS);
    }
    let whole = output.text.replace("\r\n", "\n");
    let whole = whole.trim_end_matches('\n');
    if limit == 0 || whole.is_empty() {
        return None;
    }
    let cut = whole.len() > limit;
    if cut && *kind == ToolKind::EXECUTE {
        let end = &whole[whole.ceil_char_boundary(whole.len() - limit)..];
        return Some(ChatCallOutput {
            text: end.split_once('\n').map_or(end, |(_, lines)| lines).into(),
            truncated: Some(true),
            first_line: None,
        });
    }
    Some(ChatCallOutput {
        text: whole[..whole.floor_char_boundary(limit)].into(),
        truncated: truthy(cut || output.truncated),
        first_line: nonzero(output.first_line),
    })
}

pub(super) fn present_diff(diff: &Diff) -> ChatCallDiff {
    let mut ends = diff.patch.match_indices('\n');
    let cut = ends.nth(DIFF_LINES - 1).map(|(end, _)| end);
    ChatCallDiff {
        added: diff.added,
        removed: diff.removed,
        patch: diff.patch[..cut.unwrap_or(diff.patch.len())].into(),
        truncated: truthy(diff.truncated || cut.is_some()),
    }
}
