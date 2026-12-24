//! attn's markdown import and export, and the document they read and write.
//!
//! `goldmark` is converted from `github.com/yuin/goldmark` 1.8.6 and `internal/attndoc/gfm_parser.go`;
//! `attndoc` from `internal/attndoc`.
//!
//! `goldmark::parse_with_cell_paragraphs` is the parser of `internal/ask`: goldmark's own, without what GitHub adds.
//!
//! Left out of goldmark, because attn never turns them on: heading attributes, automatic heading ids, parser options,
//! custom parsers and renderers.
//!
//! Left out of `attndoc`: merges, edits by agents, offsets, titles as Go reads them, links and stamps are in
//! `attn-documents`. The app keeps the transform of operations that it makes while it edits.
//!
//! `nested` lets every walk go as deep as a document does.
//!
//! Differs from Go:
//! - An operation with an offset below zero, or with a part of another type, is refused when it is read.
//! - `replace` refuses a block that holds one id twice.
//! - The value of an attribute, an argument of a mark and a field that this crate does not know are kept as values, not as
//!   the text that they were read from. An operation and a projection write them as a document file does: keys in order, no
//!   spaces, no needless escapes. Two values that only their text tells apart are equal, so runs with such marks join, and
//!   no edit is planned between them.
//! - An id with characters that cannot be printed is quoted in an error as Rust quotes it.
//! - Import takes text. Go also reads bytes that are not UTF-8, and makes the block ids from those bytes.
//! - Export reads a table column's `align` only in lower case.

pub mod attndoc;
pub mod goldmark;
pub mod json;
pub mod nested;
