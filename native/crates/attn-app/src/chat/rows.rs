use std::collections::HashMap;
use std::rc::Rc;

use attn_client::{Row, RowKind};
use attn_ui::blocks::{
    CHAT_MEASURE, CallLine, CallMark, DiffSign, Kept, call_detail, call_diff_card, call_read_card,
    call_shell_card, call_tool_card, chat_compaction, chat_measure, chat_notice, chat_row,
    folded_body, person_said, spaced_row, thought_row, within_work, work_line, work_rail,
};
use attn_ui::system::{Button, Look, Size};
use attn_ui::{GlyphButton, Tokens, glyph};
use rune::{El, Tx, col, memo, row};
use rune_kit::Markdown;
use serde_json::Value;

use crate::State;

const MSG_COPY_INDEX: usize = usize::MAX;
const CALL_COPY_INDEX: usize = usize::MAX - 1;

pub(super) fn build(state: &State, pane: &str, session: &str, i: usize, t: &Tokens) -> El {
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return rune::el();
    };
    let Some(item) = tile.items.get(i) else {
        return rune::el();
    };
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
    let is_assistant = item.row.kind() == Some(RowKind::Assistant);
    let viewport_w = tile
        .viewport
        .map_or(CHAT_MEASURE, |(w, _)| (w as f32 - 32.0).max(200.0));
    let width_key = if is_assistant {
        viewport_w.round() as u32
    } else {
        0
    };
    let view_id = format!("chat/{session}/{}", item.row.id());
    let copied = state.readings.copied_in(&view_id);
    let session_info = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id == session)
        .map(|s| {
            (
                s.directory.clone(),
                s.host.clone().filter(|h| !h.is_empty()),
            )
        });
    let ids = if is_assistant {
        Some(state.terminals.known_ids().clone())
    } else {
        None
    };
    let version = (
        item.revision,
        (open, selected, reading, streaming_thought),
        (user_tall, user_expanded, is_anchor, item.within.is_some()),
        (card_selected, pick),
        made.clone(),
        (width_key, copied),
        ids.clone(),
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
    let doc_dir = session_info
        .as_ref()
        .map(|(dir, _)| format!("{}/chat.md", dir.trim_end_matches('/')))
        .unwrap_or_default();
    let doc_host = session_info.and_then(|(_, host)| host);
    let notebook_root = if doc_host.is_none() {
        crate::notebook::notebook_root_for_path(&state.facts.settings, &doc_dir)
    } else {
        None
    };
    let draw = || {
        let drawn = row_of(
            &RowCtx {
                pane: &pane_owned,
                session: &session_owned,
                key: &key,
                view_id: &view_id,
                doc_path: &doc_dir,
                doc_host: doc_host.as_deref(),
                notebook_root: notebook_root.as_deref(),
                ids: ids.as_ref(),
                row: &item.row,
                open,
                reading,
                streaming_thought,
                user_tall,
                user_expanded,
                user_run,
                repeat,
                combined_ms,
                viewport_w,
                copied,
                card_selected,
                pick,
                made: made.as_ref(),
                reason: reason.as_ref(),
            },
            t,
        );
        let drawn = chat_row(drawn, selected, t);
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
                let wrapped = chat_measure(within_work(rail, drawn, gap));
                if expandable {
                    wrapped.expanded(open)
                } else {
                    wrapped
                }
            }
            None => {
                let framed = if is_assistant {
                    drawn
                } else {
                    chat_measure(drawn)
                };
                let spaced = spaced_row(framed, gap);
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
    view_id: &'a str,
    doc_path: &'a str,
    doc_host: Option<&'a str>,
    notebook_root: Option<&'a str>,
    ids: Option<&'a crate::terminal::Known>,
    row: &'a Row,
    open: bool,
    reading: Unfolding,
    streaming_thought: bool,
    user_tall: bool,
    user_expanded: bool,
    user_run: attn_ui::blocks::UserRun,
    repeat: usize,
    combined_ms: Option<f64>,
    viewport_w: f32,
    copied: Option<usize>,
    card_selected: bool,
    pick: Option<usize>,
    made: Option<&'a super::approval::Made>,
    reason: Option<&'a rune::TextEdit>,
}

fn copy_icon_button(
    source: String,
    view_id: &str,
    index: usize,
    copied: Option<usize>,
    label: &'static str,
    hover_reveal: bool,
    t: &Tokens,
) -> El {
    let done = copied == Some(index);
    let (mark, help) = if done {
        (glyph::CHECK, "Copied!")
    } else {
        (glyph::COPY, label)
    };
    let view = view_id.to_owned();
    let btn = GlyphButton::new(mark, help)
        .help(help)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            tx.copy(source.clone());
            state.readings.copied(&view, index, tx);
        })
        .build(attn_ui::kit(t));
    if done {
        btn.color(t.success)
    } else if hover_reveal {
        btn.group_opacity(0.0, 1.0)
    } else {
        btn
    }
}

fn row_of(ctx: &RowCtx<'_>, t: &Tokens) -> El {
    let value = ctx.row.value();
    match ctx.row.kind() {
        Some(RowKind::User) => {
            let session_measure = ctx.session.to_owned();
            let key_measure = ctx.key.to_owned();
            let body = note_markdown(text(value, "text"), false, t.text_primary, t).on_layout_tx(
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
            let src = text(value, "text");
            let streaming = value.get("streaming").and_then(Value::as_bool) == Some(true);
            let body = assistant_markdown(ctx, src, streaming, t);
            if streaming || src.trim().is_empty() {
                body
            } else {
                let copy = copy_icon_button(
                    src.to_owned(),
                    ctx.view_id,
                    MSG_COPY_INDEX,
                    ctx.copied,
                    "Copy message",
                    true,
                    t,
                )
                .key(format!("tile.{}.chat.copy.{}", ctx.pane, ctx.row.id()));
                let bar = chat_measure(row().w_full().justify_end().child(copy));
                col().w_full().hover_group().child(body).child(bar)
            }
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
            ctx,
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
        None => rune::el(),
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
    let preview = thought
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned);
    let show_body = (open || streaming) && !thought.is_empty();
    let body = show_body.then(|| note_markdown(thought, streaming, t.text_secondary, t));
    thought_row(open, streaming, lead, preview, body, t)
}

fn note_markdown(source: &str, streaming: bool, ink: rune::Color, t: &Tokens) -> El {
    let style = attn_ui::system::note_style(ink, t);
    col().w_full().child(
        Markdown::new(source.to_owned())
            .streaming(streaming)
            .selectable(true)
            .smart_punctuation(true)
            .render(&style),
    )
}

fn assistant_markdown(ctx: &RowCtx<'_>, source: &str, streaming: bool, t: &Tokens) -> El {
    let style = attn_ui::system::laid_out(
        crate::markdown::look(t),
        Some(CHAT_MEASURE),
        Some(ctx.viewport_w),
    );
    let doc = crate::markdown::Document {
        path: ctx.doc_path.to_owned(),
        session: Some(ctx.session.to_owned()),
        away: ctx.doc_host.map(|h| crate::markdown::Away {
            host: Some(h.to_owned()),
            name: h.to_owned(),
        }),
        view: ctx.view_id.to_owned(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: ctx.ids.cloned().unwrap_or_default(),
        placed: Vec::new(),
        notebook_root: ctx.notebook_root.map(str::to_owned),
        tile: None,
    };
    let bars = format!("{}.", ctx.view_id.replace('/', "."));
    let view = ctx.view_id.to_owned();
    let copied = ctx.copied;
    let tok = *t;
    let md = Markdown::new(source.to_owned())
        .streaming(streaming)
        .selectable(true)
        .smart_punctuation(true)
        .scroll_wide(true)
        .code_frame(move |card, frame| {
            crate::markdown::with_copy(card, frame, &view, copied, &tok)
        });
    let md = crate::markdown::diagrams(md, bars, t);
    let md = crate::markdown::linked(md, doc, Rc::new(HashMap::new()), t);
    col().w_full().child(md.style(style).build(attn_ui::kit(t)))
}

fn parse_mcp(raw: &str) -> Option<(String, String)> {
    let rest = raw.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    if server.is_empty() || tool.is_empty() {
        return None;
    }
    Some((server.to_owned(), tool.to_owned()))
}

fn call_presentation(value: &Value, status: &str) -> (&'static rune::Icon, String, Option<String>) {
    let kind = text(value, "kind");
    let name = text(value, "name");
    let raw_subject = value
        .get("subject")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some((server, tool)) = parse_mcp(name).or_else(|| raw_subject.and_then(parse_mcp)) {
        let held = super::approval::held_back(value);
        return (&attn_ui::icon::PLUG, held.unwrap_or(server), Some(tool));
    }
    let verb_text = super::approval::held_back(value).unwrap_or_else(|| {
        if kind == "other" && (name.is_empty() || name.eq_ignore_ascii_case("other")) {
            "Tool".to_owned()
        } else {
            verb(kind, name, status)
        }
    });
    (kind_icon(kind), verb_text, raw_subject.map(str::to_owned))
}

fn redundant_summary(summary: &str, verb: &str, name: &str, subject: Option<&str>) -> bool {
    let s = summary.trim();
    if s.is_empty() {
        return true;
    }
    let Some(subj) = subject.map(str::trim).filter(|sub| !sub.is_empty()) else {
        return s.eq_ignore_ascii_case(verb) || s.eq_ignore_ascii_case(name);
    };
    if s.eq_ignore_ascii_case(subj) {
        return true;
    }
    let lower_s = s.to_ascii_lowercase();
    let lower_subj = subj.to_ascii_lowercase();
    if lower_s == format!("{} {lower_subj}", verb.to_ascii_lowercase())
        || lower_s == format!("{} {lower_subj}", name.to_ascii_lowercase())
    {
        return true;
    }
    if let Some((first, rest)) = lower_s.split_once(' ')
        && rest.trim() == lower_subj
        && matches!(
            first,
            "read"
                | "reading"
                | "edit"
                | "edited"
                | "editing"
                | "write"
                | "wrote"
                | "writing"
                | "run"
                | "ran"
                | "running"
        )
    {
        return true;
    }
    false
}

fn split_numbered_read(raw: &str) -> (Option<String>, String) {
    let lines: Vec<&str> = raw.lines().collect();
    if lines.is_empty() {
        return (None, String::new());
    }
    let mut parsed: Vec<(String, &str)> = Vec::with_capacity(lines.len());
    let mut matched = 0usize;
    let mut non_empty = 0usize;
    for line in &lines {
        if line.is_empty() {
            parsed.push((String::new(), ""));
            continue;
        }
        non_empty += 1;
        let trimmed = line.trim_start();
        let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_len > 0 {
            let num = &trimmed[..digits_len];
            let after = &trimmed[digits_len..];
            if let Some(code) = after.strip_prefix('→').or_else(|| after.strip_prefix('\t')) {
                parsed.push((num.to_owned(), code));
                matched += 1;
                continue;
            }
            if let Some(rest) = after.strip_prefix("  ") {
                let code = rest.strip_prefix(' ').unwrap_or(rest);
                parsed.push((num.to_owned(), code));
                matched += 1;
                continue;
            }
        }
        parsed.push((String::new(), line));
    }
    if non_empty > 0 && matched * 5 >= non_empty * 4 {
        let nums = parsed
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let code = parsed
            .iter()
            .map(|(_, c)| *c)
            .collect::<Vec<_>>()
            .join("\n");
        (Some(nums), code)
    } else {
        (None, raw.to_owned())
    }
}

fn format_json_if_valid(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

fn call(
    ctx: &RowCtx<'_>,
    value: &Value,
    opens: Option<bool>,
    (repeat, combined_ms): (usize, Option<f64>),
    rules_made: Option<El>,
    t: &Tokens,
) -> El {
    let status = text(value, "status");
    let kind = text(value, "kind");
    let name = text(value, "name");
    let over = status != "running";
    let diff = value.get("diff");
    let (icon_glyph, verb_text, subject) = call_presentation(value, status);
    let summary_text = summary(value, &verb_text, name, subject.as_deref());
    let added = diff.and_then(|d| d.get("added")).and_then(Value::as_i64);
    let removed = diff.and_then(|d| d.get("removed")).and_then(Value::as_i64);
    let line = CallLine {
        kind: icon_glyph,
        verb: verb_text.clone(),
        subject: subject.clone(),
        summary: summary_text,
        added,
        removed,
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
    let patch_text = diff.and_then(|d| d.get("patch")).and_then(Value::as_str);
    let change: Vec<(DiffSign, String)> = patch_text
        .map(|patch| {
            patch
                .lines()
                .map(|line| (sign(line), line.to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let output_keeps = if kind == "execute" {
        Kept::End
    } else {
        Kept::Start
    };
    let output = value.get("output").and_then(|output| {
        let printed = output.get("text").and_then(Value::as_str)?.to_owned();
        Some((printed, kept(output, output_keeps)))
    });
    let detail = if !change.is_empty() {
        let path = subject.clone().unwrap_or_else(|| name.to_owned());
        let copy = patch_text.map(|p| {
            copy_icon_button(
                p.to_owned(),
                ctx.view_id,
                CALL_COPY_INDEX,
                ctx.copied,
                "Copy diff",
                false,
                t,
            )
        });
        call_diff_card(
            path,
            (added, removed),
            change,
            diff.map_or(Kept::Whole, |diff| kept(diff, Kept::Start)),
            output,
            copy,
            t,
        )
    } else if kind == "execute" {
        let cmd = subject.clone().unwrap_or_else(|| name.to_owned());
        let copy_src = output
            .as_ref()
            .map(|(o, _)| format!("{cmd}\n{o}"))
            .unwrap_or_else(|| cmd.clone());
        let copy = Some(copy_icon_button(
            copy_src,
            ctx.view_id,
            CALL_COPY_INDEX,
            ctx.copied,
            "Copy command and output",
            false,
            t,
        ));
        call_shell_card(cmd, output, copy, t)
    } else if kind == "read"
        && let Some((printed, out_kept)) = output
    {
        let path = subject.clone().unwrap_or_else(|| name.to_owned());
        let (numbers, clean_code) = split_numbered_read(&printed);
        let lang = rune_kit::syntax::lang_for_path(&path);
        let copy = Some(copy_icon_button(
            clean_code.clone(),
            ctx.view_id,
            CALL_COPY_INDEX,
            ctx.copied,
            "Copy file snippet",
            false,
            t,
        ));
        call_read_card(path, numbers, clean_code, lang, out_kept, copy, t)
    } else if let Some((printed, out_kept)) = output {
        let title = match &subject {
            Some(sub) => format!("{verb_text} · {sub}"),
            None => verb_text,
        };
        let (shown, lang) = match format_json_if_valid(&printed) {
            Some(pretty) => (pretty, Some("json")),
            None => (printed, None),
        };
        let copy = Some(copy_icon_button(
            shown.clone(),
            ctx.view_id,
            CALL_COPY_INDEX,
            ctx.copied,
            "Copy output",
            false,
            t,
        ));
        call_tool_card(icon_glyph, title, shown, lang, out_kept, copy, t)
    } else {
        call_detail(Vec::new(), Kept::Whole, None, t)
    };
    col().w_full().child(line).child(detail)
}

fn summary(value: &Value, verb: &str, name: &str, subject: Option<&str>) -> Option<String> {
    let raw = value
        .get("summary")
        .and_then(Value::as_str)
        .filter(|s| !redundant_summary(s, verb, name, subject))
        .map(str::to_owned);
    let parts: Vec<String> = raw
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
    if line.starts_with("@@") {
        DiffSign::Hunk
    } else if line.starts_with('+') && !line.starts_with("+++") {
        DiffSign::Added
    } else if line.starts_with('-') && !line.starts_with("---") {
        DiffSign::Removed
    } else {
        DiffSign::Kept
    }
}

fn kind_icon(kind: &str) -> &'static rune::Icon {
    match kind {
        "read" => &attn_ui::icon::EYE,
        "edit" => &attn_ui::icon::PENCIL,
        "execute" => &attn_ui::icon::TERMINAL,
        "search" => &attn_ui::icon::SEARCH,
        "fetch" => &attn_ui::icon::BROWSER,
        "agent" => &attn_ui::icon::AGENT,
        "plan" => &attn_ui::icon::PLAN,
        _ => &attn_ui::icon::PLUG,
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
