//! attn's markdown import and export, and the document they read and write.
//!
//! `goldmark` is converted from `github.com/yuin/goldmark` 1.8.6 and `internal/attndoc/gfm_parser.go`;
//! `attndoc` from `internal/attndoc`.
//!
//! Left out of goldmark, because attn's import never turns them on: heading attributes, automatic
//! heading ids, parser options, custom parsers and renderers.
//!
//! Left out of `attndoc`, which stays in Go: merges, edits by agents (`exportRunGroupSpans` among
//! them), links, titles as Go reads them, and stamps. The editing transform is in the app.
//!
//! Differs from Go:
//! - Import, export and the writing of a document overflow the stack when blocks or emphasis nest
//!   thousands deep. On a 2 MiB stack 1,000 levels pass and 5,000 do not (2026-12-24). Go grows its
//!   stack.
//! - `parse_tolerant` refuses JSON nested over 128 deep, which a list of 32 levels reaches.
//! - `marshal_canonical` writes numbers as serde_json reads them: `1.50` becomes `1.5`.
//! - Export reads a table column's `align` only in lower case.

pub mod attndoc;
mod goldmark;
