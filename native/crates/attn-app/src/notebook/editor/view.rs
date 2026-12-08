//! How the editor draws: one row per line, built only near the viewport, each a `rich()` text
//! laid out on its own; the caret, the selection and find's matches drawn over the rows; rules,
//! images and the front matter card as rows of their own.

use std::borrow::Cow;

use attn_ui::Tokens;
use attn_ui::blocks::{Card, Inline, Surface};
use attn_ui::system::{
    IconSize, Reading, Tone, Type, WRITTEN_GUTTER, WRITTEN_MEASURE, hung_marks, icon, read_aside,
    tag, words, written_as, written_cell, written_faces, written_footnote_span,
};
use rune::text::{Span, TextHighlight};
use rune::{Color, El, GrowthSpec, Phase, Tx, col, el, rich, row, text};

use super::markdown::{Alert, LineKind, Shown, Style};
use super::{CODE_BAND_INSET, Editor, Pos};
use crate::State;

/// How far left of a quoted line's text its rail is drawn.
const QUOTE_RAIL_OFFSET: f32 = 8.0;
/// How far left of a row the tick for an edit it does not draw stands: clear of the code band,
/// which reaches `CODE_BAND_INSET` left of the text.
const CHANGE_MARK_OFFSET: f32 = super::CODE_BAND_INSET + 6.0;
const CHANGE_MARK_W: f32 = 3.0;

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
    (file_uri, draft, glow): (
        Option<&str>,
        Option<&crate::markdown::drafts::Draft>,
        Option<&str>,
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

/// The row that draws line `line`: the first line of a table or of the front matter's card,
/// which draw the lines after them, else the line's own.
pub(super) fn drawing_row(editor: &Editor, line: usize) -> usize {
    match editor.kinds().get(line) {
        Some(LineKind::FrontMatter { card: true, .. }) if !editor.editing_front_matter() => editor
            .kinds()[..=line]
            .iter()
            .rposition(|k| matches!(k, LineKind::FrontMatter { first: true, .. }))
            .unwrap_or(line),
        Some(LineKind::Table { lines, .. }) if !editor.touches(lines) => lines.start,
        Some(LineKind::Mermaid { lines, .. }) if !editor.touches(lines) => lines.start,
        _ => line,
    }
}

/// A tick beside a row in the colour of an author whose edit in `lines` the row does not draw.
fn hidden_mark(
    editor: &Editor,
    lines: std::ops::Range<usize>,
    removals_only: bool,
    t: &Tokens,
) -> Option<El> {
    let ink = editor.attribution.hidden_mark(lines, removals_only, t)?;
    Some(
        el().absolute(-CHANGE_MARK_OFFSET, 0.0)
            .w(CHANGE_MARK_W)
            .h(estimated_row())
            .fill(ink),
    )
}

#[derive(Clone, Copy)]
struct RowMarks<'a> {
    draft: Option<&'a crate::markdown::drafts::Draft>,
    glow: Option<&'a str>,
    has_active_mark: bool,
}

fn table_mark_tick(
    editor: &Editor,
    marks: RowMarks<'_>,
    lines: std::ops::Range<usize>,
    t: &Tokens,
) -> Option<El> {
    let (glowing, deletion) = editor.range_mark_tone(marks.draft, lines, marks.glow)?;
    let ink = if glowing {
        t.accent
    } else if deletion {
        t.error
    } else {
        t.warning
    };
    Some(
        el().absolute(-CODE_BAND_INSET, 0.0)
            .w(CALLOUT_RAIL_W)
            .h(estimated_row())
            .fill(ink),
    )
}

fn line_row(
    editor: &Editor,
    (pictures, place): (&crate::markdown::Pictures, &(Option<String>, String)),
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
                front_matter_card(editor, (key, row_key), access, t).children(hidden_mark(
                    editor,
                    i..end,
                    false,
                    t,
                ))
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Rule if !editor.active(i) => col()
            .key(row_key)
            .w_full()
            .h(estimated_row())
            .justify_center()
            .child(el().w_full().h(1.0).fill(t.border))
            .children(hidden_mark(editor, i..i + 1, false, t))
            .with_press(key, i, access),
        LineKind::Table { first, lines } if !editor.touches(lines) => {
            if *first {
                table_grid(editor, key, lines.start, access, t)
                    .key(row_key)
                    .children(hidden_mark(editor, lines.clone(), false, t))
                    .children(table_mark_tick(editor, marks, lines.clone(), t))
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
                .children(hidden_mark(editor, lines.clone(), false, t))
            } else {
                el().key(row_key).h(0.0)
            }
        }
        LineKind::Image { alt, src } if !editor.active(i) => {
            image_row(editor, (pictures, place), alt, src, t)
                .key(row_key)
                .children(hidden_mark(editor, i..i + 1, false, t))
                .with_press(key, i, access)
        }
        LineKind::Callout { alert, head } => {
            let alert = *alert;
            let accent = alert_color(alert, t);
            let active = editor.active(i);
            let h = if *head && !active {
                estimated_row()
            } else {
                editor.row_height(i)
            };
            let band = el()
                .absolute(-CODE_BAND_INSET, 0.0)
                .w(editor.width + 2.0 * CODE_BAND_INSET)
                .h(h)
                .fill(accent.alpha(0.08));
            let rail = el()
                .absolute(-CODE_BAND_INSET, 0.0)
                .w(CALLOUT_RAIL_W)
                .h(h)
                .fill(accent);
            let content = if *head && !active {
                let key = key.to_owned();
                col()
                    .w_full()
                    .h(h)
                    .justify_center()
                    .child(
                        Inline::tight()
                            .child(icon(alert_icon(alert), IconSize::Small, accent))
                            .child(words(alert.title(), Type::Name, accent)),
                    )
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        if let Some(editor) = access(state, &key) {
                            editor.focused = true;
                            let end = editor.doc.line(i).len();
                            editor.move_to(Pos::new(i, end), false);
                            tx.focus(key.clone(), false);
                        }
                        crate::notebook::edited_editor(state, &key, tx);
                    })
            } else {
                let (shown, spans, role) = editor.row_text(i, Some(t));
                let row_line_marks = editor.line_marks(marks.draft, i);
                let ink = if *head {
                    accent
                } else if matches!(role, Reading::Text) {
                    text_ink(t)
                } else {
                    t.text_primary
                };
                text_row(
                    editor,
                    key,
                    i,
                    &shown,
                    spans,
                    role,
                    ink,
                    (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                    access,
                    t,
                )
            };
            col()
                .key(row_key)
                .w_full()
                .child(band)
                .child(rail)
                .child(content)
                .children(hidden_mark(editor, i..i + 1, false, t))
        }
        LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { .. } => {
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            let color = match editor.kinds()[i] {
                LineKind::Fence { .. } | LineKind::Mermaid { fence: true, .. } => t.text_tertiary,
                LineKind::Code { .. } => {
                    attn_ui::colors::syntax(t.dark).color(rune_kit::syntax::Syntax::Variable)
                }
                _ => t.text_primary,
            };
            let band = el()
                .absolute(-CODE_BAND_INSET, 0.0)
                .w(editor.width + 2.0 * CODE_BAND_INSET)
                .h(editor.row_height(i))
                .fill(code_band(t));
            col()
                .key(row_key)
                .w_full()
                .child(band)
                .child(text_row(
                    editor,
                    key,
                    i,
                    &shown,
                    spans,
                    role,
                    color,
                    (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                    access,
                    t,
                ))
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
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                access,
                t,
            )
            .key(row_key)
        }
        _ => {
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            let ink = match role {
                Reading::Text if shown.quote => t.text_secondary,
                Reading::Item if shown.footnote_def => t.text_secondary,
                Reading::Text => text_ink(t),
                _ => t.text_primary,
            };
            text_row(
                editor,
                key,
                i,
                &shown,
                spans,
                role,
                ink,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                access,
                t,
            )
            .key(row_key)
            .description(if !shown.broken.is_empty() {
                "Link target not found in the notebook"
            } else {
                ""
            })
            .children(shown.quote.then(|| {
                el().absolute(-QUOTE_RAIL_OFFSET, 0.0)
                    .w(2.0)
                    .h(estimated_row())
                    .fill(t.border)
            }))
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
                Some(t) => span.color(t.accent).underline(t.accent),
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
    if let Some(bullet) = &shown.bullet {
        spans.push(Span::new(bullet.start, bullet.end).color(t.brand));
    }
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
    let (display, spans) = match (&editor.preedit, caret_here) {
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
            (text, spans)
        }
        _ => (shown.text.clone(), spans),
    };
    let style = role.written();
    let faces = written_faces(&spans);
    let body = written_as(rich(display, spans).span_styles(faces), role)
        .color(color)
        .wrap()
        .w_full()
        .text_highlights(highlights)
        .strikes(
            removed
                .into_iter()
                .chain(deleted_marks)
                .map(|r| (r.start, r.end, Some(t.error))),
        );
    let mut line = col().w_full().child(body).with_press(key, i, access);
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

/// The ink a note's text is written in: a step under its headings.
fn text_ink(t: &Tokens) -> Color {
    t.text_primary.alpha(0.88)
}

const CALLOUT_RAIL_W: f32 = 3.0; // matches rune-kit alert rail width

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
            if matches!(d.phase, Phase::Down) && editor.toggle_task(i, x, y, tx.clock()) {
                editor.toggling = true;
                crate::notebook::edited_editor(state, &key, tx);
                return;
            }
            if editor.toggling {
                editor.toggling = !matches!(d.phase, Phase::Up);
                return;
            }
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

/// The table starting at line `start` as a grid: a press on the header puts the caret on the
/// table's first line, a press on a row on that row's line, which shows the table's source.
fn table_grid(editor: &Editor, key: &str, start: usize, access: Access, t: &Tokens) -> El {
    let Some(table) = super::table::table_at(editor.doc.lines(), start) else {
        return el();
    };
    let columns = table.header.len();
    let align = |a: super::table::Align| match a {
        super::table::Align::Right => rune::Align::End,
        super::table::Align::Center => rune::Align::Center,
        _ => rune::Align::Start,
    };
    let row_of = |cells: &[String], line: usize, header: bool| {
        let key = key.to_owned();
        row()
            .key(format!("{key}.table.{line}"))
            .w_full()
            .equal_columns(columns)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle)
            .children(cells.iter().take(columns).enumerate().map(|(c, cell)| {
                written_cell(
                    text(cell.clone())
                        .color(t.text_primary)
                        .align(align(
                            table
                                .align
                                .get(c)
                                .copied()
                                .unwrap_or(super::table::Align::None),
                        ))
                        .wrap(),
                    header,
                )
                .grid_cell(c)
            }))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                if let Some(editor) = access(state, &key) {
                    editor.focused = true;
                    editor.move_to(Pos::new(line, 0), false);
                    tx.focus(key.clone(), false);
                }
                crate::notebook::edited_editor(state, &key, tx);
            })
    };
    let grid = col()
        .w_full()
        .child(row_of(&table.header, start, true))
        .children(
            table
                .rows
                .iter()
                .enumerate()
                .map(|(r, cells)| row_of(cells, start + 2 + r, false)),
        );
    Surface::ground(grid, Color::TRANSPARENT, t.border_subtle)
        .role("table")
        .label("Table")
        .w_full()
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
    let width = if super::margin::has_side_cards(editor, has_active_mark) {
        editor.width.max(1.0)
    } else if editor.page_width > 1.0 {
        editor.page_width
    } else {
        WRITTEN_MEASURE
    }
    .floor();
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
    col().w_full().items_center().child(
        col()
            .w(width)
            .min_w(width)
            .label("Edit Mermaid diagram")
            .child(diagram)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                if let Some(editor) = access(state, &key) {
                    editor.focused = true;
                    editor.move_to(Pos::new(enter, 0), false);
                    tx.focus(key.clone(), false);
                }
                crate::notebook::edited_editor(state, &key, tx);
            }),
    )
}

/// An image alone on its line: the picture, fitted to the note's width, or what it is and that
/// it could not be found.
fn image_row(
    editor: &Editor,
    (pictures, (root, dir)): (&crate::markdown::Pictures, &(Option<String>, String)),
    alt: &str,
    src: &str,
    t: &Tokens,
) -> El {
    let name = if alt.is_empty() { src } else { alt }.to_owned();
    let found = match Editor::note_of(src, dir) {
        Some(path) => pictures.of_notebook(root.as_deref()).get(&path).cloned(),
        None => Some(None),
    };
    let body = match found {
        Some(Some(image)) => {
            let [w, h] = image.size().unwrap_or([1, 1]).map(|v| v.max(1) as f32);
            let width = w.min(editor.width.max(1.0));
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

/// The front matter as a card of its properties: pressing it, or Return or Space on it, opens
/// the YAML for editing.
fn front_matter_card(
    editor: &Editor,
    (key, row_key): (&str, String),
    access: Access,
    t: &Tokens,
) -> El {
    let close = editor
        .kinds()
        .iter()
        .take_while(|k| matches!(k, LineKind::FrontMatter { .. }))
        .count();
    let yaml: Vec<&str> = editor.doc.lines()[1..close.saturating_sub(1)]
        .iter()
        .map(String::as_str)
        .collect();
    let entries = crate::markdown::front_matter_entries(&yaml.join("\n"));
    let field = |name: &str| {
        entries
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| match v {
                crate::markdown::FrontMatterValue::Text(s) => s.clone(),
                crate::markdown::FrontMatterValue::List(items) => items.join(", "),
            })
    };
    let kind = field("type").unwrap_or_else(|| "note".into());
    let dates = [
        field("created").map(|c| format!("created {c}")),
        field("updated").map(|u| format!("updated {u}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ·  ");
    let tags: Vec<String> = entries
        .iter()
        .find_map(|(k, v)| match v {
            crate::markdown::FrontMatterValue::List(items) if k == "tags" => Some(items.clone()),
            _ => None,
        })
        .unwrap_or_default();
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
    let quiet = |said: String, kind: Type| words(said, kind, t.text_tertiary).wrap();
    let tags =
        (!tags.is_empty()).then(|| {
            attn_ui::blocks::Inline::tight().children(tags.into_iter().enumerate().map(
                |(i, said)| El::from(tag(format!("{row_key}.tag.{i}"), said, Tone::Neutral, t)),
            ))
        });
    Card::new(row_key.clone())
        .control("button", "Edit note properties")
        .push(words(kind, Type::Label, t.accent))
        .push_all((!dates.is_empty()).then(|| quiet(dates, Type::Small)))
        .push_all(field("summary").map(|s| words(s, Type::Body, t.text_secondary).wrap()))
        .push_all(tags)
        .push_all(field("sources").map(|s| quiet(s, Type::Small)))
        .push(words("click to edit", Type::Small, t.text_dimmed))
        .build(t)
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
