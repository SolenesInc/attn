use std::collections::BTreeMap;

use attn_harness::chatlog::{Call, CallStatus, Diff, Output};
use attn_harness::timeline::SUBJECT_WIDTH;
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

pub(crate) fn passed_to(call: &Call) -> &str {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one reader for the code of each protocol"
    )]
    call.input.in_words_of_agent()
}

pub fn subject(input: &str) -> String {
    first_text(input, &SUBJECT_KEYS)
}

/// What the agent said the call with this input does.
pub fn description(input: &str) -> String {
    first_text(input, &DESCRIPTION_KEYS)
}

/// The first text of the input under one of the keys that is not empty.
pub fn first_text(input: &str, keys: &[&str]) -> String {
    let args: BTreeMap<String, Raw> = gojson::read(input.as_bytes()).unwrap_or_default();
    let texts = keys.iter().filter_map(|key| {
        let said = args.get(*key)?.text();
        serde_json::from_str::<String>(said).ok()
    });
    texts
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// The first line that says something, cut to the width of a subject.
pub fn first_line(text: &str) -> String {
    let mut lines = text.lines().map(str::trim);
    let line = lines.find(|line| !line.is_empty()).unwrap_or_default();
    match line.chars().nth(SUBJECT_WIDTH) {
        Some(_) => line.chars().take(SUBJECT_WIDTH - 1).chain(['…']).collect(),
        None => line.into(),
    }
}

pub fn command_label(call: &Call) -> String {
    match first_line(&call.title) {
        title if title.is_empty() => first_line(&call.subject),
        title => title,
    }
}

/// What a chat says when work that ran in the background ended.
pub fn ended_in_background(status: &CallStatus, what: &str) -> String {
    let how = match () {
        () if *status == CallStatus::DONE => "Finished",
        () if *status == CallStatus::INTERRUPTED => "Stopped",
        () => "Failed",
    };
    format!("{how} in the background: {what}")
}

#[cfg(test)]
mod tests {
    use attn_harness::chatlog::Call;
    use attn_harness::timeline::SUBJECT_WIDTH;

    use super::command_label;

    #[test]
    fn a_command_label_picks_one_clipped_line_from_title_or_subject() {
        let exact_ascii = "a".repeat(SUBJECT_WIDTH);
        let long_ascii = "a".repeat(SUBJECT_WIDTH + 5);
        let clipped_ascii = format!("{}…", "a".repeat(SUBJECT_WIDTH - 1));
        let exact_utf8 = "é".repeat(SUBJECT_WIDTH);
        let long_utf8 = format!("{}éé", "a".repeat(SUBJECT_WIDTH - 1));
        let clipped_utf8 = format!("{}…", "a".repeat(SUBJECT_WIDTH - 1));
        let long_emoji = "🔥".repeat(SUBJECT_WIDTH + 1);
        let clipped_emoji = format!("{}…", "🔥".repeat(SUBJECT_WIDTH - 1));

        for (title, subject, want) in [
            ("Run targeted tests", "cargo test", "Run targeted tests"),
            (
                "\n  Run targeted tests  \nsecond line",
                "cargo test",
                "Run targeted tests",
            ),
            ("  \n\t ", "cargo test", "cargo test"),
            ("", "cargo test --locked", "cargo test --locked"),
            ("", "\n  \n  cat <<'EOF'\nhello\nEOF\n", "cat <<'EOF'"),
            ("", &exact_ascii, &exact_ascii),
            ("", &long_ascii, &clipped_ascii),
            ("", &exact_utf8, &exact_utf8),
            ("", &long_utf8, &clipped_utf8),
            (&long_emoji, "ignored", &clipped_emoji),
            ("", "", ""),
            (" \n ", "\r\n\t", ""),
        ] {
            let call = Call {
                title: title.into(),
                subject: subject.into(),
                ..Call::default()
            };
            assert_eq!(
                command_label(&call),
                want,
                "title={title:?} subject={subject:?}"
            );
        }
    }
}
