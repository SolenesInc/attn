//! Each row of a chat as its tile draws it, from the fields Sigma's timeline gives the row.

use attn_client::{Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{
    CallLine, CallMark, DiffSign, Kept, call_detail, chat_notice, chat_row, person_said,
    within_work, work_line,
};
use rune::{El, col, memo};
use rune_kit::Markdown;
use serde_json::Value;

use crate::State;

/// Row `i` of the chat of `session`, built again only when the row, its open state or the
/// keyboard's place on it changes.
pub(super) fn build(state: &State, session: &str, i: usize, t: &Tokens) -> El {
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return rune::el();
    };
    let Some(item) = tile.items.get(i) else {
        return rune::el();
    };
    let open = tile.open.contains(&item.key);
    let selected = tile.row() == Some(item.key.as_str());
    let unfolded = (open && item.row.kind() == Some(RowKind::Work))
        .then(|| tile.chat.as_ref()?.unfolded(item.row.id()))
        .flatten();
    let reading = match unfolded {
        Some(unfolded) if unfolded.failed() => Unfolding::Failed,
        Some(unfolded) if unfolded.reading() => Unfolding::Reading,
        _ => Unfolding::Read,
    };
    let version = (
        item.revision,
        open,
        selected,
        reading,
        item.within.is_some(),
        *t,
    );
    let (session, key) = (session.to_owned(), item.key.clone());
    memo(item.key.clone(), version, || {
        let drawn = chat_row(row_of(&item.row, open, reading, t), selected, t);
        let drawn = match opens(&item.row) {
            true => drawn
                .role("button")
                .expanded(open)
                .on_press(move |s: &mut State| super::toggle(s, &session, &key)),
            false => drawn,
        };
        match item.within {
            Some(_) => within_work(drawn, t),
            None => drawn,
        }
    })
}

/// How the calls of an open work row stand.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Unfolding {
    Reading,
    Read,
    Failed,
}

/// Whether the row opens: a work row onto its calls, a call onto its change or output.
pub(super) fn opens(row: &Row) -> bool {
    match row.kind() {
        Some(RowKind::Work) => true,
        Some(RowKind::Call) => {
            row.value().get("diff").is_some() || row.value().get("output").is_some()
        }
        _ => false,
    }
}

fn text<'a>(row: &'a Value, field: &str) -> &'a str {
    row.get(field).and_then(Value::as_str).unwrap_or_default()
}

fn row_of(row: &Row, open: bool, reading: Unfolding, t: &Tokens) -> El {
    let value = row.value();
    match row.kind() {
        Some(RowKind::User) => person_said(markdown(text(value, "text"), false, t), t),
        Some(RowKind::Assistant) => {
            let streaming = value.get("streaming").and_then(Value::as_bool) == Some(true);
            markdown(text(value, "text"), streaming, t)
        }
        Some(RowKind::Reasoning) => {
            let thought = text(value, "text");
            chat_notice(
                if thought.is_empty() {
                    "Thinking…"
                } else {
                    thought
                },
                t.text_tertiary,
            )
        }
        Some(RowKind::Inbound) => {
            let said = format!("{}: {}", text(value, "name"), text(value, "text"));
            chat_notice(said, t.text_secondary)
        }
        Some(RowKind::Call) => call(value, opens(row).then_some(open), t),
        Some(RowKind::Work) => work(value, open, reading, t),
        Some(RowKind::Notice) => chat_notice(text(value, "text"), t.text_tertiary),
        Some(RowKind::End) => ended(value, t),
        None => rune::el(),
    }
}

/// Markdown as a chat reads it: every row is, so a row reads the same in view and out of it
/// (scroll spike, seed s-84dp0k).
fn markdown(source: &str, streaming: bool, t: &Tokens) -> El {
    let style = attn_ui::system::note_style(t.text_primary, t);
    col().w_full().child(
        Markdown::new(source.to_owned())
            .streaming(streaming)
            .render(&style),
    )
}

fn call(value: &Value, opens: Option<bool>, t: &Tokens) -> El {
    let status = text(value, "status");
    let background = value.get("background").and_then(Value::as_str);
    let over = !matches!(status, "running" | "waiting");
    let diff = value.get("diff");
    let does = |status| verb(text(value, "kind"), text(value, "name"), status);
    let line = CallLine {
        kind: kind_icon(text(value, "kind")),
        verb: match background {
            Some("working") => format!("{} in the background", does("running")),
            Some(_) => format!("{} in the background", does(status)),
            None => does(status),
        },
        subject: value
            .get("subject")
            .and_then(Value::as_str)
            .map(str::to_owned),
        summary: match background {
            Some("stopped") => Some("stopped".to_owned()),
            Some("cut off") => Some("cut off by a restart".to_owned()),
            _ => value
                .get("summary")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        added: diff.and_then(|d| d.get("added")).and_then(Value::as_i64),
        removed: diff.and_then(|d| d.get("removed")).and_then(Value::as_i64),
        took: (over && background.is_none())
            .then(|| value.get("ms").and_then(Value::as_f64))
            .flatten()
            .map(took),
        mark: match background.unwrap_or(status) {
            "running" | "working" => CallMark::Running,
            "waiting" => CallMark::Waiting,
            "failed" | "denied" => CallMark::Failed,
            "interrupted" | "stopped" | "cut off" => CallMark::Interrupted,
            _ => CallMark::Done,
        },
        opens,
    }
    .build(t);
    if opens != Some(true) {
        return line;
    }
    let change = diff
        .and_then(|d| d.get("patch"))
        .and_then(Value::as_str)
        .map(|patch| {
            patch
                .lines()
                .map(|line| (sign(line), line.to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let output_keeps = if text(value, "kind") == "execute" {
        Kept::End
    } else {
        Kept::Start
    };
    let output = value.get("output").and_then(|output| {
        let printed = output.get("text").and_then(Value::as_str)?.to_owned();
        Some((printed, kept(output, output_keeps)))
    });
    col().w_full().child(line).child(call_detail(
        change,
        diff.map_or(Kept::Whole, |diff| kept(diff, Kept::Start)),
        output,
        t,
    ))
}

fn kept(body: &Value, cut: Kept) -> Kept {
    if body.get("truncated").and_then(Value::as_bool) == Some(true) {
        cut
    } else {
        Kept::Whole
    }
}

fn sign(line: &str) -> DiffSign {
    match line.as_bytes().first() {
        Some(b'+') => DiffSign::Added,
        Some(b'-') => DiffSign::Removed,
        _ => DiffSign::Kept,
    }
}

fn kind_icon(kind: &str) -> &'static rune::Icon {
    match kind {
        "read" => &attn_ui::icon::FILE,
        "edit" => &attn_ui::icon::PENCIL,
        "execute" => &attn_ui::icon::TERMINAL,
        "search" => &attn_ui::icon::SEARCH,
        "fetch" => &attn_ui::icon::BROWSER,
        "agent" => &attn_ui::icon::AGENT,
        "plan" => &attn_ui::icon::PLAN,
        _ => &attn_ui::icon::COMMANDS,
    }
}

/// What a call did, in its own tense: what it does while it runs, what it wants while it
/// waits for a person, what it did once it is over.
fn verb(kind: &str, name: &str, status: &str) -> String {
    let (running, waiting, over) = match kind {
        "read" => ("Reading", "Wants to read", "Read"),
        "edit" if name.to_lowercase().starts_with("write") => {
            ("Writing", "Wants to write", "Wrote")
        }
        "edit" => ("Editing", "Wants to edit", "Edited"),
        "execute" => ("Running", "Wants to run", "Ran"),
        "search" => ("Searching", "Wants to search", "Searched"),
        "fetch" => ("Fetching", "Wants to fetch", "Fetched"),
        "agent" => (
            "Starting an agent",
            "Wants to start an agent",
            "Started an agent",
        ),
        "plan" => ("Planning", "Wants to plan", "Planned"),
        _ => return name.to_owned(),
    };
    match status {
        "running" => running,
        "waiting" => waiting,
        _ => over,
    }
    .to_owned()
}

/// How long something took, as a person reads it: 640ms, 12s, 2m 14s.
fn took(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", ms.round());
    }
    let seconds = (ms / 1000.0).round() as u64;
    match seconds {
        0..60 => format!("{seconds}s"),
        _ => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

fn work(value: &Value, open: bool, reading: Unfolding, t: &Tokens) -> El {
    let lead = format!(
        "Worked for {}",
        took(value.get("ms").and_then(Value::as_f64).unwrap_or(0.0))
    );
    let calls = value.get("calls");
    let count = |kind: &str| {
        calls
            .and_then(|c| c.get(kind))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let files = value.get("files").and_then(Value::as_i64).unwrap_or(0);
    let plural = |n: i64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut did = Vec::new();
    if count("read") > 0 {
        did.push(format!("read {}", plural(count("read"), "file", "files")));
    }
    if count("edit") > 0 {
        let edits = plural(count("edit"), "edit", "edits");
        did.push(match files {
            0 => edits,
            files => format!("{edits} in {}", plural(files, "file", "files")),
        });
    }
    if count("execute") > 0 {
        did.push(format!(
            "ran {}",
            plural(count("execute"), "command", "commands")
        ));
    }
    if count("search") > 0 {
        did.push(plural(count("search"), "search", "searches"));
    }
    if count("fetch") > 0 {
        did.push(format!(
            "fetched {}",
            plural(count("fetch"), "page", "pages")
        ));
    }
    if count("agent") > 0 {
        did.push(format!(
            "started {}",
            plural(count("agent"), "agent", "agents")
        ));
    }
    let others = count("plan") + count("other");
    if others > 0 {
        did.push(plural(others, "other call", "other calls"));
    }
    let note = match reading {
        Unfolding::Reading => Some(("Reading…", t.text_dimmed)),
        Unfolding::Failed => Some(("Couldn't read its calls", t.warning)),
        Unfolding::Read => None,
    };
    work_line(open, lead, did.join(" · "), note, t)
}

fn ended(value: &Value, t: &Tokens) -> El {
    let said = match text(value, "outcome") {
        "interrupted" => "Stopped before it answered".to_owned(),
        "restart_limit" => "Stopped after restarting too often".to_owned(),
        _ => "The run failed".to_owned(),
    };
    let said = match value.get("message").and_then(Value::as_str) {
        Some(message) => format!("{said}: {message}"),
        None => said,
    };
    chat_notice(said, t.warning)
}
