mod ast;
mod blocks;
mod delimiter;
mod gfm;
mod html_block;
mod inlines;
mod link;
mod link_ref;
mod list;
mod parser;
mod raw_html;
mod tables;
mod text;
mod util;

pub use ast::{Alignment, Delimiter, Kind, LinkLabelState, NodeId, Text, Tree};
pub(crate) use parser::parse;
pub use parser::{Document, parse_with_cell_paragraphs};
pub use text::Segment;
pub(crate) use util::{decode_rune, is_punct, look_up_entity};
pub use util::{
    escape_url, resolve_entity_names, resolve_numeric_references, unescape_punctuations,
};
