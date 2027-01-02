//! attn's design system: the spacing scale, the type roles, the corners and the controls every
//! view shares. Only this crate can make a step of the scale, so a view cannot invent one.

mod ask;
mod attachment;
pub mod attention;
mod attndoc;
mod busy_dots;
mod button;
mod check;
mod chip;
mod choice;
mod composer;
mod control;
pub(crate) mod disabled;
mod disclosure;
pub(crate) mod door;
mod dot;
mod drop_zone;
mod expander;
mod field_box;
pub(crate) mod focus;
mod group_head;
mod icon_box;
mod icon_button;
mod icon_size;
pub(crate) mod layers;
mod link;
mod list_row;
mod long_text;
mod mark;
mod menu;
mod pager;
mod press_area;
mod radius;
mod reading;
mod round_mark;
mod said;
mod search_field;
mod segmented;
mod shimmer;
mod side_scroll;
mod size;
mod slider;
mod space;
mod split;
mod stepper;
mod switch;
mod tag;
mod text_field;
mod trigger;
mod type_role;
mod unread;
mod word_look;

pub use ask::{AskChip, ask_mark, bot_ask_mark};
pub use attachment::{drop_overlay, file_chip, file_kind, file_size, image_tile, tile_number};
pub use attndoc::{
    ATTNDOC_WIDE_MEASURE, attndoc_block_gutter, attndoc_block_gutter_add,
    attndoc_block_gutter_handle, attndoc_block_input, attndoc_block_row, attndoc_callout,
    attndoc_chip_strip, attndoc_code_frame, attndoc_column_pane, attndoc_column_splitter,
    attndoc_columns_row, attndoc_divider, attndoc_entity_chip, attndoc_format_bar,
    attndoc_image_frame, attndoc_insert_menu, attndoc_insert_menu_heading, attndoc_insert_menu_row,
    attndoc_list_row, attndoc_page, attndoc_quote_frame, attndoc_quote_of_blocks,
    attndoc_quoted_block_row, attndoc_row_tight, attndoc_row_wrap, attndoc_stack_tight,
    attndoc_table_cell, attndoc_table_col_resize_handle, attndoc_table_frame, attndoc_toggle,
    attndoc_toggle_chevron, attndoc_toolbar, attndoc_unknown_block,
};
pub use busy_dots::BusyDots;
pub use button::{Button, Look};
pub use check::Check;
pub use chip::{
    PillFace, PillLook, PillWears, chip_button, chip_edge, chip_width, count_badge, face_pill,
    keycaps, keycaps_width, keys_hint, keys_hint_width, number_chip, pill_button, pill_surface,
    slot_badge, tonal_chip,
};
pub use choice::{Choice, ChoicePill, answers, checks, choices, key_under_choices, pills};
pub use composer::{composer, text_input};
pub use control::Control;
pub use disabled::dim;
pub use disclosure::disclosure;
pub use door::{resizable_text_area, text_area};
pub use dot::{DotShape, DotSize, RINGED_DOT, dot, ringed_dot, state_dot, struck_dot};
pub use drop_zone::drop_zone;
pub use expander::{expander, opens_in_place};
pub use field_box::{
    FieldState, NUMBER_WIDTH, area_box, code_area_box, code_box, code_written_box, line_box,
    line_box_width, number_box, written_box,
};
pub use focus::{RING_REACH, ring_scroll, ring_scroll_beside_bar};
pub use group_head::GroupHead;
pub use icon_box::icon_box;
pub use icon_button::{IconButton, drawn_icon_button, icon_button};
pub use icon_size::{IconSize, glyph, icon};
pub use layers::{hover_layer, pressed_layer};
pub use link::Link;
pub use list_row::{ListRow, Reveal, TreeLead, TreeLines};
pub use long_text::LongText;
pub use mark::{
    bar_stack, code_span, dot_on_line, grounded, inked_line, marked, meter, meter_of, meter_ticked,
    sparkline, strong_span, whole_code, whole_code_layout, with_command, written_footnote_span,
};
pub use menu::{Menu, Spot};
pub use pager::pager;
pub use press_area::{hears_press_outside, holds_keys, pick_area, press_area};
pub use radius::Radius;
pub use reading::{
    ALERT_RAIL, LIST_GAP, LIST_INDENT, LIST_MARKER_GAP, Laid, QUOTE_PAD, QUOTE_RAIL, Reading,
    TABLE_CELL_PAD_X, TASK_BOX, WRITTEN_GUTTER, WRITTEN_MARK_GAP, WRITTEN_MEASURE, alert_heading,
    block_focus_ring, code_band_edge, collab_menu_frame, collab_quote_bar, collab_rail_frame,
    collab_rail_list, collab_rail_section, collab_stack, document_style, held, hung_marks,
    laid_across, laid_out, laid_out_as_set, list_marker_box, note_style, passage_mark, quote_rail,
    read_alone_style, read_as, read_aside, row_box, table_cell_font, table_ghost_row,
    table_grid_bar, table_grid_cell, table_grid_cell_input, table_grid_cell_text, table_grid_frame,
    table_grid_row, table_raw_overlay, task_ring, written_as, written_mark,
};
pub use round_mark::{MarkSize, round_mark};
pub use said::{Part, Said};
pub use search_field::{SEARCH_FLOOR, search_field};
pub use segmented::{Segment, Segmented};
pub use shimmer::shimmer_words;
pub use side_scroll::{SideScroll, side_scroll_bar, side_scrolled};
pub use size::Size;
pub use slider::{SliderLine, SliderLook, slider};
pub(crate) use space::Space;
pub use split::{Join, split};
pub use stepper::{arrows, stepper};
pub use switch::{Beside, switch};
pub(crate) use tag::inks;
pub use tag::{Tone, pill, quiet_tag, tag, tag_width, tinted_pill};
pub use text_field::{TextArea, TextInput};
pub use trigger::{Trigger, TriggerLook};
pub(crate) use type_role::lines_at;
pub use type_role::{Type, width_of, words};
pub use unread::{Unread, unread_dot, unread_mark};
pub use word_look::{dress, dress_with_mentions, word_look};

use crate::Tokens;

/// The kit attn's controls build on: `primary` as its brand and `focus` as its focus, placeholders
/// dimmed.
pub(crate) fn kit(t: &Tokens) -> &'static rune_kit::Kit {
    crate::kit(&Tokens {
        brand: t.primary,
        border_focus: t.focus,
        text_tertiary: t.text_dimmed,
        ..*t
    })
}

/// How readily an element gives up its width beside siblings that shrink as text does: it is at
/// its least before they lose any.
pub const FIRST_TO_SHRINK: f32 = (1u32 << 20) as f32;

/// The mark that leads an item of a row's menu.
pub fn menu_mark(mark: impl Into<crate::Glyph>, t: &Tokens) -> rune::El {
    glyph(mark, IconSize::Regular, t.text_secondary)
}

/// `e` lifted over what is under it, on the raised surface with `radius` corners and a shadow.
pub fn raised(e: rune::El, radius: Radius, t: &Tokens) -> rune::El {
    door::raised(e, radius, t)
}

/// `e` with `radius` corners that also clip what it holds, such as a tile's contents.
pub fn rounded(e: rune::El, radius: Radius) -> rune::El {
    door::clip_corner(door::corner(e, radius), radius)
}

/// `e` centred over the window with the scale's `S8` round it, no larger than the window leaves
/// it, its scrolling part shrinking: a popover that fits beside its anchor on neither side.
pub fn over_window(e: rune::El) -> rune::El {
    door::inset(rune::col(), Space::S8, Space::S8)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .child(e.shrink().min_h(0.0).max_w_frac(1.0))
}
