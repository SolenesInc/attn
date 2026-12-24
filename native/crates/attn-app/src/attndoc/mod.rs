pub(crate) mod editor;
pub(crate) mod leaving;
pub(crate) mod ot;
pub(crate) mod session;

pub(crate) use attn_markdown::attndoc::{
    Block, Doc, Mark, Page, ParseOutcome, Run, SCHEMA_VERSION, decode_block, decode_mark,
    marshal_canonical, parse_tolerant,
};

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
