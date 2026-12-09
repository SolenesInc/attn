//! How the editor draws: one row per line, built only near the viewport, each a `rich()` text
//! laid out on its own; the caret, the selection and find's matches drawn over the rows; rules,
//! images and the front matter card as rows of their own.

use std::borrow::Cow;

use attn_ui::blocks::Surface;
use attn_ui::system::{
    ALERT_RAIL, LIST_MARKER_GAP, QUOTE_PAD, QUOTE_RAIL, Reading, TASK_BOX, Type, WRITTEN_GUTTER,
    WRITTEN_MEASURE, alert_heading, code_band_edge, hung_marks, list_marker_box, quote_rail,
    read_aside, row_box, task_ring, words, written_as, written_footnote_span,
};
use attn_ui::{GlyphButton, Tokens};
use rune::text::{LinkPaint, Span, TextHighlight};
use rune::{Color, Cursor, El, GrowthSpec, Link, Phase, Tx, col, el, rich, row, text};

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
    let cached_meta = std::cell::OnceCell::new();
    let key_for_visible = key.to_owned();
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
                    let (place, doc) = cached_meta.get_or_init(|| {
                        let place = std::rc::Rc::new(
                            crate::notebook::place_of_editor(state, &build_key).unwrap_or_default(),
                        );
                        let doc = crate::notebook::document_of_editor(state, &build_key)
                            .map(|(d, pinned)| (std::rc::Rc::new(d), pinned));
                        (place, doc)
                    });
                    let draft = row_uri.as_deref().and_then(|u| state.drafts.get(u));
                    let marks = RowMarks {
                        draft,
                        glow: row_glow.as_deref(),
                        has_active_mark,
                        has_comment,
                        match_lines: &match_lines,
                        readings: &state.readings,
                        doc: doc.as_ref(),
                    };
                    let line = format!("{build_key}.line.{}", editor.doc.id(i));
                    let under_cards = (!super::margin::beside(editor))
                        .then(|| {
                            let under_mark =
                                draft.zip(row_caret_mark.as_deref()).and_then(|(d, id)| {
                                    d.marks
                                        .iter()
                                        .find(|m| m.id == id)
                                        .map(|m| (editor.doc.caret.line, m))
                                });
                            super::margin::under(
                                editor,
                                &build_key,
                                i,
                                under_mark,
                                state.window.now_ms,
                                &tokens,
                            )
                        })
                        .flatten();
                    let built = line_row(
                        editor,
                        (&state.pictures, place.as_ref()),
                        marks,
                        &build_key,
                        &line,
                        i,
                        access,
                        &tokens,
                    );
                    if built.hidden {
                        match under_cards {
                            Some(cards) => col().key(line).w_full().child(built.el).child(cards),
                            None => built.el.key(line),
                        }
                    } else {
                        col()
                            .key(line.clone())
                            .w_full()
                            .child(built.el.key(format!("{line}.text")))
                            .children(under_cards)
                            .description(built.desc)
                    }
                }
                _ => el(),
            },
        )
        .virtual_rows_version(editor.doc.structure)
        .on_visible_rows(move |state: &mut State, range| {
            if let Some(editor) = access(state, &key_for_visible) {
                editor.visible_rows = range;
            }
            false
        });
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
            if ev.key == rune::Key::Escape && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
                if editor.doc.has_selection() {
                    let caret = editor.doc.caret;
                    editor.move_to(caret, false);
                    editor.refresh();
                    crate::notebook::edited_editor(state, &key_for_keys, tx);
                    return true;
                }
                if key_for_keys != "notebook.editor" {
                    editor.focused = false;
                    editor.preedit = None;
                    tx.blur();
                    state.notebook.revision += 1;
                    return true;
                }
                return false;
            }
            let prev_caret = editor.doc.caret;
            let handled = super::on_key(editor, ev, now, tx);
            if handled {
                if editor.doc.caret.line != prev_caret.line {
                    let line_id = editor.doc.id(editor.doc.caret.line);
                    tx.scroll_into_view(format!("{key_for_keys}.line.{line_id}"));
                }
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
        .child(crate::markdown::ids::pointed(
            textbox,
            crate::markdown::ids::Cards::All,
        ))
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
        Some(LineKind::Details { lines, .. }) if !editor.touches(lines) => lines.start,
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
    readings: &'a crate::markdown::Readings,
    doc: Option<&'a (std::rc::Rc<crate::markdown::links::Document>, bool)>,
}

fn doc_identity(
    doc: Option<&(std::rc::Rc<crate::markdown::links::Document>, bool)>,
) -> Option<(&str, Option<&str>, Option<&str>, bool)> {
    doc.map(|(d, pinned)| {
        (
            d.path.as_str(),
            d.away.as_ref().and_then(|a| a.host.as_deref()),
            d.notebook_root.as_deref(),
            *pinned,
        )
    })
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

struct LineRow {
    el: El,
    hidden: bool,
    desc: &'static str,
}

impl LineRow {
    fn hidden() -> Self {
        Self {
            el: el().h(0.0),
            hidden: true,
            desc: "",
        }
    }

    fn shown(el: El, desc: &'static str) -> Self {
        Self {
            el,
            hidden: false,
            desc,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn line_row(
    editor: &Editor,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    i: usize,
    access: Access,
    t: &Tokens,
) -> LineRow {
    match &editor.kinds()[i] {
        LineKind::FrontMatter { card: true, first } if !editor.editing_front_matter() => {
            if *first {
                let end = editor.kinds()[i..]
                    .iter()
                    .position(|k| !matches!(k, LineKind::FrontMatter { .. }))
                    .map_or(editor.kinds().len(), |n| i + n);
                let width = wide_block_width(editor, marks.has_active_mark);
                let (_, bottom) = editor.row_vertical_pad(i);
                let card = front_matter_card(editor, (key, row_key), access, t);
                let mark = hidden_mark_at(editor, i..end, false, WIDE_MARK_OFFSET, t);
                LineRow::shown(row_box(wide_wrap(width, card, mark), 0.0, bottom, 0.0), "")
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Rule if !editor.active(i) => LineRow::shown(
            col()
                .w_full()
                .h(estimated_row())
                .justify_center()
                .child(el().w_full().h(1.0).fill(t.border.alpha(0.3)))
                .children(hidden_mark(editor, i..i + 1, false, t))
                .with_press(key, i, access),
            "",
        ),
        LineKind::Table { first, lines }
            if !editor.touches(lines) && !range_has_line(marks.match_lines, lines) =>
        {
            if *first {
                LineRow::shown(
                    table_block(
                        editor,
                        (pictures, place),
                        marks,
                        key,
                        row_key,
                        lines.clone(),
                        access,
                        t,
                    ),
                    "",
                )
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Details { first, lines }
            if !code_held_open(editor, lines, marks.has_comment)
                && !range_has_line(marks.match_lines, lines) =>
        {
            if *first {
                LineRow::shown(
                    details_block(
                        editor,
                        (pictures, place),
                        marks,
                        key,
                        row_key,
                        lines.clone(),
                        access,
                        t,
                    ),
                    "",
                )
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Mermaid { first, lines, .. } if !editor.touches(lines) => {
            if *first {
                LineRow::shown(
                    mermaid_block(
                        editor,
                        marks.has_active_mark,
                        key,
                        row_key,
                        lines.clone(),
                        access,
                        t,
                    ),
                    "",
                )
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Image { alt, src } if !editor.active(i) => {
            let width = wide_block_width(editor, marks.has_active_mark);
            let pic = image_row(
                width,
                (pictures, place),
                (key, row_key, i, access),
                alt,
                src,
                t,
            );
            let mark = hidden_mark_at(editor, i..i + 1, false, WIDE_MARK_OFFSET, t);
            LineRow::shown(wide_wrap(width, pic, mark), "")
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
                    &shown, active, rail_inset, list_w, top, key, row_key, i, access, t,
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
                    marks.doc,
                    access,
                    t,
                );
                let wrapped = wrap_indented(body, top, bottom, indent, key, i, access);
                (wrapped, dec)
            };
            let rail = quote_rail(ALERT_RAIL, false, accent);
            LineRow::shown(
                col()
                    .w_full()
                    .child(content)
                    .child(rail)
                    .children(list_dec)
                    .children(hidden_mark(editor, i..i + 1, false, t)),
                "",
            )
        }
        LineKind::Fence { lines, .. } | LineKind::Code { lines }
            if is_collapsed_code(editor, lines, marks.has_comment, marks.match_lines) =>
        {
            if i == lines.start {
                LineRow::shown(
                    code_block(
                        editor,
                        (pictures, place),
                        marks,
                        key,
                        row_key,
                        lines.clone(),
                        access,
                        t,
                    ),
                    "",
                )
            } else {
                LineRow::hidden()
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
                None,
                access,
                t,
            ));
            let inner = wrap_indented(inner, top, bottom, CODE_BAND_INSET, key, i, access);
            LineRow::shown(
                col()
                    .w_full()
                    .child(band)
                    .child(inner)
                    .children(hidden_mark(editor, i..i + 1, true, t)),
                "",
            )
        }
        LineKind::FrontMatter { .. } => {
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            LineRow::shown(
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
                    None,
                    access,
                    t,
                ),
                "",
            )
        }
        _ => {
            let active = editor.active(i);
            let (shown, spans, role) = editor.row_text(i, Some(t));
            if !active && editor.doc.line(i).is_empty() && shown.text.is_empty() {
                return LineRow::shown(
                    col()
                        .w_full()
                        .h(editor.blank_row_height(i))
                        .children(hidden_mark(editor, i..i + 1, false, t))
                        .with_press(key, i, access),
                    "",
                );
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
                &shown, active, quote_w, list_w, top, key, row_key, i, access, t,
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
                false,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                marks.doc,
                access,
                t,
            );
            let rail = shown
                .quote
                .then(|| quote_rail(QUOTE_RAIL, true, t.accent.alpha(0.5)));
            let inner = if wrapped {
                row_box(col().w_full().child(body), top, bottom, indent).w_full()
            } else {
                body
            };
            let desc = if !shown.broken.is_empty() {
                "Link target not found in the notebook"
            } else {
                ""
            };
            LineRow::shown(
                col()
                    .w_full()
                    .child(inner)
                    .children(rail)
                    .children(dec)
                    .with_row_press(key, i, access),
                desc,
            )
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
    doc: Option<&(std::rc::Rc<crate::markdown::links::Document>, bool)>,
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
    let mut inline_links: Vec<(std::ops::Range<usize>, String, bool, Option<String>)> = Vec::new();
    let mut spans = spans;
    if !caret_here && let Some((doc, is_pinned)) = doc {
        for (range, href) in &shown.links {
            let r = shift(range.clone());
            if r.start >= r.end || r.end > display.len() {
                continue;
            }
            let (follows, help) = if !*is_pinned && Editor::note_of(href, editor.dir()).is_some() {
                (true, None)
            } else {
                let verdict = doc.verdict(href);
                (verdict.follows, verdict.help)
            };
            if *is_pinned && !follows {
                spans.push(Span::new(r.start, r.end).color(color));
            }
            inline_links.push((r, href.clone(), follows, help));
        }
        let id_links = crate::markdown::ids::links(&doc.ids, &display);
        if !id_links.is_empty() {
            let code_ranges: Vec<std::ops::Range<usize>> = shown
                .styles
                .iter()
                .filter(|(_, s)| *s == Style::Code)
                .map(|(r, _)| shift(r.clone()))
                .collect();
            for (range, href) in id_links {
                if range.start >= range.end || range.end > display.len() {
                    continue;
                }
                let overlaps_existing = inline_links
                    .iter()
                    .any(|(r, _, _, _)| r.start < range.end && range.start < r.end)
                    || code_ranges
                        .iter()
                        .any(|r| r.start < range.end && range.start < r.end);
                if overlaps_existing {
                    continue;
                }
                spans.push(Span::new(range.start, range.end).color(t.accent));
                inline_links.push((range, href, true, None));
            }
        }
    }
    let mut body = written_as(rich(display, spans), role)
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
    if !inline_links.is_empty()
        && let Some((doc, is_pinned)) = doc
    {
        let is_pinned = *is_pinned;
        let has_clickable = inline_links.iter().any(|(_, _, follows, _)| *follows);
        body = body.focusable(false).link_menu(false);
        if is_pinned && !has_clickable {
            body = body.link_cursor(Cursor::Default);
        }
        for (range, href, follows, help) in inline_links {
            let paint = if !is_pinned || follows {
                LinkPaint::new().underline(t.accent.alpha(0.4))
            } else {
                LinkPaint::new().color(color)
            };
            let mut link = Link::new(range, href).hover(paint).part_of_text();
            if let Some(help) = help {
                link = link.help(help);
            }
            body = body.link(link);
        }
        let doc_press = std::rc::Rc::clone(doc);
        let doc_menu = std::rc::Rc::clone(doc);
        let editor_key = key.to_owned();
        let note_dir = (!is_pinned).then(|| editor.dir().to_owned());
        body = body
            .on_link(move |state: &mut State, href: &str, tx: &mut Tx| {
                let is_note = note_dir
                    .as_deref()
                    .is_some_and(|dir| Editor::note_of(href, dir).is_some());
                let follows = is_note || doc_press.verdict(href).follows;
                if is_pinned {
                    if follows {
                        crate::notebook::follow_document_link(state, &doc_press, href, tx);
                    }
                    return;
                }
                if (tx.mods().cmd || tx.mods().ctrl) && follows {
                    crate::notebook::follow_document_link(state, &doc_press, href, tx);
                    return;
                }
                if let Some(editor) = access(state, &editor_key) {
                    editor.focused = true;
                    editor.move_to(Pos::new(i, 0), false);
                    tx.focus(editor_key.clone(), false);
                }
                crate::notebook::edited_editor(state, &editor_key, tx);
            })
            .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                crate::markdown::links::menu(
                    &doc_menu,
                    href,
                    at,
                    crate::notebook::follow_document_link,
                    tx,
                );
            });
    }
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
    fn with_row_press(self, key: &str, i: usize, access: Access) -> El;
}

impl Press for El {
    /// A press in row `i` places the caret where it lands; a drag extends the selection; two
    /// presses select the word and three the line. ⌘ or Ctrl with a press follows a link.
    fn with_press(self, key: &str, i: usize, access: Access) -> El {
        self.with_press_from(key, i, access, [0.0, 0.0])
    }

    /// [`Press::with_press`] on an element drawn at `origin` within row `i`.
    fn with_press_from(self, key: &str, i: usize, access: Access, [ox, oy]: [f32; 2]) -> El {
        bind_row_drag(self, key, i, access, Some([ox, oy]))
    }

    /// [`Press::with_press`] reading `row_indent` and `row_vertical_pad` live on each pointer
    /// event so toggling active indentation mid-drag keeps pointer hit-testing accurate.
    fn with_row_press(self, key: &str, i: usize, access: Access) -> El {
        bind_row_drag(self, key, i, access, None)
    }
}

fn bind_row_drag(
    el: El,
    key: &str,
    i: usize,
    access: Access,
    fixed_origin: Option<[f32; 2]>,
) -> El {
    let key = key.to_owned();
    el.on_drag(move |state: &mut State, d, tx: &mut Tx| {
        let follow_link = matches!(d.phase, Phase::Down) && (tx.mods().cmd || tx.mods().ctrl);
        let Some(editor) = access(state, &key) else {
            return;
        };
        let [ox, oy] = fixed_origin.unwrap_or_else(|| {
            let active = editor.active(i);
            [-editor.row_indent(i, active), -editor.row_vertical_pad(i).0]
        });
        let (x, y) = (d.x + ox, d.y + oy);
        let at = editor.hit(i, x, y);
        if follow_link
            && editor.active(i)
            && let Some(href) = editor.link_at(i, x, y)
        {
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

fn pictures_for_place(
    pictures: &crate::markdown::Pictures,
    place: &crate::notebook::EditorPlace,
) -> std::rc::Rc<std::collections::HashMap<String, Option<rune::Image>>> {
    if let Some(host) = place.host.as_deref() {
        return pictures.of(Some(host));
    }
    let local = pictures.of(None);
    let notebook = pictures.of_notebook(place.root.as_deref());
    if notebook.is_empty() {
        return local;
    }
    let base = place.root.as_deref().or(place.notebook_root.as_deref());
    let mut merged = (*local).clone();
    for (rel, img) in notebook {
        let key = match base {
            Some(root) => super::super::model::join_posix(root, &rel),
            None => rel,
        };
        merged.entry(key).or_insert(img);
    }
    std::rc::Rc::new(merged)
}

fn edit_block_button(
    key: &str,
    button_key: String,
    label: &'static str,
    enter_line: usize,
    access: Access,
    t: &Tokens,
) -> El {
    let key = key.to_owned();
    GlyphButton::new(attn_ui::glyph::PENCIL, label)
        .help(label)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = access(state, &key) {
                editor.focused = true;
                editor.move_to(Pos::new(enter_line, 0), false);
                tx.focus(key.clone(), false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        })
        .build(attn_ui::kit(t))
        .key(button_key)
        .pin(
            None,
            Some(crate::markdown::COPY_INSET),
            Some(crate::markdown::COPY_INSET),
            None,
        )
        .group_opacity(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn markdown_block(
    editor: &Editor,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    (memo_key, copy_view, label, table): (String, String, &'static str, bool),
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    let width = wide_block_width(editor, marks.has_active_mark);
    let slice = &editor.doc.lines()[lines.clone()];
    let marks_hash = editor.block_highlights_hash(marks.draft, lines.clone(), marks.glow);
    let copied = (!table)
        .then(|| marks.readings.copied_in(&copy_view))
        .flatten();
    let enter_line = lines.start;
    let rendered = rune::memo(
        memo_key,
        (
            slice,
            width.to_bits(),
            marks_hash,
            copied,
            table.then_some(&marks.readings.ids),
            table.then_some(pictures.revision),
            table.then(|| doc_identity(marks.doc)),
            *t,
        ),
        || {
            let mut source = String::with_capacity(slice.iter().map(|l| l.len() + 1).sum());
            for (idx, line) in slice.iter().enumerate() {
                if idx > 0 {
                    source.push('\n');
                }
                let strip = super::block_line_strip(slice, table, idx);
                source.push_str(&line[strip..]);
            }
            let highlights =
                editor.block_highlights(marks.draft, lines.clone(), table, marks.glow, t);
            let style = attn_ui::system::laid_out(crate::markdown::look(t), None, Some(width));
            let mut md = rune_kit::Markdown::new(source)
                .scroll_wide(true)
                .highlights(highlights);
            if !table {
                let (tokens, view) = (*t, copy_view.clone());
                md = md.code_frame(move |card, frame| {
                    crate::markdown::with_copy(card, frame, &view, copied, &tokens)
                });
            } else if let Some((doc, is_pinned)) = marks.doc {
                let is_pinned = *is_pinned;
                let doc_press = std::rc::Rc::clone(doc);
                let doc_menu = std::rc::Rc::clone(doc);
                let edit_key = key.to_owned();
                md = crate::markdown::linked(
                    md,
                    (**doc).clone(),
                    pictures_for_place(pictures, place),
                    t,
                )
                .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                    crate::markdown::links::menu(
                        &doc_menu,
                        href,
                        at,
                        crate::notebook::follow_document_link,
                        tx,
                    );
                })
                .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                    if is_pinned || tx.mods().cmd || tx.mods().ctrl {
                        crate::notebook::follow_document_link(state, &doc_press, href, tx);
                        return;
                    }
                    if let Some(editor) = access(state, &edit_key) {
                        editor.focused = true;
                        editor.move_to(Pos::new(enter_line, 0), false);
                        tx.focus(edit_key.clone(), false);
                    }
                    crate::notebook::edited_editor(state, &edit_key, tx);
                });
            }
            md.style(style).build(attn_ui::kit(t))
        },
    );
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

#[allow(clippy::too_many_arguments)]
fn table_block(
    editor: &Editor,
    assets: (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    markdown_block(
        editor,
        assets,
        marks,
        key,
        (
            format!("{row_key}.table"),
            row_key.to_owned(),
            "Edit table",
            true,
        ),
        lines,
        access,
        t,
    )
}

#[allow(clippy::too_many_arguments)]
fn code_block(
    editor: &Editor,
    assets: (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    markdown_block(
        editor,
        assets,
        marks,
        key,
        (
            format!("{row_key}.code"),
            row_key.to_owned(),
            "Edit code block",
            false,
        ),
        lines,
        access,
        t,
    )
}

#[allow(clippy::too_many_arguments)]
fn details_block(
    editor: &Editor,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    let width = wide_block_width(editor, marks.has_active_mark);
    let slice = &editor.doc.lines()[lines.clone()];
    let marks_hash = editor.block_highlights_hash(marks.draft, lines.clone(), marks.glow);
    let folds = marks.readings.folds(row_key);
    let copied = marks.readings.copied_in(row_key);
    let memo_key = format!("{row_key}.details");
    let rendered = rune::memo(
        memo_key,
        (
            slice,
            width.to_bits(),
            marks_hash,
            folds,
            copied,
            &marks.readings.ids,
            pictures.revision,
            doc_identity(marks.doc),
            *t,
        ),
        || {
            let mut source = String::with_capacity(slice.iter().map(|l| l.len() + 1).sum());
            for (idx, line) in slice.iter().enumerate() {
                if idx > 0 {
                    source.push('\n');
                }
                let strip = super::block_line_strip(slice, false, idx);
                source.push_str(&line[strip..]);
            }
            let highlights =
                editor.block_highlights(marks.draft, lines.clone(), false, marks.glow, t);
            let style = attn_ui::system::laid_out(crate::markdown::look(t), None, Some(width));
            let fold_read = folds.cloned().unwrap_or_default();
            let fold_write = row_key.to_owned();
            let copy_view = row_key.to_owned();
            let bars = format!("{row_key}.details.");
            let tokens = *t;
            let md = rune_kit::Markdown::new(source)
                .scroll_wide(true)
                .highlights(highlights)
                .details(
                    move |at, tag| fold_read.get(&at).copied().unwrap_or(tag),
                    move |state: &mut State, at, open, _: &mut Tx| {
                        state.readings.fold(&fold_write, at, open);
                    },
                )
                .code_frame(move |card, frame| {
                    crate::markdown::with_copy(card, frame, &copy_view, copied, &tokens)
                });
            let md = crate::markdown::diagrams(md, bars, t);
            let md = if let Some((doc, is_pinned)) = marks.doc {
                let is_pinned = *is_pinned;
                let doc_press = std::rc::Rc::clone(doc);
                let doc_menu = std::rc::Rc::clone(doc);
                crate::markdown::linked(md, (**doc).clone(), pictures_for_place(pictures, place), t)
                    .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                        crate::markdown::links::menu(
                            &doc_menu,
                            href,
                            at,
                            crate::notebook::follow_document_link,
                            tx,
                        );
                    })
                    .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                        if is_pinned || tx.mods().cmd || tx.mods().ctrl {
                            crate::notebook::follow_document_link(state, &doc_press, href, tx);
                        }
                    })
            } else {
                md
            };
            md.style(style).build(attn_ui::kit(t))
        },
    );
    let edit = edit_block_button(
        key,
        format!("{row_key}.edit"),
        "Edit disclosure",
        lines.start,
        access,
        t,
    );
    let block = col().w_full().hover_group().child(rendered).child(edit);
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, block, mark)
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

/// An image alone on its line: the picture, fitted to the card's width and opening larger in a
/// lightbox on click (with a hover Edit button to reveal its source), or missing/loading/blocked.
fn image_row(
    max_width: f32,
    (pictures, place): (&crate::markdown::Pictures, &crate::notebook::EditorPlace),
    (key, row_key, line, access): (&str, &str, usize, Access),
    alt: &str,
    src: &str,
    t: &Tokens,
) -> El {
    let name = if alt.is_empty() {
        src.rsplit('/').next().unwrap_or(src)
    } else {
        alt
    }
    .to_owned();
    enum ImageState {
        Ready(rune::Image),
        Missing,
        Loading,
        Blocked,
    }
    let tile_mode = place.doc_abs.is_some();
    let notebook_lookup = |abs: Option<&str>| {
        let from_abs = abs.zip(place.notebook_root.as_deref()).and_then(|(a, r)| {
            a.strip_prefix(r.trim_end_matches('/'))
                .and_then(|rest| rest.strip_prefix('/'))
        });
        from_abs
            .and_then(|rel| pictures.get_notebook(place.root.as_deref(), rel))
            .or_else(|| {
                Editor::note_of(src, &place.dir)
                    .and_then(|p| pictures.get_notebook(place.root.as_deref(), &p))
            })
    };
    let state = if let Some(doc_abs) = place.doc_abs.as_deref() {
        let host = place.host.as_deref();
        match crate::markdown::links::resolve_with_root(
            doc_abs,
            place.notebook_root.as_deref(),
            src,
        ) {
            Some(crate::markdown::links::Target::Local(abs))
                if crate::markdown::links::is_image(&abs) =>
            {
                let hit = if place.on_notebook {
                    notebook_lookup(Some(&abs)).or_else(|| pictures.get(None, &abs))
                } else {
                    pictures.get(host, &abs).or_else(|| {
                        host.is_none()
                            .then(|| notebook_lookup(Some(&abs)))
                            .flatten()
                    })
                };
                match hit {
                    Some(Some(img)) => ImageState::Ready(img),
                    Some(None) => ImageState::Missing,
                    None => ImageState::Loading,
                }
            }
            _ => ImageState::Blocked,
        }
    } else {
        match Editor::note_of(src, &place.dir) {
            Some(path) => match pictures.get_notebook(place.root.as_deref(), &path) {
                Some(Some(img)) => ImageState::Ready(img),
                Some(None) => ImageState::Missing,
                None => ImageState::Loading,
            },
            None => ImageState::Missing,
        }
    };
    match state {
        ImageState::Ready(image) => {
            let [w, h] = image.size().unwrap_or([1, 1]).map(|v| v.max(1) as f32);
            let width = w.min(max_width.max(1.0));
            let lightbox_alt = alt.to_owned();
            let lightbox_image = image.clone();
            let pic = el()
                .key(format!("{row_key}.image"))
                .role("image")
                .label(name)
                .cursor(Cursor::Pointer)
                .size(width, h * width / w)
                .pixels(image.pixels())
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    crate::markdown::images::show(state, lightbox_image.clone(), &lightbox_alt, tx);
                });
            let edit = edit_block_button(
                key,
                format!("{row_key}.edit"),
                "Edit image",
                line,
                access,
                t,
            );
            row()
                .w_full()
                .child(col().w(width).hover_group().child(pic).child(edit))
        }
        ImageState::Missing => {
            let label = read_aside(text(format!("[missing image: {name}]")), Reading::Text)
                .color(t.text_tertiary)
                .wrap();
            let label = if tile_mode {
                label
            } else {
                label.role("image").label(format!("{name} (not found)"))
            };
            row().w_full().child(label).with_press(key, line, access)
        }
        ImageState::Blocked => {
            let label = read_aside(text(format!("[blocked image: {name}]")), Reading::Text)
                .color(t.text_tertiary)
                .wrap();
            let label = if tile_mode {
                label
            } else {
                label.role("image").label(format!("{name} (not found)"))
            };
            row().w_full().child(label).with_press(key, line, access)
        }
        ImageState::Loading => {
            let box_el = if tile_mode {
                read_aside(text(format!("[loading image: {name}]")), Reading::Text)
                    .color(t.text_tertiary)
                    .wrap()
            } else {
                Surface::ground(
                    el().w_full().h(IMAGE_ESTIMATE),
                    t.bg_elevated,
                    t.bg_elevated,
                )
                .role("image")
                .label(format!("{name} (loading)"))
                .w_full()
            };
            row().w_full().child(box_el).with_press(key, line, access)
        }
    }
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
