use rune::{Align, El, TextEdit};

use super::Reading;
use super::door::attndoc as d;
use crate::Tokens;

pub const ATTNDOC_WIDE_MEASURE: f32 = d::WIDE_MEASURE;

pub fn attndoc_page(wide: bool, children: Vec<El>) -> El {
    d::page(wide, children)
}

pub fn attndoc_toolbar(items: Vec<El>, t: &Tokens) -> El {
    d::toolbar(items, t)
}

pub fn attndoc_block_row(gutter: El, body: El, active: bool, t: &Tokens) -> El {
    d::block_row(gutter, body, active, t)
}

pub fn attndoc_block_gutter(controls: Vec<El>, held: bool) -> El {
    d::block_gutter(controls, held)
}

pub fn attndoc_quoted_block_row(handle: El, held: bool, body: El, active: bool, t: &Tokens) -> El {
    d::quoted_block_row(handle, held, body, active, t)
}

pub fn attndoc_block_gutter_handle(key: String, label: String, t: &Tokens) -> El {
    d::block_gutter_handle(key, label, t)
}

pub fn attndoc_block_gutter_add(key: String, label: String, t: &Tokens) -> El {
    d::block_gutter_add(key, label, t)
}

pub fn attndoc_block_input(
    edit: &TextEdit,
    role: Reading,
    italic: bool,
    align: Align,
    placeholder: Option<&str>,
    t: &Tokens,
) -> El {
    d::block_input(edit, role, italic, align, placeholder, t)
}

pub fn attndoc_code_frame(header: El, body: El, t: &Tokens) -> El {
    d::code_frame(header, body, t)
}

pub fn attndoc_callout(tone: &str, header: El, body: El, t: &Tokens) -> El {
    d::callout(tone, header, body, t)
}

pub fn attndoc_toggle(expanded: bool, chevron_btn: El, header: El, children: Option<El>) -> El {
    d::toggle(expanded, chevron_btn, header, children)
}

pub fn attndoc_toggle_chevron(key: String, expanded: bool, label: String, t: &Tokens) -> El {
    d::toggle_chevron(key, expanded, label, t)
}

pub fn attndoc_table_col_resize_handle(key: String, label: String, t: &Tokens) -> El {
    d::table_col_resize_handle(key, label, t)
}

pub fn attndoc_table_cell(
    body: El,
    weight: f32,
    header: bool,
    active: bool,
    first_col: bool,
    resize_handle: Option<El>,
    t: &Tokens,
) -> El {
    d::table_cell(body, weight, header, active, first_col, resize_handle, t)
}

pub fn attndoc_table_frame(bar: El, rows: Vec<El>, t: &Tokens) -> El {
    d::table_frame(bar, rows, t)
}

pub fn attndoc_columns_row(children: Vec<El>) -> El {
    d::columns_row(children)
}

pub fn attndoc_column_pane(children: Vec<El>, weight: f32, t: &Tokens) -> El {
    d::column_pane(children, weight, t)
}

pub fn attndoc_column_splitter(key: String, label: String, t: &Tokens) -> El {
    d::column_splitter(key, label, t)
}

/// The chip of a thing a document names. `marks` draws on its label the parts that act alone.
pub fn attndoc_entity_chip(
    key: String,
    kind: &str,
    label: String,
    resolved: bool,
    marks: impl FnOnce(El) -> El,
    t: &Tokens,
) -> El {
    d::entity_chip(key, kind, label, resolved, marks, t)
}

pub fn attndoc_chip_strip(chips: Vec<El>) -> El {
    d::chip_strip(chips)
}

pub fn attndoc_divider(t: &Tokens) -> El {
    d::divider(t)
}

pub fn attndoc_unknown_block(block_type: &str, block_id: &str, t: &Tokens) -> El {
    d::unknown_block(block_type, block_id, t)
}

pub fn attndoc_insert_menu(key: String, label: String, rows: Vec<El>, foot: El, t: &Tokens) -> El {
    d::insert_menu(key, label, rows, foot, t)
}

pub fn attndoc_insert_menu_heading(said: &str, first: bool, t: &Tokens) -> El {
    d::insert_menu_heading(said, first, t)
}

pub fn attndoc_insert_menu_row(
    key: String,
    label: &str,
    icon: Option<&'static rune::Icon>,
    shorthand: &str,
    selected: bool,
    t: &Tokens,
) -> El {
    d::insert_menu_row(key, label, icon, shorthand, selected, t)
}

pub fn attndoc_format_bar(key: String, items: Vec<El>, t: &Tokens) -> El {
    d::format_bar(key, items, t)
}

pub fn attndoc_list_row(marker: El, body: El, nested: Option<El>) -> El {
    d::list_row(marker, body, nested)
}

pub fn attndoc_quote_frame(body: El, t: &Tokens) -> El {
    d::quote_frame(body, t)
}

pub fn attndoc_quote_of_blocks(rows: Vec<El>, t: &Tokens) -> El {
    d::quote_of_blocks(rows, t)
}

pub fn attndoc_image_frame(width: Option<f32>, header: El, caption: Option<El>, t: &Tokens) -> El {
    d::image_frame(width, header, caption, t)
}

pub fn attndoc_stack_tight(children: Vec<El>) -> El {
    d::stack_tight(children)
}

pub fn attndoc_row_tight(children: Vec<El>) -> El {
    d::row_tight(children)
}

pub fn attndoc_row_wrap(children: Vec<El>) -> El {
    d::row_wrap(children)
}
