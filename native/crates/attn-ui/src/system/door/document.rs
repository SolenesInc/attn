use rune::{Color, TextStyle};
use rune_kit::syntax::Syntax;
use rune_kit::{AlertKind, MarkdownStyle};

use crate::Tokens;
use crate::colors::{READS, mix_srgb, moved_until_it_reads};
use crate::system::reading::HEAD_WEIGHT;
use crate::system::{Reading, Space, Type};

pub(crate) const fn style(role: Reading) -> TextStyle {
    let (size, weight, line) = role.metrics();
    let face = TextStyle::new(size, weight).lh(line);
    match role {
        Reading::Code | Reading::InlineCode => face.mono(),
        Reading::Title => face.tracking(-0.5),
        _ => face,
    }
}

pub(crate) const fn written_mark() -> TextStyle {
    TextStyle::new(MARK_SIZE, 400.0)
        .lh(Reading::Code.metrics().2)
        .mono()
        .features("'liga' 0, 'calt' 0")
}

pub(crate) const fn written(role: Reading) -> TextStyle {
    style(role).features("'liga' 0, 'calt' 0")
}

pub(crate) fn list_marker_box(
    marker: String,
    indent: f32,
    tabular: bool,
    color: Color,
) -> rune::El {
    let mut font = written(Reading::Text);
    if tabular {
        font = font.features("'liga' 0, 'calt' 0, 'tnum' 1");
    }
    rune::text(marker)
        .font(font)
        .color(color)
        .exact_lines()
        .w(indent)
        .align(rune::Align::End)
        .pr(Space::S8.pt())
        .a11y_hidden()
}

pub(crate) fn task_ring(checked: bool, t: &Tokens) -> rune::El {
    let border = if checked {
        t.success
    } else {
        t.text_secondary.alpha(0.5)
    };
    let top = ((Reading::Text.line_height() - CHECKBOX) * 0.5).max(0.0);
    let mut ring = rune::el()
        .size(CHECKBOX, CHECKBOX)
        .mt(top)
        .center()
        .radius(CHECK_RING)
        .fill(Color::TRANSPARENT)
        .border(RAIL, border);
    if checked {
        ring = ring.child(rune::icon(&crate::icon::CHECK, CHECKBOX * 0.625).color(t.success));
    }
    ring
}

pub(crate) fn quote_rail(width: f32, rounded: bool, color: Color) -> rune::El {
    let bar = rune::el()
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .w(width)
        .fill(color);
    if rounded {
        bar.radius((width / 2.0).min(1.0))
    } else {
        bar
    }
}

pub(crate) fn alert_heading(
    glyph: &'static rune::Icon,
    title: &'static str,
    color: Color,
) -> rune::El {
    rune::row()
        .gap(Space::S8.pt())
        .items_center()
        .pb(Space::S4.pt())
        .child(
            rune::icon(glyph, super::IconSize::Regular.pt())
                .color(color)
                .a11y_hidden(),
        )
        .child(
            rune::text(title)
                .label(title)
                .font(style(Reading::Subheading))
                .color(color),
        )
}

pub(crate) fn row_box(mut e: rune::El, top: f32, bottom: f32, left: f32) -> rune::El {
    if top > 0.0 {
        e = e.pt(top);
    }
    if bottom > 0.0 {
        e = e.pb(bottom);
    }
    if left > 0.0 {
        e = e.pl(left);
    }
    e
}

pub(crate) fn code_band_edge(
    e: rune::El,
    open: bool,
    close: bool,
    fill: Color,
    border: Color,
) -> rune::El {
    let r = super::Radius::Card.pt();
    let corners = [
        if open { r } else { 0.0 },
        if open { r } else { 0.0 },
        if close { r } else { 0.0 },
        if close { r } else { 0.0 },
    ];
    let sides = [
        if open { 1.0 } else { 0.0 },
        1.0,
        if close { 1.0 } else { 0.0 },
        1.0,
    ];
    e.corners(corners).fill(fill).border_sides(sides, border)
}

pub(crate) fn block_focus_ring(border: Color) -> rune::El {
    rune::el()
        .pin(Some(-2.0), Some(-2.0), Some(-2.0), Some(-2.0))
        .radius(super::Radius::Card.pt())
        .border(1.5, border)
        .inert()
}

pub(crate) fn table_grid_bar(e: rune::El) -> rune::El {
    e.pb(Space::S4.pt())
        .gap(Space::S4.pt())
        .items_center()
        .w_full()
}

pub(crate) fn collab_rail_frame(e: rune::El, width: f32, t: &Tokens) -> rune::El {
    e.w(width)
        .h_full()
        .min_h(0.0)
        .fill(t.bg_panel)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border.alpha(0.6))
}

pub(crate) fn collab_rail_section(e: rune::El, bottom_rule: bool, t: &Tokens) -> rune::El {
    let base = e
        .w_full()
        .px(Space::S12.pt())
        .py(Space::S8.pt())
        .gap(Space::S4.pt());
    if bottom_rule {
        base.border_sides([0.0, 0.0, 1.0, 0.0], t.border.alpha(0.5))
    } else {
        base.border_sides([1.0, 0.0, 0.0, 0.0], t.border.alpha(0.5))
    }
}

pub(crate) fn collab_rail_list(e: rune::El) -> rune::El {
    e.w_full()
        .px(Space::S12.pt())
        .py(Space::S8.pt())
        .gap(Space::S8.pt())
}

pub(crate) fn collab_quote_bar(e: rune::El, agent: bool, t: &Tokens) -> rune::El {
    let accent = if agent { t.accent } else { t.warning };
    e.w_full()
        .pl(Space::S8.pt())
        .border_sides([0.0, 0.0, 0.0, RAIL], accent.alpha(0.7))
}

pub(crate) fn collab_menu_frame(e: rune::El, width: f32) -> rune::El {
    e.w(width)
        .px(Space::S12.pt())
        .py(Space::S12.pt())
        .gap(Space::S8.pt())
}

pub(crate) fn collab_stack(e: rune::El, tight: bool) -> rune::El {
    e.w_full().gap(if tight {
        Space::S2.pt()
    } else {
        Space::S4.pt()
    })
}

pub(crate) const TABLE_CELL_PAD_X: f32 = Space::S12.pt();
pub(crate) const TABLE_CELL_PAD_Y: f32 = Space::S8.pt();

pub(crate) const fn table_cell_font(header: bool) -> TextStyle {
    let base = style(Reading::Minor).features("'tnum' 1");
    if header {
        TextStyle {
            weight: HEAD_WEIGHT,
            ..base
        }
    } else {
        base
    }
}

pub(crate) fn table_cell_ink(header: bool, t: &Tokens) -> Color {
    if header {
        t.text_primary.alpha(0.9)
    } else {
        t.text_primary.alpha(0.8)
    }
}

pub(crate) fn table_grid_row(e: rune::El, header: bool, t: &Tokens) -> rune::El {
    let fill = if header {
        t.bg_elevated.alpha(0.3)
    } else {
        Color::TRANSPARENT
    };
    let rule = if header {
        t.border
    } else {
        t.border.alpha(0.5)
    };
    e.w_full()
        .fill(fill)
        .border_sides([0.0, 0.0, 1.0, 0.0], rule)
}

pub(crate) fn table_grid_cell(
    e: rune::El,
    width: f32,
    active: bool,
    first_col: bool,
    t: &Tokens,
) -> rune::El {
    let mut cell = rune::col()
        .w(width)
        .min_w(width)
        .px(TABLE_CELL_PAD_X)
        .py(TABLE_CELL_PAD_Y)
        .clip_soft(0.0)
        .child(e);
    if !first_col {
        cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], t.border.alpha(0.25));
    }
    if active {
        cell = cell.fill(t.accent.alpha(0.06)).child(
            rune::el()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .border(1.5, t.accent)
                .inert(),
        );
    }
    cell
}

pub(crate) fn table_grid_cell_text(
    content: String,
    spans: Vec<rune::text::Span>,
    strikes: Vec<(usize, usize, Option<Color>)>,
    header: bool,
    align: rune::Align,
    t: &Tokens,
) -> rune::El {
    let mut el = rune::rich(content, spans)
        .font(table_cell_font(header))
        .color(table_cell_ink(header, t))
        .align(align)
        .wrap()
        .w_full()
        .min_h(Reading::Minor.line_height());
    if !strikes.is_empty() {
        el = el.strikes(strikes);
    }
    el
}

pub(crate) fn table_grid_cell_input(
    cell: &rune::TextEdit,
    header: bool,
    align: rune::Align,
    t: &Tokens,
) -> rune::El {
    let ink = table_cell_ink(header, t);
    rune::text_input(cell, table_cell_font(header))
        .color(ink)
        .align(align)
        .caret(ink, crate::kit(t).selection())
        .reveal_caret_on_focus(true)
        .w_full()
        .min_h(Reading::Minor.line_height())
}

pub(crate) fn table_grid_frame(
    bar: rune::El,
    rows: rune::El,
    total_width: f32,
    avail_width: f32,
    scroll_key: String,
    t: &Tokens,
) -> rune::El {
    let body = if total_width > avail_width + 0.5 {
        let viewport = rune::col()
            .key(scroll_key)
            .w_full()
            .scroll_x()
            .child(rows.w(total_width));
        let sb = rune_kit::ScrollBarStyle::native(t.border, t.text_tertiary).horizontal();
        rune_kit::ScrollBar::scroll_bar_styled(viewport, sb).pb(sb.strip())
    } else {
        rows.w_full()
    };
    rune::col()
        .my(Space::S16.pt())
        .w_full()
        .child(bar)
        .child(body)
}

pub(crate) fn table_ghost_row(e: rune::El, t: &Tokens) -> rune::El {
    e.center()
        .fill(t.bg_elevated.alpha(0.14))
        .w_full()
        .h(26.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border.alpha(0.3))
}

pub(crate) fn table_raw_overlay(e: rune::El) -> rune::El {
    e.pin(None, Some(Space::S8.pt()), Some(Space::S8.pt()), None)
}

pub(crate) fn inline_code_ink(t: &Tokens) -> Color {
    let quiet = mix_srgb(t.bg_tile, t.text_primary, 0.66);
    [t.bg_tile, t.bg_panel, t.bg_elevated]
        .into_iter()
        .fold(quiet, |ink, ground| {
            moved_until_it_reads(ink, t.text_primary, ground, READS)
        })
}

pub(crate) fn family(t: &Tokens) -> MarkdownStyle {
    let kit = crate::kit(t);
    let text = t.text_primary.alpha(0.9);
    let code = crate::colors::syntax(t.dark);
    let pt = |s: Space| s.pt();
    let ink = |alpha| kit.alpha(t.text_primary, alpha);
    with_deep_headings(MarkdownStyle::from_kit(kit), t.text_primary)
        .text(text)
        .body_font(Reading::Text.style())
        .heading_font(1, Reading::Title.style())
        .heading_font(2, Reading::Heading.style())
        .heading_font(3, Reading::Subheading.style())
        .heading_font(4, Reading::Subheading.style())
        .heading_level_color(1, t.text_primary)
        .heading_level_color(2, text)
        .heading_level_color(3, t.text_primary.alpha(0.8))
        .paragraph_margin(0.0, pt(Space::S16))
        .heading_margin(1, pt(Space::S24), pt(Space::S16))
        .heading_margin(2, pt(Space::S32), pt(Space::S12))
        .heading_margin(3, pt(Space::S24), pt(Space::S8))
        .heading_margin(4, pt(Space::S16), pt(Space::S8))
        .muted(t.accent.alpha(0.6))
        .list(LIST_INDENT, LIST_GAP)
        .list_margin(LIST_GAP, pt(Space::S16))
        .list_markers_outside(true)
        .link_underline(Color::TRANSPARENT)
        .inline_code_font(
            Reading::InlineCode.style().size / Reading::Text.style().size,
            400.0,
        )
        .inline_code_pad(CODE_PAD)
        .inline_code_bg(Color::TRANSPARENT)
        .inline_code_text(inline_code_ink(t))
        .shortcut_keycaps(false)
        .strong_color(t.text_primary)
        .strong_weight(HEAD_WEIGHT)
        .prose_text_width(crate::blocks::DOCUMENT)
        .inline_code_keep_hyphens(true)
        .code_block_font(Reading::Code.style())
        .code_block(t.bg_elevated.alpha(0.5), t.border.alpha(CODE_EDGE))
        .code_block_padding(pt(Space::S16), pt(Space::S12))
        .code_margin(pt(Space::S16), pt(Space::S16))
        .code_block_text(code.color(Syntax::Variable))
        .syntax_theme(code)
        .quote(t.accent.alpha(0.5), RAIL, QUOTE_PAD, t.text_secondary)
        .alert_colors(alert_inks(t.dark))
        .quote_margin(pt(Space::S16), pt(Space::S16))
        .rule(t.border.alpha(0.3))
        .rule_margin(pt(Space::S32), pt(Space::S32))
        .table_font(Reading::Minor.style())
        .table_outline(None)
        .table_header_rule(t.border)
        .table_rules(t.border.alpha(0.5))
        .table_header_fill(t.bg_elevated.alpha(0.3))
        .table_header_text(table_cell_ink(true, t))
        .table_header_weight(HEAD_WEIGHT)
        .table_cell_padding(TABLE_CELL_PAD_X, TABLE_CELL_PAD_Y)
        .table_margin(pt(Space::S16), pt(Space::S16))
        .table_full_width(true)
        .table_scroll_bar(t.border, t.text_tertiary)
        .code_scroll_bar(crate::code_scroll_bar(t))
        .diagram_font(Reading::Diagram.style())
        .diagram(
            node_card(t),
            ink(if t.dark { 0.16 } else { 0.18 }),
            ink(0.5),
        )
        .task_checkbox(
            CHECKBOX,
            pt(Space::S8),
            pt(Space::S8),
            None,
            Color::TRANSPARENT,
            t.success,
            Color::TRANSPARENT,
            t.text_secondary.alpha(0.5),
        )
}

/// GitHub's own colours for a note, a tip, an important point, a warning and a caution.
fn alert_inks(dark: bool) -> [Color; 5] {
    let inks = if dark {
        [
            [0x44, 0x93, 0xf8],
            [0x3f, 0xb9, 0x50],
            [0xab, 0x7d, 0xf8],
            [0xd2, 0x99, 0x22],
            [0xf8, 0x51, 0x49],
        ]
    } else {
        [
            [0x09, 0x69, 0xda],
            [0x1a, 0x7f, 0x37],
            [0x82, 0x50, 0xdf],
            [0x9a, 0x67, 0x00],
            [0xcf, 0x22, 0x2e],
        ]
    };
    inks.map(crate::colors::rgb)
}

/// `title` with the icon of its kind of alert before it.
pub(crate) fn alert_title(title: rune::El, kind: AlertKind, dark: bool) -> rune::El {
    let [note, tip, important, warning, caution] = alert_inks(dark);
    let (glyph, ink) = match kind {
        AlertKind::Note => (&crate::icon::ALERT_NOTE, note),
        AlertKind::Tip => (&crate::icon::ALERT_TIP, tip),
        AlertKind::Important => (&crate::icon::ALERT_IMPORTANT, important),
        AlertKind::Warning => (&crate::icon::ALERT_WARNING, warning),
        AlertKind::Caution => (&crate::icon::ALERT_CAUTION, caution),
    };
    rune::row()
        .gap(Space::S8.pt())
        .items_center()
        .child(
            rune::icon(glyph, super::IconSize::Regular.pt())
                .color(ink)
                .a11y_hidden(),
        )
        .child(title)
}

/// A diagram node's card as it shows on the panel a diagram sits on. A colour the diagram's
/// author gives a node is fitted to this one, and takes its opacity.
fn node_card(t: &Tokens) -> Color {
    if !t.dark {
        return t.bg_panel;
    }
    let wash = crate::kit(t).c.layer_02;
    mix_srgb(t.bg_panel, wash.alpha(1.0), wash.a)
}

fn note_type(t: &Tokens) -> TextStyle {
    TextStyle {
        line_height: NOTE_LINE,
        family: crate::kit(t).ty.body.family,
        ..super::style(Type::Body)
    }
}

/// A field whose words are set as [`note`] sets a paragraph.
pub(crate) fn note_input(edit: &rune::TextEdit, t: &Tokens) -> rune::El {
    super::text_input(edit, Type::Body).font(note_type(t))
}

pub(crate) fn note(ink: Color, t: &Tokens) -> MarkdownStyle {
    let body = note_type(t);
    let style = family(t)
        .body_font(body)
        .list(Space::S24.pt(), Space::S4.pt())
        .inline_code_font(NOTE_CODE / body.size, 400.0)
        .text(ink);
    with_deep_headings(style, ink)
}

/// `style` with its headings of level 4 and deeper in `ink`.
pub(crate) fn with_deep_headings(style: MarkdownStyle, ink: Color) -> MarkdownStyle {
    (4..=6).fold(style, |style, level| style.heading_level_color(level, ink))
}

/// How strong a code block's edge is: Rune draws it half a point wide, so it takes twice the
/// opacity of the document's other lines, which are a point wide at 0.3.
const CODE_EDGE: f32 = 0.6;
/// A quote's rail and a checkbox's ring.
pub(crate) const RAIL: f32 = 2.0;
/// An alert's left rail, matching rune-kit markdown alerts.
pub(crate) const ALERT_RAIL: f32 = 3.0;
/// A task's checkbox, as tall as a line of list text is high less its leading.
pub(crate) const CHECKBOX: f32 = 16.0;
pub(crate) const LIST_INDENT: f32 = Space::S24.pt();
pub(crate) const LIST_GAP: f32 = Space::S8.pt();
pub(crate) const LIST_MARKER_GAP: f32 = Space::S8.pt();
pub(crate) const QUOTE_PAD: f32 = Space::S16.pt();
const CHECK_RING: f32 = 11.0;
/// `Body` read as a document: 13 on a 20 line.
pub(crate) const NOTE_LINE: f32 = 20.0;
/// Code inside a note's sentence, as far under `Body` as `InlineCode` is under `Text`.
const NOTE_CODE: f32 = 12.0;
/// How large code stands in a document whose text is `body`.
pub(crate) fn code_beside(body: TextStyle) -> f32 {
    if body.size == super::style(Type::Body).size {
        NOTE_CODE
    } else {
        Reading::InlineCode.style().size
    }
}
/// The marks a writer types, hung before their line, and a footnote's number.
pub(crate) const MARK_SIZE: f32 = 12.0;
/// Room beside inline code, which has no ground to pad.
const CODE_PAD: f32 = 0.0;
