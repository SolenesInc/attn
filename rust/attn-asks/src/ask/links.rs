use attn_markdown::goldmark::{
    Kind, parse_with_cell_paragraphs, resolve_entity_names, resolve_numeric_references,
    unescape_punctuations,
};
use attn_rt::golang::tolerant_text;

use super::images::image_targets;

/// The targets of the links and images in markdown, as written.
pub fn link_targets(markdown: &str) -> Vec<String> {
    let markdown = markdown.replace("\r\n", "\n");
    let document = parse_with_cell_paragraphs(&markdown);
    let links = document.tree.within(document.root).filter_map(|node| {
        let Kind::Link { destination } = document.tree.kind(node) else {
            return None;
        };
        Some(written_target(destination))
    });
    let images = image_targets(&markdown).into_iter().map(|image| image.src);
    links.chain(images).collect()
}

pub(super) fn written_target(destination: &[u8]) -> String {
    let target = unescape_punctuations(&tolerant_text(destination));
    resolve_entity_names(&resolve_numeric_references(&target))
}
