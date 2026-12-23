use std::ops::Range;

use rune::Span;
use rune_kit::markdown::Style;
use rune_kit::{InlineBlockKind, InlineDecorations, InlineTextCtx, Markdown};

use super::door::{document, sized};
use crate::Tokens;

/// The parts of a document's look that sit on its words and not on its blocks: a quote reads in
/// italics, code keeps one size in a heading, a table and a sentence, and a table's cells read
/// quieter than the text.
pub fn word_look(t: &Tokens) -> impl Fn(&InlineTextCtx<'_>, &str) -> InlineDecorations + 'static {
    let cell = document::table_cell_ink(false, t);
    move |words, text| {
        let code = document::code_beside(words.style().body_text_style());
        let mut look = InlineDecorations::new();
        for &(start, end, style) in words.spans() {
            if style == Style::Code {
                look = look.with_span(sized(Span::new(start as usize, end as usize), code));
            }
        }
        if words.in_quote_ink() {
            let italic = |r: Range<usize>| Span::new(r.start, r.end).italic();
            look = look.with_spans(besides(words, text, &[Style::Code]).into_iter().map(italic));
        }
        if words.kind() == InlineBlockKind::TableCell {
            let quiet = |r: Range<usize>| Span::new(r.start, r.end).color(cell);
            let own_ink = [Style::Code, Style::Link, Style::Strong];
            look = look.with_spans(besides(words, text, &own_ink).into_iter().map(quiet));
        }
        look
    }
}

/// `markdown` with [`word_look`].
pub fn dress(markdown: Markdown, t: &Tokens) -> Markdown {
    let cell = document::table_cell_ink(false, t);
    markdown
        .on_inline_text(word_look(t))
        .on_inline_text_key([cell.r, cell.g, cell.b, cell.a].map(f32::to_bits))
}

/// The parts of `text` that no span of one of `styles` covers.
fn besides(words: &InlineTextCtx<'_>, text: &str, styles: &[Style]) -> Vec<Range<usize>> {
    let mut covered: Vec<Range<usize>> = words
        .spans()
        .iter()
        .filter(|(_, _, style)| styles.contains(style))
        .map(|&(start, end, _)| start as usize..end as usize)
        .collect();
    covered.sort_by_key(|r| r.start);
    let mut open = Vec::new();
    let mut at = 0;
    for r in covered {
        if at < r.start {
            open.push(at..r.start);
        }
        at = at.max(r.end);
    }
    if at < text.len() {
        open.push(at..text.len());
    }
    open
}
