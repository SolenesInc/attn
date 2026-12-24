pub(crate) mod editor;
pub(crate) mod leaving;
pub(crate) mod ot;
pub(crate) mod session;

use attn_markdown::attndoc::FallbackReason;
pub(crate) use attn_markdown::attndoc::{
    Block, Doc, Mark, ParseOutcome, Run, SCHEMA_VERSION, canonical_text,
};

/// Quotes 1,200 deep open in 3.9 s, and 2,500 deep overflow an 8 MiB stack (optimized, Linux, 2026-12-24).
const DRAWN_LEVELS: usize = 64;

pub(crate) fn parse_tolerant(raw: &str) -> ParseOutcome {
    match attn_markdown::attndoc::parse_tolerant(raw) {
        ParseOutcome::Parsed { doc, .. } if !can_be_drawn(&doc) => ParseOutcome::RawFallback {
            reason: FallbackReason::InvalidJson,
            detail: format!("blocks nested more than {DRAWN_LEVELS} deep"),
        },
        parsed => parsed,
    }
}

pub(crate) fn can_be_drawn(doc: &Doc) -> bool {
    has_at_most(DRAWN_LEVELS, &doc.blocks)
}

fn has_at_most(levels: usize, blocks: &[Block]) -> bool {
    blocks.is_empty()
        || levels > 0
            && blocks
                .iter()
                .all(|block| has_at_most(levels - 1, &block.kids))
}

pub(crate) fn is_enabled(facts: &attn_client::Facts) -> bool {
    facts
        .settings
        .get("attn_docs_enabled")
        .is_some_and(|v| v == "true")
}

pub(crate) fn is_attndoc_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("attndoc"))
}
