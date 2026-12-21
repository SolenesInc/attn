use attn_client::{Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{
    CallLine, CallMark, DiffSign, Kept, call_detail, chat_compaction, chat_notice, chat_row,
    folded_body, person_said, spaced_row, thought_row, within_work, work_line, work_rail,
};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx, col, memo};
use rune_kit::Markdown;
use serde_json::Value;

use crate::State;

pub(super) fn build(state: &State, pane: &str, session: &str, i: usize, t: &Tokens) -> El {
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return rune::el();
    };
    let Some(item) = tile.items.get(i) else {
        return rune::el();
    };
    if item.row.kind() == Some(RowKind::Card) {
        let selected = tile.row() == Some(item.key.as_str());
        let card = super::cards::card(state, pane, session, (i, &item.row), t);
        return spaced_row(chat_row(card, selected, t), item.gap);
    }
    let open = tile.is_open(&item.key, &item.row);
    let selected = tile.row() == Some(item.key.as_str());
    let unfolded = (open && item.row.holds_rows())
        .then(|| tile.chat.as_ref()?.unfolded(item.row.id()))
        .flatten();
    let reading = match unfolded {
        Some(unfolded) if unfolded.failed() => Unfolding::Failed,
        Some(unfolded) if unfolded.reading() => Unfolding::Reading,
        _ => Unfolding::Read,
    };
    let streaming_thought = item.row.kind() == Some(RowKind::Reasoning)
        && match item.row.value().get("streaming").and_then(Value::as_bool) {
            Some(streaming) => streaming,
            None => {
                i + 1 == tile.items.len() && tile.chat.as_deref().is_some_and(super::talk::working)
            }
        };
    let user_tall = item.row.kind() == Some(RowKind::User) && tile.user_tall.contains(&item.key);
    let user_expanded =
        item.row.kind() == Some(RowKind::User) && tile.user_expanded.contains(&item.key);
    let is_anchor = tile.is_anchor(&item.key);
    let card_selected = super::approval::shows_selection(tile, &item.key);
    let pick = super::approval::pick_of(tile, &item.key);
    let made = super::approval::made(state, item.row.value());
    let reason = (tile.reason.as_ref())
        .filter(|(key, _)| *key == item.key)
        .map(|(_, edit)| edit.clone());
    let version = (
        item.revision,
        open,
        selected,
        reading,
        streaming_thought,
        user_tall,
        user_expanded,
        is_anchor,
        item.within.is_some(),
        (card_selected, pick),
        made.clone(),
        *t,
    );
    let (pane_owned, session_owned, key) = (pane.to_owned(), session.to_owned(), item.key.clone());
    let within = item.within.clone();
    let repeat = item.repeat;
    let combined_ms = item.combined_ms;
    let gap = item.gap;
    let user_run = item.user_run;
    let row_suffix = key
        .strip_prefix(&format!("chat.{session_owned}."))
        .unwrap_or(&key)
        .to_owned();
    let draw = || {
        let drawn = chat_row(
            row_of(
                &RowCtx {
                    pane: &pane_owned,
                    session: &session_owned,
                    key: &key,
                    row: &item.row,
                    open,
                    reading,
                    streaming_thought,
                    user_tall,
                    user_expanded,
                    user_run,
                    repeat,
                    combined_ms,
                    card_selected,
                    pick,
                    made: made.as_ref(),
                    reason: reason.as_ref(),
                },
                t,
            ),
            selected,
            t,
        );
        let expandable = opens(&item.row);
        match within {
            Some(work_key) => {
                let drawn = if expandable {
                    let (session_press, key_press) = (session_owned.clone(), key.clone());
                    drawn
                        .role("button")
                        .expanded(open)
                        .on_press(move |s: &mut State| super::toggle(s, &session_press, &key_press))
                } else {
                    drawn
                };
                let rail_key = format!("tile.{pane_owned}.chat.rail.{row_suffix}");
                let rail = work_rail(t)
                    .key(rail_key)
                    .role("button")
                    .label("Collapse work")
                    .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                        super::collapse_work(s, &pane_owned, &session_owned, &work_key, tx)
                    });
                let wrapped = within_work(rail, drawn, gap);
                if expandable {
                    wrapped.expanded(open)
                } else {
                    wrapped
                }
            }
            None => {
                let spaced = spaced_row(drawn, gap);
                let spaced = if expandable {
                    let (session_press, key_press) = (session_owned.clone(), key.clone());
                    spaced
                        .role("button")
                        .expanded(open)
                        .on_press(move |s: &mut State| super::toggle(s, &session_press, &key_press))
                } else {
                    spaced
                };
                if is_anchor {
                    let session_anchor = session_owned.clone();
                    spaced.on_layout_tx(move |s: &mut State, [_, y, _, h], tx: &mut Tx| {
                        super::record_anchor_top(s, &session_anchor, y, h, tx)
                    })
                } else {
                    spaced
                }
            }
        }
    };
    match reason.is_some() {
        true => draw(),
        false => memo(item.key.clone(), version, draw),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Unfolding {
    Reading,
    Read,
    Failed,
}

pub(super) fn opens(row: &Row) -> bool {
    match row.kind() {
        Some(RowKind::Work) => true,
        Some(RowKind::Call) if row.waits() => false,
        Some(RowKind::Call) => {
            row.value().get("diff").is_some()
                || row.value().get("output").is_some()
                || row.holds_rows()
        }
        Some(RowKind::Reasoning) => !text(row.value(), "text").trim().is_empty(),
        _ => false,
    }
}

fn text<'a>(row: &'a Value, field: &str) -> &'a str {
    row.get(field).and_then(Value::as_str).unwrap_or_default()
}

struct RowCtx<'a> {
    pane: &'a str,
    session: &'a str,
    key: &'a str,
    row: &'a Row,
    open: bool,
    reading: Unfolding,
    streaming_thought: bool,
    user_tall: bool,
    user_expanded: bool,
    user_run: attn_ui::blocks::UserRun,
    repeat: usize,
    combined_ms: Option<f64>,
    card_selected: bool,
    pick: Option<usize>,
    made: Option<&'a super::approval::Made>,
    reason: Option<&'a rune::TextEdit>,
}

fn row_of(ctx: &RowCtx<'_>, t: &Tokens) -> El {
    let value = ctx.row.value();
    match ctx.row.kind() {
        Some(RowKind::User) => {
            let session_measure = ctx.session.to_owned();
            let key_measure = ctx.key.to_owned();
            let body = markdown(text(value, "text"), false, t).on_layout_tx(
                move |s: &mut State, [_, _, _, h], tx: &mut Tx| {
                    super::record_user_height(s, &session_measure, &key_measure, h, tx)
                },
            );
            let folded = ctx.user_tall && !ctx.user_expanded;
            let toggle = ctx.user_tall.then(|| {
                let session_btn = ctx.session.to_owned();
                let key_btn = ctx.key.to_owned();
                let label = if folded { "Show more" } else { "Show less" };
                El::from(
                    Button::new(label)
                        .look(Look::Quiet)
                        .size(Size::Compact)
                        .on_press(move |s: &mut State| {
                            super::toggle_user_fold(s, &session_btn, &key_btn)
                        })
                        .build(t),
                )
                .key(format!("tile.{}.chat.fold.{}", ctx.pane, ctx.row.id()))
            });
            person_said(folded_body(body, folded), ctx.user_run, toggle, t)
        }
        Some(RowKind::Assistant) => {
            let streaming = value.get("streaming").and_then(Value::as_bool) == Some(true);
            markdown(text(value, "text"), streaming, t)
        }
        Some(RowKind::Reasoning) => reasoning(value, ctx.open, ctx.streaming_thought, t),
        Some(RowKind::Call) if ctx.row.waits() => super::approval::card(
            (ctx.pane, ctx.session, ctx.key),
            ctx.row,
            (ctx.card_selected, ctx.pick),
            ctx.reason,
            t,
        ),
        Some(RowKind::Call) => call(
            value,
            opens(ctx.row).then_some(ctx.open),
            (ctx.repeat, ctx.combined_ms),
            ctx.made
                .map(|made| super::approval::kept((ctx.pane, ctx.row.id()), made, t)),
            t,
        ),
        Some(RowKind::Work) => work(value, ctx.open, ctx.reading, t),
        Some(RowKind::Notice) => match compaction(ctx.row) {
            Some(stage) => chat_compaction(
                text(value, "text").to_owned(),
                value
                    .get("at")
                    .and_then(Value::as_i64)
                    .map(crate::calendar::clock),
                stage.ink(t),
                t,
            ),
            None => chat_notice(text(value, "text"), t.text_tertiary),
        },
        Some(RowKind::End) => ended(value, t),
        Some(RowKind::Card) | None => rune::el(),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Compaction {
    Running,
    Done,
    Failed,
}

impl Compaction {
    fn ink(self, t: &Tokens) -> rune::Color {
        match self {
            Compaction::Running => t.state_working,
            Compaction::Done => t.text_tertiary,
            Compaction::Failed => t.warning,
        }
    }
}

pub(super) fn compaction(row: &Row) -> Option<Compaction> {
    if row.kind() != Some(RowKind::Notice) {
        return None;
    }
    match text(row.value(), "event") {
        "compacting" => Some(Compaction::Running),
        "compacted" => Some(Compaction::Done),
        "compaction_failed" => Some(Compaction::Failed),
        _ => None,
    }
}

fn reasoning(value: &Value, open: bool, streaming: bool, t: &Tokens) -> El {
    let thought = text(value, "text").trim();
    let lead = if streaming {
        "Thinking…".to_owned()
    } else if let Some(ms) = value.get("ms").and_then(Value::as_f64).filter(|&m| m > 0.0) {
        format!("Thought · {}", took(ms))
    } else {
        "Thought".to_owned()
    };
    let show_body = (open || streaming) && !thought.is_empty();
    let body = show_body.then(|| chat_notice(thought, t.text_tertiary));
    thought_row(open, streaming, lead, body, t)
}

fn markdown(source: &str, streaming: bool, t: &Tokens) -> El {
    let style = attn_ui::system::note_style(t.text_primary, t);
    col().w_full().child(
        Markdown::new(source.to_owned())
            .streaming(streaming)
            .render(&style),
    )
}

fn call(
    value: &Value,
    opens: Option<bool>,
    (repeat, combined_ms): (usize, Option<f64>),
    rules_made: Option<El>,
    t: &Tokens,
) -> El {
    let status = text(value, "status");
    let over = status != "running";
    let diff = value.get("diff");
    let line = CallLine {
        kind: kind_icon(text(value, "kind")),
        verb: super::approval::held_back(value)
            .unwrap_or_else(|| verb(text(value, "kind"), text(value, "name"), status)),
        subject: value
            .get("subject")
            .and_then(Value::as_str)
            .map(str::to_owned),
        summary: summary(value),
        added: diff.and_then(|d| d.get("added")).and_then(Value::as_i64),
        removed: diff.and_then(|d| d.get("removed")).and_then(Value::as_i64),
        repeat: (repeat > 1).then_some(repeat),
        took: over
            .then(|| combined_ms.or_else(|| value.get("ms").and_then(Value::as_f64)))
            .flatten()
            .map(took),
        mark: match status {
            "running" => CallMark::Running,
            "failed" => CallMark::Failed,
            "interrupted" => CallMark::Interrupted,
            _ => CallMark::Done,
        },
        opens,
    }
    .build(t);
    let refused = super::approval::refused_with(value)
        .map(|words| chat_notice(format!("You wrote: “{words}”"), t.text_tertiary));
    let line = match (refused, rules_made) {
        (None, None) => line,
        (refused, made) => col().w_full().child(line).children(refused).children(made),
    };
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

fn summary(value: &Value) -> Option<String> {
    let parts: Vec<String> = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .chain(did(value))
        .chain(super::approval::answered(value).map(str::to_owned))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn kept(body: &Value, cut: Kept) -> Kept {
    if body.get("truncated").and_then(Value::as_bool) == Some(true) {
        cut
    } else {
        Kept::Whole
    }
}

pub(super) fn sign(line: &str) -> DiffSign {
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

pub(super) fn verb(kind: &str, name: &str, status: &str) -> String {
    let (running, over) = match kind {
        "read" => ("Reading", "Read"),
        "edit" if name.to_lowercase().starts_with("write") => ("Writing", "Wrote"),
        "edit" => ("Editing", "Edited"),
        "execute" => ("Running", "Ran"),
        "search" => ("Searching", "Searched"),
        "fetch" => ("Fetching", "Fetched"),
        "agent" => ("Starting an agent", "Started an agent"),
        "plan" => ("Planning", "Planned"),
        _ => return name.to_owned(),
    };
    match status {
        "running" => running,
        _ => over,
    }
    .to_owned()
}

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
    let note = match reading {
        Unfolding::Reading => Some(("Reading…", t.text_dimmed)),
        Unfolding::Failed => Some(("Couldn't read its calls", t.warning)),
        Unfolding::Read => None,
    };
    work_line(open, lead, did(value).join(" · "), note, t)
}

/// What the calls a work row or a subagent's call stands for did, by kind.
fn did(value: &Value) -> Vec<String> {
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
    if count("read") > 0 {
        did.push(format!("read {}", plural(count("read"), "file", "files")));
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
    did
}

fn ended(value: &Value, t: &Tokens) -> El {
    let said = match text(value, "outcome") {
        "interrupted" => "Stopped before it answered".to_owned(),
        _ => "The run failed".to_owned(),
    };
    let said = match value.get("message").and_then(Value::as_str) {
        Some(message) => format!("{said}: {message}"),
        None => said,
    };
    let said = match limit_reset(value) {
        Some(reset) => format!("{said} · {reset}"),
        None => said,
    };
    chat_notice(said, t.warning)
}

/// When the usage limit that stopped a run resets, in the limit's own words.
fn limit_reset(value: &Value) -> Option<String> {
    if text(value, "reason") != "rate_limited" {
        return None;
    }
    let limit = value.get("rateLimit")?;
    let name = Some(text(limit, "name"))
        .filter(|name| !name.is_empty())
        .unwrap_or("Usage limit");
    let Some(seconds) = limit.get("resetsAt").and_then(Value::as_i64) else {
        return Some(format!("{name} reached"));
    };
    Some(format!(
        "{name} resets at {}",
        crate::calendar::day_and_clock(seconds * 1000)
    ))
}
