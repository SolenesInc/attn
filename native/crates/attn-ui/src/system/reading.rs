use rune::{Color, TextStyle};
use rune_kit::MarkdownStyle;

use super::door;
use crate::Tokens;

/// What a run of a document's text is: the family a document is read in, apart from the
/// interface's [`Type`], since a document is read at length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// A paragraph or a quote: 15/400 on a 24 line, the size reading at length asks for.
    Text,
    /// A document's first heading: 20/700, tight.
    Title,
    /// A second-level heading: 17/600.
    Heading,
    /// A heading below that: 15/600, the text's size in its weight.
    Subheading,
    /// A table cell or a choice's note: 14/400, a step under the text.
    Minor,
    /// A block of code: 13/400 mono.
    Code,
    /// Code inside a sentence: 13.5/400 mono, whose lowercase stands as tall as `Text`'s.
    InlineCode,
    /// A diagram's labels: 16/400.
    Diagram,
}

impl Reading {
    /// How tall the role's letters are, the em a document's columns are measured in.
    pub fn size(self) -> f32 {
        self.metrics().0
    }

    /// How far apart the role's lines sit.
    pub fn line_height(self) -> f32 {
        self.metrics().2
    }

    pub(crate) const fn metrics(self) -> (f32, f32, f32) {
        match self {
            Reading::Text => (15.0, 400.0, 24.0),
            Reading::Title => (20.0, 700.0, 26.0),
            Reading::Heading => (17.0, 600.0, 24.0),
            Reading::Subheading => (15.0, 600.0, 22.0),
            Reading::Minor => (14.0, 400.0, 22.0),
            Reading::Code => (13.0, 400.0, 20.0),
            Reading::InlineCode => (13.5, 400.0, 16.0),
            Reading::Diagram => (16.0, 400.0, 24.0),
        }
    }

    /// The role as a text style, to measure text set in it.
    pub const fn style(self) -> TextStyle {
        door::document::style(self)
    }

    /// The role as a person writes in it, on a page set at [`WRITTEN_MEASURE`]: the same scale and
    /// faces as [`Reading::style`], with ligatures off so `-->` draws as three characters.
    pub const fn written(self) -> TextStyle {
        door::document::written(self)
    }
}

pub const WRITTEN_MEASURE: f32 = crate::blocks::DOCUMENT;
pub const LIST_INDENT: f32 = door::document::LIST_INDENT;
pub const LIST_GAP: f32 = door::document::LIST_GAP;
pub const TASK_BOX: f32 = door::document::CHECKBOX;
pub const LIST_MARKER_GAP: f32 = door::document::LIST_MARKER_GAP;
pub const QUOTE_RAIL: f32 = door::document::RAIL;
pub const ALERT_RAIL: f32 = door::document::ALERT_RAIL;
pub const QUOTE_PAD: f32 = door::document::QUOTE_PAD;

/// The room before a written line where the marks of the line being written hang: three
/// heading marks and a space in mono, with room to spare.
pub const WRITTEN_GUTTER: f32 = 72.0;

/// How far a hanging mark stands from the line it marks.
pub const WRITTEN_MARK_GAP: f32 = 12.0;

/// A mark of markdown, such as `##` or a code fence, as it hangs beside the line being written:
/// small, in mono, quiet.
pub const fn written_mark() -> TextStyle {
    door::document::written_mark()
}

/// `e`, the marks of a line's block hung before it, set in [`written_mark`].
pub fn hung_marks(e: rune::El) -> rune::El {
    door::styled(e, written_mark())
}

/// `e`, words set apart from a document's own, such as what stands in for an image that did
/// not load: `role` in italic.
pub fn read_aside(e: rune::El, role: Reading) -> rune::El {
    door::styled(
        e,
        TextStyle {
            italic: true,
            ..role.style()
        },
    )
}

/// A mark painted over a passage of a document in `fill`: a square block exactly as wide and
/// tall as its words, so marks side by side meet with no seam.
pub fn passage_mark(fill: Color) -> rune_kit::Highlight {
    door::flush(rune_kit::Highlight::new().bg(fill))
}

/// `e`, text of a document, set in `role`.
pub fn read_as(e: rune::El, role: Reading) -> rune::El {
    door::styled(e, role.style())
}

/// `e`, text a person writes in a document, set in `role` as they typed it.
pub fn written_as(e: rune::El, role: Reading) -> rune::El {
    door::styled(e, role.written())
}

/// A list item's bullet or ordered number, right-aligned inside `indent` in `Item` style.
pub fn list_marker_box(marker: String, indent: f32, tabular: bool, color: Color) -> rune::El {
    door::document::list_marker_box(marker, indent, tabular, color)
}

/// A task item's circular ring checkbox, matching [`document_style`].
pub fn task_ring(checked: bool, t: &Tokens) -> rune::El {
    door::document::task_ring(checked, t)
}

/// A vertical rail beside a blockquote or alert line, pinned to the row's top and bottom edges.
pub fn quote_rail(width: f32, rounded: bool, color: Color) -> rune::El {
    door::document::quote_rail(width, rounded, color)
}

/// An alert block's icon and heading row, matching Read mode's markdown alerts.
pub fn alert_heading(glyph: &'static rune::Icon, title: &'static str, color: Color) -> rune::El {
    door::document::alert_heading(glyph, title, color)
}

/// Pads an editor row's top, bottom, and start edges on the document scale.
pub fn row_box(e: rune::El, top: f32, bottom: f32, left: f32) -> rune::El {
    door::document::row_box(e, top, bottom, left)
}

/// Styles an expanded code block row's background band, corners, and subtle hairline edges.
pub fn code_band_edge(
    e: rune::El,
    open: bool,
    close: bool,
    fill: Color,
    border: Color,
) -> rune::El {
    door::document::code_band_edge(e, open, close, fill, border)
}

/// Out-of-flow focus ring overlaid around a selected collapsed composite block.
pub fn block_focus_ring(border: Color) -> rune::El {
    door::document::block_focus_ring(border)
}

/// Compact inline action strip above the editable table grid.
pub fn table_grid_bar(e: rune::El) -> rune::El {
    door::document::table_grid_bar(e)
}

pub fn collab_rail_frame(e: rune::El, width: f32, t: &Tokens) -> rune::El {
    door::document::collab_rail_frame(e, width, t)
}

pub fn collab_rail_section(e: rune::El, bottom_rule: bool, t: &Tokens) -> rune::El {
    door::document::collab_rail_section(e, bottom_rule, t)
}

pub fn collab_rail_list(e: rune::El) -> rune::El {
    door::document::collab_rail_list(e)
}

pub fn collab_quote_bar(e: rune::El, agent: bool, t: &Tokens) -> rune::El {
    door::document::collab_quote_bar(e, agent, t)
}

pub fn collab_menu_frame(e: rune::El, width: f32) -> rune::El {
    door::document::collab_menu_frame(e, width)
}

pub fn collab_stack(e: rune::El, tight: bool) -> rune::El {
    door::document::collab_stack(e, tight)
}

/// Horizontal padding on each side of a markdown table cell, matching [`document_style`].
pub const TABLE_CELL_PAD_X: f32 = door::document::TABLE_CELL_PAD_X;

/// Text style of a markdown table cell (tabular figures, header weight on row 0), matching [`document_style`].
pub const fn table_cell_font(header: bool) -> TextStyle {
    door::document::table_cell_font(header)
}

/// Header or body row styling matching [`document_style`]'s markdown table rules.
pub fn table_grid_row(e: rune::El, header: bool, t: &Tokens) -> rune::El {
    door::document::table_grid_row(e, header, t)
}

/// Measured-width editable table cell matching [`document_style`]'s cell padding with an inset active ring.
pub fn table_grid_cell(
    e: rune::El,
    width: f32,
    active: bool,
    first_col: bool,
    t: &Tokens,
) -> rune::El {
    door::document::table_grid_cell(e, width, active, first_col, t)
}

/// Resting rich text inside an inactive inline table cell matching markdown table typography.
pub fn table_grid_cell_text(
    content: String,
    spans: Vec<rune::text::Span>,
    strikes: Vec<(usize, usize, Option<Color>)>,
    header: bool,
    align: rune::Align,
    t: &Tokens,
) -> rune::El {
    door::document::table_grid_cell_text(content, spans, strikes, header, align, t)
}

/// Wrapping editable text input inside the active inline table cell, matching [`table_grid_cell_text`].
pub fn table_grid_cell_input(
    cell: &rune::TextEdit,
    header: bool,
    align: rune::Align,
    t: &Tokens,
) -> rune::El {
    door::document::table_grid_cell_input(cell, header, align, t)
}

/// Outer margin and horizontal scroll container for an inline table grid, matching [`document_style`].
pub fn table_grid_frame(
    bar: rune::El,
    rows: rune::El,
    total_width: f32,
    avail_width: f32,
    scroll_key: String,
    t: &Tokens,
) -> rune::El {
    door::document::table_grid_frame(bar, rows, total_width, avail_width, scroll_key, t)
}

/// Subtle ghost strip along the bottom edge of an editable table grid for appending a row.
pub fn table_ghost_row(e: rune::El, t: &Tokens) -> rune::El {
    door::document::table_ghost_row(e, t)
}

/// Pinned top-right container holding the inline table's raw-markdown toggle button.
pub fn table_raw_overlay(e: rune::El) -> rune::El {
    door::document::table_raw_overlay(e)
}

/// How a document reads: its type by [`Reading`] role, its blocks spaced on the scale, list
/// markers in the accent, ring checkboxes and struck finished tasks, italic quotes on an accent
/// rail, code in GitHub's colours on a half-tinted card that scrolls sideways, and tables
/// across the text with hairline rules. [`laid_out`] gives it its widths.
pub fn document_style(t: &Tokens) -> MarkdownStyle {
    door::document::family(t)
}

/// A seed's body or a log entry's words in `ink`: a document at the interface's `Body` size,
/// since it is read beside the interface rather than on its own, across the column it is given
/// and with its lists drawn closer.
pub fn note_style(ink: Color, t: &Tokens) -> MarkdownStyle {
    door::document::note(ink, t)
}

/// Words read on their own in `ink`, such as an ask: a document's type, which [`laid_out`]
/// gives its widths.
pub fn read_alone_style(ink: Color, t: &Tokens) -> MarkdownStyle {
    door::document::with_deep_headings(door::document::family(t).text(ink), ink)
}

/// `style` laid out across the `column` its reading measured, once it has: its paragraphs,
/// lists, quotes and headings kept to `measure` and centred, while its tables, pictures, code
/// and diagrams take the column, each diagram laid out for its block's whole room. Until then
/// a diagram keeps the kit's width.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place a markdown reading's measure and column are set"
)]
pub fn laid_out(style: MarkdownStyle, measure: Option<f32>, column: Option<f32>) -> MarkdownStyle {
    let style = match measure {
        Some(points) => style
            .prose_width(points)
            .prose_center(true)
            .prose_center_wide_blocks(true),
        None => style,
    };
    match column {
        Some(width) => style.text_width(width).diagram_max_width(width),
        None => style,
    }
}

/// A document's style, and the widest its reading is drawn, which [`held`] holds it to.
pub struct Laid {
    pub style: MarkdownStyle,
    pub widest: f32,
}

/// `style` for a reading that runs across whatever holds it.
pub fn laid_across(style: MarkdownStyle) -> Laid {
    Laid {
        style,
        widest: f32::from(u16::MAX),
    }
}

/// `reading` no wider than `widest`, in the middle of its column.
pub fn held(reading: rune::El, widest: f32) -> rune::El {
    reading.w_full().max_w(widest).self_center()
}

/// [`laid_out`] for a document whose wide blocks run no wider than the person set them, and never
/// narrower than `measure`.
pub fn laid_out_as_set(
    style: MarkdownStyle,
    measure: f32,
    column: Option<f32>,
    t: &Tokens,
) -> Laid {
    let widest = t.document_block().max(measure);
    Laid {
        style: laid_out(
            style,
            Some(measure),
            column.map(|column| column.min(widest)),
        ),
        widest,
    }
}

/// A table head's words.
pub(crate) const HEAD_WEIGHT: f32 = 600.0;
