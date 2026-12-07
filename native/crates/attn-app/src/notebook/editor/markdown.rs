//! How each line of a note reads in the live preview: headings sized, inline styles
//! drawn without their marks, bullets and task boxes, rules and images as blocks, and the front
//! matter as a card. A line the caret is on shows its source, still styled, its block's marks
//! (`#`, `>`, a list's marker) hung before it when the page leaves room for them.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// What a line is, read with the lines around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Text,
    /// A line of a closed front matter block; `card` when the note continues after it, so it
    /// shows as a properties card on its first line.
    FrontMatter {
        card: bool,
        first: bool,
    },
    /// A fence line of a code block, with its info string: the one that opens it, or the one
    /// that closes it.
    Fence {
        open: bool,
    },
    Code,
    /// `---`, `***` or `___` alone, not the underline of a heading.
    Rule,
    /// A line of a GFM table; the first shows the whole table as a grid.
    Table {
        first: bool,
        lines: std::ops::Range<usize>,
    },
    /// A line of a closed Mermaid fenced block; the first draws the diagram when the caret is outside.
    Mermaid {
        first: bool,
        fence: bool,
        lines: std::ops::Range<usize>,
    },
    /// An image alone on its line.
    Image {
        alt: String,
        src: String,
    },
}

/// The kind of every line of `lines`.
pub(crate) fn kinds(lines: &[String]) -> Vec<LineKind> {
    let mut kinds = vec![LineKind::Text; lines.len()];
    let mut start = 0;
    if let Some(close) = front_matter_end(lines) {
        let rest = &lines[close + 1..];
        let card = !(rest.is_empty() || rest.len() == 1 && rest[0].is_empty());
        for (i, kind) in kinds.iter_mut().enumerate().take(close + 1) {
            *kind = LineKind::FrontMatter {
                card,
                first: i == 0,
            };
        }
        start = close + 1;
    }
    let mut fence: Option<(char, usize, usize, bool)> = None;
    let mut i = start;
    while i < lines.len() {
        let line = &lines[i];
        if fence.is_none()
            && let Some(table) = super::table::table_at(lines, i)
        {
            for j in table.lines.clone() {
                kinds[j] = LineKind::Table {
                    first: j == table.lines.start,
                    lines: table.lines.clone(),
                };
            }
            i = table.lines.end;
            continue;
        }
        match (fence_of(line), fence) {
            (Some((c, n, info)), None) => {
                let is_mermaid = info
                    .split_whitespace()
                    .next()
                    .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"));
                fence = Some((c, n, i, is_mermaid));
                kinds[i] = LineKind::Fence { open: true };
            }
            (Some((c, n, info)), Some((open, len, open_at, is_mermaid)))
                if c == open && n >= len && info.is_empty() =>
            {
                fence = None;
                if is_mermaid {
                    let block = open_at..i + 1;
                    for (j, slot) in kinds
                        .iter_mut()
                        .enumerate()
                        .take(block.end)
                        .skip(block.start)
                    {
                        *slot = LineKind::Mermaid {
                            first: j == block.start,
                            fence: j == block.start || j == i,
                            lines: block.clone(),
                        };
                    }
                } else {
                    kinds[i] = LineKind::Fence { open: false };
                }
            }
            (_, Some(_)) => kinds[i] = LineKind::Code,
            (None, None) => {
                if is_rule(line) && !underlines(lines, i, &kinds) {
                    kinds[i] = LineKind::Rule;
                } else if let Some((alt, src)) = lone_image(line) {
                    kinds[i] = LineKind::Image { alt, src };
                }
            }
        }
        i += 1;
    }
    kinds
}

/// How far into a note its front matter may close: a fence that closes later is a rule, not front
/// matter.
const FRONT_MATTER_SCAN: usize = 4096;

/// The closing line of the front matter: line 0 is `---` and a later line is `---` or `...`.
fn front_matter_end(lines: &[String]) -> Option<usize> {
    if lines.first()?.trim() != "---" {
        return None;
    }
    let mut at = 0;
    for (i, line) in lines.iter().enumerate() {
        if at >= FRONT_MATTER_SCAN {
            return None;
        }
        if i > 0 && matches!(line.trim(), "---" | "...") {
            return Some(i);
        }
        at += line.len() + 1;
    }
    None
}

fn fence_of(line: &str) -> Option<(char, usize, &str)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let c = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = rest.chars().take_while(|&x| x == c).count();
    (n >= 3).then(|| (c, n, rest[n..].trim()))
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    let indent = line.len() - line.trim_start_matches(' ').len();
    indent <= 3
        && compact.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|&c| compact.chars().all(|x| x == c))
}

/// Whether a `---` line underlines the paragraph line above it, making that a heading.
fn underlines(lines: &[String], i: usize, kinds: &[LineKind]) -> bool {
    let above = i.checked_sub(1).map(|j| (&lines[j], &kinds[j]));
    let dashes = lines[i].trim().chars().all(|c| c == '-');
    dashes
        && above.is_some_and(|(line, kind)| {
            *kind == LineKind::Text
                && !line.trim().is_empty()
                && !line.trim_start().starts_with(['#', '>', '-', '*', '+'])
        })
}

fn lone_image(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if !(trimmed.starts_with("![") && trimmed.ends_with(')')) {
        return None;
    }
    let mut parser = Parser::new_ext(trimmed, Options::empty()).into_offset_iter();
    let mut image = None;
    for (event, range) in &mut parser {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) if range == (0..trimmed.len()) => {
                image = Some((String::new(), dest_url.to_string()));
            }
            Event::Text(text) if image.is_some() => {
                if let Some((alt, _)) = image.as_mut() {
                    alt.push_str(&text);
                }
            }
            Event::Start(Tag::Paragraph)
            | Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Image) => {}
            _ if image.is_none() => return None,
            _ => {}
        }
    }
    image.filter(|(_, src)| !src.is_empty())
}

/// How a line draws: its text, styles over it, and where each piece came from in the source.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) text: String,
    pub(crate) styles: Vec<(Range<usize>, Style)>,
    /// `(display start, source start, length)` for each run of text kept from the source; the
    /// bytes between runs are glyphs the preview put in, such as a bullet.
    runs: Vec<(usize, usize, usize)>,
    pub(crate) links: Vec<(Range<usize>, String)>,
    /// A task box: its source range (`[ ]` or `[x]`) and whether it is checked.
    pub(crate) task: Option<(Range<usize>, bool)>,
    /// Where the task box's glyph shows.
    pub(crate) task_glyph: Option<Range<usize>>,
    /// Where the list item's bullet shows.
    pub(crate) bullet: Option<Range<usize>>,
    /// Links to a note that is missing, each with the warning put after it.
    pub(crate) broken: Vec<(Range<usize>, Range<usize>)>,
    /// Where an edit not yet reviewed removed text, each the pill put there and its edit's id.
    pub(crate) removals: Vec<(Range<usize>, String)>,
    /// Where the words the focused suggestion card's alternative adds show.
    pub(crate) added: Vec<Range<usize>>,
    pub(crate) heading: Option<u8>,
    pub(crate) quote: bool,
    /// The block's marks hung before the line rather than drawn in it.
    pub(crate) hung: Option<Hung>,
}

/// Marks of a line's block drawn before it: their source bytes, and the display offset of what
/// they stand before, such as a heading's first letter or the bullet put in their place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hung {
    pub(crate) source: Range<usize>,
    pub(crate) before: usize,
}

/// How a line shows its markdown marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Marks {
    /// Not at all, as a line away from the caret reads.
    Hidden,
    /// Every mark where it is written, as the caret's line reads on a page too narrow to hang
    /// them.
    Inline,
    /// Inline marks where they are written, and the block's marks hung before the line.
    Hung,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Strong,
    Emphasis,
    Code,
    Strike,
    Link,
    Mark,
    Heading(u8),
}

pub(crate) const CHECKED: &str = attn_ui::glyph::CHECKED;
pub(crate) const UNCHECKED: &str = attn_ui::glyph::UNCHECKED;
pub(crate) const BULLET: &str = "•";
/// Around a task box, which is a letter of the icon font: the row then takes its direction from
/// its text, as it does after a bullet.
const LEFT_TO_RIGHT_ISOLATE: &str = "\u{2066}";
const POP_DIRECTIONAL_ISOLATE: &str = "\u{2069}";
pub(crate) const BROKEN: &str = " ⚠";

impl Shown {
    /// A line shown as written, without styles: code and front matter.
    pub(crate) fn raw(line: &str) -> Shown {
        Shown {
            text: line.to_owned(),
            runs: vec![(0, 0, line.len())],
            ..Shown::default()
        }
    }

    /// A line that draws nothing of its source, which a press on it lands after: a code fence
    /// away from the caret.
    pub(crate) fn hidden(line: &str) -> Shown {
        Shown {
            runs: vec![(0, line.len(), 0)],
            ..Shown::default()
        }
    }

    /// A line whose whole source hangs before it, drawing nothing of its own: a code fence the
    /// caret's block shows.
    pub(crate) fn hung_whole(line: &str) -> Shown {
        Shown {
            hung: Some(Hung {
                source: 0..line.len(),
                before: 0,
            }),
            ..Shown::default()
        }
    }

    /// The display offset of source byte `col`.
    pub(crate) fn to_display(&self, col: usize) -> usize {
        let mut last = 0;
        for &(d, s, n) in &self.runs {
            if col < s {
                return d;
            }
            if col <= s + n {
                return d + col - s;
            }
            last = d + n;
        }
        last.max(self.text.len().min(last))
    }

    /// Puts [`BROKEN`] after the link shown at `link`, which marks a link to a missing note.
    pub(crate) fn mark_broken(&mut self, link: Range<usize>) {
        let mark = self.put_in(link.end, BROKEN);
        self.broken.push((link, mark));
    }

    /// Puts `glyphs`, which stand for no source, at display offset `at`, and answers where they
    /// show: the text after them moves along.
    pub(crate) fn put_in(&mut self, at: usize, glyphs: &str) -> Range<usize> {
        let n = glyphs.len();
        self.text.insert_str(at, glyphs);
        let mut runs = Vec::with_capacity(self.runs.len() + 1);
        for &(d, s, len) in &self.runs {
            if d < at && at < d + len {
                runs.push((d, s, at - d));
                runs.push((at + n, s + at - d, d + len - at));
            } else if d >= at {
                runs.push((d + n, s, len));
            } else {
                runs.push((d, s, len));
            }
        }
        self.runs = runs;
        let shift = |r: &mut Range<usize>| {
            if r.start >= at {
                r.start += n;
            }
            if r.end > at {
                r.end += n;
            }
        };
        self.styles.iter_mut().for_each(|(r, _)| shift(r));
        self.links.iter_mut().for_each(|(r, _)| shift(r));
        for (r, mark) in &mut self.broken {
            shift(r);
            shift(mark);
        }
        self.removals.iter_mut().for_each(|(r, _)| shift(r));
        self.added.iter_mut().for_each(shift);
        if let Some(r) = self.task_glyph.as_mut() {
            shift(r);
        }
        if let Some(r) = self.bullet.as_mut() {
            shift(r);
        }
        at..at + n
    }

    /// The source byte of display offset `at`: from where the hung marks stand on, past them.
    pub(crate) fn to_source(&self, at: usize) -> usize {
        let mut last = 0;
        for &(d, s, n) in &self.runs {
            if at < d {
                return s;
            }
            if at < d + n {
                return s + at - d;
            }
            last = s + n;
        }
        match &self.hung {
            Some(hung) if at >= hung.before => last.max(hung.source.end),
            _ => last,
        }
    }
}

/// Builds a line's display from source pieces: kept runs and glyphs put in.
struct Builder<'a> {
    source: &'a str,
    shown: Shown,
    at: usize,
}

impl<'a> Builder<'a> {
    fn keep(&mut self, to: usize) {
        if to > self.at {
            let d = self.shown.text.len();
            self.shown.text.push_str(&self.source[self.at..to]);
            self.shown.runs.push((d, self.at, to - self.at));
            self.at = to;
        }
    }

    fn skip(&mut self, to: usize) {
        self.at = self.at.max(to);
    }

    fn put(&mut self, glyph: &str) {
        self.shown.text.push_str(glyph);
    }
}

/// How `line` of kind `Text` reads with its `marks` shown as asked.
pub(crate) fn shown(line: &str, marks: Marks) -> Shown {
    let mut hidden: Vec<Range<usize>> = Vec::new();
    let mut put: Vec<(usize, &'static str)> = Vec::new();
    let mut block: Vec<Range<usize>> = Vec::new();
    let mut block_put: Vec<(usize, &'static str)> = Vec::new();
    let mut styles: Vec<(Range<usize>, Style)> = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut task = None;
    let mut heading = None;
    let quote_marks = quote_prefix(line);
    let quote = quote_marks > 0;
    block.push(0..quote_marks);
    let body = &line[quote_marks..];
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut stack: Vec<Element> = Vec::new();
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        let range = range.start + quote_marks..range.end + quote_marks;
        match event {
            Event::Start(tag) => stack.push((tag, range, None)),
            Event::End(_) => {
                let Some((tag, outer, inner)) = stack.pop() else {
                    continue;
                };
                let inner = inner.unwrap_or(outer.end..outer.end);
                widen(&mut stack, &outer);
                match tag {
                    Tag::Heading { level, .. } => {
                        let level = level as u8;
                        heading = Some(level);
                        let marks = line[outer.start..]
                            .chars()
                            .take_while(|c| *c == '#')
                            .count();
                        let space = line[outer.start + marks..]
                            .chars()
                            .take_while(|c| *c == ' ' || *c == '\t')
                            .count();
                        block.push(outer.start..outer.start + marks + space);
                        styles.push((outer.start..outer.start + marks + space, Style::Mark));
                        styles.push((inner.clone(), Style::Heading(level)));
                    }
                    Tag::Strong | Tag::Emphasis | Tag::Strikethrough => {
                        let style = match tag {
                            Tag::Strong => Style::Strong,
                            Tag::Emphasis => Style::Emphasis,
                            _ => Style::Strike,
                        };
                        hidden.push(outer.start..inner.start);
                        hidden.push(inner.end..outer.end);
                        styles.push((outer.start..inner.start, Style::Mark));
                        styles.push((inner.end..outer.end, Style::Mark));
                        styles.push((inner, style));
                    }
                    Tag::Link { dest_url, .. } => {
                        hidden.push(outer.start..inner.start);
                        hidden.push(inner.end..outer.end);
                        styles.push((outer.start..inner.start, Style::Mark));
                        styles.push((inner.end..outer.end, Style::Mark));
                        styles.push((inner.clone(), Style::Link));
                        links.push((inner, dest_url.to_string()));
                    }
                    Tag::Item => {
                        let at = outer.start + line[outer.start..].len()
                            - line[outer.start..].trim_start_matches(' ').len();
                        let marker = line[at..].chars().next();
                        let is_bullet = matches!(marker, Some('-' | '*' | '+'));
                        if is_bullet {
                            let mark = at..at + 1;
                            if let Some((boxed, _)) = &task {
                                let boxed: &Range<usize> = boxed;
                                block.push(at..boxed.start);
                            } else {
                                block.push(mark.clone());
                                block_put.push((mark.start, BULLET));
                                mark_space(line, mark.end, &mut block, &mut block_put);
                            }
                            styles.push((mark, Style::Mark));
                        }
                    }
                    _ => {}
                }
            }
            Event::TaskListMarker(checked) => {
                let Some(open) = line[range.start..].find('[').map(|i| range.start + i) else {
                    continue;
                };
                let close = (open + 3).min(line.len());
                task = Some((open..close, checked));
                block.push(open..close);
                block_put.push((open, LEFT_TO_RIGHT_ISOLATE));
                block_put.push((open, if checked { CHECKED } else { UNCHECKED }));
                block_put.push((open, POP_DIRECTIONAL_ISOLATE));
                mark_space(line, close, &mut block, &mut block_put);
                widen(&mut stack, &range);
            }
            Event::Code(_) => {
                let ticks = line[range.start..]
                    .chars()
                    .take_while(|c| *c == '`')
                    .count();
                let inner = range.start + ticks..range.end - ticks;
                hidden.push(range.start..inner.start);
                hidden.push(inner.end..range.end);
                styles.push((range.start..inner.start, Style::Mark));
                styles.push((inner.end..range.end, Style::Mark));
                styles.push((inner, Style::Code));
                widen(&mut stack, &range);
            }
            _ => widen(&mut stack, &range),
        }
    }
    let mut b = Builder {
        source: line,
        shown: Shown::default(),
        at: 0,
    };
    block.retain(|r| !r.is_empty());
    if marks == Marks::Inline {
        b.keep(line.len());
        b.shown.styles = styles;
        b.shown.links = links;
    } else {
        if marks == Marks::Hidden {
            hidden.append(&mut block.clone());
            put.extend(block_put.iter().copied());
        } else {
            hidden.clone_from(&block);
            put.clone_from(&block_put);
        }
        let hung = (marks == Marks::Hung)
            .then(|| {
                let start = block.iter().map(|r| r.start).min()?;
                let end = block.iter().map(|r| r.end).max()?;
                Some(start..end)
            })
            .flatten();
        let mut cuts: Vec<(usize, usize, Option<&str>)> = hidden
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r.start, r.end, None))
            .chain(put.iter().map(|(at, glyph)| (*at, *at, Some(*glyph))))
            .collect();
        cuts.sort_by_key(|(start, end, glyph)| (*start, glyph.is_none(), *end));
        for (start, end, glyph) in cuts {
            b.keep(start);
            if let Some(source) = hung.as_ref().filter(|h| h.start == start)
                && b.shown.hung.is_none()
            {
                b.shown.hung = Some(Hung {
                    source: source.clone(),
                    before: b.shown.text.len(),
                });
            }
            if let Some(glyph) = glyph {
                let at = b.shown.text.len();
                if glyph == CHECKED || glyph == UNCHECKED {
                    b.shown.task_glyph = Some(at..at + glyph.len());
                } else if glyph == BULLET {
                    b.shown.bullet = Some(at..at + glyph.len());
                }
                b.put(glyph);
            }
            b.skip(end);
        }
        b.keep(line.len());
        let shown = &b.shown;
        let map = |r: &Range<usize>| shown.to_display(r.start)..shown.to_display(r.end);
        let styles: Vec<_> = styles
            .iter()
            .filter(|(_, s)| *s != Style::Mark || marks == Marks::Hung)
            .map(|(r, s)| (map(r), *s))
            .filter(|(r, _)| !r.is_empty())
            .collect();
        let links: Vec<_> = links
            .iter()
            .map(|(r, href)| (map(r), href.clone()))
            .collect();
        b.shown.styles = styles;
        b.shown.links = links;
    }
    b.shown.task = task;
    b.shown.heading = heading;
    b.shown.quote = quote;
    b.shown
}

/// Takes the space after a list's mark at `at` into the block's marks and puts a space in its
/// place, so the marks end where the item's text starts, as a heading's and a quote's do.
fn mark_space(
    line: &str,
    at: usize,
    block: &mut Vec<Range<usize>>,
    put: &mut Vec<(usize, &'static str)>,
) {
    if line[at..].starts_with(' ') {
        block.push(at..at + 1);
        put.push((at, " "));
    }
}

/// An element being read: its tag, its whole range, and the range of the text inside it.
type Element<'a> = (Tag<'a>, Range<usize>, Option<Range<usize>>);

/// Each element in `stack` covers at least `range` with its inner text.
fn widen(stack: &mut [Element], range: &Range<usize>) {
    if let Some((_, _, inner)) = stack.last_mut() {
        *inner = Some(match inner.take() {
            Some(r) => r.start.min(range.start)..r.end.max(range.end),
            None => range.clone(),
        });
    }
}

/// The bytes of `>` marks, each with one space after it, that open a quote line.
fn quote_prefix(line: &str) -> usize {
    let mut at = line.len() - line.trim_start_matches(' ').len();
    if at > 3 || !line[at..].starts_with('>') {
        return 0;
    }
    while line[at..].starts_with('>') {
        at += 1;
        if line[at..].starts_with(' ') {
            at += 1;
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each line reads as away from the caret.
    fn reads(text: &str) -> Vec<String> {
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let kinds = kinds(&lines);
        let mut out = Vec::new();
        for (line, kind) in lines.iter().zip(&kinds) {
            match kind {
                LineKind::FrontMatter {
                    card: true,
                    first: true,
                } => out.push("[properties]".to_owned()),
                LineKind::FrontMatter {
                    card: true,
                    first: false,
                } => {}
                LineKind::Rule => out.push(String::new()),
                LineKind::Image { .. } => out.push("[image]".to_owned()),
                LineKind::Text => out.push(
                    shown(line, Marks::Hidden)
                        .text
                        .replace(LEFT_TO_RIGHT_ISOLATE, "")
                        .replace(POP_DIRECTIONAL_ISOLATE, "")
                        .replace(CHECKED, "\u{2611}")
                        .replace(UNCHECKED, "\u{2610}"),
                ),
                _ => out.push(line.clone()),
            }
        }
        out
    }

    #[test]
    fn a_note_reads_without_its_marks_with_blocks_for_rules_images_and_front_matter() {
        for (name, content, lines) in [
            (
                "a heading without its marker",
                "# Title\n\nbody",
                vec!["Title", "", "body"],
            ),
            (
                "inline styles and a link as text alone",
                "x **b** *i* `c` ~~s~~ [the note](/k/foo.md)",
                vec!["x b i c s the note"],
            ),
            (
                "bullets and task boxes, and an ordered list as written",
                "- item\n- [ ] todo\n- [x] done\n\n1. first",
                vec!["• item", "\u{2610} todo", "\u{2611} done", "", "1. first"],
            ),
            (
                "a fenced code block with its fences",
                "```ts\ncode\n```",
                vec!["```ts", "code", "```"],
            ),
            (
                "every line of a blockquote, nested ones too, without their marks",
                "> one\n> two\n\n> > nested",
                vec!["one", "two", "", "nested"],
            ),
            (
                "a rule, but not the underline of a heading",
                "para\n\n---\n\ntitle\n---",
                vec!["para", "", "", "", "title", "---"],
            ),
            (
                "an image on its own line",
                "Before.\n\n![a cat](a.png)\n\nAfter.",
                vec!["Before.", "", "[image]", "", "After."],
            ),
            (
                "frontmatter as a properties card",
                "---\ntype: area\n---\n# Body",
                vec!["[properties]", "Body"],
            ),
            (
                "frontmatter with no body line as raw YAML",
                "---\ntype: area\n---\n",
                vec!["---", "type: area", "---", ""],
            ),
            (
                "an unclosed frontmatter fence as markdown",
                "---\ntags:\n  - one\n- item",
                vec!["", "tags:", "  • one", "• item"],
            ),
        ] {
            assert_eq!(reads(content), lines, "{name}");
        }
    }

    #[test]
    fn the_caret_s_line_shows_its_source_styled_and_offsets_map_both_ways() {
        let line = "x **bold** [a](/b.md)";
        let active = shown(line, Marks::Inline);
        assert_eq!(active.text, line);
        assert!(
            active
                .styles
                .iter()
                .any(|(r, s)| *s == Style::Strong && &line[r.clone()] == "bold")
        );
        let quiet = shown(line, Marks::Hidden);
        assert_eq!(quiet.text, "x bold a");
        assert_eq!(quiet.links, [(7..8, "/b.md".to_owned())]);
        assert_eq!(quiet.to_display(line.find("bold").unwrap()), 2);
        assert_eq!(quiet.to_source(2), line.find("bold").unwrap());
        assert_eq!(
            quiet.to_source(quiet.text.len()),
            line.len() - "](/b.md)".len()
        );
        let task = shown("- [ ] todo", Marks::Hidden);
        assert_eq!(task.task, Some((2..5, false)));
        assert_eq!(shown("## Title", Marks::Inline).heading, Some(2));
    }

    #[test]
    fn a_warning_after_a_broken_link_moves_what_follows_and_maps_to_no_source() {
        let line = "a [gone](g.md) b [x](x.md) c";
        for (links, text) in [
            (vec![0], "a gone ⚠ b x c"),
            (vec![1], "a gone b x ⚠ c"),
            (vec![0, 1], "a gone ⚠ b x ⚠ c"),
        ] {
            let mut quiet = shown(line, Marks::Hidden);
            for i in links {
                quiet.mark_broken(quiet.links[i].0.clone());
            }
            assert_eq!(quiet.text, text);
            for (r, _) in &quiet.links {
                assert!(matches!(&quiet.text[r.clone()], "gone" | "x"), "{text}");
            }
            for word in ["a", "gone", "b", "x", "c"] {
                let at = quiet
                    .text
                    .find(&format!("{word} "))
                    .unwrap_or(quiet.text.len() - 1);
                assert_eq!(&line[quiet.to_source(at)..][..word.len()], word, "{text}");
                assert_eq!(quiet.to_display(quiet.to_source(at)), at, "{text}");
            }
        }
    }
}
