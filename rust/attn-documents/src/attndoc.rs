//! The document, its canonical text, markdown and the transform of its edits are in attn-markdown, which the app shares.

mod agent_edit;
mod merge;
mod offsets;

use attn_markdown::nested::deep;
use sha2::{Digest, Sha256};

pub use agent_edit::{
    EditError, Guard, PatchOp, ProjectOpts, Projection, block_canonical_values, plan_doc_diff,
    plan_patch, plan_str_replace, plan_whole_doc_diff, project_markdown,
};
pub use attn_markdown::attndoc::*;
pub use attn_markdown::json;
use attn_rt::golang::filepath;
use attn_rt::golang::text::equal_fold;
pub use merge::{ATTR_SYNC_CONFLICT, block_canonical_hash, merge_two_way_conflict};
pub use offsets::{utf8_to_utf16_offset, utf16_to_utf8_offset};

pub const FILE_EXT: &str = ".attndoc";

pub fn is_attndoc_path(path: &str) -> bool {
    equal_fold(filepath::ext(path.trim()), FILE_EXT)
}

pub fn is_rich_block(kind: &str) -> bool {
    !matches!(
        kind,
        "p" | "h1" | "h2" | "h3" | "ul" | "ol" | "li" | "todo" | "quote" | "code" | "divider"
    )
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn stamp_bytes(raw: &[u8]) -> String {
    hex(&Sha256::digest(raw))
}

pub fn stamp(doc: &Doc) -> Result<String, String> {
    Ok(stamp_bytes(marshal_canonical(doc)?.as_bytes()))
}

/// Reads a file as Go does: a byte that is not UTF-8 is a U+FFFD.
pub fn parse_file(raw: &[u8]) -> ParseOutcome {
    parse_tolerant(&attn_rt::golang::tolerant_text(raw))
}

/// The first h1 that says something. `Doc::title` is the app's, which takes an h2 and an h3 too.
pub fn title(doc: &Doc) -> String {
    first_heading(&doc.blocks).unwrap_or_default()
}

fn first_heading(blocks: &[Block]) -> Option<String> {
    deep(|| {
        blocks.iter().find_map(|block| {
            let own = (block.t == "h1").then(|| block.plain_text().trim().to_owned());
            own.filter(|text| !text.is_empty())
                .or_else(|| first_heading(&block.kids))
        })
    })
}

fn each_block<'a>(blocks: &'a [Block], visit: &mut impl FnMut(&'a Block)) {
    deep(|| {
        for block in blocks {
            visit(block);
            each_block(&block.kids, visit);
        }
    })
}

pub fn plain_text(doc: &Doc) -> String {
    plain_text_links(doc).0
}

/// A link of a doc whose words start at byte `at` of the doc's plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainLink {
    pub at: usize,
    pub href: String,
}

pub fn plain_text_links(doc: &Doc) -> (String, Vec<PlainLink>) {
    let (mut text, mut links) = (String::new(), Vec::new());
    each_block(&doc.blocks, &mut |block| {
        let whole = block.plain_text();
        let part = whole.trim();
        if part.is_empty() {
            return;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        let (start, cut) = (text.len(), leading_space(&whole));
        text.push_str(part);
        let (mut at, mut within) = (0, "");
        for run in &block.c {
            let (href, words) = (link_of(run), leading_space(&run.text));
            if href != within {
                within = "";
            }
            if words < run.text.len() && href != within {
                links.push(PlainLink {
                    at: start + at + words - cut,
                    href: href.to_owned(),
                });
                within = href;
            }
            at += run.text.len();
        }
    });
    (text, links)
}

fn leading_space(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

fn link_of(run: &Run) -> &str {
    let links = run.marks.iter().filter(|mark| mark.tag == "link");
    let mut targets = links.filter_map(|mark| mark.args.first()?.as_str());
    targets.next_back().unwrap_or_default()
}

pub fn doc_links(doc: &Doc) -> Vec<String> {
    let mut links = Vec::new();
    each_block(&doc.blocks, &mut |block| {
        for mark in block.c.iter().flat_map(|run| &run.marks) {
            if !matches!(mark.tag.as_str(), "link" | "doc") {
                continue;
            }
            if let Some(target) = mark.args.first().and_then(json::Value::as_str)
                && !target.is_empty()
            {
                links.push(target.to_owned());
            }
        }
    });
    links
}
