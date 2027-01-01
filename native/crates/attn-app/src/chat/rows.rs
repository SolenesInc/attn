use std::borrow::Cow;
use std::rc::Rc;

use attn_client::{Row, RowKind};
use attn_ui::blocks::{
    CHAT_MEASURE, CallLine, CallMark, CallWhat, DiffSign, Kept, RowGap, USER_FOLD_HEIGHT,
    call_detail, call_diff_card, call_read_card, call_shell_card, call_tool_card, card_reaction,
    chat_answer, chat_card_row, chat_compaction, chat_from_line, chat_given, chat_measure,
    chat_notice, chat_reply_dots, chat_row, folded_body, person_said, spaced_row, thought_row,
    thought_said, within_work, work_line, work_rail,
};
use attn_ui::system::{Button, Look, Part, Said, Size, Type, words};
use attn_ui::{GlyphButton, Tokens, glyph};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use rune::{El, Tx, col, memo};
use rune_kit::Markdown;
use serde_json::Value;

use super::REPLY_DOTS;
use super::failure::Failure;
use super::place::{self, Standing};
use crate::State;
use crate::files::place::From;
use crate::markdown::{images, links};

const MSG_COPY_INDEX: usize = usize::MAX;
const CALL_COPY_INDEX: usize = usize::MAX - 1;

#[derive(Hash)]
pub(super) struct DocContext {
    pub(super) doc_path: String,
    pub(super) doc_host: Option<String>,
    pub(super) doc_away: Option<String>,
    pub(super) notebook_root: Option<String>,
}

impl DocContext {
    pub(super) fn for_session(facts: &attn_client::Facts, session: &str) -> Self {
        let info = facts.sessions.iter().find(|s| s.id.as_str() == session);
        let doc_path = info
            .map(|s| {
                format!(
                    "{}/chat.md",
                    s.directory.as_unverified_str().trim_end_matches('/')
                )
            })
            .unwrap_or_default();
        let doc_host = info.and_then(|s| s.host.clone()).filter(|h| !h.is_empty());
        let notebook_root = if doc_host.is_none() {
            crate::notebook::notebook_root_for_path(&facts.settings, &doc_path)
        } else {
            None
        };
        Self {
            doc_path,
            doc_away: crate::machine::Machines::of(facts).away(doc_host.as_deref()),
            doc_host,
            notebook_root,
        }
    }
}

pub(super) fn build(
    state: &State,
    pane: &str,
    session: &str,
    i: usize,
    doc: &DocContext,
    t: &Tokens,
) -> El {
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return rune::el();
    };
    let Some(item) = tile.items.get(i) else {
        let last = tile.items.last().and_then(|item| item.row.kind());
        let under_words = last == Some(RowKind::Assistant);
        return chat_reply_dots(format!("tile.{pane}.chat.{REPLY_DOTS}"), under_words, t);
    };
    if item.row.kind() == Some(RowKind::Card) {
        let selected = tile.row() == Some(item.key.as_str());
        let card = super::cards::card(state, pane, session, (i, &item.row), t);
        let light = tile.light(session, &item.key, t);
        let reaction = item.reaction.as_ref().map(|emoji| card_reaction(emoji, t));
        let card = chat_card_row(card, light, reaction, selected, t);
        return spaced_row(chat_measure(card), item.gap);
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
    let streaming_thought = item.within.is_none()
        && tile
            .chat
            .as_deref()
            .is_some_and(|chat| super::is_streaming_thought(chat, &item.row));
    let tall = tile.tall.contains(&item.key);
    let shown_whole = tile.shown_whole.contains(&item.key);
    let standing = place::standing(tile, &item.row);
    let card_selected = super::approval::shows_selection(tile, &item.key);
    let pick = super::approval::pick_of(tile, &item.key);
    let can_go_yolo = item.row.waits()
        && (state.facts.chats.get(session))
            .is_some_and(|chat| super::permission::can_go_yolo(chat));
    let made = super::approval::made(state, item.row.value());
    let reason = (tile.reason.as_ref())
        .filter(|(key, _)| *key == item.key)
        .map(|(_, edit)| edit.clone());
    let asked = tile.asked.contains_key(item.row.id());
    let is_assistant = item.row.kind() == Some(RowKind::Assistant);
    let viewport_w = tile
        .viewport
        .map_or(CHAT_MEASURE, |(w, _)| (w as f32 - 64.0).max(200.0));
    let width_key = if is_assistant {
        viewport_w.round() as u32
    } else {
        0
    };
    let copied = if state.readings.has_copied() {
        let view_id = format!("chat/{session}/{}", item.row.id());
        state.readings.copied_in(&view_id)
    } else {
        None
    };
    let ids = match is_assistant || item.row.kind() == Some(RowKind::User) {
        true => state.readings.ids.clone(),
        false => state.readings.ids.only_links(),
    };
    let failed = super::failure::of_row(state, session, &item.row);
    let error_open = (failed.as_ref()).is_some_and(|failed| failed.is_open(tile, session));
    let bare_compaction_failed = super::failure::hides_compaction_reason(state, session, &item.row);
    let drawn_pictures =
        (text(item.row.value(), "text").contains("![")).then_some(state.pictures.revision);
    let sent = match item.row.kind() {
        Some(RowKind::User) => super::pictures::of(item.row.value()),
        _ => Vec::new(),
    };
    let sent_shown: Vec<_> = (sent.iter())
        .map(|picture| {
            let shown = state.pictures.of_chat(session, &picture.id).flatten();
            shown.map(|image| image.id())
        })
        .collect();
    let version = (
        (item.revision, sent_shown),
        (open, selected, reading, streaming_thought),
        (tall, shown_whole, item.within.is_some()),
        standing.clone(),
        (card_selected, pick, can_go_yolo, asked),
        (
            made.clone(),
            failed.clone(),
            error_open,
            bare_compaction_failed,
        ),
        (width_key, copied),
        (ids.clone(), drawn_pictures),
        doc,
        *t,
    );
    let draw = || {
        let pane_owned = pane.to_owned();
        let session_owned = session.to_owned();
        let key = item.key.clone();
        let within = item.within.clone();
        let gap = item.gap;
        let view_id = format!("chat/{session}/{}", item.row.id());
        let row_suffix = key
            .strip_prefix(&format!("chat.{session_owned}."))
            .unwrap_or(&key)
            .to_owned();
        let ctx = RowCtx {
            pane: &pane_owned,
            session: &session_owned,
            key: &key,
            view_id: &view_id,
            doc_path: &doc.doc_path,
            doc_host: doc.doc_host.as_deref(),
            doc_away: doc.doc_away.as_deref(),
            notebook_root: doc.notebook_root.as_deref(),
            ids: &ids,
            row: &item.row,
            folded_in: within.is_some(),
            gap,
            open,
            reading,
            streaming_thought,
            tall,
            shown_whole,
            user_run: item.user_run,
            repeat: item.repeat,
            combined_ms: item.combined_ms,
            viewport_w,
            copied,
            card_selected,
            pick,
            can_go_yolo,
            made: made.as_ref(),
            failed: failed.as_ref().map(|failed| (failed, error_open)),
            bare_compaction_failed,
            standing: standing.as_ref(),
            reason: reason.as_ref(),
            asked,
            sent,
            pictures: &state.pictures,
        };
        let expandable = opens(&item.row);
        let toggles = {
            let (session, key) = (session_owned.clone(), key.clone());
            let toggle = move |s: &mut State, _: &mut Tx| super::toggle(s, &session, &key);
            document(&ctx).references().or_mark(toggle)
        };
        let drawn = row_of(&ctx, t);
        let drawn = chat_row(drawn, selected, t);
        match within {
            Some(work_key) => {
                let drawn = if expandable {
                    let pressed = drawn.role("button").expanded(open).on_press(toggles);
                    tells_of_presses(pressed, &pane_owned)
                } else {
                    drawn
                };
                let rail_key = format!("tile.{pane_owned}.chat.rail.{row_suffix}");
                let rail = work_rail(t)
                    .key(rail_key)
                    .role("button")
                    .label("Collapse work")
                    .on_press(move |s: &mut State, tx: &mut Tx| {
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
                if expandable {
                    let pressed = spaced.role("button").expanded(open).on_press(toggles);
                    tells_of_presses(pressed, &pane_owned)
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

/// `el`, which takes presses, telling the chat of each so that its composer leaves the keyboard and
/// the selection alone meanwhile.
fn tells_of_presses(el: El, pane: &str) -> El {
    let pane = pane.to_owned();
    el.on_pressing_change(move |state: &mut State, pressing, tx| {
        super::set_pressing(state, &pane, pressing, tx)
    })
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
                || row.value().get("command").is_some()
                || said_by_its_agent(row.value()).is_some()
                || row.holds_rows()
        }
        Some(RowKind::Reasoning | RowKind::Attn) => !text(row.value(), "text").trim().is_empty(),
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
    doc_away: Option<&'a str>,
    notebook_root: Option<&'a str>,
    ids: &'a crate::markdown::ids::Ids,
    row: &'a Row,
    folded_in: bool,
    gap: RowGap,
    open: bool,
    reading: Unfolding,
    streaming_thought: bool,
    tall: bool,
    shown_whole: bool,
    user_run: attn_ui::blocks::UserRun,
    repeat: usize,
    combined_ms: Option<f64>,
    viewport_w: f32,
    copied: Option<usize>,
    card_selected: bool,
    pick: Option<usize>,
    can_go_yolo: bool,
    made: Option<&'a super::approval::Made>,
    failed: Option<(&'a Failure, bool)>,
    bare_compaction_failed: bool,
    standing: Option<&'a Standing>,
    reason: Option<&'a rune::TextEdit>,
    asked: bool,
    sent: Vec<attn_protocol::ChatPicture>,
    pictures: &'a crate::markdown::images::Pictures,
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
        .on_press(move |state: &mut State, tx: &mut Tx| {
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
            let said = text(value, "text");
            let named = super::pictures::linked(&super::files::linked_by_name(said), &ctx.sent);
            let body = said_markdown(ctx, &named, t).on_layout_tx(
                move |s: &mut State, [_, _, _, h], tx: &mut Tx| {
                    let tall = h >= USER_FOLD_HEIGHT * 2.0;
                    super::record_tall(s, &session_measure, &key_measure, tall, tx)
                },
            );
            let folded = ctx.tall && !ctx.shown_whole;
            let toggle = ctx.tall.then(|| {
                let session_btn = ctx.session.to_owned();
                let key_btn = ctx.key.to_owned();
                let label = if folded { "Show more" } else { "Show less" };
                El::from(
                    Button::new(label)
                        .look(Look::Quiet)
                        .size(Size::Compact)
                        .on_press(move |s: &mut State| {
                            super::toggle_fold(s, &session_btn, &key_btn)
                        })
                        .build(t),
                )
                .key(format!("tile.{}.chat.fold.{}", ctx.pane, ctx.row.id()))
            });
            let pictures =
                super::pictures::said((ctx.pane, ctx.session), &ctx.sent, ctx.pictures, t);
            let body = (!said.trim().is_empty()).then(|| folded_body(body, folded));
            let at = (ctx.pane, ctx.session);
            let above = (ctx.standing).and_then(|standing| place::went(at, standing, t));
            let under = ctx.standing.map(|standing| place::under(at, standing, t));
            let reaction = value.get("reaction").and_then(Value::as_str);
            person_said(
                pictures,
                body,
                ctx.user_run,
                toggle,
                (above, under),
                reaction,
                t,
            )
        }
        Some(RowKind::Attn) => handed(ctx, value, t),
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
                chat_answer(body, copy, ctx.gap == RowGap::ToItsCard)
            }
        }
        Some(RowKind::Reasoning) => reasoning(ctx, value, t),
        Some(RowKind::Call) if ctx.row.waits() => super::approval::card(
            (ctx.pane, ctx.session, ctx.key),
            ctx.row,
            (ctx.card_selected, ctx.pick, ctx.can_go_yolo),
            ctx.reason,
            t,
        ),
        Some(RowKind::Call) => call(
            ctx,
            value,
            opens(ctx.row).then_some(ctx.open),
            (ctx.repeat, ctx.combined_ms),
            ctx.made
                .map(|made| super::approval::kept((ctx.pane, ctx.session, ctx.row.id()), made, t)),
            t,
        ),
        Some(RowKind::Work) => work(value, ctx.open, ctx.reading, t),
        Some(RowKind::Notice) => match compaction(ctx.row) {
            Some(stage) => chat_compaction(
                match ctx.bare_compaction_failed {
                    true => "Compaction failed".to_owned(),
                    false => text(value, "text").to_owned(),
                },
                value
                    .get("at")
                    .and_then(Value::as_i64)
                    .map(crate::calendar::clock),
                stage.ink(t),
                t,
            ),
            None => {
                let failed = value.get("failed").and_then(Value::as_bool) == Some(true);
                let ink = if failed { t.error } else { t.text_tertiary };
                chat_notice(text(value, "text"), ink)
            }
        },
        Some(RowKind::End) => match ctx.failed {
            Some((failed, _)) if failed.is_over => {
                failed.line((ctx.pane, ctx.session, ctx.key), ctx.open, t)
            }
            Some((failed, open)) => failed.card((ctx.pane, ctx.session), open, t),
            None => chat_notice("Stopped before it answered", t.warning),
        },
        Some(RowKind::Card) | None => rune::el(),
    }
}

fn handed(ctx: &RowCtx<'_>, value: &Value, t: &Tokens) -> El {
    let from = value.get("from").unwrap_or(&Value::Null);
    let at = (value.get("at").and_then(Value::as_i64)).map(crate::calendar::clock);
    let at = at.map(|at| format!("· {at}"));
    let line = chat_from_line(ctx.open, came_from(from), at, source(ctx, from, t), t);
    if !ctx.open {
        return line;
    }
    let given = text(value, "text").to_owned();
    let copy = copy_icon_button(
        given.clone(),
        ctx.view_id,
        MSG_COPY_INDEX,
        ctx.copied,
        "Copy text",
        false,
        t,
    );
    let card = chat_given(given, copy, t);
    col().w_full().child(line).child(card)
}

pub(super) fn came_from(from: &Value) -> String {
    let name = text(from, "name");
    match text(from, "kind") {
        "automation" => format!("From the routine {name}"),
        "seed" => format!("From the seed {name}"),
        "ask" => format!("From the ask {name}"),
        _ => format!("From {name}"),
    }
}

fn source(ctx: &RowCtx<'_>, from: &Value, t: &Tokens) -> Option<El> {
    let session = from.get("session").and_then(Value::as_str);
    let seed = (text(from, "kind") == "seed").then(|| text(from, "id"));
    let (label, target) = match (text(from, "kind"), session, seed) {
        ("automation", Some(session), _) => ("Open run", session),
        (_, Some(session), _) => ("Open agent", session),
        (_, None, Some(seed)) => ("Open seed", seed),
        _ => return None,
    };
    let (target, opens_session) = (target.to_owned(), session.is_some());
    let beside = ctx.session.to_owned();
    let button = Button::new(label)
        .look(Look::Quiet)
        .size(Size::Compact)
        .on_press(move |s: &mut State, tx: &mut Tx| match opens_session {
            true => crate::sidebar::open_agent_beside(
                s,
                &attn_protocol::SessionID::new(&target),
                Some(&attn_protocol::SessionID::new(&beside)),
                tx,
            ),
            false => crate::garden::open_seed_or_tile(s, &target, tx),
        })
        .build(t);
    Some(El::from(button).key(format!("tile.{}.chat.source.{}", ctx.pane, ctx.row.id())))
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
            Compaction::Failed => t.error,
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

fn reasoning(ctx: &RowCtx<'_>, value: &Value, t: &Tokens) -> El {
    let (open, streaming, folded_in) = (ctx.open, ctx.streaming_thought, ctx.folded_in);
    let raw_thought = text(value, "text");
    let thought = raw_thought.trim();
    if !folded_in
        && !streaming
        && !thought.is_empty()
        && !is_heading_only_thought(raw_thought, false)
    {
        return match open {
            true => note_markdown(ctx, thought, false, t.text_secondary, t),
            false => thought_said(first_block(thought), t),
        };
    }
    let lead = if streaming {
        "Thinking…".to_owned()
    } else if let Some(ms) = value.get("ms").and_then(Value::as_f64).filter(|&m| m > 0.0) {
        format!("Thought · {}", took(ms))
    } else {
        "Thought".to_owned()
    };
    let preview = (!thought.is_empty()).then(|| first_block(thought));
    let show_body = (open || streaming) && !thought.is_empty();
    let body = show_body.then(|| note_markdown(ctx, thought, streaming, t.text_secondary, t));
    thought_row(open, streaming, lead, preview, body, t)
}

const THOUGHT_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

enum NormalizedThought<'a> {
    Empty,
    BareDelimiter,
    Markdown(Cow<'a, str>),
}

fn normalize_thought(text: &str, streaming: bool) -> NormalizedThought<'_> {
    if text.trim().is_empty() {
        return NormalizedThought::Empty;
    }
    let trimmed = text.trim_end();
    if !streaming {
        return NormalizedThought::Markdown(Cow::Borrowed(trimmed));
    }
    let (prefix, last_line) = match trimmed.rsplit_once('\n') {
        Some((prefix, last)) => (Some(prefix), last),
        None => (None, trimmed),
    };
    let line = last_line.trim_end();
    let leading_spaces = line.len() - line.trim_start_matches(' ').len();
    if leading_spaces >= 4 || line.starts_with('\t') {
        return NormalizedThought::Markdown(Cow::Borrowed(trimmed));
    }
    let stripped = &line[leading_spaces..];
    for (delim, ch) in [("**", '*'), ("__", '_')] {
        if stripped == delim {
            return match prefix.filter(|p| !p.trim().is_empty()) {
                Some(prev) => NormalizedThought::Markdown(Cow::Borrowed(prev.trim_end())),
                None => NormalizedThought::BareDelimiter,
            };
        }
        if let Some(rest) = stripped.strip_prefix(delim)
            && !rest.contains(delim)
            && !rest.starts_with(char::is_whitespace)
        {
            let close = if rest.ends_with(ch) && rest.chars().filter(|&c| c == ch).count() % 2 == 1
            {
                &delim[..1]
            } else {
                delim
            };
            let mut owned = String::with_capacity(trimmed.len() + close.len());
            if let Some(prev) = prefix {
                owned.push_str(prev);
                owned.push('\n');
            }
            owned.push_str(line);
            owned.push_str(close);
            return NormalizedThought::Markdown(Cow::Owned(owned));
        }
    }
    NormalizedThought::Markdown(Cow::Borrowed(trimmed))
}

pub(super) fn is_heading_only_thought(text: &str, streaming: bool) -> bool {
    let src = match normalize_thought(text, streaming) {
        NormalizedThought::Empty => return false,
        NormalizedThought::BareDelimiter => return true,
        NormalizedThought::Markdown(src) => src,
    };
    let mut heading_depth = 0usize;
    let mut strong_depth = 0usize;
    let mut saw_content = false;
    for event in Parser::new_ext(&src, THOUGHT_OPTIONS) {
        match event {
            Event::Start(Tag::Heading { .. }) => heading_depth += 1,
            Event::End(TagEnd::Heading(_)) => heading_depth = heading_depth.saturating_sub(1),
            Event::Start(Tag::Strong) => strong_depth += 1,
            Event::End(TagEnd::Strong) => strong_depth = strong_depth.saturating_sub(1),
            Event::Start(Tag::Paragraph)
            | Event::End(TagEnd::Paragraph)
            | Event::SoftBreak
            | Event::HardBreak => {}
            Event::Start(Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. })
                if heading_depth > 0 || strong_depth > 0 => {}
            Event::End(TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link)
                if heading_depth > 0 || strong_depth > 0 => {}
            Event::Text(said) | Event::InlineHtml(said) => {
                if !said.trim().is_empty() {
                    if heading_depth == 0 && strong_depth == 0 {
                        return false;
                    }
                    saw_content = true;
                }
            }
            Event::Code(_) => {
                if heading_depth == 0 && strong_depth == 0 {
                    return false;
                }
                saw_content = true;
            }
            _ => return false,
        }
    }
    saw_content
}

pub(super) fn live_thought(row: &Row, streaming: bool) -> Option<Said> {
    live_thought_text(text(row.value(), "text"), streaming)
}

fn live_thought_text(thought: &str, streaming: bool) -> Option<Said> {
    match normalize_thought(thought, streaming) {
        NormalizedThought::Empty | NormalizedThought::BareDelimiter => None,
        NormalizedThought::Markdown(src) => last_block(&src),
    }
}

fn last_block(thought: &str) -> Option<Said> {
    let mut current: Vec<Part> = Vec::new();
    let mut last: Vec<Part> = Vec::new();
    let flush = |current: &mut Vec<Part>, last: &mut Vec<Part>| {
        if current.iter().any(|part| match part {
            Part::Text(said) => !said.trim().is_empty(),
            Part::Code(code) => !code.trim().is_empty(),
        }) {
            *last = std::mem::take(current);
        } else {
            current.clear();
        }
    };
    for event in Parser::new_ext(thought, THOUGHT_OPTIONS) {
        match event {
            Event::Code(code) => current.push(Part::Code(code.into_string())),
            Event::Text(said) | Event::Html(said) | Event::InlineHtml(said) => {
                current.push(Part::Text(said.replace('\n', " ")));
            }
            Event::SoftBreak | Event::HardBreak => {
                if !current.is_empty() {
                    current.push(Part::Text(" ".to_owned()));
                }
            }
            Event::Start(tag) if is_inline(tag.to_end()) => {}
            Event::End(tag) if is_inline(tag) => {}
            _ => flush(&mut current, &mut last),
        }
    }
    flush(&mut current, &mut last);
    (!last.is_empty()).then(|| Said::parts(last))
}

fn first_block(thought: &str) -> Said {
    let mut parts: Vec<Part> = Vec::new();
    let mut events = Parser::new(thought);
    for event in events.by_ref() {
        match event {
            Event::Code(code) => parts.push(Part::Code(code.into_string())),
            Event::Text(said) | Event::Html(said) | Event::InlineHtml(said) => {
                parts.push(Part::Text(said.replace('\n', " ")));
            }
            Event::SoftBreak | Event::HardBreak => parts.push(Part::Text(" ".to_owned())),
            Event::Start(tag) if is_inline(tag.to_end()) => {}
            Event::End(tag) if is_inline(tag) => {}
            _ if parts.is_empty() => {}
            _ => break,
        }
    }
    if parts.is_empty() {
        return Said::from(thought.to_owned());
    }
    let goes_on = events.any(|event| {
        matches!(
            event,
            Event::Text(_) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_)
        )
    });
    if goes_on {
        parts.push(Part::Text(" …".to_owned()));
    }
    Said::parts(parts)
}

fn is_inline(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

fn said_markdown(ctx: &RowCtx<'_>, source: &str, t: &Tokens) -> El {
    let chips = super::pictures::link_chips(ctx.session, &ctx.sent, ctx.pictures, t);
    let (session, pressed, menu) = (ctx.session.to_owned(), document(ctx), document(ctx));
    let note = Markdown::new(source.to_owned())
        .dialect(attn_ui::markdown::DIALECT)
        .selectable(true)
        .input_transform(attn_ui::markdown::typeset(source))
        .style(attn_ui::system::note_style(t.text_primary, t));
    let chipped = move |note: Markdown| {
        note.link_pill(chips)
            .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                match super::pictures::in_link(href) {
                    Some(id) => super::pictures::open(state, &session, id, tx),
                    None => {
                        let text = pressed.references();
                        links::press(state, &pressed, text, href, links::follow_pressed, tx)
                    }
                }
            })
            .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                match super::pictures::in_link(href) {
                    Some(_) => tx.live_only(),
                    None => {
                        links::press_menu(&menu, menu.references(), href, at, links::follow, tx)
                    }
                }
            })
    };
    following(ctx, source, note, chipped, t)
}

fn note_markdown(
    ctx: &RowCtx<'_>,
    source: &str,
    streaming: bool,
    ink: rune::Color,
    t: &Tokens,
) -> El {
    let style = attn_ui::system::note_style(ink, t);
    let note = Markdown::new(source.to_owned())
        .dialect(attn_ui::markdown::DIALECT)
        .streaming(streaming)
        .selectable(true)
        .input_transform(attn_ui::markdown::typeset(source))
        .style(style);
    following(ctx, source, note, |note| note, t)
}

/// `markdown` with its links opening from the agent's machine, its pictures read from there, and
/// what `own` changes of either.
fn following(
    ctx: &RowCtx<'_>,
    source: &str,
    markdown: Markdown,
    own: impl FnOnce(Markdown) -> Markdown,
    t: &Tokens,
) -> El {
    let doc = document(ctx);
    let shown = images::in_message(source, &doc);
    let pictures = Rc::new(ctx.pictures.of_message(ctx.session, ctx.doc_host, &shown));
    let markdown = own(crate::markdown::linked(markdown, doc, pictures, t));
    let drawn = attn_ui::system::dress_with_mentions(markdown, t, crate::markdown::ids::is_mention)
        .build(attn_ui::kit(t));
    let copied = (ctx.pictures)
        .copied_in_message(ctx.session, ctx.doc_host, &shown)
        .into_iter()
        .map(|(path, made)| {
            let name = path.rsplit('/').next().unwrap_or(path);
            chat_measure(
                words(format!("{name} · {made}"), Type::Small, t.text_secondary)
                    .key(format!("{}.copied.{path}", ctx.view_id)),
            )
        });
    let references = document(ctx).references();
    let drawn = match opens(ctx.row) {
        true => references.keys(drawn),
        false => tells_of_presses(references.clone().keys(references.marks(drawn)), ctx.pane),
    };
    let body = col().w_full().child(drawn).children(copied);
    if shown.is_empty() {
        return body;
    }
    let (session, host) = (ctx.session.to_owned(), ctx.doc_host.map(str::to_owned));
    let body = body.on_layout_tx(move |state: &mut State, _, tx: &mut Tx| {
        images::want_message(state, &session, host.as_deref(), &shown, tx)
    });
    col().w_full().child(body)
}

fn document(ctx: &RowCtx<'_>) -> crate::markdown::Document {
    crate::markdown::Document {
        path: ctx.doc_path.to_owned(),
        session: Some(ctx.session.to_owned()),
        host: ctx.doc_host.map(str::to_owned),
        away: ctx.doc_away.map(str::to_owned),
        view: ctx.view_id.to_owned(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: ctx.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: ctx.notebook_root.map(str::to_owned),
        from: From::Desktop,
    }
}

fn assistant_markdown(ctx: &RowCtx<'_>, source: &str, streaming: bool, t: &Tokens) -> El {
    let style = attn_ui::system::laid_out(
        crate::markdown::look(t),
        Some(CHAT_MEASURE),
        (!ctx.folded_in).then_some(ctx.viewport_w),
    );
    let bars = format!("{}.", ctx.view_id.replace('/', "."));
    let view = ctx.view_id.to_owned();
    let copied = ctx.copied;
    let tok = *t;
    let md = Markdown::new(source.to_owned())
        .dialect(attn_ui::markdown::DIALECT)
        .streaming(streaming)
        .selectable(true)
        .input_transform(attn_ui::markdown::typeset(source))
        .scroll_wide(true)
        .code_frame(move |card, frame| {
            crate::markdown::with_copy(card, frame, &view, copied, &tok)
        });
    let md = crate::markdown::diagrams(md, bars, &style, t);
    following(ctx, source, md.style(style), |md| md, t)
}

struct CallPresentation {
    icon: &'static rune::Icon,
    verb: String,
    subject: Option<String>,
    extra_summary: Option<String>,
}

fn call_presentation(value: &Value, status: &str) -> CallPresentation {
    let kind = text(value, "kind");
    let name = text(value, "name");
    let server = value
        .get("server")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let raw_subject = value
        .get("subject")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let raw_summary = value
        .get("summary")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some(server) = server {
        let held = super::approval::held_back(value);
        let (subject, extra_summary) = match (raw_summary, raw_subject) {
            (Some(tool), Some(sub)) if !tool.eq_ignore_ascii_case(sub) => {
                (Some(tool.to_owned()), Some(sub.to_owned()))
            }
            (Some(tool), _) => (Some(tool.to_owned()), None),
            (None, sub) => (sub.map(str::to_owned), None),
        };
        return CallPresentation {
            icon: &attn_ui::icon::PLUG,
            verb: held.unwrap_or_else(|| server.to_owned()),
            subject,
            extra_summary,
        };
    }
    let verb_text = super::approval::held_back(value).unwrap_or_else(|| {
        if kind == "other" && (name.is_empty() || name.eq_ignore_ascii_case("other")) {
            "Tool".to_owned()
        } else {
            verb(kind, name, status)
        }
    });
    CallPresentation {
        icon: kind_icon(kind),
        verb: verb_text,
        subject: raw_subject.map(str::to_owned),
        extra_summary: None,
    }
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

fn read_line_numbers(text: &str, first_line: i64) -> Option<String> {
    let count = text.lines().count();
    if count == 0 {
        return None;
    }
    let start = first_line.max(1);
    let mut out = String::with_capacity(count * 5);
    for idx in 0..count {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&(start + idx as i64).to_string());
    }
    Some(out)
}

fn format_json_if_valid(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

/// What the agent said a command does, when its row holds the command too.
fn said_by_its_agent(value: &Value) -> Option<&str> {
    if text(value, "kind") != "execute" || value.get("server").is_some() {
        return None;
    }
    let command = Some(text(value, "subject")).filter(|command| !command.is_empty())?;
    let said = text(value, "summary");
    (!redundant_summary(said, "", text(value, "name"), Some(command))).then_some(said)
}

fn call_line(
    value: &Value,
    pres: CallPresentation,
    (repeat, combined_ms): (usize, Option<f64>),
    mark: CallMark,
    opens: Option<bool>,
) -> CallLine {
    let diff = value.get("diff");
    let counted = |field: &str| diff.and_then(|d| d.get(field)).and_then(Value::as_i64);
    let said = said_by_its_agent(value);
    let bare_command = said.filter(|said| {
        value
            .pointer("/command/text")
            .and_then(Value::as_str)
            .unwrap_or_else(|| text(value, "subject"))
            .contains(said)
    });
    let summary = match said {
        Some(_) => outcome(value, None),
        None => summary(
            value,
            &pres.verb,
            text(value, "name"),
            pres.subject.as_deref(),
            pres.extra_summary,
        ),
    };
    CallLine {
        kind: pres.icon,
        verb: (said.is_none()
            || bare_command.is_some()
            || super::approval::held_back(value).is_some())
        .then_some(pres.verb),
        what: match (bare_command, said) {
            (Some(command), _) => Some(CallWhat::Subject(command.to_owned())),
            (None, Some(said)) => Some(CallWhat::Said(said.to_owned())),
            (None, None) => pres.subject.map(CallWhat::Subject),
        },
        summary,
        added: counted("added"),
        removed: counted("removed"),
        repeat: (repeat > 1).then_some(repeat),
        took: (text(value, "status") != "running")
            .then(|| combined_ms.or_else(|| value.get("ms").and_then(Value::as_f64)))
            .flatten()
            .map(took),
        mark,
        acts: Vec::new(),
        opens,
    }
}

/// The call a working chat's live line shows.
pub(super) fn current_call(row: &Row, t: &Tokens) -> El {
    let value = row.value();
    let status = text(value, "status");
    let mark = match status {
        "failed" => CallMark::Failed,
        _ => CallMark::Done,
    };
    call_line(
        value,
        call_presentation(value, status),
        (1, None),
        mark,
        None,
    )
    .build(t)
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
    let diff = value.get("diff");
    let pres = call_presentation(value, status);
    let icon_glyph = pres.icon;
    let verb_text = pres.verb.clone();
    let subject = pres.subject.clone();
    let added = diff.and_then(|d| d.get("added")).and_then(Value::as_i64);
    let removed = diff.and_then(|d| d.get("removed")).and_then(Value::as_i64);
    let line = call_line(
        value,
        pres,
        (repeat, combined_ms),
        match status {
            "running" => CallMark::Running,
            "failed" => CallMark::Failed,
            "interrupted" => CallMark::Interrupted,
            _ => CallMark::Done,
        },
        opens,
    );
    let named = match &line.what {
        Some(CallWhat::Said(named) | CallWhat::Subject(named)) => named.as_str(),
        None => name,
    };
    let acts = super::call_acts::buttons(
        (ctx.pane, ctx.session, ctx.row.id()),
        "call",
        &super::call_acts::offered(ctx.row),
        named,
        ctx.asked,
        t,
    );
    let line = CallLine { acts, ..line }.build(t);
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
    let output_first_line = value
        .get("output")
        .and_then(|o| o.get("first_line"))
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or(1);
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
        let whole = value.get("command");
        let cmd = whole
            .map(|whole| text(whole, "text").to_owned())
            .or_else(|| subject.clone())
            .unwrap_or_else(|| name.to_owned());
        let cmd_kept = whole.map_or(Kept::Whole, |whole| kept(whole, Kept::Start));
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
        call_shell_card((cmd, cmd_kept), output, status == "running", copy, t)
    } else if kind == "read"
        && let Some((printed, out_kept)) = output
    {
        let path = subject.clone().unwrap_or_else(|| name.to_owned());
        let numbers = read_line_numbers(&printed, output_first_line);
        let lang = rune_kit::syntax::lang_for_path(&path);
        let copy = Some(copy_icon_button(
            printed.clone(),
            ctx.view_id,
            CALL_COPY_INDEX,
            ctx.copied,
            "Copy file snippet",
            false,
            t,
        ));
        call_read_card(path, numbers, printed, lang, out_kept, copy, t)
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

fn summary(
    value: &Value,
    verb: &str,
    name: &str,
    subject: Option<&str>,
    extra: Option<String>,
) -> Option<String> {
    let raw = extra.or_else(|| {
        value
            .get("summary")
            .and_then(Value::as_str)
            .filter(|s| !redundant_summary(s, verb, name, subject))
            .map(str::to_owned)
    });
    outcome(value, raw)
}

fn outcome(value: &Value, said: Option<String>) -> Option<String> {
    let parts: Vec<String> = said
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

#[cfg(test)]
mod tests {
    use attn_ui::system::{Part, Said};

    use super::{is_heading_only_thought, live_thought_text};

    #[test]
    fn is_heading_only_thought_classifies_stubs_and_prose() {
        let cases = [
            ("**Checking process IDs**", false, true),
            ("__Checking process IDs__", false, true),
            (
                "**Verifying race-condition behavior**\n\n**Guarding helper termination**",
                false,
                true,
            ),
            ("**Checking `parse_line` bounds**", false, true),
            ("**Checking Vec<String> bounds**", false, true),
            ("# Checking parser", false, true),
            ("## Checking `parse_line`\n\n**Running tests**", false, true),
            ("**Checking parser", true, true),
            ("**Checking parser ", true, true),
            ("**Checking parser*", true, true),
            ("**Checking *fast*", true, true),
            ("__Checking parser", true, true),
            ("**", true, true),
            ("__", true, true),
            ("**", false, false),
            ("__", false, false),
            ("**First heading**\n\n**Second heading", true, true),
            ("**First heading**\n\n**", true, true),
            ("**Checking `parse_line`", true, true),
            ("Some prose.\n\n**Second", true, false),
            ("**Heading** followed by prose", true, false),
            ("The loop stops early in `parse_line`.", false, false),
            (
                "**Confirming callers**\n\nThe fix is to drop the `pop`.",
                false,
                false,
            ),
            ("- **First**\n- **Second**", false, false),
            ("> **Quoted**", false, false),
            ("```\n**code**\n```", false, false),
            ("    **literal**", false, false),
            ("    **literal", true, false),
            ("\t**literal**", false, false),
            ("[**docs**](https://example.com)", false, false),
            ("*__italic bold__*", false, false),
            ("~~**struck**~~", false, false),
            (
                "| **A** | **B** |\n|---|---|\n| **C** | **D** |",
                false,
                false,
            ),
            ("---", false, false),
            ("***", false, false),
            ("#", false, false),
            ("", false, false),
            ("   \n\n  ", true, false),
        ];
        for (input, streaming, want) in cases {
            assert_eq!(
                is_heading_only_thought(input, streaming),
                want,
                "input={input:?} streaming={streaming}"
            );
        }
    }

    #[test]
    fn live_thought_extracts_newest_heading() {
        let text = |s: &str| Some(Said::parts([Part::Text(s.to_owned())]));
        let cases = [
            (
                "**Checking process IDs**",
                false,
                text("Checking process IDs"),
            ),
            (
                "**Verifying race-condition behavior**\n\n**Guarding helper termination**",
                false,
                text("Guarding helper termination"),
            ),
            (
                "**Checking `parse_line` bounds**",
                false,
                Some(Said::parts([
                    Part::Text("Checking ".to_owned()),
                    Part::Code("parse_line".to_owned()),
                    Part::Text(" bounds".to_owned()),
                ])),
            ),
            (
                "# Checking `parse_line`",
                false,
                Some(Said::parts([
                    Part::Text("Checking ".to_owned()),
                    Part::Code("parse_line".to_owned()),
                ])),
            ),
            ("**Checking parser", true, text("Checking parser")),
            ("**Checking parser*", true, text("Checking parser")),
            (
                "**First**\n\n**Second `foo`",
                true,
                Some(Said::parts([
                    Part::Text("Second ".to_owned()),
                    Part::Code("foo".to_owned()),
                ])),
            ),
            ("**First**\n\n**", true, text("First")),
            ("**", true, None),
            ("__", true, None),
            ("", false, None),
            ("   ", true, None),
        ];
        for (input, streaming, want) in cases {
            assert_eq!(
                live_thought_text(input, streaming),
                want,
                "input={input:?} streaming={streaming}"
            );
        }
    }
}
