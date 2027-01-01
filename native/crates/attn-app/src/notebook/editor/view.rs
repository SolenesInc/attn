use std::borrow::Cow;

use attn_ui::blocks::Surface;
use attn_ui::system::{
    ALERT_RAIL, LIST_MARKER_GAP, QUOTE_PAD, QUOTE_RAIL, Reading, SideScroll, TASK_BOX, Type,
    WRITTEN_GUTTER, WRITTEN_MEASURE, alert_heading, code_band_edge, hung_marks, list_marker_box,
    quote_rail, read_aside, row_box, side_scroll_bar, side_scrolled, task_ring, words, written_as,
    written_footnote_span,
};
use attn_ui::{GlyphButton, Tokens};
use rune::a11y::Action;
use rune::text::{LinkPaint, Span, TextDecoration, TextHighlight};
use rune::{
    A11yTextAction, Color, Cursor, El, GrowthSpec, Link, Phase, TextEdit, TextGeometryLine, Tx,
    col, el, rich, row, text,
};

use super::markdown::{Alert, BULLET, LineKind, ListMarker, Shown, Style};
use super::{CODE_BAND_INSET, CODE_BAND_TOP, Editor, Pos};
use crate::State;

/// How far left of a row the tick for an edit it does not draw stands: clear of the code band,
/// which reaches `CODE_BAND_INSET` left of the text.
const CHANGE_MARK_OFFSET: f32 = super::CODE_BAND_INSET + 6.0;
const CHANGE_MARK_W: f32 = 3.0;
/// Minimum vertical space between a wide block's left edge and its change tick inside a card.
const WIDE_MARK_OFFSET: f32 = 8.0;

fn estimated_row() -> f32 {
    Reading::Text.written().line_px()
}

/// An image not read yet holds this much room.
const IMAGE_ESTIMATE: f32 = 220.0;

pub(crate) type Access = for<'a> fn(&'a mut State, &str) -> Option<&'a mut Editor>;
pub(crate) type Read = for<'a> fn(&'a State, &str) -> Option<&'a Editor>;

pub(crate) type ReviewInputs<'a> = (
    Option<&'a str>,
    Option<&'a crate::markdown::drafts::Draft>,
    Option<&'a str>,
    Option<(std::ops::Range<usize>, El)>,
    bool,
);

/// The editor that a press lands in, none for the press of an agent: the keyboard and the caret
/// are the person's.
pub(crate) fn pressed<'a>(
    state: &'a mut State,
    key: &str,
    access: Access,
    tx: &Tx,
) -> Option<&'a mut Editor> {
    match tx.input_tag() {
        None => access(state, key),
        Some(_) => None,
    }
}

pub(crate) fn press_outside(state: &mut State, key: &str, access: Access, tx: &mut Tx) {
    let mine = tx.focused() == Some(key);
    if let Some(editor) = access(state, key)
        && (editor.focused
            || editor.dragging
            || editor.editing_block.is_some()
            || editor.table_edit.is_some())
    {
        let keep_for_menu = editor.margin.menu.is_some();
        editor.focused = false;
        editor.dragging = false;
        editor.drag_marks = None;
        if !keep_for_menu {
            editor.realign_table(tx.clock());
            editor.editing_block = None;
            editor.table_edit = None;
        }
        editor.preedit = None;
        if mine || (!keep_for_menu && tx.focused().is_some_and(|f| super::margin::holds(key, f))) {
            tx.blur();
        }
        state.notebook.revision += 1;
    }
}

/// The note's text and caret for a screen reader, which reads it as an editable text area by the
/// lines the editor draws, though the editor draws them itself.
fn reader_text(editor: &Editor, key: &str, label: &str, access: Access) -> El {
    let text = editor.text();
    let mut edit = TextEdit::new(text.as_str());
    edit.anchor = editor.doc.offset(editor.doc.anchor);
    edit.focus = editor.doc.offset(editor.doc.caret);
    edit.focused = editor.focused;
    let hard = text.match_indices('\n').map(|(at, _)| at + 1);
    let mut ends: Vec<usize> = hard.chain(editor.caret_row_wraps()).collect();
    ends.push(text.len());
    ends.sort_unstable();
    let mut start = 0;
    let lines: Vec<TextGeometryLine> = ends
        .into_iter()
        .map(|end| {
            let range = std::mem::replace(&mut start, end)..end;
            TextGeometryLine {
                carets: vec![0.0; text[range.clone()].chars().count() + 1],
                range,
                rect: [0.0; 4],
            }
        })
        .collect();
    let of = key.to_owned();
    let field = attn_ui::system::text_input(&edit, Type::Body)
        .key(format!("{key}.read"))
        .role("textbox")
        .label(label)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .color(Color::TRANSPARENT)
        .caret(Color::TRANSPARENT, Color::TRANSPARENT)
        .text_geometry(lines)
        .a11y_text_actions(&[Action::SetTextSelection, Action::ReplaceSelectedText])
        .on_a11y_text_action(move |state: &mut State, action, tx: &mut Tx| match action {
            A11yTextAction::SetTextSelection { anchor, focus } => {
                let Some(editor) = access(state, &of) else {
                    return false;
                };
                let (anchor, caret) = (editor.doc.pos(anchor), editor.doc.pos(focus));
                editor.doc.select(anchor, caret);
                crate::notebook::edited_editor(state, &of, tx);
                true
            }
            A11yTextAction::ReplaceSelectedText { text } => {
                let now = tx.clock();
                let Some(editor) = access(state, &of) else {
                    return false;
                };
                editor.doc.replace(&text, super::Kind::Typing, now);
                editor.refresh();
                crate::notebook::edited_editor(state, &of, tx);
                true
            }
            A11yTextAction::SetValue { .. } => false,
        });
    if editor.focused {
        field.a11y_focused()
    } else {
        field
    }
}

pub(crate) fn view(
    editor: &Editor,
    (key, scroll_key): (&str, &str),
    (label, read_aloud): (&str, bool),
    (read, access): (Read, Access),
    (file_uri, draft, glow, comment, rail_shown): ReviewInputs<'_>,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let caret_mark_id = editor.mark_at_caret(draft);
    let active_mark = draft
        .zip(caret_mark_id.as_deref())
        .and_then(|(d, id)| d.marks.iter().find(|m| m.id == id));
    let match_lines = editor.find_match_lines();
    let row_uri = file_uri.map(str::to_owned);
    let row_glow = glow.map(str::to_owned).or(caret_mark_id);
    let (row_key, build_key) = (key.to_owned(), key.to_owned());
    let ids = editor.doc.ids();
    let tokens = *t;
    let cached_meta = std::cell::OnceCell::new();
    let key_for_visible = key.to_owned();
    let rows = col()
        .key(format!("{key}.rows"))
        .w_full()
        .max_w(widest_text(editor))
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
                        match_lines: &match_lines,
                        readings: &state.readings,
                        doc: doc.as_ref(),
                    };
                    let line = format!("{build_key}.line.{}", editor.doc.id(i));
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
                        built.el.key(line)
                    } else {
                        col()
                            .key(line.clone())
                            .w_full()
                            .child(built.el.key(format!("{line}.text")))
                            .description(built.desc)
                    }
                }
                _ => el(),
            },
        )
        .virtual_rows_version(editor.doc.structure);
    let rows = if editor.is_document() {
        rows.on_visible_rows(move |state: &mut State, range| {
            if let Some(editor) = access(state, &key_for_visible) {
                editor.visible_rows = range;
            }
            false
        })
    } else {
        rows
    };
    let reader = read_aloud.then(|| reader_text(editor, key, label, access));
    let key_for_keys = key.to_owned();
    let is_document = editor.is_document();
    let key_for_focus = key.to_owned();
    let named = if read_aloud {
        col()
    } else {
        col().role("textbox").label(label).a11y_value(editor.text())
    };
    let textbox = named
        .key(key.to_owned())
        .focusable(true)
        .w_full()
        .on_focus_change(move |state: &mut State, focused, tx: &mut Tx| {
            let keep_block = !focused
                && tx
                    .focused()
                    .is_some_and(|f| super::margin::holds(&key_for_focus, f));
            let Some(editor) = access(state, &key_for_focus) else {
                return;
            };
            if focused && !editor.is_document() {
                editor.focused = true;
            }
            if !focused && (editor.focused || editor.dragging || editor.editing_block.is_some()) {
                editor.focused = false;
                editor.dragging = false;
                editor.drag_marks = None;
                if !keep_block && !editor.table_grid_active() {
                    editor.editing_block = None;
                    editor.table_edit = None;
                }
                editor.preedit = None;
                state.notebook.revision += 1;
            }
        })
        .on_focus_within_change({
            let key_for_within = key.to_owned();
            move |state: &mut State, within: bool, tx: &mut Tx| {
                if within {
                    return;
                }
                let Some(next_focus) = tx.focused() else {
                    return;
                };
                if next_focus == key_for_within || super::margin::holds(&key_for_within, next_focus)
                {
                    return;
                }
                if let Some(editor) = access(state, &key_for_within)
                    && (editor.table_edit.is_some() || editor.editing_block.is_some())
                {
                    editor.realign_table(tx.clock());
                    editor.editing_block = None;
                    editor.table_edit = None;
                    state.notebook.revision += 1;
                }
            }
        })
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            if is_document
                && crate::notebook::review::is_next_key(state, ev, tx)
                && crate::notebook::review::next_in(state, &key_for_keys, tx)
            {
                return true;
            }
            if is_document
                && crate::notebook::agent::is_send_key(state, ev, tx)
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
            if !super::keys::selects_by_word(ev) && crate::keys::moves_between_tiles(state, ev, tx)
            {
                return false;
            }
            let now = tx.clock();
            let Some(editor) = access(state, &key_for_keys) else {
                return false;
            };
            editor.focused = true;
            if is_document
                && super::margin::is_refine_key(ev)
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
            if ev.key == rune::Key::Enter
                && !ev.mods.cmd
                && !ev.mods.ctrl
                && !ev.mods.alt
                && !ev.mods.shift
                && editor.enter_selected_block()
            {
                if let Some(cell) = editor.active_table_cell_key(&key_for_keys) {
                    tx.focus_when_shown_and_reveal(cell, false);
                }
                crate::notebook::edited_editor(state, &key_for_keys, tx);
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
                if editor.close_block() {
                    crate::notebook::edited_editor(state, &key_for_keys, tx);
                    return true;
                }
                if key_for_keys != "notebook.editor" {
                    editor.focused = false;
                    editor.dragging = false;
                    editor.drag_marks = None;
                    editor.editing_block = None;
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
                if let Some(cell) = editor.active_table_cell_key(&key_for_keys) {
                    tx.focus_when_shown_and_reveal(cell, false);
                }
                if editor.doc.caret.line != prev_caret.line {
                    let line_id = editor.doc.id(editor.doc.caret.line);
                    tx.scroll_into_view(format!("{key_for_keys}.line.{line_id}"));
                }
                crate::notebook::edited_editor(state, &key_for_keys, tx);
            }
            handled
        })
        .child(
            el().key(format!("{key}.blocks"))
                .w_full()
                .max_w(t.document_block())
                .h(0.0)
                .on_layout({
                    let fit = fit_width(key, read, access, t);
                    let key = key.to_owned();
                    move |state: &mut State, _: [f32; 4]| {
                        if let Some(page_width) = read(state, &key).map(|e| e.page_width) {
                            fit(state, page_width);
                        }
                    }
                }),
        )
        .child(rows)
        .children(reader)
        .children(if rail_shown || !is_document {
            Vec::new()
        } else {
            super::margin::column(editor, key, now_ms, t)
        })
        .children(if is_document {
            super::margin::floating(editor, key, scroll_key, active_mark, comment, t)
        } else {
            Vec::new()
        });
    let textbox = if is_document {
        textbox
    } else {
        textbox.no_focus_ring()
    };
    row()
        .key(format!("{key}.page"))
        .w_full()
        .justify_center()
        .on_layout({
            let fit = fit_width(key, read, access, t);
            let key = key.to_owned();
            move |state: &mut State, r: [f32; 4]| {
                fit(state, r[2]);
                if read(state, &key).is_some_and(|editor| !editor.laid_out)
                    && let Some(editor) = access(state, &key)
                {
                    editor.laid_out = true;
                }
            }
        })
        .child(crate::markdown::ids::pointed(
            textbox,
            crate::markdown::ids::Cards::All,
        ))
}

/// Acts on a link of a document that is only read. In one that is written, a bare press places the
/// caret.
fn press_link(
    state: &mut State,
    document: &crate::markdown::links::Document,
    href: &str,
    tx: &mut Tx,
) {
    let (text, follow) = (document.references(), crate::notebook::follow_document_link);
    crate::markdown::links::press(state, document, text, href, follow, tx);
}

fn link_menu(
    document: &crate::markdown::links::Document,
    href: &str,
    at: rune::PointerPress,
    tx: &mut Tx,
) {
    let (text, follow) = (document.references(), crate::notebook::follow_document_link);
    crate::markdown::links::press_menu(document, text, href, at, follow, tx);
}

/// A document keeps its lines to a measure that reads well; what stands alone runs across the room
/// its screen gives it.
fn widest_text(editor: &Editor) -> f32 {
    match editor.is_document() {
        true => WRITTEN_MEASURE,
        false => f32::INFINITY,
    }
}

fn fit_width(
    key: &str,
    read: Read,
    access: Access,
    t: &Tokens,
) -> impl Fn(&mut State, f32) + use<> {
    let key = key.to_owned();
    let widest_block = t.document_block();
    move |state, page_width| {
        let Some((widest_text, widest_block)) = read(state, &key).map(|e| match e.is_document() {
            true => (widest_text(e), widest_block),
            false => (widest_text(e), f32::INFINITY),
        }) else {
            return;
        };
        let width = page_width.min(widest_text);
        let margin = (page_width - width) / 2.0;
        let gutter = if margin >= WRITTEN_GUTTER {
            margin
        } else {
            0.0
        };
        let moved = read(state, &key).is_some_and(|e| {
            (e.page_width - page_width).abs() > 0.5
                || (e.gutter - gutter).abs() > 0.5
                || e.widest_block != widest_block
        });
        if moved && let Some(editor) = access(state, &key) {
            editor.width = width;
            editor.page_width = page_width;
            editor.widest_block = widest_block;
            editor.gutter = gutter;
            let wide = editor.wide_width();
            if let Some(te) = editor.table_edit.as_mut() {
                te.relayout_widths(wide);
            }
            if editor.focused {
                editor.scroll_caret_into_box();
            }
        }
    }
}

fn code_held_open(editor: &Editor, lines: &std::ops::Range<usize>) -> bool {
    editor.block_open(lines)
        || editor.selection_in_use() && editor.selection_meets(lines)
        || editor.attribution.shows_in(lines)
        || editor.margin.shows_in(editor, lines)
}

fn is_collapsed_code(
    editor: &Editor,
    lines: &std::ops::Range<usize>,
    match_lines: &[usize],
) -> bool {
    let closed = matches!(
        editor.kinds().get(lines.end.saturating_sub(1)),
        Some(LineKind::Fence { open: false, .. })
    );
    closed && !code_held_open(editor, lines) && !super::range_has_line(match_lines, lines)
}

pub(super) fn drawing_row(editor: &Editor, line: usize) -> usize {
    match editor.kinds().get(line) {
        Some(LineKind::FrontMatter { card: true, .. }) if !editor.editing_front_matter() => editor
            .kinds()[..=line]
            .iter()
            .rposition(|k| matches!(k, LineKind::FrontMatter { first: true, .. }))
            .unwrap_or(line),
        Some(LineKind::Table { lines, .. })
            if !editor.block_open(lines) || editor.is_table_grid_shown(lines, &[]) =>
        {
            lines.start
        }
        Some(LineKind::Details { lines, .. }) if !editor.block_open(lines) => lines.start,
        Some(LineKind::Mermaid { lines, .. }) if !editor.block_open(lines) => lines.start,
        Some(LineKind::Fence { lines, .. } | LineKind::Code { lines })
            if is_collapsed_code(editor, lines, &[]) =>
        {
            lines.start
        }
        _ => line,
    }
}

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
    match_lines: &'a [usize],
    readings: &'a crate::markdown::Readings,
    doc: Option<&'a (std::rc::Rc<crate::markdown::links::Document>, bool)>,
}

pub(super) fn wide_block_width(editor: &Editor) -> f32 {
    editor.wide_width()
}

fn selection_ring(selected: bool, t: &Tokens) -> Option<El> {
    selected.then(|| crate::markdown::diagram_comments::selection_ring(t))
}

fn thread_ink(is_agent: bool, t: &Tokens) -> Color {
    if is_agent { t.accent } else { t.warning }
}

fn drawn_mark(
    editor: &Editor,
    marks: RowMarks<'_>,
    row_key: &str,
    lines: std::ops::Range<usize>,
    t: &Tokens,
) -> Option<El> {
    let marked: Vec<_> = (lines.clone())
        .filter_map(|line| editor.line_marks(marks.draft, line))
        .collect();
    let mut marked = marked.iter().flat_map(|line| line.iter());
    let glows = |mark: &super::LineMark| marks.glow == Some(mark.id.as_str());
    let wash = match marked.next() {
        Some(first) => {
            let glowing = glows(first) || marked.any(glows);
            crate::markdown::annotating::mark_wash(glowing, first.deletion, t)
        }
        None => {
            let (_, spans) = editor.margin.thread_lines.range(lines).next()?;
            thread_ink(spans.iter().all(|(_, is_agent)| *is_agent), t)
        }
    };
    Some(crate::markdown::annotating::drawn_mark(wash).key(format!("{row_key}.marked")))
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
        Reading::Text if checked_done || shown.footnote_def || shown.quote => t.text_secondary,
        _ => text_ink(t),
    }
}

fn list_decoration(
    shown: &Shown,
    block_inline: bool,
    quote_w: f32,
    list_w: f32,
    top: f32,
    key: &str,
    row_key: &str,
    i: usize,
    access: Access,
    t: &Tokens,
) -> Option<El> {
    if block_inline || list_w <= 0.0 {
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
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(editor) = pressed(state, &key, access, tx)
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
                let width = wide_block_width(editor);
                let (_, bottom) = editor.row_vertical_pad(i);
                let selected = editor.block_selected(&(i..end));
                let card = front_matter_card(editor, (key, row_key), access, t)
                    .children(drawn_mark(editor, marks, row_key, i..end, t))
                    .children(selection_ring(selected, t));
                let mark = hidden_mark_at(editor, i..end, false, WIDE_MARK_OFFSET, t);
                LineRow::shown(row_box(wide_wrap(width, card, mark), 0.0, bottom, 0.0), "")
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Rule if !editor.block_open(&(i..i + 1)) => {
            let open_key = key.to_owned();
            let selected = editor.block_selected(&(i..i + 1));
            LineRow::shown(
                col()
                    .w_full()
                    .h(estimated_row())
                    .justify_center()
                    .child(el().w_full().h(1.0).fill(t.border.alpha(0.3)))
                    .children(drawn_mark(editor, marks, row_key, i..i + 1, t))
                    .children(selection_ring(selected, t))
                    .children(hidden_mark(editor, i..i + 1, false, t))
                    .label("Edit divider")
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        if let Some(editor) = pressed(state, &open_key, access, tx) {
                            editor.enter_block(i, Pos::new(i, 0));
                            tx.focus(open_key.clone(), false);
                        }
                        crate::notebook::edited_editor(state, &open_key, tx);
                    }),
                "",
            )
        }
        LineKind::Table { first, lines } if !editor.is_composite_open(lines, marks.match_lines) => {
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
        LineKind::Table { first, lines }
            if editor.is_table_grid_shown(lines, marks.match_lines) =>
        {
            if *first {
                let te = editor
                    .table_edit
                    .as_ref()
                    .expect("checked by is_table_grid_shown");
                let width = wide_block_width(editor);
                let grid = super::table_view::grid(key, te, width, access, t);
                let mark = hidden_mark_at(editor, lines.clone(), false, WIDE_MARK_OFFSET, t);
                LineRow::shown(wide_wrap(width, grid, mark), "")
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Table { first, lines } => {
            let width = wide_block_width(editor);
            let (shown, spans, role) = editor.row_text(i, Some(t));
            let row_line_marks = editor.line_marks(marks.draft, i);
            let body = text_row(
                editor,
                key,
                i,
                &shown,
                spans,
                role,
                t.text_primary,
                false,
                false,
                (row_line_marks.as_deref().unwrap_or(&[]), marks.glow),
                None,
                access,
                t,
            )
            .w(width)
            .with_row_press(key, i, access);
            let block_id = editor.doc.id(lines.start);
            let show_bar = *first
                && !super::range_has_line(marks.match_lines, lines)
                && editor.can_open_table_grid(lines);
            let header =
                show_bar.then(|| super::table_view::raw_mode_bar(key, block_id, access, t));
            let row_el = col().w_full().children(header).child(body);
            let mark = hidden_mark_at(editor, i..i + 1, false, WIDE_MARK_OFFSET, t);
            LineRow::shown(wide_wrap(width, row_el, mark), "")
        }
        LineKind::Details { first, lines }
            if !editor.is_composite_open(lines, marks.match_lines) =>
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
        LineKind::Mermaid { first, lines, .. } if !editor.block_open(lines) => {
            if *first {
                LineRow::shown(
                    mermaid_block(editor, marks, key, row_key, lines.clone(), access, t),
                    "",
                )
            } else {
                LineRow::hidden()
            }
        }
        LineKind::Image { alt, src } if !editor.block_open(&(i..i + 1)) => {
            let width = wide_block_width(editor);
            let selected = editor.block_selected(&(i..i + 1));
            let pic = image_row(
                width,
                (pictures, place),
                (key, row_key, i, access),
                alt,
                src,
                t,
            )
            .children(drawn_mark(editor, marks, row_key, i..i + 1, t))
            .children(selection_ring(selected, t));
            let pic = if editor.widest_block < editor.page_width {
                pic.justify_center()
            } else {
                pic
            };
            let mark = hidden_mark_at(editor, i..i + 1, false, WIDE_MARK_OFFSET, t);
            LineRow::shown(wide_wrap(width, pic, mark), "")
        }
        LineKind::Callout { alert, head } => {
            let alert = *alert;
            let accent = alert_color(alert, t);
            let active = editor.active(i);
            let (top, bottom) = editor.row_vertical_pad(i);
            let rail_inset = ALERT_RAIL + QUOTE_PAD;
            let (content, list_dec) = if *head && !editor.block_open(&(i..i + 1)) {
                let key = key.to_owned();
                let selected = editor.block_selected(&(i..i + 1));
                let heading = row_box(
                    alert_heading(alert_icon(alert), alert.title(), accent),
                    top,
                    bottom,
                    rail_inset,
                )
                .w_full()
                .children(drawn_mark(editor, marks, row_key, i..i + 1, t))
                .children(selection_ring(selected, t))
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(editor) = pressed(state, &key, access, tx) {
                        let end = editor.doc.line(i).len();
                        editor.enter_block(i, Pos::new(i, end));
                        tx.focus(key.clone(), false);
                    }
                    crate::notebook::edited_editor(state, &key, tx);
                });
                (heading, None)
            } else {
                let (shown, spans, role) = editor.row_text(i, Some(t));
                let row_line_marks = editor.line_marks(marks.draft, i);
                let block_marks = editor.block_marks_for(i, active);
                let hide_dec = block_marks != super::markdown::BlockMarks::Hidden;
                let checked_done = !hide_dec && matches!(shown.task, Some((_, true)));
                let ink = if *head {
                    accent
                } else {
                    role_ink(role, &shown, checked_done, t)
                };
                let indent =
                    editor.row_indent_with(i, block_marks == super::markdown::BlockMarks::Inline);
                let list_w = (indent - rail_inset).max(0.0);
                let dec = list_decoration(
                    &shown, hide_dec, rail_inset, list_w, top, key, row_key, i, access, t,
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
            if is_collapsed_code(editor, lines, marks.match_lines) =>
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
            let scroll = editor.block_scroll(i);
            let bar = (is_close && scroll.overflows()).then(|| {
                side_scroll_bar(
                    format!("{key}.sideways.{}", editor.doc.id(block.start)),
                    &scroll,
                    t,
                )
                .pin(Some(CODE_BAND_INSET), None, None, Some(2.0))
            });
            let top = if is_open { CODE_BAND_TOP } else { 0.0 };
            let bottom = match (is_close, &bar) {
                (true, Some(_)) => 14.0,
                (true, None) => 6.0,
                (false, _) => 0.0,
            };
            let band = editor.code_language().is_none().then(|| {
                code_band_edge(
                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                    is_open,
                    is_close,
                    code_band(t),
                    t.border.alpha(0.3),
                )
            });
            let inner = col().child(text_row(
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
            let is_wide_code = matches!(
                editor.kinds()[i],
                LineKind::Fence { .. } | LineKind::Code { .. }
            );
            let inner = match editor.side_scroll(i) {
                Some(scroll) => side_scrolled(inner, &scroll),
                None => inner.w(editor.row_text_width(i, editor.active(i))),
            };
            let turned = scroll.clone();
            let inner = wrap_indented(inner, top, bottom, CODE_BAND_INSET, key, i, access)
                .on_wheel_any(move |wheel: rune::WheelEvent, tx: &mut Tx| {
                    let taken = turned.wheel(&wheel);
                    if taken {
                        tx.live_only();
                    }
                    taken
                });
            if is_wide_code {
                let width = wide_block_width(editor);
                let row_el = col().w_full().children(band).child(inner).children(bar);
                let mark = hidden_mark_at(editor, i..i + 1, true, WIDE_MARK_OFFSET, t);
                LineRow::shown(wide_wrap(width, row_el, mark), "")
            } else {
                LineRow::shown(
                    col()
                        .w_full()
                        .children(band)
                        .child(inner)
                        .children(bar)
                        .children(hidden_mark(editor, i..i + 1, true, t)),
                    "",
                )
            }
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
            let caret_here = editor.focused && editor.doc.caret.line == i;
            if editor.doc.line(i).is_empty()
                && shown.text.is_empty()
                && !(caret_here && editor.preedit.is_some())
            {
                let h = editor.blank_row_height(i);
                let caret = caret_here.then(|| {
                    let ch = Reading::Text.written().line_px() * 0.8;
                    el().key(format!("{key}.caret"))
                        .absolute(0.0, (h - ch) / 2.0)
                        .w(1.5)
                        .h(ch)
                        .fill(t.text_primary)
                        .ime_cursor()
                });
                return LineRow::shown(
                    col()
                        .w_full()
                        .h(h)
                        .children(caret)
                        .children(hidden_mark(editor, i..i + 1, false, t))
                        .with_press(key, i, access),
                    "",
                );
            }
            let block_marks = editor.block_marks_for(i, active);
            let hide_dec = block_marks != super::markdown::BlockMarks::Hidden;
            let row_line_marks = editor.line_marks(marks.draft, i);
            let checked_done = !hide_dec && matches!(shown.task, Some((_, true)));
            let ink = role_ink(role, &shown, checked_done, t);
            let indent =
                editor.row_indent_with(i, block_marks == super::markdown::BlockMarks::Inline);
            let (top, bottom) = editor.row_vertical_pad(i);
            let quote_w = if shown.quote {
                QUOTE_RAIL + QUOTE_PAD
            } else {
                0.0
            };
            let list_w = (indent - quote_w).max(0.0);
            let dec = list_decoration(
                &shown, hide_dec, quote_w, list_w, top, key, row_key, i, access, t,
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
/// measured with alike, and in `t`'s colours when given, a link's over its words', its bullet in the brand colour and a
/// link to a missing note in it too, underlined in dashes of the error colour and followed by its
/// warning.
pub(crate) fn spans(shown: &Shown, italic_quote: bool, t: Option<&Tokens>) -> Vec<Span> {
    let mut spans = Vec::new();
    let (links, words): (Vec<_>, Vec<_>) = shown
        .styles
        .iter()
        .partition(|(_, style)| *style == Style::Link);
    for (range, style) in words.into_iter().chain(links) {
        let span = Span::new(range.start, range.end);
        let span = match style {
            Style::Strong => attn_ui::system::strong_span(span, t),
            Style::Emphasis => span.italic(),
            Style::Code => attn_ui::system::code_span(span, t),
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
        spans.push(Span::new(link.start, link.end).color(t.brand));
        spans.push(Span::new(mark.start, mark.end).color(t.error));
    }
    spans
}

/// The dashes under a line's links to missing notes.
pub(crate) fn broken_dashes(shown: &Shown, t: &Tokens) -> impl Iterator<Item = TextDecoration> {
    let ink = t.error.alpha(0.5);
    (shown.broken.iter())
        .map(move |(link, _)| TextDecoration::underline(link.clone()).dashed().color(ink))
}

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
    if let Some(spans) = editor.margin.thread_lines.get(&i) {
        for (cols, is_agent) in spans {
            let from = shown.to_display(cols.start);
            let to = shown.to_display(cols.end);
            if to > from {
                let alpha = if *is_agent { 0.14 } else { 0.16 };
                let bg = thread_ink(*is_agent, t).alpha(alpha);
                highlights.push(TextHighlight::new(from..to, bg));
            }
        }
    }
    let (mut dashes, tints) = editor.attribution.decorate(i, shown, t);
    dashes.extend(broken_dashes(shown, t));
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
    if a != b && editor.shows_selection() && a.line <= i && i <= b.line {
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
            let code_ranges: Vec<std::ops::Range<usize>> = shown.code().map(shift).collect();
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
    let body = attn_ui::system::whole_code(
        rich(display.clone(), spans),
        &display,
        shown.code().map(shift),
    );
    let dashes = dashes.into_iter().map(|mut dash| {
        let moved = shift(dash.start as usize..dash.end as usize);
        (dash.start, dash.end) = (moved.start as u32, moved.end as u32);
        dash
    });
    let mut body = written_as(body, role)
        .text_decorations(dashes)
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
            let mut link = Link::new(range, href).hover(paint);
            if let Some(help) = help {
                link = link.help(help);
            }
            body = body.link(link);
        }
        let doc_press = std::rc::Rc::clone(doc);
        let doc_menu = std::rc::Rc::clone(doc);
        let editor_key = key.to_owned();
        let note_dir = (!is_pinned).then(|| editor.dir().to_owned());
        let link_starts: Vec<(String, usize)> = if !is_pinned {
            shown
                .links
                .iter()
                .map(|(r, h)| (h.clone(), shown.to_source(r.start)))
                .collect()
        } else {
            Vec::new()
        };
        body = body
            .on_link(move |state: &mut State, href: &str, tx: &mut Tx| {
                let is_note = note_dir
                    .as_deref()
                    .is_some_and(|dir| Editor::note_of(href, dir).is_some());
                let follows = is_note || doc_press.verdict(href).follows;
                if is_pinned {
                    if follows {
                        press_link(state, &doc_press, href, tx);
                    }
                    return;
                }
                if (tx.mods().cmd || tx.mods().ctrl) && follows {
                    crate::notebook::follow_document_link(state, &doc_press, href, tx);
                    return;
                }
                if let Some(editor) = pressed(state, &editor_key, access, tx) {
                    let col = link_starts
                        .iter()
                        .find_map(|(h, start)| (h == href).then_some(*start))
                        .unwrap_or(0);
                    editor.focused = true;
                    editor.move_to(Pos::new(i, col), false);
                    tx.focus(editor_key.clone(), false);
                }
                crate::notebook::edited_editor(state, &editor_key, tx);
            })
            .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                link_menu(&doc_menu, href, at, tx);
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
    fn with_press(self, key: &str, i: usize, access: Access) -> El {
        self.with_press_from(key, i, access, [0.0, 0.0])
    }

    fn with_press_from(self, key: &str, i: usize, access: Access, [ox, oy]: [f32; 2]) -> El {
        bind_row_drag(self, key, i, access, Some([ox, oy]))
    }

    fn with_row_press(self, key: &str, i: usize, access: Access) -> El {
        bind_row_drag(self, key, i, access, None)
    }
}

/// How long a selection held past the edge of its block waits before it goes on.
const DRAG_ON: std::time::Duration = std::time::Duration::from_millis(50);

fn bind_row_drag(
    el: El,
    key: &str,
    i: usize,
    access: Access,
    fixed_origin: Option<[f32; 2]>,
) -> El {
    let key = key.to_owned();
    el.on_drag(move |state: &mut State, d, tx: &mut Tx| {
        let Some(editor) = pressed(state, &key, access, tx) else {
            return;
        };
        if matches!(d.phase, Phase::Up) {
            if editor.dragging || editor.drag_marks.is_some() {
                editor.dragging = false;
                editor.drag_marks = None;
                state.notebook.revision += 1;
            }
            return;
        }
        let follow_link = matches!(d.phase, Phase::Down) && (tx.mods().cmd || tx.mods().ctrl);
        let active = editor.active(i);
        let [ox, oy] = fixed_origin
            .unwrap_or_else(|| [-editor.row_indent(i, active), -editor.row_vertical_pad(i).0]);
        let scroll = editor.side_scroll(i);
        let scrolled = scroll.as_ref().map_or(0.0, SideScroll::at);
        let (x, y) = (d.x + ox + scrolled, d.y + oy);
        let at = editor.hit(i, x, y);
        if follow_link
            && active
            && let Some(href) = editor.link_at(i, x, y)
        {
            crate::notebook::follow_link(state, &key, &href, tx);
            return;
        }
        match (d.phase, d.clicks) {
            (Phase::Down, 2) => {
                editor.dragging = false;
                editor.drag_marks = None;
                let (a, b) = editor.word_at(at);
                editor.doc.select(a, b);
            }
            (Phase::Down, n) if n >= 3 => {
                editor.dragging = false;
                editor.drag_marks = None;
                let len = editor.doc.line(i).len();
                editor.doc.select(Pos::new(i, 0), Pos::new(i, len));
            }
            (Phase::Down, _) => {
                let locked = editor.marks_for(i, active);
                editor.dragging = true;
                editor.drag_marks = Some((i, locked));
                editor.move_to(at, tx.mods().shift);
            }
            (Phase::Move, _) if d.clicks <= 1 => editor.move_to(at, true),
            _ => {}
        }
        editor.focused = true;
        if matches!(d.phase, Phase::Down) {
            editor.realign_table(tx.clock());
            editor.sync_editing_block();
            editor.adopt_editing_block();
        }
        tx.focus(key.clone(), false);
        crate::notebook::edited_editor(state, &key, tx);
        if d.phase == Phase::Move && scroll.is_some_and(|scroll| scroll.at() != scrolled) {
            tx.drag_repeat_after(DRAG_ON);
        }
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

fn comment_drawing_button(key: &str, row_key: &str, line: usize, access: Access, t: &Tokens) -> El {
    let key = key.to_owned();
    let comment = move |state: &mut State, tx: &mut Tx| {
        if let Some(editor) = access(state, &key) {
            editor.realign_table(tx.clock());
            editor.clear_table_cell_selection();
            let at = Pos::new(line, 0);
            editor.doc.select(at, at);
            editor.sync_editing_block();
        }
        crate::notebook::comment_in(state, &key, tx);
    };
    crate::markdown::diagram_comments::button(format!("{row_key}.comment"), comment, t)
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
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = pressed(state, &key, access, tx) {
                editor.enter_block(enter_line, Pos::new(enter_line, 0));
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
    let width = wide_block_width(editor);
    let slice = &editor.doc.lines()[lines.clone()];
    let marks_hash = editor.block_highlights_hash(marks.draft, lines.clone(), marks.glow);
    let copied = (!table)
        .then(|| marks.readings.copied_in(&copy_view))
        .flatten();
    let enter_line = lines.start;
    let block_id = editor.doc.id(enter_line);
    let rendered = rune::memo(
        memo_key,
        (
            slice,
            width.to_bits(),
            marks_hash,
            copied,
            table.then_some(&marks.readings.ids),
            table.then_some(pictures.revision),
            table.then_some(marks.doc),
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
            let written = attn_ui::markdown::as_written(&source);
            let mut md = rune_kit::Markdown::new(source)
                .dialect(attn_ui::markdown::DIALECT)
                .input_transform(written)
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
                md = crate::markdown::linked_unmarked(
                    md,
                    (**doc).clone(),
                    pictures_for_place(pictures, place),
                    t,
                )
                .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                    link_menu(&doc_menu, href, at, tx);
                })
                .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                    if is_pinned {
                        return press_link(state, &doc_press, href, tx);
                    }
                    if tx.mods().cmd || tx.mods().ctrl {
                        crate::notebook::follow_document_link(state, &doc_press, href, tx);
                        return;
                    }
                    if let Some(editor) = pressed(state, &edit_key, access, tx) {
                        editor.open_block_by_id(block_id);
                        if let Some(cell) = editor.active_table_cell_key(&edit_key) {
                            tx.focus_when_shown_and_reveal(cell, false);
                        } else {
                            tx.focus(edit_key.clone(), false);
                        }
                    }
                    crate::notebook::edited_editor(state, &edit_key, tx);
                });
            }
            let read = attn_ui::system::dress(md.style(style), t).build(attn_ui::kit(t));
            match marks.doc {
                Some((doc, _)) => doc.references().keys(read),
                None => read,
            }
        },
    );
    let raw_toggle =
        table.then(|| super::table_view::collapsed_raw_toggle(key, block_id, access, t));
    let key = key.to_owned();
    let selected = table && editor.block_selected(&lines);
    let frame = col().w_full();
    let frame = if table { frame.hover_group() } else { frame };
    let block = frame
        .label(label)
        .child(rendered)
        .children(raw_toggle)
        .children(selection_ring(selected, t))
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = pressed(state, &key, access, tx) {
                if table {
                    editor.open_block_at(enter_line, Pos::new(enter_line, 0));
                    if let Some(cell) = editor.active_table_cell_key(&key) {
                        tx.focus_when_shown_and_reveal(cell, false);
                    } else {
                        tx.focus(key.clone(), false);
                    }
                } else {
                    editor.focused = true;
                    editor.move_to(Pos::new(enter_line, 0), false);
                    tx.focus(key.clone(), false);
                }
            }
            crate::notebook::edited_editor(state, &key, tx);
        });
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, block, mark)
}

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
    let width = wide_block_width(editor);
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
            marks.doc,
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
            let written = attn_ui::markdown::as_written(&source);
            let md = rune_kit::Markdown::new(source)
                .dialect(attn_ui::markdown::DIALECT)
                .input_transform(written)
                .scroll_wide(true)
                .highlights(highlights)
                .details(
                    move |nth, tag| fold_read.get(&nth).copied().unwrap_or(tag),
                    move |state: &mut State, nth, open, _: &mut Tx| {
                        state.readings.fold(&fold_write, nth, open);
                    },
                )
                .code_frame(move |card, frame| {
                    crate::markdown::with_copy(card, frame, &copy_view, copied, &tokens)
                });
            let md = crate::markdown::diagrams(md, bars, &style, t);
            let md = if let Some((doc, is_pinned)) = marks.doc {
                let is_pinned = *is_pinned;
                let doc_press = std::rc::Rc::clone(doc);
                let doc_menu = std::rc::Rc::clone(doc);
                crate::markdown::linked_unmarked(
                    md,
                    (**doc).clone(),
                    pictures_for_place(pictures, place),
                    t,
                )
                .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                    link_menu(&doc_menu, href, at, tx);
                })
                .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                    if is_pinned {
                        press_link(state, &doc_press, href, tx);
                    } else if tx.mods().cmd || tx.mods().ctrl {
                        crate::notebook::follow_document_link(state, &doc_press, href, tx);
                    }
                })
            } else {
                md
            };
            let read = attn_ui::system::dress(md.style(style), t).build(attn_ui::kit(t));
            match marks.doc {
                Some((doc, _)) => doc.references().keys(read),
                None => read,
            }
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
    let selected = editor.block_selected(&lines);
    let block = col()
        .w_full()
        .hover_group()
        .child(rendered)
        .child(edit)
        .children(selection_ring(selected, t));
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, block, mark)
}

fn mermaid_block(
    editor: &Editor,
    marks: RowMarks<'_>,
    key: &str,
    row_key: &str,
    lines: std::ops::Range<usize>,
    access: Access,
    t: &Tokens,
) -> El {
    let width = wide_block_width(editor);
    let block_start = lines.start;
    let selected = editor.block_selected(&lines);
    let slice = &editor.doc.lines()[lines.clone()];
    let memo_key = format!("{row_key}.mermaid");
    let bars = format!("{row_key}.mermaid.");
    let diagram = rune::memo(memo_key, (slice, width.to_bits(), *t), || {
        let source = slice.join("\n");
        let style = attn_ui::system::laid_out(
            attn_ui::system::read_alone_style(t.text_secondary, t),
            None,
            Some(width),
        );
        let written = attn_ui::markdown::as_written(&source);
        let read = rune_kit::Markdown::new(source)
            .dialect(attn_ui::markdown::DIALECT)
            .input_transform(written)
            .code_frame({
                let t = *t;
                move |card, frame| crate::markdown::undrawn(card, frame, &t)
            });
        let read = crate::markdown::diagrams(read, bars.clone(), &style, t);
        attn_ui::system::dress(read.style(style), t).build(attn_ui::kit(t))
    });
    let enter = (lines.start + 1).min(lines.end.saturating_sub(1));
    let comment = (editor.is_document())
        .then(|| comment_drawing_button(key, row_key, block_start, access, t));
    let key = key.to_owned();
    let rings = drawn_mark(editor, marks, row_key, lines.clone(), t)
        .into_iter()
        .chain(selection_ring(selected, t));
    let inner = crate::markdown::diagram_comments::framed(diagram, rings, comment)
        .label("Edit Mermaid diagram")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = pressed(state, &key, access, tx) {
                editor.enter_block(block_start, Pos::new(enter, 0));
                tx.focus(key.clone(), false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        });
    let mark = hidden_mark_at(editor, lines, false, WIDE_MARK_OFFSET, t);
    wide_wrap(width, inner, mark)
}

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
    let open_image = |content: El| {
        let key = key.to_owned();
        row()
            .w_full()
            .child(content)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                if let Some(editor) = pressed(state, &key, access, tx) {
                    editor.enter_block(line, Pos::new(line, 0));
                    tx.focus(key.clone(), false);
                }
                crate::notebook::edited_editor(state, &key, tx);
            })
    };
    match state {
        ImageState::Ready(image) => {
            let [w, h] = crate::markdown::images::natural_size(&image)
                .unwrap_or([1.0, 1.0])
                .map(|v| v.max(1.0));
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
                .on_press(move |state: &mut State, tx: &mut Tx| {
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
            open_image(label)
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
            open_image(label)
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
            open_image(box_el)
        }
    }
}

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
        if let Some(editor) = pressed(state, &key, access, tx) {
            editor.enter_block(0, Pos::new(1, 0));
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
        .on_press(open)
        .on_key(move |state: &mut State, ev, tx: &mut Tx| {
            let opens = matches!(ev.key, rune::Key::Enter)
                || matches!(&ev.key, rune::Key::Text(t) if t == " ");
            if opens {
                keyed(state, tx);
            }
            opens
        })
}
