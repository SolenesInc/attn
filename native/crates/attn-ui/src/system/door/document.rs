use rune::{Color, TextStyle};
use rune_kit::MarkdownStyle;
use rune_kit::syntax::Syntax;

use crate::Tokens;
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
    TextStyle::new(Reading::InlineCode.metrics().0, 400.0)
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
    let mut font = written(Reading::Item);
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
    let top = ((Reading::Item.line_height() - CHECKBOX) * 0.5).max(0.0);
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

pub(crate) fn family(t: &Tokens) -> MarkdownStyle {
    let kit = crate::kit(t);
    let text = t.text_primary.alpha(0.9);
    let code = crate::colors::syntax(t.dark);
    let pt = |s: Space| s.pt();
    MarkdownStyle::from_kit(kit)
        .text(text)
        .body_font(Reading::Text.style())
        .heading_font(1, Reading::Title.style())
        .heading_font(2, Reading::Heading.style())
        .heading_font(3, Reading::Subheading.style())
        .heading_font(4, Reading::Subheading.style())
        .heading_text(1, t.text_primary)
        .heading_text(2, text)
        .heading_text(3, t.text_primary.alpha(0.8))
        .deep_heading(t.text_primary)
        .paragraph_margin(0.0, pt(Space::S16))
        .heading_margin(1, pt(Space::S24), pt(Space::S16))
        .heading_margin(2, pt(Space::S32), pt(Space::S12))
        .heading_margin(3, pt(Space::S24), pt(Space::S8))
        .heading_margin(4, pt(Space::S16), pt(Space::S8))
        .heading_margins_collapse(true)
        .list_font(Reading::Item.style())
        .list_marker(t.accent.alpha(0.6))
        .list(pt(Space::S24), pt(Space::S6))
        .list_margin(pt(Space::S6), pt(Space::S6))
        .list_markers_outside(true)
        .list_marker_gap(pt(Space::S8))
        .link_underline(Color::TRANSPARENT)
        .inline_code_size(Reading::InlineCode.style().size)
        .inline_code_font(1.0, 400.0)
        .inline_code_pad(pt(Space::S6))
        .inline_code_pad_y(pt(Space::S2))
        .inline_code_bg(t.bg_elevated)
        .code_block_font(Reading::Code.style())
        .code_block(t.bg_elevated.alpha(0.5), t.border.alpha(0.3))
        .code_block_padding(pt(Space::S16), pt(Space::S12))
        .code_margin(pt(Space::S16), pt(Space::S16))
        .code_block_text(code.color(Syntax::Variable))
        .syntax_theme(code)
        .quote(t.accent.alpha(0.5), RAIL, pt(Space::S16), t.text_secondary)
        .quote_italic(true)
        .quote_margin(pt(Space::S16), pt(Space::S16))
        .rule(t.border.alpha(0.3))
        .rule_margin(pt(Space::S32), pt(Space::S32))
        .lines(1.0)
        .table_font(Reading::Item.style())
        .table_outline(None)
        .table_header_rule(t.border)
        .table_rules(t.border.alpha(0.5))
        .table_header_fill(t.bg_elevated.alpha(0.3))
        .table_header_text(text)
        .table_text(t.text_primary.alpha(0.8))
        .table_header_weight(HEAD_WEIGHT)
        .table_cell_padding(pt(Space::S12), pt(Space::S8))
        .table_margin(pt(Space::S16), pt(Space::S16))
        .table_full_width(true)
        .table_scroll_bar(t.border, t.text_tertiary)
        .code_scroll_bar(crate::code_scroll_bar(t))
        .diagram_font(Reading::Diagram.style())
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
        .task_checked(Color::TRANSPARENT, t.success, t.success)
        .task_ring(RAIL, CHECK_RING)
        .task_done(t.text_secondary)
}

pub(crate) fn note(ink: Color, t: &Tokens) -> MarkdownStyle {
    let body = TextStyle {
        line_height: NOTE_LINE,
        ..super::style(Type::Body)
    };
    let body = TextStyle {
        family: crate::kit(t).ty.body.family,
        ..body
    };
    family(t)
        .body_font(body)
        .list_font(body)
        .list(Space::S24.pt(), Space::S4.pt())
        .text(ink)
        .deep_heading(ink)
}

/// A quote's rail and a checkbox's ring.
pub(crate) const RAIL: f32 = 2.0;
/// An alert's left rail, matching rune-kit markdown alerts.
pub(crate) const ALERT_RAIL: f32 = 3.0;
/// A task's checkbox, as tall as a line of list text is high less its leading.
pub(crate) const CHECKBOX: f32 = 16.0;
const CHECK_RING: f32 = 11.0;
/// `Body` read as a document: 13 on a 20 line.
const NOTE_LINE: f32 = 20.0;
