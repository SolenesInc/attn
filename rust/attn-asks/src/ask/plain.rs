use attn_markdown::goldmark::{
    Document, Kind, NodeId, parse_with_cell_paragraphs, unescape_punctuations,
};

/// The words of a line of markdown, without its marks.
pub fn plain(line: &str) -> String {
    let document = parse_with_cell_paragraphs(line);
    let tree = &document.tree;
    match tree.first_child(document.root) {
        Some(only) if tree.is_paragraph(only) && tree.next_sibling(only).is_none() => {
            words(&document, only, line)
        }
        _ => line.to_string(),
    }
}

/// The words of each paragraph, or none when the markdown holds more than words.
pub fn plain_paragraphs(markdown: &str) -> Option<Vec<String>> {
    let document = parse_with_cell_paragraphs(markdown);
    let tree = &document.tree;
    let paragraph = |block: NodeId| {
        let leads_away = |node| {
            let kind = tree.kind(node);
            matches!(
                kind,
                Kind::Link { .. } | Kind::AutoLink { .. } | Kind::Image { .. }
            )
        };
        let only_words = tree.is_paragraph(block) && !tree.within(block).any(leads_away);
        only_words.then(|| words(&document, block, markdown))
    };
    tree.children(document.root).map(paragraph).collect()
}

fn words(document: &Document, paragraph: NodeId, source: &str) -> String {
    let (tree, source) = (&document.tree, source.as_bytes());
    let mut words = String::new();
    for node in tree.within(paragraph) {
        match tree.kind(node) {
            Kind::Text(text) => {
                let written = text.segment.text(source);
                let parent = tree.parent(node).map(|parent| tree.kind(parent));
                if matches!(parent, Some(Kind::CodeSpan)) {
                    words.push_str(&written);
                } else {
                    words.push_str(&unescape_punctuations(&written));
                }
                if text.soft_line_break || text.hard_line_break {
                    words.push(' ');
                }
            }
            Kind::AutoLink { value, .. } => words.push_str(&value.text(source)),
            Kind::RawHtml { segments } => {
                words.extend(segments.iter().map(|segment| segment.text(source)));
            }
            _ => {}
        }
    }
    words
}
