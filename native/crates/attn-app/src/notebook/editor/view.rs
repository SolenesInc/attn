//! How the editor draws: one row per line, built only near the viewport, each a `rich()` text
//! laid out on its own; the caret, the selection and find's matches drawn over the rows; rules,
//! images and the front matter card as rows of their own.

use std::borrow::Cow;

use attn_ui::Tokens;
use attn_ui::blocks::Surface;
use attn_ui::system::{
    ALERT_RAIL, LIST_MARKER_GAP, QUOTE_PAD, QUOTE_RAIL, Reading, TASK_BOX, Type, WRITTEN_GUTTER,
    WRITTEN_MEASURE, alert_heading, code_band_edge, hung_marks, list_marker_box, quote_rail,
    read_aside, row_box, task_ring, words, written_as, written_footnote_span,
};
use rune::text::{Span, TextHighlight};
use rune::{Color, El, GrowthSpec, Phase, Tx, col, el, rich, row, text};

use super::markdown::{Alert, BULLET, LineKind, ListMarker, Shown, Style};
use super::{CODE_BAND_INSET, Editor, Pos};
use crate::State;

/// How far left of a row the tick for an edit it does not draw stands: clear of the code band,
/// which reaches `CODE_BAND_INSET` left of the text.
const CHANGE_MARK_OFFSET: f32 = super::CODE_BAND_INSET + 6.0;
const CHANGE_MARK_W: f32 = 3.0;
/// Minimum vertical space between a wide block's left edge and its change tick inside a card.
const WIDE_MARK_OFFSET: f32 = 8.0;

/// Rows not built yet are this tall until they are: one line of the note's text.
fn estimated_row() -> f32 {
    Reading::Text.written().line_px()
}

/// An image not read yet holds this much room.
const IMAGE_ESTIMATE: f32 = 220.0;

/// How the editor finds itself in the window's state from a handler.
pub(crate) type Access = for<'a> fn(&'a mut State, &str) -> Option<&'a mut Editor>;
/// How the editor finds itself in the window's state to build a row.
pub(crate) type Read = for<'a> fn(&'a State, &str) -> Option<&'a Editor>;

/// The editor keyed `key`, labelled `label` for assistive technology, its lines at the
/// manuscript's measure centred across the page, hanging the caret's marks in the gutter when the
/// page leaves one. Rows build only near the viewport, each keyed by its line's id so a row keeps
/// its layout while lines come and go.
pub(crate) fn view(
    editor: &Editor,
    key: &str,
    label: &str,
    (read, access): (Read, Access),
    (file_uri, draft, glow, has_comment): (
        Option<&str>,
        Option<&crate::markdown::drafts::Draft>,
        Option<&str>,
        bool,
    ),
    now_ms: i64,
    t: &Tokens,
) -> El {
    let caret_mark_id = editor.mark_at_caret(draft);
    let active_mark = draft.zip(caret_mark_id.as_deref()).and_then(|(d, id)| {
        d.marks
            .iter()
            .find(|m| m.id == id)
            .map(|m| (editor.doc.caret.line, m))
    });
    let has_active_mark = active_mark.is_some();
    let match_lines = editor.find_match_lines();
    let row_uri = file_uri.map(str::to_owned);
    let row_glow = glow.map(str::to_owned).or_else(|| caret_mark_id.clone());
    let row_caret_mark = caret_mark_id;
    let (row_key, build_key) = (key.to_owned(), key.to_owned());
    let ids = editor.doc.ids();
    let tokens = *t;
    let rows = col()
        .key(format!("{key}.rows"))
        .w_full()
        .max_w(WRITTEN_MEASURE)
        .self_center()
        .growth(GrowthSpec::default())
        .virtual_rows(
            editor.doc.len(),
            estimated_row(),
            move |_: &State, i| -> Cow<'_, str> {
                Cow::Owned(format!(
                    "{row_key}.line.{}",
                    ids.get(i).copied().unwrap_or(i as u64)
                ))
            },
            move |state: &State, i| match read(state, &build_key) {
                Some(editor) if i < editor.doc.len() => {
                    let place =
                        crate::notebook::place_of_editor(state, &build_key).unwrap_or_default();
                    let draft = row_uri.as_deref().and_then(|u| state.drafts.get(u));
                    let marks = RowMarks {
                        draft,
                        glow: row_glow.as_deref(),
                        has_active_mark,
                        has_comment,
                        match_lines: &match_lines,
                    };
                    let row = line_row(
                        editor,
                        (&state.pictures, &place),
                        marks,
                        &build_key,
                        i,
                        access,
                        &tokens,
                    );
                    if super::margin::beside(editor) {
                        return row;
                    }
                    let under_mark = draft.zip(row_caret_mark.as_deref()).and_then(|(d, id)| {
                        d.marks
                            .iter()
                            .find(|m| m.id == id)
                            .map(|m| (editor.doc.caret.line, m))
                    });
                    let now_ms = state.window.now_ms;
                    match super::margin::under(editor, &build_key, i, under_mark, now_ms, &tokens) {
                        Some(cards) => {
                            let line = format!("{build_key}.line.{}", editor.doc.id(i));
                            col()
                                .w_full()
                                .child(row.key(format!("{line}.text")))
                                .child(cards)
                        }
                        None => row,
                    }
                }
                _ => el(),
            },
        )
        .virtual_rows_version(editor.doc.structure);
    let key_for_keys = key.to_owned();
    let key_for_width = key.to_owned();
    let key_for_outside = key.to_owned();
    let key_for_focus = key.to_owned();
    let textbox = col()
        .key(key.to_owned())
        .role("textbox")
        .label(label)
        .a11y_text(
            editor.text(),
            editor.doc.offset(editor.doc.anchor),
            editor.doc.offset(editor.doc.caret),
            editor.caret_row_wraps(),
        )
        .focusable(true)
        .w_full()
        .on_press_outside(move |state: &mut State, tx: &mut Tx| {
            let mine = tx.focused() == Some(key_for_outside.as_str());
            if let Some(editor) = access(state, &key_for_outside)
                && editor.focused
            {
                editor.focused = false;
                editor.preedit = None;
                if mine {
                    tx.blur();
                }
                state.notebook.revision += 1;
            }
        })
        .on_focus_change(move |state: &mut State, focused, _: &mut Tx| {
            if let Some(editor) = access(state, &key_for_focus)
                && editor.focused
                && !focused
            {
                editor.focused = false;
                editor.preedit = None;
                state.notebook.revision += 1;
            }
        })
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            if crate::notebook::review::is_next_key(state, ev, tx)
                && crate::notebook::review::next_in(state, &key_for_keys, tx)
            {
                return true;
            }
            if crate::notebook::agent::is_send_key(state, ev, tx)
                && crate::notebook::agent::send_active(state, tx)
            {
                return true;
            }
            if tx
                .focused()
                .is_some_and(|f| super::margin::holds(&key_for_keys, f))
            {
                return false;
            }
            let now = tx.clock();
            let Some(editor) = access(state, &key_for_keys) else {
                return false;
            };
            editor.focused = true;
            if super::margin::is_refine_key(ev)
                && crate::notebook::editor::margin::open_menu(state, &key_for_keys, tx)
            {
                return true;
            }
            let Some(editor) = access(state, &key_for_keys) else {
                return false;
            };
            if matches!(ev.key, rune::Key::Command('f')) && !ev.mods.shift {
                super::find::open(editor, &key_for_keys, tx);
                state.notebook.revision += 1;
                return true;
            }
            let handled = super::on_key(editor, ev, now, tx);
            if handled {
                crate::notebook::edited_editor(state, &key_for_keys, tx);
            }
            handled
        })
        .child(rows)
        .children(super::margin::column(editor, key, active_mark, now_ms, t));
    row()
        .key(format!("{key}.page"))
        .w_full()
        .justify_center()
        .on_layout(move |state: &mut State, r: [f32; 4]| {
            let page_width = r[2];
            let width = page_width.min(WRITTEN_MEASURE);
            let margin = (page_width - width) / 2.0;
            let gutter = if margin >= WRITTEN_GUTTER {
                margin
            } else {
                0.0
            };
            let moved = read(state, &key_for_width).is_some_and(|e| {
                (e.page_width - page_width).abs() > 0.5 || (e.gutter - gutter).abs() > 0.5
            });
            if moved && let Some(editor) = access(state, &key_for_width) {
                editor.width = width;
                editor.page_width = page_width;
                editor.gutter = gutter;
            }
        })
        .child(textbox)
}

fn range_has_line(sorted: &[usize], lines: &std::ops::Range<usize>) -> bool {
    let idx = sorted.partition_point(|&l| l < lines.start);
    sorted.get(idx).is_some_and(|&l| l < lines.end)
}

fn code_held_open(editor: &Editor, lines: &std::ops::Range<usize>, has_comment: bool) -> bool {
    editor.touches(lines)
        || editor.attribution.shows_in(lines)
        || editor.margin.shows_in(editor, lines)
        || (has_comment && {
            let (a, b) = editor.doc.range();
            a.line < lines.end && b.line >= lines.start
        })
}

fn is_collapsed_code(
    editor: &Editor,
    lines: &std::ops::Range<usize>,
    has_comment: bool,
    match_lines: &[usize],
) -> bool {
    let closed = matches!(
        editor.kinds().get(lines.end.saturating_sub(1)),
        Some(LineKind::Fence { open: false, .. })
    );
    closed && !code_held_open(editor, lines, has_comment) && !range_has_line(match_lines, lines)
}

/// The row that draws line `line`: the first line of a collapsed block, which draws the lines
/// after it, else the line's own.
pub(super) fn drawing_row(editor: &Editor, line: usize) -> usize {
    match editor.kinds().get(line) {
        Some(LineKind::FrontMatter { card: true, .. }) if !editor.editing_front_matter() => editor
            .kinds()[..=line]
            .iter()
            .rposition(|k| matches!(k, LineKind::FrontMatter { first: true, .. }))
            .unwrap_or(line),
        Some(LineKind::Table { lines, .. }) if !editor.touches(lines) => lines.start,
        Some(LineKind::Mermaid { lines, .. }) if !editor.touches(lines) => lines.start,
        Some(LineKind::Fence { lines, .. } | LineKind::Code { lines })
            if is_collapsed_code(editor, lines, false, &[]) =>
        {
            lines.start
        }
        _ => line,
    }
}

/// A tick beside a row in the colour of an author whose edit in `lines` the row does not draw.
fn hidden_mark_at(
    editor: &Editor,
    lines: std::ops::Range<usize>,
    removals_only: bool,
    offset: f32,
    t: &Tokens,
) -> Option<El> {
    let ink = editor.attribution.hidden_mark(lines, removals_only, t)?;
    Some(
        el().absolute(-offset, 0.0)
            .w(CHANGE_MARK_W)
            .h(estimated_row())
            .fill(ink),
    )
}

fn hidden_mark(
    editor: &Editor,
    lines: std::ops::Range<usize>,
    removals_only: bool,
    t: &Tokens,
) -> Option<El> {
    hidden_mark_at(editor, lines, removals_only, CHANGE_MARK_OFFSET, t)
}

#[derive(Clone, Copy)]
struct RowMarks<'a> {
    draft: Option<&'a crate::markdown::drafts::Draft>,
    glow: Option<&'a str>,
    has_active_mark: bool,
    has_comment: bool,
    match_lines: &'a [usize],
}

fn wide_block_width(editor: &Editor, has_active_mark: bool) -> f32 {
    if super::margin::has_side_cards(editor, has_active_mark) {
        editor.width.max(1.0)
    } else if editor.page_width > 1.0 {
        editor.page_width
    } else {
        WRITTEN_MEASURE
    }
    .floor()
}

fn wide_wrap(width: f32, inner: El, mark: Option<El>) -> El {
    col()
        .w_full()
        .items_center()
        .child(col().w(width).min_w(width).child(inner).children(mark))
}

fn role_ink(role: Reading, shown: &Shown, checked_done: bool, t: &Tokens) -> Color {
    match role {
        Reading::Title => t.text_primary,
        Reading::Heading => text_ink(t),
        Reading::Subheading => t.text_primary.alpha(0.8),
        Reading::Item if checked_done || shown.footnote_def => t.text_secondary,
        Reading::Text if shown.quote => t.text_secondary,
        _ => text_ink(t),
    }
}

#[allow(clippy::too_many_arguments)]
fn list_decoration(
    shown: &Shown,
    active: bool,
    quote_w: f32,
    list_w: f32,
    top: f32,
    key: &str,
    row_key: &str,
    i: usize,
    access: Access,
    t: &Tokens,
) -> Option<El> {
    if active || list_w <= 0.0 {
        return None;
    }
    let marker = shown.list.as_ref()?;
    if let Some((_, checked)) = shown.task {
        let x = quote_w + (list_w - TASK_BOX - LIST_MARKER_GAP).max(0.0);
        let key = key.to_owned();
        return Some(
            task_ring(checked, t)
                .key(format!("{row_key}.task"))
                .role("checkbox")
                .checked(checked)
                .label(shown.text.clone())
                .cursor(rune::Cursor::Pointer)
                .absolute(x, top)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    if let Some(editor) = access(state, &key)
                        && editor.toggle_task_line(i, tx.clock())
                    {
                        crate::notebook::edited_editor(state, &key, tx);
                    }
                }),
        );
    }
    let (glyph, tabular) = match marker {
        ListMarker::Bullet => (BULLET.to_owned(), false),
        ListMarker::Ordered(num) => (num.clone(), true),
    };
    Some(list_marker_box(glyph, list_w, tabular, t.accent.alpha(0.6)).absolute(quote_w, top))
}

fn wrap_indented(
    body: El,
    top: f32,
    bottom: f32,
    indent: f32,
    key: &str,
    i: usize,
    access: Access,
) -> El {
    row_box(col().w_full().child(body), top, bottom, indent)
        .w_full()
        .with_press_from(key, i, access, [-indent, -top])
}

fn line_row(
    editor: &Editor,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    i: usize,
    access: Access,
    t: &Tokens,
) -> El {
    let row_key = format!("{key}.line.{}", editor.doc.id(i));
    match &editor.kinds()[i] {
        LineKind::FrontMatter { card: true, first } if !editor.editing_front_matter() => {
            if *first {
                let end = editor.kinds()[i..]
                    .iter()
                    .position(|k| !matches!(k, LineKind::FrontMatter { .. }))
                    .map_or(editor.kinds().len(), |n| i + n);
                let width = wide_block_width(editor, marks.has_active_mark);
                let (_, bottom) = editor.row_vertical_pad(i);
                let card = front_matter_card(editor, (key, &row_key), access, t);
                let mark = hidden_mark_at(editor, i..end, false, WIDE_MARK_OFFSET, t);
                row_box(wide_wrap(width, card, mark), 0.0, bottom, 0.0).key(row_key)
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Rule if !editor.active(i) => col()
            .key(row_key)
            .w_full()
            .h(estimated_row())
            .justify_center()
            .child(el().w_full().h(1.0).fill(t.border.alpha(0.3)))
            .children(hidden_mark(editor, i..i + 1, false, t))
            .with_press(key, i, access),
        LineKind::Table { first, lines }
            if !editor.touches(lines) && !range_has_line(marks.match_lines, lines) =>
        {
            if *first {
                table_block(editor, marks, key, &row_key, lines.clone(), access, t).key(row_key)
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Mermaid { first, lines, .. } if !editor.touches(lines) => {
            if *first {
                mermaid_block(
                    editor,
                    marks.has_active_mark,
                    key,
                    &row_key,
                    lines.clone(),
                    access,
                    t,
                )
                .key(row_key)
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Image { alt, src } if !editor.active(i) => {
            let width = wide_block_width(editor, marks.has_active_mark);
            let pic = image_row(width, (pictures, place), alt, src, t).with_press(key, i, access);
            let mark = hidden_mark_at(editor, i..i + 1, false, WIDE_MARK_OFFSET, t);
            wide_wrap(width, pic, mark).key(row_key)
        }
        LineKind::Callout { alert, head } => {
            let alert = *alert;
            let accent = alert_color(alert, t);
            let active = editor.active(i);
            let (top, bottom) = editor.row_vertical_pad(i);
            let rail_inset = ALERT_RAIL + QUOTE_PAD;
            let (content, list_dec) = if *head && !active {
                let key = key.to_owned();
                let heading = row_box(
                    alert_heading(alert_icon(alert), alert.title(), accent),
                    top,
                    bottom,
                    rail_inset,
                )
                .w_full()
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    if let Some(editor) = access(state, &key) {
                        editor.focused = true;
                        let end = editor.doc.line(i).len();
                        editor.move_to(Pos::new(i, end), false);
                        tx.focus(key.clone(), false);
                    }
                    crate::notebook::edited_editor(state, &key, tx);
                });
                (heading, None)
            } else {
                let (shown, spans, role) = editor.row_text(i, Some(t));
                let row_line_marks = editor.line_marks(marks.draft, i);
                let checked_done = !active && matches!(shown.task, Some((_, true)));
                let ink = if *head {
                    accent
                } else {
                    role_ink(role, &shown, checked_done, t)
                };
                let indent = editor.row_indent(i, active);
                let list_w = (indent - rail_inset).max(0.0);
                let dec = list_decoration(
                    &shown, active, rail_inset, list_w, top, key, &row_key, i, access, t,
                );
                let body = text_row(
                    editor,
                    key,
                    i,
                    &shown,
                    spans,
                    role,
                    ink,
                    checked_done,
                    false,
                    (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                    access,
                    t,
                );
                let wrapped = wrap_indented(body, top, bottom, indent, key, i, access);
                (wrapped, dec)
            };
            let rail = quote_rail(ALERT_RAIL, false, accent);
            col()
                .key(row_key)
                .w_full()
                .child(content)
                .child(rail)
                .children(list_dec)
                .children(hidden_mark(editor, i..i + 1, false, t))
        }
        LineKind::Fence { lines, .. } | LineKind::Code { lines }
            if is_collapsed_code(editor, lines, marks.has_comment, marks.match_lines) =>
        {
            if i == lines.start {
                code_block(editor, marks, key, &row_key, lines.clone(), access, t).key(row_key)
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { .. } => {
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            let block = editor.code_block(i);
            let is_open = i == block.start;
            let is_close = i + 1 == block.end;
            let color = match editor.kinds()[i] {
                LineKind::Fence { .. } | LineKind::Mermaid { fence: true, .. } => t.text_tertiary,
                LineKind::Code { .. } => {
                    attn_ui::colors::syntax(t.dark).color(rune_kit::syntax::Syntax::Variable)
                }
                _ => t.text_primary,
            };
            let top = if is_open { 6.0 } else { 0.0 };
            let bottom = if is_close { 6.0 } else { 0.0 };
            let text_w = editor.row_text_width(i, editor.active(i));
            let band = code_band_edge(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                is_open,
                is_close,
                code_band(t),
                t.border.alpha(0.3),
            );
            let inner = col().w(text_w).child(text_row(
                editor,
                key,
                i,
                &shown,
                spans,
                role,
                color,
                false,
                false,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                access,
                t,
            ));
            let inner = wrap_indented(inner, top, bottom, CODE_BAND_INSET, key, i, access);
            col()
                .key(row_key)
                .w_full()
                .child(band)
                .child(inner)
                .children(hidden_mark(editor, i..i + 1, true, t))
        }
        LineKind::FrontMatter { .. } => {
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            text_row(
                editor,
                key,
                i,
                &shown,
                spans,
                role,
                t.text_primary,
                false,
                true,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                access,
                t,
            )
            .key(row_key)
        }
        _ => {
            let active = editor.active(i);
            let (shown, spans, role) = editor.row_text(i, Some(t));
            if !active && editor.doc.line(i).is_empty() && shown.text.is_empty() {
                return col()
                    .key(row_key)
                    .w_full()
                    .h(editor.blank_row_height(i))
                    .children(hidden_mark(editor, i..i + 1, false, t))
                    .with_press(key, i, access);
            }
            let row_line_marks = editor.line_marks(marks.draft, i);
            let checked_done = !active && matches!(shown.task, Some((_, true)));
            let ink = role_ink(role, &shown, checked_done, t);
            let indent = editor.row_indent(i, active);
            let (top, bottom) = editor.row_vertical_pad(i);
            let quote_w = if shown.quote {
                QUOTE_RAIL + QUOTE_PAD
            } else {
                0.0
            };
            let list_w = (indent - quote_w).max(0.0);
            let dec = list_decoration(
                &shown, active, quote_w, list_w, top, key, &row_key, i, access, t,
            );
            let wrapped = indent > 0.0 || top > 0.0 || bottom > 0.0;
            let body = text_row(
                editor,
                key,
                i,
                &shown,
                spans,
                role,
                ink,
                checked_done,
                !wrapped,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                access,
                t,
            );
            let rail = shown
                .quote
                .then(|| quote_rail(QUOTE_RAIL, true, t.accent.alpha(0.5)));
            let row_el = if wrapped {
                col()
                    .w_full()
                    .child(wrap_indented(body, top, bottom, indent, key, i, access))
                    .children(rail)
                    .children(dec)
            } else {
                body.children(rail).children(dec)
            };
            row_el
                .key(row_key)
                .description(if !shown.broken.is_empty() {
                    "Link target not found in the notebook"
                } else {
                    ""
                })
        }
    }
}

/// The spans of a line's styles: weight, slant, type and size, which its row is drawn and
/// measured with alike, and in `t`'s colours when given, its bullet in the brand colour and a
/// link to a missing note in it too, underlined in dashes of the error colour and followed by its
/// warning.
pub(crate) fn spans(shown: &Shown, italic_quote: bool, t: Option<&Tokens>) -> Vec<Span> {
    let mut spans = Vec::new();
    for (range, style) in &shown.styles {
        let span = Span::new(range.start, range.end);
        let span = match style {
            Style::Strong => span.bold(),
            Style::Emphasis => span.italic(),
            Style::Code => attn_ui::system::written_code_span(span, t.map(|t| t.bg_elevated)),
            Style::Strike => span,
            Style::Link => match t {
                Some(t) => span.color(t.accent),
                None => span,
            },
            Style::Mark => match t {
                Some(t) => span.color(t.text_tertiary),
                None => span,
            },
            Style::Heading(_) => span.bold(),
            Style::FootnoteSup => match t {
                Some(t) => span.color(t.accent),
                None => span,
            },
            Style::FootnoteRef => written_footnote_span(span, t.map(|t| t.accent)),
            Style::FootnoteDef => written_footnote_span(span, t.map(|t| t.text_tertiary)).bold(),
        };
        spans.push(span);
    }
    if italic_quote {
        spans.push(Span::new(0, shown.text.len()).italic());
    }
    let Some(t) = t else {
        return spans;
    };
    for (link, mark) in &shown.broken {
        spans.push(
            Span::new(link.start, link.end)
                .color(t.brand)
                .underline_dashed(t.error.alpha(0.5)),
        );
        spans.push(Span::new(mark.start, mark.end).color(t.error));
    }
    spans
}

#[allow(clippy::too_many_arguments)]
fn text_row(
    editor: &Editor,
    key: &str,
    i: usize,
    shown: &Shown,
    spans: Vec<Span>,
    role: Reading,
    color: Color,
    checked_done: bool,
    bind_press: bool,
    (line_marks, glow): (&[super::LineMark], Option<&str>),
    access: Access,
    t: &Tokens,
) -> El {
    let caret_here = editor.focused && editor.doc.caret.line == i;
    let (a, b) = editor.doc.range();
    let mut highlights = Vec::new();
    let mut deleted_marks = Vec::new();
    for mark in line_marks {
        let from = shown.to_display(mark.cols.start);
        let to = shown.to_display(mark.cols.end);
        if to <= from {
            continue;
        }
        let bg = crate::markdown::annotating::mark_wash(
            glow == Some(mark.id.as_str()),
            mark.deletion,
            t,
        );
        highlights.push(TextHighlight::new(from..to, bg));
        if mark.deletion {
            deleted_marks.push(from..to);
        }
    }
    let (marks, tints) = editor.attribution.decorate(i, shown, t);
    highlights.extend(tints);
    let removed = super::margin::removed(editor, i, shown);
    highlights.extend(
        removed
            .iter()
            .map(|r| TextHighlight::new(r.clone(), t.error.alpha(0.12))),
    );
    highlights.extend(
        shown
            .added
            .iter()
            .map(|r| TextHighlight::new(r.clone(), t.success.alpha(0.16)).color(t.success)),
    );
    if let Some(find) = editor.query() {
        for m in super::find::find_in(&shown.text, find) {
            highlights.push(TextHighlight::new(m, find_color(t)));
        }
    }
    if a != b && a.line <= i && i <= b.line {
        let from = if a.line == i {
            shown.to_display(a.col)
        } else {
            0
        };
        let to = if b.line == i {
            shown.to_display(b.col)
        } else {
            shown.text.len()
        };
        if to > from {
            highlights.push(TextHighlight::new(from..to, selection_color(t)));
        }
    }
    let spans: Vec<Span> = spans.into_iter().chain(marks).collect();
    let (display, spans, preedit_shift) = match (&editor.preedit, caret_here) {
        (Some(preedit), true) => {
            let at = shown.to_display(editor.doc.caret.col);
            let mut text = shown.text.clone();
            text.insert_str(at, preedit);
            let mut spans: Vec<Span> = spans
                .into_iter()
                .map(|mut s| {
                    if s.start as usize >= at {
                        s.start += preedit.len() as u32;
                    }
                    if s.end as usize > at {
                        s.end += preedit.len() as u32;
                    }
                    s
                })
                .collect();
            spans.push(Span::new(at, at + preedit.len()).underline(t.text_primary));
            (text, spans, Some((at, preedit.len())))
        }
        _ => (shown.text.clone(), spans, None),
    };
    let shift = |r: std::ops::Range<usize>| match preedit_shift {
        Some((at, len)) => {
            let s = if r.start >= at {
                r.start + len
            } else {
                r.start
            };
            let e = if r.end > at { r.end + len } else { r.end };
            s..e
        }
        None => r,
    };
    let inline_strikes = shown
        .styles
        .iter()
        .filter(|(_, style)| *style == Style::Strike)
        .map(|(r, _)| {
            let r = shift(r.clone());
            (r.start, r.end, None)
        });
    let done_strike =
        (checked_done && !display.is_empty()).then_some((0, display.len(), Some(t.text_secondary)));
    let style = role.written();
    let body = written_as(rich(display, spans), role)
        .color(color)
        .wrap()
        .w_full()
        .text_highlights(highlights)
        .strikes(
            removed
                .into_iter()
                .chain(deleted_marks)
                .map(|r| {
                    let r = shift(r);
                    (r.start, r.end, Some(t.error))
                })
                .chain(inline_strikes)
                .chain(done_strike),
        );
    let mut line = col().w_full().child(body);
    if bind_press {
        line = line.with_press(key, i, access);
    }
    if let Some(hanging) = editor.hung_mark(i) {
        let (marks, [x, y]) = (hanging.source, hanging.at);
        let drawn = match hanging.rtl {
            true => RIGHT_TO_LEFT_MARK,
            false => "",
        };
        let selected = editor
            .selected_cols(i)
            .map(|cols| cols.start.max(marks.start)..cols.end.min(marks.end))
            .filter(|cols| cols.start < cols.end)
            .map(|cols| {
                let at = |col: usize| col - marks.start + drawn.len();
                TextHighlight::new(at(cols.start)..at(cols.end), selection_color(t))
            });
        line = line.child(
            hung_marks(text(format!("{drawn}{}", &editor.doc.line(i)[marks])))
                .key(format!("{key}.marks"))
                .color(t.text_tertiary)
                .text_highlights(selected)
                .absolute(x, y)
                .with_press_from(key, i, access, [x, y]),
        );
    }
    if caret_here {
        let r = editor.caret_rect();
        let x = match &editor.preedit {
            Some(p) => r[0] + rune::text::advance(p, style),
            None => r[0],
        };
        line = line.child(
            el().key(format!("{key}.caret"))
                .absolute(x, r[1])
                .w(1.5)
                .h(r[3].max(style.line_px() * 0.8))
                .fill(t.text_primary)
                .ime_cursor(),
        );
    }
    line
}

/// The ink a note's text is written in, matching Read mode's `document_style`.
fn text_ink(t: &Tokens) -> Color {
    t.text_primary.alpha(0.9)
}

fn alert_color(alert: Alert, t: &Tokens) -> Color {
    match alert {
        Alert::Note => t.accent,
        Alert::Tip => t.success,
        Alert::Important => t.merged,
        Alert::Warning => t.warning,
        Alert::Caution => t.error,
    }
}

fn alert_icon(alert: Alert) -> &'static rune::Icon {
    match alert {
        Alert::Note => &attn_ui::icon::ALERT_NOTE,
        Alert::Tip => &attn_ui::icon::ALERT_TIP,
        Alert::Important => &attn_ui::icon::ALERT_IMPORTANT,
        Alert::Warning => &attn_ui::icon::ALERT_WARNING,
        Alert::Caution => &attn_ui::icon::ALERT_CAUTION,
    }
}

/// A code block's band: the editor's ground raised half a step.
fn code_band(t: &Tokens) -> Color {
    t.bg_elevated.alpha(0.5)
}

/// Sets the marks a right-to-left row hangs as right-to-left text, in the order that row reads
/// them.
const RIGHT_TO_LEFT_MARK: &str = "\u{200F}";

fn selection_color(t: &Tokens) -> Color {
    t.accent.alpha(0.3)
}

fn find_color(t: &Tokens) -> Color {
    t.warning.alpha(0.25)
}

trait Press {
    fn with_press(self, key: &str, i: usize, access: Access) -> El;
    fn with_press_from(self, key: &str, i: usize, access: Access, origin: [f32; 2]) -> El;
}

impl Press for El {
    /// A press in row `i` places the caret where it lands; a drag extends the selection; two
    /// presses select the word and three the line. ⌘ or Ctrl with a press follows a link.
    fn with_press(self, key: &str, i: usize, access: Access) -> El {
        self.with_press_from(key, i, access, [0.0, 0.0])
    }

    /// [`Press::with_press`] on an element drawn at `origin` within row `i`.
    fn with_press_from(self, key: &str, i: usize, access: Access, [ox, oy]: [f32; 2]) -> El {
        let key = key.to_owned();
        self.on_drag(move |state: &mut State, d, tx: &mut Tx| {
            let (x, y) = (d.x + ox, d.y + oy);
            let follow_link = matches!(d.phase, Phase::Down) && (tx.mods().cmd || tx.mods().ctrl);
            let Some(editor) = access(state, &key) else {
                return;
            };
            let at = editor.hit(i, x, y);
            if follow_link && let Some(href) = editor.link_at(i, x, y) {
                crate::notebook::follow_link(state, &key, &href, tx);
                return;
            }
            match (d.phase, d.clicks) {
                (Phase::Down, 2) => {
                    let (a, b) = editor.word_at(at);
                    editor.doc.select(a, b);
                }
                (Phase::Down, n) if n >= 3 => {
                    let len = editor.doc.line(i).len();
                    editor.doc.select(Pos::new(i, 0), Pos::new(i, len));
                }
                (Phase::Down, _) => editor.move_to(at, tx.mods().shift),
                _ if d.clicks <= 1 => editor.move_to(at, true),
                _ => {}
            }
            editor.focused = true;
            tx.focus(key.clone(), false);
            crate::notebook::edited_editor(state, &key, tx);
        })
    }
}

fn markdown_block(
    editor: &Editor,
    marks: RowMarks<'_>,
    key: &str,
    (memo_key, label, table): (String, &'static str, bool),
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    let width = wide_block_width(editor, marks.has_active_mark);
    let slice = &editor.doc.lines()[lines.clone()];
    let marks_hash = editor.block_highlights_hash(marks.draft, lines.clone(), marks.glow);
    let rendered = rune::memo(memo_key, (slice, width.to_bits(), marks_hash, *t), || {
        let mut source = String::with_capacity(slice.iter().map(|l| l.len() + 1).sum());
        for (idx, line) in slice.iter().enumerate() {
            if idx > 0 {
                source.push('\n');
            }
            let strip = super::block_line_strip(slice, table, idx);
            source.push_str(&line[strip..]);
        }
        let highlights = editor.block_highlights(marks.draft, lines.clone(), table, marks.glow, t);
        let style = attn_ui::system::laid_out(crate::markdown::look(t), None, Some(width));
        rune_kit::Markdown::new(source)
            .scroll_wide(true)
            .highlights(highlights)
            .style(style)
            .build(attn_ui::kit(t))
    });
    let enter_line = lines.start;
    let key = key.to_owned();
    let block = col().w_full().label(label).child(rendered).on_press_tx(
        move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = access(state, &key) {
                editor.focused = true;
                editor.move_to(Pos::new(enter_line, 0), false);
                tx.focus(key.clone(), false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        },
    );
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, block, mark)
}

fn table_block(
    editor: &Editor,
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    markdown_block(
        editor,
        marks,
        key,
        (format!("{row_key}.table"), "Edit table", true),
        lines,
        access,
        t,
    )
}

fn code_block(
    editor: &Editor,
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    markdown_block(
        editor,
        marks,
        key,
        (format!("{row_key}.code"), "Edit code block", false),
        lines,
        access,
        t,
    )
}

fn mermaid_block(
    editor: &Editor,
    has_active_mark: bool,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    let width = wide_block_width(editor, has_active_mark);
    let slice = &editor.doc.lines()[lines.clone()];
    let memo_key = format!("{row_key}.mermaid");
    let bars = format!("{row_key}.mermaid.");
    let diagram = rune::memo(memo_key, (slice, width.to_bits(), *t), || {
        let source = slice.join("\n");
        let read = crate::markdown::diagrams(rune_kit::Markdown::new(source), bars.clone(), t);
        let style = attn_ui::system::laid_out(
            attn_ui::system::read_alone_style(t.text_secondary, t),
            None,
            Some(width),
        );
        read.style(style).build(attn_ui::kit(t))
    });
    let enter = (lines.start + 1).min(lines.end.saturating_sub(1));
    let key = key.to_owned();
    let inner = col()
        .w_full()
        .label("Edit Mermaid diagram")
        .child(diagram)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = access(state, &key) {
                editor.focused = true;
                editor.move_to(Pos::new(enter, 0), false);
                tx.focus(key.clone(), false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        });
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, inner, mark)
}

/// An image alone on its line: the picture, fitted to the card's width, or what it is and that
/// it could not be found.
fn image_row(
    max_width: f32,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    alt: &str,
    src: &str,
    t: &Tokens,
) -> El {
    let name = if alt.is_empty() { src } else { alt }.to_owned();
    let found = if let Some(host) = place.host.as_deref() {
        place
            .doc_abs
            .as_deref()
            .and_then(|doc| crate::markdown::links::resolve(doc, src))
            .and_then(|target| match target {
                crate::markdown::links::Target::Local(abs) => {
                    Some(pictures.of(Some(host)).get(&abs).cloned())
                }
                _ => None,
            })
            .unwrap_or(Some(None))
    } else {
        match Editor::note_of(src, &place.dir) {
            Some(path) => pictures
                .of_notebook(place.root.as_deref())
                .get(&path)
                .cloned(),
            None => Some(None),
        }
    };
    let body = match found {
        Some(Some(image)) => {
            let [w, h] = image.size().unwrap_or([1, 1]).map(|v| v.max(1) as f32);
            let width = w.min(max_width.max(1.0));
            el().role("image")
                .label(name)
                .size(width, h * width / w)
                .pixels(image.pixels())
        }
        Some(None) => read_aside(text(format!("[missing image: {name}]")), Reading::Text)
            .color(t.text_tertiary)
            .wrap()
            .role("image")
            .label(format!("{name} (not found)")),
        None => Surface::ground(
            el().w_full().h(IMAGE_ESTIMATE),
            t.bg_elevated,
            t.bg_elevated,
        )
        .role("image")
        .label(format!("{name} (loading)"))
        .w_full(),
    };
    row().w_full().child(body)
}

/// The front matter rendered with Read mode's `Facts` card: pressing it, or Return or Space on it,
/// opens the YAML for editing.
fn front_matter_card(
    editor: &Editor,
    (key, row_key): (&str, &str),
    access: Access,
    t: &Tokens,
) -> El {
    let close = editor
        .kinds()
        .iter()
        .take_while(|k| matches!(k, LineKind::FrontMatter { .. }))
        .count();
    let yaml = editor.doc.lines()[1..close.saturating_sub(1)].join("\n");
    let card_key = format!("{row_key}.fm");
    let rendered = if crate::markdown::front_matter_entries(&yaml).is_empty() {
        Surface::figure(
            words("Front matter", Type::Small, t.text_tertiary),
            t.bg_elevated.alpha(0.3),
            t.border.alpha(0.5),
        )
        .key(card_key)
        .w_full()
    } else {
        crate::markdown::front_matter_card(&yaml, &card_key, t)
    };
    let key = key.to_owned();
    let open = move |state: &mut State, tx: &mut Tx| {
        if let Some(editor) = access(state, &key) {
            editor.focused = true;
            editor.doc.select(Pos::new(1, 0), Pos::new(1, 0));
            tx.focus(key.clone(), false);
        }
        crate::notebook::edited_editor(state, &key, tx);
    };
    let keyed = open.clone();
    col()
        .w_full()
        .role("button")
        .label("Edit note properties")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .child(rendered)
        .on_press_tx(open)
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            let opens = matches!(ev.key, rune::Key::Enter)
                || matches!(&ev.key, rune::Key::Text(t) if t == " ");
            if opens {
                keyed(state, tx);
            }
            opens
        })
}
