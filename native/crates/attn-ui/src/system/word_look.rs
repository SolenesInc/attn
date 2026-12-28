use std::ops::Range;

use rune::Span;
use rune_kit::markdown::Style;
use rune_kit::{InlineBlockKind, InlineDecorations, InlineTextCtx, Markdown};

use super::door::{document, sized};
use crate::Tokens;

/// The parts of a document's look that sit on its words and not on its blocks: a quote reads in
/// italics, code keeps one size in a heading, a table and a sentence, and a table's cells read
/// quieter than the text. Code that is a link to what `mentions` tells is underlined, as the
/// mentions in prose are.
pub fn word_look(
    t: &Tokens,
    mentions: fn(&str) -> bool,
) -> impl Fn(&InlineTextCtx<'_>, &str) -> InlineDecorations + 'static {
    let (cell, mention_line) = (document::table_cell_ink(false, t), t.border_focus);
    move |words, text| {
        let code = document::code_beside(words.style().body_text_style());
        let mut look = InlineDecorations::new();
        for &(start, end, style) in words.spans() {
            if style == Style::Code {
                let (start, end) = (start as usize, end as usize);
                let mut span = sized(Span::new(start, end), code);
                let mut links = words.links().iter();
                if links.any(|(a, b, to)| (*a, *b) == (start, end) && mentions(to)) {
                    span = span.underline(mention_line);
                }
                look = look.with_span(span);
            }
        }
        if words.alert().is_some() {
            let own_ink = [Style::Code, Style::Link, Style::Strong];
            let ink = words.style().base_text_color();
            let plain = |r: Range<usize>| Span::new(r.start, r.end).color(ink);
            look = look.with_spans(besides(words, text, &own_ink).into_iter().map(plain));
        } else if words.in_quote() {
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

/// `markdown` with [`word_look`], and an icon before the title of each alert.
pub fn dress(markdown: Markdown, t: &Tokens) -> Markdown {
    dress_with_mentions(markdown, t, |_| false)
}

/// [`dress`], where a link is a mention when `mentions` tells so of its destination.
pub fn dress_with_mentions(markdown: Markdown, t: &Tokens, mentions: fn(&str) -> bool) -> Markdown {
    let inks = [document::table_cell_ink(false, t), t.border_focus];
    let dark = t.dark;
    markdown
        .alert_title(move |title, kind| document::alert_title(title, kind, dark))
        .alert_title_key(dark)
        .on_inline_text(word_look(t, mentions))
        .on_inline_text_key(inks.map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits)))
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
