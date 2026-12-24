//! A document that nests far deeper than a thread's 2 MiB of stack holds.

use attn_markdown::attndoc::{
    Block, Doc, canonical_text, export_markdown, import_markdown, parse_strict,
};

fn depth(doc: &Doc) -> usize {
    let mut depth = 0;
    let mut blocks: &[Block] = &doc.blocks;
    while let Some(block) = blocks.first() {
        depth += 1;
        blocks = &block.kids;
    }
    depth
}

fn quoted(levels: usize) -> Doc {
    import_markdown(&format!("{}x", ">".repeat(levels)))
}

#[test]
fn import_reads_a_quote_nested_twenty_thousand_deep() {
    let doc = quoted(20_000);
    assert_eq!(depth(&doc), 20_001);
    assert!(doc == doc.clone());
}

#[test]
fn export_writes_a_quote_nested_twenty_thousand_deep() {
    let markdown = export_markdown(&quoted(20_000));
    assert_eq!(markdown.matches('>').count(), 20_000);
}

#[test]
fn import_reads_lists_and_emphasis_nested_deep() {
    for (open, close) in [
        ("- ", ""),
        ("*a **b ", "** *"),
        ("[a](b) *", "*"),
        ("![", "](x)"),
    ] {
        let markdown = format!("{}x{}", open.repeat(5_000), close.repeat(5_000));
        assert!(!import_markdown(&markdown).blocks.is_empty());
    }
}

#[test]
fn a_document_is_read_back_as_deep_as_go_reads_json() {
    let text = canonical_text(&quoted(4_998));
    let doc = parse_strict(&text).expect("Go reads 10,000 levels of JSON");
    assert_eq!(depth(&doc), 4_999);
    assert!(canonical_text(&doc) == text);

    let refused = parse_strict(&canonical_text(&quoted(4_999))).expect_err("Go stops there");
    assert!(refused.contains("exceeded max depth"), "{refused}");
}
