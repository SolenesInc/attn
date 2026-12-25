use std::collections::BTreeMap;

use attn_harness::RawJson;
use attn_harness::chatlog::{Diff, Output};
use attn_rt::gojson::{self, Raw};

/// The characters of a call's output that a call entry keeps: the most that timeline::output_chars gives. 94.6% of 58,656
/// Claude Code commands print 4,096 characters or fewer.
pub(super) const OUTPUT_MAX: usize = 4096;

/// The lines of a diff that a call entry keeps: timeline::DIFF_LINES, past the 62 lines 99% of 7,387 Claude Code edits
/// changed.
const PATCH_LINES: usize = 200;

/// The start of the text, or its end for one whose newest part matters.
pub fn bound(text: &str, tail: bool) -> Output {
    let chars = text.chars().count();
    if chars <= OUTPUT_MAX {
        return Output {
            text: text.into(),
            ..Output::default()
        };
    }
    let kept = match tail {
        true => text.chars().skip(chars - OUTPUT_MAX).collect(),
        false => text.chars().take(OUTPUT_MAX).collect(),
    };
    Output {
        text: kept,
        truncated: true,
        ..Output::default()
    }
}

pub fn diff(old: &str, new: &str) -> Diff {
    let lines = |text: &str, mark: &str| -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }
        let whole = text.strip_suffix('\n').unwrap_or(text);
        whole
            .split('\n')
            .map(|line| [mark, line].concat())
            .collect()
    };
    patch(&[lines(old, "-"), lines(new, "+")].concat())
}

/// The diff whose lines start with "-", "+" or " ".
pub fn patch<T: AsRef<str>>(lines: &[T]) -> Diff {
    let starting = |mark: char| {
        let marked = lines.iter().filter(|line| line.as_ref().starts_with(mark));
        marked.count() as i64
    };
    let kept: Vec<&str> = lines.iter().take(PATCH_LINES).map(T::as_ref).collect();
    Diff {
        added: starting('+'),
        removed: starting('-'),
        patch: kept.join("\n"),
        truncated: lines.len() > PATCH_LINES,
    }
}

const SUBJECT_KEYS: [&str; 9] = [
    "command",
    "CommandLine",
    "file_path",
    "notebook_path",
    "path",
    "pattern",
    "url",
    "query",
    "description",
];
const DESCRIPTION_KEYS: [&str; 2] = ["description", "toolSummary"];

pub fn subject(input: &RawJson) -> String {
    first_text(input, &SUBJECT_KEYS)
}

/// What the agent said the call with this input does.
pub fn description(input: &RawJson) -> String {
    first_text(input, &DESCRIPTION_KEYS)
}

/// The first text of the input under one of the keys that is not empty.
pub fn first_text(input: &RawJson, keys: &[&str]) -> String {
    let args: BTreeMap<String, Raw> = gojson::read(input.text().as_bytes()).unwrap_or_default();
    let texts = keys.iter().filter_map(|key| {
        let said = args.get(*key)?.text();
        serde_json::from_str::<String>(said).ok()
    });
    texts
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// The server and the tool that a call's name names.
pub fn parse_mcp_name(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}
