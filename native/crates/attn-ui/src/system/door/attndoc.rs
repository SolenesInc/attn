use rune::{Align, Color, Cursor, El, TextEdit, TextStyle, col, el, row, text};

use super::document::{self, ALERT_RAIL, QUOTE_PAD, TABLE_CELL_PAD_X, TABLE_CELL_PAD_Y};
use crate::Tokens;
use crate::system::{IconSize, Radius, Reading, Size, Space, Type};

/// Width of the wide page layout in points, matching wide Notion/document reading tables and columns.
pub(crate) const WIDE_MEASURE: f32 = 1080.0;
const GUTTER_CONTROL_H: f32 = 22.0;
const GUTTER_CONTROL_W: f32 = 18.0;
const INSERT_MENU_W: f32 = 280.0;
/// The eleven basic blocks end at 324 points; this shows the next heading and half its first row.
const INSERT_MENU_ROWS_H: f32 = 359.0;
const RESIZE_GRIP_W: f32 = 6.0;
const SPLITTER_GRIP_W: f32 = 10.0;
const SPLITTER_LINE_W: f32 = 1.5;

pub(crate) fn page(wide: bool, children: Vec<El>) -> El {
    let max_w = if wide {
        WIDE_MEASURE
    } else {
        crate::blocks::DOCUMENT
    };
    col()
        .w_full()
        .max_w(max_w)
        .self_center()
        .gap(Space::S6.pt())
        .children(children)
}

pub(crate) fn toolbar(items: Vec<El>, t: &Tokens) -> El {
    row()
        .w_full()
        .items_center()
        .gap(Space::S6.pt())
        .pb(Space::S8.pt())
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border.alpha(0.35))
        .children(items)
}

pub(crate) fn block_row(gutter: El, body: El, active: bool, t: &Tokens) -> El {
    let mut r = row()
        .w_full()
        .items_start()
        .gap(Space::S6.pt())
        .py(Space::S2.pt())
        .px(Space::S4.pt())
        .radius(Radius::Control.pt())
        .hover_group_pointer()
        .hover_alone()
        .child(gutter)
        .child(body.grow(1.0).min_w(0.0));
    if active {
        r = r.fill(t.accent.alpha(0.04));
    }
    r
}

/// A block's controls, shown while the pointer is over the block or `held` keeps them.
pub(crate) fn block_gutter(controls: Vec<El>, held: bool) -> El {
    let gutter = row().items_center().children(controls);
    if held {
        gutter
    } else {
        gutter.group_opacity(0.0, 1.0)
    }
}

/// A block in [`quote_of_blocks`]: `handle` fills the space between the quote's rail and the text.
pub(crate) fn quoted_block_row(handle: El, held: bool, body: El, active: bool, t: &Tokens) -> El {
    let gutter = block_gutter(vec![handle.w(QUOTE_PAD - document::RAIL)], held);
    let mut r = row()
        .w_full()
        .items_start()
        .py(Space::S2.pt())
        .radius(Radius::Control.pt())
        .hover_group_pointer()
        .child(gutter)
        .child(body.grow(1.0).min_w(0.0));
    if active {
        r = r.fill(t.accent.alpha(0.04));
    }
    r
}

pub(crate) fn block_gutter_handle(key: String, label: String, t: &Tokens) -> El {
    gutter_control(key, label, &crate::icon::GRIP, t).cursor(Cursor::Grab)
}

pub(crate) fn block_gutter_add(key: String, label: String, t: &Tokens) -> El {
    gutter_control(key, label, &crate::icon::PLUS, t).cursor(Cursor::Pointer)
}

fn gutter_control(key: String, label: String, icon: &'static rune::Icon, t: &Tokens) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .size(GUTTER_CONTROL_W, GUTTER_CONTROL_H)
        .center()
        .radius(Radius::Tag.pt())
        .hover(t.bg_elevated)
        .preserve_focus_on_press(true)
        .child(rune::icon(icon, IconSize::Small.pt()).color(t.text_tertiary))
}

pub(crate) fn block_input(
    edit: &TextEdit,
    role: Reading,
    italic: bool,
    align: Align,
    placeholder: Option<&str>,
    t: &Tokens,
) -> El {
    let base = document::written(role);
    let style = if italic {
        TextStyle {
            italic: true,
            ..base
        }
    } else {
        base
    };
    let ink = match role {
        Reading::Title => t.text_primary,
        Reading::Heading => t.text_primary.alpha(0.95),
        Reading::Subheading => t.text_primary.alpha(0.88),
        _ => t.text_primary.alpha(0.9),
    };
    let mut input = rune::text_input(edit, style)
        .color(ink)
        .align(align)
        .caret(ink, crate::system::kit(t).selection())
        .reveal_caret_on_focus(true)
        .w_full()
        .min_h(role.line_height());
    if edit.text.is_empty()
        && let Some(ph) = placeholder
    {
        input = input.placeholder(ph, t.text_tertiary.alpha(0.7));
    }
    input
}

pub(crate) fn code_frame(header: El, body: El, t: &Tokens) -> El {
    col()
        .w_full()
        .gap(Space::S6.pt())
        .px(Space::S12.pt())
        .py(Space::S12.pt())
        .radius(Radius::Card.pt())
        .fill(t.bg_elevated.alpha(0.5))
        .border(1.0, t.border.alpha(0.35))
        .child(header)
        .child(body)
}

pub(crate) fn callout(tone: &str, header: El, body: El, t: &Tokens) -> El {
    let accent = callout_tone_color(tone, t);
    col()
        .w_full()
        .gap(Space::S6.pt())
        .px(Space::S12.pt())
        .py(Space::S12.pt())
        .radius(Radius::Card.pt())
        .fill(accent.alpha(0.08))
        .border_sides([1.0, 1.0, 1.0, ALERT_RAIL], accent.alpha(0.65))
        .child(header)
        .child(body)
}

fn callout_tone_color(tone: &str, t: &Tokens) -> Color {
    match tone.to_ascii_lowercase().as_str() {
        "tip" | "success" => t.success,
        "warning" | "caution" => t.warning,
        "danger" | "important" | "error" => t.error,
        "note" | "info" => t.accent,
        _ => t.accent,
    }
}

pub(crate) fn toggle(expanded: bool, chevron_btn: El, header: El, children: Option<El>) -> El {
    let head_row = row()
        .w_full()
        .items_start()
        .gap(Space::S4.pt())
        .child(chevron_btn)
        .child(header.grow(1.0).min_w(0.0));
    let mut stack = col().w_full().gap(Space::S4.pt()).child(head_row);
    if expanded && let Some(kids) = children {
        stack = stack.child(
            col()
                .w_full()
                .pl(Space::S24.pt())
                .gap(Space::S4.pt())
                .child(kids),
        );
    }
    stack
}

pub(crate) fn toggle_chevron(key: String, expanded: bool, label: String, t: &Tokens) -> El {
    let glyph = if expanded {
        &crate::icon::CHEVRON_DOWN
    } else {
        &crate::icon::EXPAND
    };
    el().key(key)
        .role("button")
        .label(label)
        .size(GUTTER_CONTROL_H, GUTTER_CONTROL_H)
        .center()
        .radius(Radius::Tag.pt())
        .hover(t.bg_elevated)
        .cursor(Cursor::Pointer)
        .child(rune::icon(glyph, IconSize::Small.pt()).color(t.text_secondary))
}

pub(crate) fn table_col_resize_handle(key: String, label: String, t: &Tokens) -> El {
    el().key(key)
        .role("separator")
        .label(label)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .w(RESIZE_GRIP_W)
        .cursor(Cursor::ResizeColumn)
        .hover(t.accent.alpha(0.55))
}

pub(crate) fn table_cell(
    body: El,
    weight: f32,
    header: bool,
    active: bool,
    first_col: bool,
    resize_handle: Option<El>,
    t: &Tokens,
) -> El {
    let mut cell = col()
        .grow(weight.max(0.1))
        .flex_basis(0.0)
        .min_w(0.0)
        .px(TABLE_CELL_PAD_X)
        .py(TABLE_CELL_PAD_Y)
        .child(body);
    if !first_col {
        cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], t.border.alpha(0.3));
    }
    if header {
        cell = cell.fill(t.bg_elevated.alpha(0.28));
    }
    if active {
        cell = cell.fill(t.accent.alpha(0.07)).child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .border(1.5, t.accent)
                .inert(),
        );
    }
    if let Some(handle) = resize_handle {
        cell = cell.child(handle);
    }
    cell
}

pub(crate) fn table_frame(bar: El, rows: Vec<El>, t: &Tokens) -> El {
    let grid = col()
        .w_full()
        .radius(Radius::Card.pt())
        .border(1.0, t.border.alpha(0.45))
        .children(rows);
    col()
        .w_full()
        .gap(Space::S6.pt())
        .py(Space::S4.pt())
        .child(bar)
        .child(grid)
}

pub(crate) fn columns_row(children: Vec<El>) -> El {
    row()
        .w_full()
        .items_start()
        .gap(Space::S4.pt())
        .children(children)
}

pub(crate) fn column_pane(children: Vec<El>, weight: f32, t: &Tokens) -> El {
    col()
        .grow(weight.max(0.1))
        .flex_basis(0.0)
        .min_w(0.0)
        .gap(Space::S4.pt())
        .px(Space::S8.pt())
        .py(Space::S6.pt())
        .radius(Radius::Card.pt())
        .border(1.0, t.border.alpha(0.25))
        .children(children)
}

pub(crate) fn column_splitter(key: String, label: String, t: &Tokens) -> El {
    el().key(key)
        .role("separator")
        .label(label)
        .w(SPLITTER_GRIP_W)
        .min_h(Space::S32.pt())
        .center()
        .cursor(Cursor::ResizeColumn)
        .hover(t.accent.alpha(0.18))
        .radius(Radius::Tag.pt())
        .child(
            el().w(SPLITTER_LINE_W)
                .h(Space::S24.pt())
                .fill(t.border.alpha(0.6))
                .radius(Radius::Round.pt()),
        )
}

pub(crate) fn entity_chip(
    key: String,
    kind: &str,
    label: String,
    resolved: bool,
    marks: impl FnOnce(El) -> El,
    t: &Tokens,
) -> El {
    let (bg, border, ink) = if resolved {
        (t.accent.alpha(0.12), t.accent.alpha(0.45), t.accent)
    } else {
        (t.bg_elevated, t.border.alpha(0.45), t.text_secondary)
    };
    let prefix = match kind {
        "seed" => "@",
        "doc" => "§",
        "session" => "⌘",
        "pr" => "#",
        "crew" => "@",
        _ => "@",
    };
    let mut chip = row()
        .key(key)
        .role(if resolved { "button" } else { "note" })
        .label(label.clone())
        .items_center()
        .gap(Space::S4.pt())
        .px(Space::S8.pt())
        .py(Space::S2.pt())
        .radius(Radius::Round.pt())
        .fill(bg)
        .border(1.0, border)
        .child(text(prefix).font(super::style(Type::Small)).color(ink))
        .child(marks(
            text(label).font(super::style(Type::Small)).color(ink),
        ));
    if resolved {
        chip = chip.cursor(Cursor::Pointer).hover(t.accent.alpha(0.2));
    }
    chip
}

pub(crate) fn chip_strip(chips: Vec<El>) -> El {
    row()
        .w_full()
        .wrap()
        .items_center()
        .gap(Space::S6.pt())
        .pt(Space::S4.pt())
        .children(chips)
}

pub(crate) fn divider(t: &Tokens) -> El {
    col()
        .w_full()
        .py(Space::S12.pt())
        .child(el().w_full().h(1.0).fill(t.border.alpha(0.45)))
}

pub(crate) fn unknown_block(block_type: &str, block_id: &str, t: &Tokens) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .px(Space::S12.pt())
        .py(Space::S8.pt())
        .radius(Radius::Card.pt())
        .fill(t.bg_elevated.alpha(0.4))
        .border(1.0, t.border.alpha(0.45))
        .child(
            text(format!(
                "Unsupported block ({block_type}) · preserved on save"
            ))
            .font(super::style(Type::Small))
            .color(t.text_secondary),
        )
        .child(
            text(block_id.to_owned())
                .font(super::style(Type::Mono))
                .color(t.text_tertiary),
        )
}

/// The menu a text field drives while it keeps the keyboard: its rows, which scroll, over a foot.
pub(crate) fn insert_menu(key: String, label: String, rows: Vec<El>, foot: El, t: &Tokens) -> El {
    let list = rune_kit::popover::fit_scroll(
        col()
            .w_full()
            .px(Space::S4.pt())
            .py(Space::S4.pt())
            .children(rows),
    )
    .max_h(INSERT_MENU_ROWS_H);
    let foot = super::rule_above(
        col()
            .w_full()
            .px(Space::S4.pt())
            .py(Space::S4.pt())
            .child(foot),
        t.border_subtle,
    );
    let menu = col()
        .key(key)
        .role("listbox")
        .label(label)
        .w(INSERT_MENU_W)
        .min_h(0.0)
        .preserve_focus_on_press(true)
        .child(list)
        .child(foot);
    crate::Frame::menu(t).draw_clipped(menu)
}

pub(crate) fn insert_menu_heading(said: &str, first: bool, t: &Tokens) -> El {
    let heading = row().w_full().px(Space::S8.pt()).py(Space::S4.pt()).child(
        text(said.to_owned())
            .font(crate::kit(t).ty.text_xsmall_medium)
            .color(t.text_tertiary),
    );
    if first {
        heading
    } else {
        super::ruled_above(heading, Space::S8, t.border_subtle)
    }
}

/// A row as tall and as inset as a kit menu's, so the two menus of a block read as one.
pub(crate) fn insert_menu_row(
    key: String,
    label: &str,
    icon: Option<&'static rune::Icon>,
    shorthand: &str,
    selected: bool,
    t: &Tokens,
) -> El {
    let ink = if selected {
        t.text_primary
    } else {
        t.text_secondary
    };
    row()
        .key(key)
        .label(label.to_owned())
        .w_full()
        .h(Size::Compact.height())
        .px(Size::Compact.inset().pt())
        .gap(Space::S8.pt())
        .items_center()
        .radius(Radius::Control.pt())
        .fill(if selected {
            t.bg_selected
        } else {
            Color::TRANSPARENT
        })
        .cursor(Cursor::Pointer)
        .children(icon.map(|icon| rune::icon(icon, IconSize::Regular.pt()).color(ink)))
        .child(
            text(label.to_owned())
                .font(super::style(Type::Small))
                .color(ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .a11y_hidden(),
        )
        .child(
            text(shorthand.to_owned())
                .font(super::style(Type::Mono))
                .color(t.text_tertiary)
                .a11y_hidden(),
        )
}

pub(crate) fn format_bar(key: String, items: Vec<El>, t: &Tokens) -> El {
    let inner = row()
        .key(key)
        .role("toolbar")
        .label("Text formatting")
        .items_center()
        .gap(Space::S4.pt())
        .px(Space::S6.pt())
        .py(Space::S4.pt())
        .children(items);
    super::raised(inner, Radius::Control, t)
}

pub(crate) fn list_row(marker: El, body: El, nested: Option<El>) -> El {
    let top = row()
        .w_full()
        .items_start()
        .gap(Space::S6.pt())
        .child(marker)
        .child(body.grow(1.0).min_w(0.0));
    let mut stack = col().w_full().gap(Space::S4.pt()).child(top);
    if let Some(kids) = nested {
        stack = stack.child(
            col()
                .w_full()
                .pl(Space::S24.pt())
                .gap(Space::S4.pt())
                .child(kids),
        );
    }
    stack
}

pub(crate) fn quote_frame(body: El, t: &Tokens) -> El {
    railed(QUOTE_PAD, body, t)
}

pub(crate) fn quote_of_blocks(rows: Vec<El>, t: &Tokens) -> El {
    railed(document::RAIL, stack_tight(rows), t)
}

fn railed(pad: f32, body: El, t: &Tokens) -> El {
    el().w_full()
        .pl(pad)
        .py(Space::S2.pt())
        .child(document::quote_rail(
            document::RAIL,
            true,
            t.accent.alpha(0.5),
        ))
        .child(body)
}

pub(crate) fn image_frame(width: Option<f32>, header: El, caption: Option<El>, t: &Tokens) -> El {
    let mut card = col()
        .gap(Space::S6.pt())
        .px(Space::S12.pt())
        .py(Space::S12.pt())
        .radius(Radius::Card.pt())
        .fill(t.bg_elevated.alpha(0.35))
        .border(1.0, t.border.alpha(0.4))
        .child(header);
    if let Some(w) = width {
        card = card.w_full().max_w(w.clamp(120.0, WIDE_MEASURE));
    } else {
        card = card.w_full();
    }
    if let Some(cap) = caption {
        card = card.child(cap);
    }
    card
}

pub(crate) fn stack_tight(children: Vec<El>) -> El {
    col().w_full().gap(Space::S4.pt()).children(children)
}

pub(crate) fn row_tight(children: Vec<El>) -> El {
    row()
        .w_full()
        .items_center()
        .gap(Space::S6.pt())
        .children(children)
}

pub(crate) fn row_wrap(children: Vec<El>) -> El {
    row()
        .w_full()
        .wrap()
        .items_center()
        .gap(Space::S6.pt())
        .children(children)
}
