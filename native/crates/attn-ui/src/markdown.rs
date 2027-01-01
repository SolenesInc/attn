//! What a document reads as before Rune parses it: typographic punctuation and emoji shortcodes in
//! its prose, the inline HTML tags attn draws, its front matter as a fence, and a diagram that does
//! not draw as code.

use std::ops::Range;
use std::rc::Rc;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use rune_kit::markdown::Dialect;
use rune_kit::{InputEdit, InputTransform};

mod prose;

pub use prose::EMOJI;

/// The Markdown that attn reads, wherever it reads some.
pub const DIALECT: Dialect = Dialect::new()
    .alerts(true)
    .details(true)
    .html_breaks(true)
    .footnotes(true);

/// The language of the fence a document's front matter reads as.
pub const FRONT_MATTER: &str = "attn-front-matter";

/// The language of the fence that a diagram which does not draw reads as.
pub const UNDRAWN_DIAGRAM: &str = "mermaid-source";

const DIAGRAM: &str = "mermaid";

const FENCE: &str = "~~~~~~~~~~~~";

/// `source` with typographic punctuation, and its front matter in a [`FRONT_MATTER`] fence.
pub fn typeset(source: &str) -> InputTransform {
    transform(source, true, true)
}

/// `source` with its own punctuation, and its front matter in a [`FRONT_MATTER`] fence.
pub fn as_written(source: &str) -> InputTransform {
    transform(source, false, true)
}

/// `source` as a search reads it: with its own punctuation and without its front matter.
pub fn searched(source: &str) -> InputTransform {
    transform(source, false, false)
}

fn transform(source: &str, punctuate: bool, keep_front_matter: bool) -> InputTransform {
    let front: Option<Rc<str>> = front_matter(source).map(|at| source[at].into());
    let key = (front.clone(), punctuate, keep_front_matter);
    InputTransform::new(move |slice: &str| {
        let front = front.as_deref().filter(|front| slice.starts_with(*front));
        let body = front.map_or(0, str::len);
        let mut edits = match front {
            Some(front) if keep_front_matter => fenced(front),
            Some(front) => vec![InputEdit::delete(0..front.len())],
            None => Vec::new(),
        };
        edits.extend(Rewrite::of(&slice[body..], punctuate).into_iter().map(
            |InputEdit { range, replacement }| {
                InputEdit::new(body + range.start..body + range.end, replacement)
            },
        ));
        edits
    })
    .key(key)
}

/// The extensions of Markdown that attn reads, for [`pulldown_cmark`].
pub fn options() -> Options {
    Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_FOOTNOTES
}

/// Where `source`'s front matter is, from its first `---` to the end of its last line's marks.
pub fn front_matter(source: &str) -> Option<Range<usize>> {
    if !source.starts_with("---") {
        return None;
    }
    let yaml = options() | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    match Parser::new_ext(source, yaml).into_offset_iter().next()? {
        (Event::Start(Tag::MetadataBlock(_)), at) => {
            Some(0..at.start + source[at].trim_end().len())
        }
        _ => None,
    }
}

/// The diagrams `source` writes, in order: where each fence is, and the lines inside it.
pub fn diagrams(source: &str) -> Vec<(Range<usize>, String)> {
    let body = front_matter(source).map_or(0, |front| front.end);
    let mut found: Vec<(Range<usize>, String)> = Vec::new();
    let mut inside = false;
    for (event, at) in Parser::new_ext(&source[body..], options()).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) if is_diagram(&kind) => {
                inside = true;
                found.push((body + at.start..body + at.end, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => inside = false,
            Event::Text(line) if inside => {
                if let Some((_, lines)) = found.last_mut() {
                    lines.push_str(&line);
                }
            }
            _ => {}
        }
    }
    found
}

fn fenced(front: &str) -> Vec<InputEdit> {
    let opening = front.lines().next().map_or(0, str::len);
    let closing = front.rfind('\n').map_or(0, |at| at + 1);
    vec![
        InputEdit::new(0..opening, format!("{FENCE}{FRONT_MATTER}")),
        InputEdit::new(closing..front.len(), FENCE),
    ]
}

/// The places, among the `<details>` tags of `source`, of those whose body holds byte `at`, the
/// outermost first.
pub fn enclosing_details(source: &str, at: usize) -> Vec<usize> {
    let mut open: Vec<usize> = Vec::new();
    let mut depths: Vec<usize> = Vec::new();
    let mut summary: Option<usize> = None;
    let mut tags = 0..;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Html(html) | Event::InlineHtml(html) => {
                for (offset, _) in html.match_indices('<') {
                    let tag_at = range.start + offset;
                    if tag_at > at {
                        return enclosing(open, summary);
                    }
                    match tag_name(&html[offset..]) {
                        Some((false, "details")) => open.extend(tags.next()),
                        Some((true, "details")) if open.len() > depths.last().map_or(0, |d| *d) => {
                            open.pop();
                        }
                        Some((false, "summary")) => summary = open.last().copied(),
                        Some((true, "summary")) => summary = None,
                        _ => {}
                    }
                }
            }
            _ if range.start > at => return enclosing(open, summary),
            Event::Start(Tag::Item | Tag::BlockQuote(_) | Tag::FootnoteDefinition(_)) => {
                depths.push(open.len());
            }
            Event::End(TagEnd::Item | TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition)
                if range.end <= at =>
            {
                open.truncate(depths.pop().unwrap_or(0));
            }
            _ => {}
        }
    }
    enclosing(open, summary)
}

fn enclosing(mut open: Vec<usize>, summary: Option<usize>) -> Vec<usize> {
    open.retain(|&tag| Some(tag) != summary);
    open
}

/// The parts of `html` that a reader sees: all of it but the tags that attn draws.
pub fn outside_drawn_tags(html: &str) -> Vec<Range<usize>> {
    let (mut shown, mut from) = (Vec::new(), 0);
    for (at, _) in html.match_indices('<') {
        let tag = &html[at..];
        if at >= from
            && tag_name(tag).is_some()
            && let Some(len) = tag.find('>')
        {
            shown.push(from..at);
            from = at + len + 1;
        }
    }
    shown.push(from..html.len());
    shown.retain(|part| !part.is_empty());
    shown
}

/// Whether the tag `html` starts with closes an element, and the element's name where attn knows it.
fn tag_name(html: &str) -> Option<(bool, &'static str)> {
    const NAMES: [&str; 11] = [
        "details", "summary", "b", "strong", "i", "em", "code", "kbd", "s", "del", "br",
    ];
    let rest = html.strip_prefix('<')?;
    let (closes, rest) = match rest.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let len = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let name = NAMES
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(&rest[..len]))?;
    Some((closes, name))
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Strong,
    Em,
    Strike,
    Code,
}

impl Mark {
    fn of(name: &str) -> Option<Mark> {
        Some(match name {
            "b" | "strong" => Mark::Strong,
            "i" | "em" => Mark::Em,
            "s" | "del" => Mark::Strike,
            "code" | "kbd" => Mark::Code,
            _ => return None,
        })
    }

    fn delimiter(self) -> &'static str {
        match self {
            Mark::Strong => "**",
            Mark::Em => "*",
            Mark::Strike => "~~",
            Mark::Code => "`",
        }
    }
}

enum Open {
    Written,
    Tag {
        mark: Mark,
        at: Range<usize>,
        edits: usize,
        only_words: bool,
    },
}

/// The edits that read a document's prose as attn sets it.
struct Rewrite<'a> {
    source: &'a str,
    punctuate: bool,
    edits: Vec<InputEdit>,
    open: Vec<Open>,
    links: Vec<(LinkType, usize)>,
    before: Option<char>,
    read_to: usize,
    closed_at: Option<usize>,
}

impl Rewrite<'_> {
    fn of(source: &str, punctuate: bool) -> Vec<InputEdit> {
        let mut rewrite = Rewrite {
            source,
            punctuate,
            edits: Vec::new(),
            open: Vec::new(),
            links: Vec::new(),
            before: None,
            read_to: 0,
            closed_at: None,
        };
        let mut in_code = false;
        let mut diagram: Option<String> = None;
        for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
            match event {
                Event::Start(Tag::CodeBlock(kind)) => {
                    in_code = true;
                    diagram = is_diagram(&kind).then(String::new);
                }
                Event::End(TagEnd::CodeBlock) => {
                    in_code = false;
                    if let Some(diagram) = diagram.take()
                        && is_closed(&source[range.clone()])
                        && !draws(&diagram)
                    {
                        rewrite.undrawn(&range);
                    }
                }
                Event::Text(line) if in_code => {
                    if let Some(diagram) = &mut diagram {
                        diagram.push_str(&line);
                    }
                }
                event => rewrite.read(event, range),
            }
        }
        rewrite.edits
    }

    fn undrawn(&mut self, fence: &Range<usize>) {
        let opening = self.source[fence.clone()].lines().next().unwrap_or("");
        let Some(at) = opening.to_ascii_lowercase().find(DIAGRAM) else {
            return;
        };
        let at = fence.start + at;
        self.edits
            .push(InputEdit::new(at..at + DIAGRAM.len(), UNDRAWN_DIAGRAM));
    }

    fn read(&mut self, event: Event<'_>, range: Range<usize>) {
        match event {
            Event::Text(words) => {
                self.words(&words, &range);
                self.read_to = range.end;
            }
            Event::InlineHtml(tag) => {
                self.tag(&tag, &range);
                self.read_to = range.end;
            }
            Event::Code(_) | Event::FootnoteReference(_) => {
                self.not_only_words();
                self.before = Some('`');
                self.read_to = range.end;
            }
            Event::SoftBreak | Event::HardBreak => {
                self.before = Some(' ');
                self.read_to = range.end;
            }
            Event::Start(Tag::Link { link_type, .. }) => {
                self.links.push((link_type, self.edits.len()));
                self.begin(range.start);
            }
            Event::End(TagEnd::Link) => {
                self.keep_label(&range);
                self.end(range.end);
            }
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Image { .. }) => {
                self.begin(range.start)
            }
            Event::End(
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Image,
            ) => self.end(range.end),
            Event::Start(_) | Event::End(_) => {
                self.before = None;
                self.open.clear();
                self.closed_at = None;
                self.read_to = range.start;
            }
            _ => {}
        }
    }

    fn begin(&mut self, at: usize) {
        self.not_only_words();
        self.open.push(Open::Written);
        self.read_to = at;
    }

    fn end(&mut self, at: usize) {
        while let Some(open) = self.open.pop() {
            if matches!(open, Open::Written) {
                break;
            }
        }
        self.read_to = at;
    }

    fn not_only_words(&mut self) {
        for open in &mut self.open {
            if let Open::Tag { only_words, .. } = open {
                *only_words = false;
            }
        }
    }

    fn words(&mut self, words: &str, range: &Range<usize>) {
        let automatic = self
            .links
            .last()
            .is_some_and(|(kind, _)| matches!(kind, LinkType::Autolink | LinkType::Email));
        let in_code = self.open.iter().any(|open| {
            matches!(
                open,
                Open::Tag {
                    mark: Mark::Code,
                    ..
                }
            )
        });
        let written = self.source.get(range.clone()) == Some(words);
        if automatic || in_code || !written {
            self.before = words.chars().next_back().or(self.before);
            return;
        }
        let escaped = range.start > self.read_to
            && self.source.as_bytes().get(range.start - 1) == Some(&b'\\');
        let pieces = match self.punctuate {
            true => prose::pieces(words, self.before),
            false => vec![(0..words.len(), words)],
        };
        for (at, shown) in pieces {
            self.before = shown.chars().next_back().or(self.before);
            let escaped = escaped && at.start == 0;
            let from = range.start + at.start;
            if words.get(at.clone()) != Some(shown) {
                let from = from - usize::from(escaped);
                self.edits
                    .push(InputEdit::new(from..range.start + at.end, shown));
            } else {
                self.no_equation(from, shown, escaped);
            }
        }
    }

    /// Rune reads `$…$`, `\(…\)` and `\[…\]` as equations, which attn does not draw: their marks
    /// are written as the characters that Markdown reads them as.
    fn no_equation(&mut self, from: usize, words: &str, escaped: bool) {
        for (at, mark) in words.match_indices(['$', '(', ')', '[', ']']) {
            let escaped = escaped && at == 0;
            let written = match mark {
                "$" => "&#36;",
                _ if !escaped => continue,
                "(" => "&#40;",
                ")" => "&#41;",
                "[" => "&#91;",
                _ => "&#93;",
            };
            let at = from + at;
            self.edits
                .push(InputEdit::new(at - usize::from(escaped)..at + 1, written));
        }
    }

    /// Writes the label of a reference link out where its words name it and were set in type.
    fn keep_label(&mut self, range: &Range<usize>) {
        let Some((kind, edits)) = self.links.pop() else {
            return;
        };
        if self.edits.len() == edits {
            return;
        }
        let written = &self.source[range.clone()];
        let (label, brackets) = match kind {
            LinkType::Shortcut => (written, ""),
            LinkType::Collapsed => (written.strip_suffix("[]").unwrap_or(written), "[]"),
            _ => return,
        };
        let end = range.start + label.len();
        let edit = InputEdit::new(end..end + brackets.len(), label);
        self.edits.push(edit);
    }

    fn tag(&mut self, html: &str, range: &Range<usize>) {
        let Some((closes, name)) = tag_name(html) else {
            return;
        };
        let Some(mark) = Mark::of(name) else {
            if name == "br" {
                self.not_only_words();
                self.before = Some('\n');
            }
            return;
        };
        if !closes {
            self.not_only_words();
            self.open.push(Open::Tag {
                mark,
                at: range.clone(),
                edits: self.edits.len(),
                only_words: true,
            });
            return;
        }
        let ends_innermost =
            matches!(self.open.last(), Some(Open::Tag { mark: open, .. }) if *open == mark);
        if ends_innermost
            && let Some(Open::Tag {
                at,
                edits,
                only_words,
                ..
            }) = self.open.pop()
        {
            self.element(mark, at, range.clone(), edits, only_words);
        }
    }

    fn element(
        &mut self,
        mark: Mark,
        opening: Range<usize>,
        closing: Range<usize>,
        edits: usize,
        only_words: bool,
    ) {
        let inside = &self.source[opening.end..closing.start];
        let readable = match mark {
            Mark::Code => only_words && !inside.is_empty() && !inside.contains(['`', '\\', '&']),
            _ => self.closed_at != Some(opening.start) && self.delimits(mark, &opening, &closing),
        };
        if !readable {
            return;
        }
        let delimiter = mark.delimiter();
        self.edits.insert(edits, InputEdit::new(opening, delimiter));
        self.closed_at = Some(closing.end);
        self.edits.push(InputEdit::new(closing, delimiter));
    }

    /// Whether `mark`'s delimiters, in place of the two tags, open and close emphasis there.
    fn delimits(&self, mark: Mark, opening: &Range<usize>, closing: &Range<usize>) -> bool {
        let own = |c: Option<char>| c == mark.delimiter().chars().next();
        let (before, first) = around(self.source, opening);
        let (last, after) = around(self.source, closing);
        let hugs = |inner: Option<char>, outer: Option<char>| {
            inner.is_some_and(|c| {
                !c.is_whitespace()
                    && (c.is_alphanumeric() || !outer.is_some_and(char::is_alphanumeric))
            })
        };
        ![before, first, last, after].into_iter().any(own)
            && opening.end < closing.start
            && hugs(first, before)
            && hugs(last, after)
    }
}

fn is_diagram(kind: &CodeBlockKind<'_>) -> bool {
    matches!(kind, CodeBlockKind::Fenced(info)
        if info.split_whitespace().next().is_some_and(|tag| tag.eq_ignore_ascii_case(DIAGRAM)))
}

#[cfg(feature = "diagrams")]
fn draws(diagram: &str) -> bool {
    rune_kit::mermaid::supported(diagram)
}

#[cfg(not(feature = "diagrams"))]
fn draws(_: &str) -> bool {
    true
}

fn is_closed(fence: &str) -> bool {
    fence.trim_end().lines().skip(1).last().is_some_and(|last| {
        let marks = last.trim_start_matches([' ', '\t', '>']);
        marks.starts_with("```") || marks.starts_with("~~~")
    })
}

fn around(source: &str, at: &Range<usize>) -> (Option<char>, Option<char>) {
    (
        source[..at.start].chars().next_back(),
        source[at.end..].chars().next(),
    )
}

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{Block, Style, parse_with_transform};

    use super::*;

    fn read(source: &str) -> Vec<Block> {
        parse_with_transform(source, DIALECT, &typeset(source))
    }

    fn words(source: &str) -> (String, Vec<(String, Style)>) {
        let blocks = read(source);
        let [Block::Para(words)] = blocks.as_slice() else {
            panic!("one paragraph: {blocks:?}");
        };
        let styled = words
            .spans
            .iter()
            .filter(|(.., style)| *style != Style::CodePad)
            .map(|&(start, end, style)| {
                (
                    words.text[start as usize..end as usize]
                        .trim_matches(is_pad)
                        .to_owned(),
                    style,
                )
            })
            .collect();
        (words.text.replace(is_pad, ""), styled)
    }

    fn is_pad(c: char) -> bool {
        matches!(c, '\u{200b}'..='\u{200f}' | '\u{2066}'..='\u{2069}' | '\u{202f}' | '\u{2009}' | '\u{a0}')
    }

    #[test]
    fn prose_is_set_in_type_and_code_addresses_and_escapes_are_not() {
        for (source, shown) in [
            ("Wait... it's \"on\"", "Wait… it’s “on”"),
            ("pages 10--12 :tada:", "pages 10–12 🎉"),
            (
                "`a...b` and <https://x.test/a...b>",
                "a...b and https://x.test/a...b",
            ),
            (r#"say \"hi\""#, "say “hi”"),
            ("**\"loud\"** 'x'", "“loud” ‘x’"),
        ] {
            assert_eq!(words(source).0, shown, "{source:?}");
        }
    }

    #[test]
    fn a_reference_link_named_by_its_quoted_words_still_leads_there() {
        for source in [
            "[it's]\n\n[it's]: https://x.test",
            "[it's][]\n\n[it's]: https://x.test",
        ] {
            let (text, styled) = words(source);
            assert_eq!(text, "it’s", "{source:?}");
            assert_eq!(styled, [("it’s".to_owned(), Style::Link)], "{source:?}");
        }
    }

    #[test]
    fn the_marks_of_an_equation_read_as_markdown_reads_them() {
        for (source, shown) in [
            (r"my \[final\] report", "my [final] report"),
            (r"see \(a\) and \[b\]", "see (a) and [b]"),
            (r"$x$ and $$y$$", "$x$ and $$y$$"),
            (r"$$x$$", "$$x$$"),
            (r"\$x\$ and \\[z\\]", r"$x$ and \[z\]"),
            (r"from $HOME to $USER", "from $HOME to $USER"),
        ] {
            assert_eq!(words(source), (shown.to_owned(), vec![]), "{source}");
            let searched = parse_with_transform(source, DIALECT, &searched(source));
            let [Block::Para(words)] = searched.as_slice() else {
                panic!("one paragraph: {searched:?}");
            };
            assert_eq!(words.text, shown, "as a search reads {source}");
        }
        let (text, styled) = words(r"[my \[final\] report](</a/x y>) costs $a *b* c$");
        assert_eq!(text, "my [final] report costs $a b c$");
        let link = ("my [final] report".to_owned(), Style::Link);
        assert_eq!(styled, vec![link, ("b".to_owned(), Style::Em)]);
        let (text, styled) = words("`$x$` at https://x.dev/?a=$b&c=$d");
        assert_eq!(text, "$x$ at https://x.dev/?a=$b&c=$d");
        let link = ("https://x.dev/?a=$b&c=$d".to_owned(), Style::Link);
        assert_eq!(styled, vec![("$x$".to_owned(), Style::Code), link]);
    }

    #[test]
    fn inline_tags_style_the_words_between_them() {
        for (source, shown, styled) in [
            (
                "a <b>bold</b> word",
                "a bold word",
                vec![("bold", Style::Strong)],
            ),
            ("<EM>so</EM>, x", "so, x", vec![("so", Style::Em)]),
            (
                "press <kbd>Cmd</kbd>",
                "press Cmd",
                vec![("Cmd", Style::Code)],
            ),
            (
                "<del>old</del> new",
                "old new",
                vec![("old", Style::Strike)],
            ),
            ("<b>open", "open", vec![]),
            ("<u>under</u>", "under", vec![]),
        ] {
            let styled: Vec<_> = styled.into_iter().map(|(w, s)| (w.to_owned(), s)).collect();
            assert_eq!(words(source), (shown.to_owned(), styled), "{source:?}");
        }
    }

    #[test]
    fn front_matter_reads_as_its_fence_and_leaves_what_is_searched() {
        let source = "---\ntitle: \"x\"\n---\n# Plan\n";
        assert!(
            matches!(&read(source)[..], [Block::Code(yaml), Block::Heading(..)] if yaml.trim() == "title: \"x\"")
        );
        let searched = parse_with_transform(source, DIALECT, &searched(source));
        assert!(matches!(&searched[..], [Block::Heading(..)]));
        assert_eq!(front_matter("---\n\ntext\n\n---\n"), None);
    }

    #[test]
    fn only_the_blocks_whose_body_holds_the_byte_enclose_it() {
        let source = "<details>\n<summary>one</summary>\n\nbody\n\n<details>\n<summary>two</summary>\n\ndeep\n\n</details>\n\n</details>\n\n```\n<details>\n```\n\nafter\n";
        for (word, holds) in [
            ("one", vec![]),
            ("body", vec![0]),
            ("two", vec![0]),
            ("deep", vec![0, 1]),
            ("after", vec![]),
        ] {
            let at = source.find(word).unwrap();
            assert_eq!(enclosing_details(source, at), holds, "{word}");
        }
    }
}
