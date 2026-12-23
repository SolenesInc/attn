use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl Alert {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Alert::Note => "Note",
            Alert::Tip => "Tip",
            Alert::Important => "Important",
            Alert::Warning => "Warning",
            Alert::Caution => "Caution",
        }
    }
}

pub(crate) fn parse_alert(raw: &str) -> Option<Alert> {
    let name = raw.trim().strip_prefix("[!")?.strip_suffix(']')?;
    if name.eq_ignore_ascii_case("note") {
        Some(Alert::Note)
    } else if name.eq_ignore_ascii_case("tip") {
        Some(Alert::Tip)
    } else if name.eq_ignore_ascii_case("important") {
        Some(Alert::Important)
    } else if name.eq_ignore_ascii_case("warning") {
        Some(Alert::Warning)
    } else if name.eq_ignore_ascii_case("caution") {
        Some(Alert::Caution)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Text,
    FrontMatter {
        card: bool,
        first: bool,
    },
    Fence {
        open: bool,
        lines: Range<usize>,
    },
    Code {
        lines: Range<usize>,
    },
    Rule,
    Callout {
        alert: Alert,
        head: bool,
    },
    Table {
        first: bool,
        lines: std::ops::Range<usize>,
    },
    Mermaid {
        first: bool,
        fence: bool,
        lines: std::ops::Range<usize>,
    },
    Details {
        first: bool,
        lines: std::ops::Range<usize>,
    },
    Image {
        alt: String,
        src: String,
    },
}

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
    let mut no_details_close = false;
    let mut i = start;
    while i < lines.len() {
        let line = &lines[i];
        if fence.is_none()
            && !no_details_close
            && let Some(res) = details_at(lines, i)
        {
            match res {
                DetailsScan::Closed(details) => {
                    for j in details.clone() {
                        kinds[j] = LineKind::Details {
                            first: j == details.start,
                            lines: details.clone(),
                        };
                    }
                    i = details.end;
                    continue;
                }
                DetailsScan::NoCloseInRest => no_details_close = true,
                DetailsScan::Unclosed => {}
            }
        }
        if fence.is_none()
            && let Some(table) = super::table::table_at(lines, i)
        {
            for j in table.clone() {
                kinds[j] = LineKind::Table {
                    first: j == table.start,
                    lines: table.clone(),
                };
            }
            i = table.end;
            continue;
        }
        match (fence_of(line), fence) {
            (Some((c, n, info)), None) => {
                let is_mermaid = info
                    .split_whitespace()
                    .next()
                    .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"));
                fence = Some((c, n, i, is_mermaid));
                kinds[i] = LineKind::Fence {
                    open: true,
                    lines: i..i + 1,
                };
            }
            (Some((c, n, info)), Some((open, len, open_at, is_mermaid)))
                if c == open && n >= len && info.is_empty() =>
            {
                fence = None;
                let block = open_at..i + 1;
                if is_mermaid {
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
                    kinds[open_at] = LineKind::Fence {
                        open: true,
                        lines: block.clone(),
                    };
                    for slot in &mut kinds[open_at + 1..i] {
                        *slot = LineKind::Code {
                            lines: block.clone(),
                        };
                    }
                    kinds[i] = LineKind::Fence {
                        open: false,
                        lines: block,
                    };
                }
            }
            (_, Some((_, _, open_at, _))) => {
                kinds[i] = LineKind::Code {
                    lines: open_at..i + 1,
                };
            }
            (None, None) => {
                if (i == start || quote_prefix(&lines[i - 1]) == 0)
                    && let Some(prefix) = single_quote_prefix(line)
                    && let Some(alert) = parse_alert(&line[prefix..])
                {
                    kinds[i] = LineKind::Callout { alert, head: true };
                    while i + 1 < lines.len() && quote_prefix(&lines[i + 1]) > 0 {
                        i += 1;
                        kinds[i] = LineKind::Callout { alert, head: false };
                    }
                } else if is_rule(line) && !underlines(lines, i, &kinds) {
                    kinds[i] = LineKind::Rule;
                } else if let Some((alt, src)) = lone_image(line) {
                    kinds[i] = LineKind::Image { alt, src };
                }
            }
        }
        i += 1;
    }
    if let Some((_, _, open_at, _)) = fence {
        let block = open_at..lines.len();
        kinds[open_at] = LineKind::Fence {
            open: true,
            lines: block.clone(),
        };
        for slot in &mut kinds[open_at + 1..lines.len()] {
            *slot = LineKind::Code {
                lines: block.clone(),
            };
        }
    }
    kinds
}

/// How far into a note its front matter may close: a fence that closes later is a rule, not front
/// matter.
const FRONT_MATTER_SCAN: usize = 4096;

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

pub(crate) fn fence_lang(line: &str) -> Option<&str> {
    let (_, _, info) = fence_of(line)?;
    info.split(|c: char| c.is_whitespace() || c == ',')
        .next()
        .filter(|s| !s.is_empty())
}

enum DetailsScan {
    Closed(Range<usize>),
    Unclosed,
    NoCloseInRest,
}

fn is_details_tag_boundary(b: Option<&u8>, require_present: bool) -> bool {
    match b {
        Some(b) => *b == b'>' || b.is_ascii_whitespace(),
        None => !require_present,
    }
}

fn details_tag_counts(line: &str) -> (usize, usize) {
    let bytes = line.as_bytes();
    let indent = bytes.iter().take_while(|&&b| b == b' ').count();
    if indent >= 4 || bytes.get(indent) == Some(&b'\t') || !bytes.contains(&b'<') {
        return (0, 0);
    }
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut i = indent;
    let mut code_ticks = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if code_ticks == 0 {
                code_ticks = run;
            } else if run == code_ticks {
                code_ticks = 0;
            }
            i += run;
            continue;
        }
        if code_ticks == 0 && bytes[i] == b'<' {
            let rest = &bytes[i..];
            if rest
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"<details"))
                && is_details_tag_boundary(rest.get(8), false)
            {
                opens += 1;
                i += 8;
                continue;
            }
            if rest
                .get(..9)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"</details"))
                && is_details_tag_boundary(rest.get(9), true)
            {
                closes += 1;
                i += 9;
                continue;
            }
        }
        i += 1;
    }
    (opens, closes)
}

fn details_at(lines: &[String], start: usize) -> Option<DetailsScan> {
    let first = lines[start].as_bytes();
    let indent = first.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &first[indent..];
    if !rest
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"<details"))
        || !rest.get(8).is_none_or(|b| matches!(b, b'>' | b' ' | b'\t'))
    {
        return None;
    }
    let mut depth = 0isize;
    let mut saw_close = false;
    let mut inner_fence: Option<(char, usize)> = None;
    for (j, line) in lines.iter().enumerate().skip(start) {
        if j > start {
            match (fence_of(line), inner_fence) {
                (Some((c, n, _)), None) => {
                    inner_fence = Some((c, n));
                    continue;
                }
                (Some((c, n, info)), Some((open, len)))
                    if c == open && n >= len && info.is_empty() =>
                {
                    inner_fence = None;
                    continue;
                }
                (_, Some(_)) => continue,
                (None, None) => {}
            }
        }
        let (opens, closes) = details_tag_counts(line);
        if closes > 0 {
            saw_close = true;
        }
        depth += opens as isize - closes as isize;
        if depth <= 0 {
            return Some(DetailsScan::Closed(start..j + 1));
        }
    }
    Some(if saw_close {
        DetailsScan::Unclosed
    } else {
        DetailsScan::NoCloseInRest
    })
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListMarker {
    Bullet,
    Ordered(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListPrefix {
    pub(crate) ws_bytes: usize,
    pub(crate) indent_cols: usize,
    pub(crate) ordered: bool,
    pub(crate) marker_bytes: usize,
    pub(crate) space_bytes: usize,
}

impl ListPrefix {
    pub(crate) fn marker(&self, body: &str) -> ListMarker {
        if self.ordered {
            ListMarker::Ordered(body[self.ws_bytes..self.ws_bytes + self.marker_bytes].to_owned())
        } else {
            ListMarker::Bullet
        }
    }
}

pub(crate) fn list_prefix(body: &str) -> Option<ListPrefix> {
    let mut ws_bytes = 0;
    let mut indent_cols = 0;
    for b in body.bytes() {
        match b {
            b' ' => {
                ws_bytes += 1;
                indent_cols += 1;
            }
            b'\t' => {
                ws_bytes += 1;
                indent_cols += 4 - (indent_cols % 4);
            }
            _ => break,
        }
    }
    let rest = &body[ws_bytes..];
    let bytes = rest.as_bytes();
    if let Some(&first) = bytes.first()
        && matches!(first, b'-' | b'*' | b'+')
        && matches!(bytes.get(1), Some(b' ' | b'\t'))
    {
        return Some(ListPrefix {
            ws_bytes,
            indent_cols,
            ordered: false,
            marker_bytes: 1,
            space_bytes: 1,
        });
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if (1..=9).contains(&digits)
        && matches!(bytes.get(digits), Some(b'.' | b')'))
        && matches!(bytes.get(digits + 1), Some(b' ' | b'\t'))
    {
        return Some(ListPrefix {
            ws_bytes,
            indent_cols,
            ordered: true,
            marker_bytes: digits + 1,
            space_bytes: 1,
        });
    }
    None
}

pub(crate) fn heading_level(line: &str) -> Option<u8> {
    let q = quote_prefix(line);
    let rest = line[q..].trim_start_matches(' ');
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes)
        && (rest.len() == hashes || matches!(rest.as_bytes().get(hashes), Some(b' ' | b'\t')))
    {
        Some(hashes as u8)
    } else {
        None
    }
}

fn heading_prefix_end(rest: &str) -> Option<usize> {
    let lead = rest.len() - rest.trim_start_matches(' ').len();
    if lead > 3 {
        return None;
    }
    let after = &rest[lead..];
    let hashes = after.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let space = after[hashes..]
        .bytes()
        .take_while(|&b| matches!(b, b' ' | b'\t'))
        .count();
    (after.len() == hashes || space > 0).then_some(lead + hashes + space)
}

pub(crate) fn block_prefix_end(line: &str) -> usize {
    let quote = quote_prefix(line);
    let mut end = if quote > 0 {
        quote
    } else if let Some((_, body_start)) = footnote_def_prefix(line) {
        return body_start;
    } else {
        0
    };
    if let Some(lp) = list_prefix(&line[end..]) {
        end += lp.ws_bytes + lp.marker_bytes + lp.space_bytes;
        let bytes = &line.as_bytes()[end..];
        if bytes.len() >= 3
            && bytes[0] == b'['
            && matches!(bytes[1], b' ' | b'x' | b'X')
            && bytes[2] == b']'
            && bytes.get(3).is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            end += 4;
        }
    }
    if let Some(h) = heading_prefix_end(&line[end..]) {
        end += h;
    }
    end
}

pub(crate) fn list_depths(lines: &[String], kinds: &[LineKind]) -> Vec<u8> {
    const MAX_DEPTH: usize = 6;
    let mut depths = vec![0u8; lines.len()];
    let mut stack: Vec<usize> = Vec::new();
    let mut prev_quote = 0usize;
    for (i, (line, kind)) in lines.iter().zip(kinds).enumerate() {
        if !matches!(kind, LineKind::Text | LineKind::Callout { head: false, .. }) {
            stack.clear();
            prev_quote = 0;
            continue;
        }
        let q = quote_prefix(line);
        if q != prev_quote {
            stack.clear();
            prev_quote = q;
        }
        let body = &line[q..];
        if let Some(lp) = list_prefix(body) {
            while stack.last().is_some_and(|&top| top > lp.indent_cols) {
                stack.pop();
            }
            if stack.last() != Some(&lp.indent_cols) {
                stack.push(lp.indent_cols);
            }
            depths[i] = stack.len().saturating_sub(1).min(MAX_DEPTH) as u8;
        } else if !body.trim().is_empty() {
            let cols =
                body.bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .fold(0usize, |acc, b| {
                        if b == b'\t' {
                            acc + (4 - (acc % 4))
                        } else {
                            acc + 1
                        }
                    });
            if stack.first().is_some_and(|&base| cols <= base) {
                stack.clear();
            }
        }
    }
    depths
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) text: String,
    pub(crate) styles: Vec<(Range<usize>, Style)>,
    runs: Vec<(usize, usize, usize)>,
    pub(crate) links: Vec<(Range<usize>, String)>,
    pub(crate) task: Option<(Range<usize>, bool)>,
    pub(crate) list: Option<ListMarker>,
    pub(crate) broken: Vec<(Range<usize>, Range<usize>)>,
    pub(crate) removals: Vec<(Range<usize>, String)>,
    pub(crate) added: Vec<Range<usize>>,
    pub(crate) heading: Option<u8>,
    pub(crate) quote: bool,
    pub(crate) footnote_def: bool,
    pub(crate) hung: Option<Hung>,
    pub(crate) block_prefix_end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hung {
    pub(crate) source: Range<usize>,
    pub(crate) before: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockMarks {
    Hidden,
    Inline,
    Hung,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineMarks {
    Hidden,
    Near(usize),
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Marks {
    pub(crate) block: BlockMarks,
    pub(crate) inline: InlineMarks,
}

impl Marks {
    pub(crate) const HIDDEN: Marks = Marks {
        block: BlockMarks::Hidden,
        inline: InlineMarks::Hidden,
    };

    pub(crate) const ALL: Marks = Marks {
        block: BlockMarks::Inline,
        inline: InlineMarks::All,
    };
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
    FootnoteSup,
    FootnoteRef,
    FootnoteDef,
}

pub(crate) const BULLET: &str = "•";
pub(crate) const BROKEN: &str = " ⚠";

impl Shown {
    pub(crate) fn raw(line: &str) -> Shown {
        Shown {
            text: line.to_owned(),
            runs: vec![(0, 0, line.len())],
            ..Shown::default()
        }
    }

    pub(crate) fn hidden(line: &str) -> Shown {
        Shown {
            runs: vec![(0, line.len(), 0)],
            ..Shown::default()
        }
    }

    pub(crate) fn hung_whole(line: &str) -> Shown {
        Shown {
            hung: Some(Hung {
                source: 0..line.len(),
                before: 0,
            }),
            ..Shown::default()
        }
    }

    pub(crate) fn code(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.styles
            .iter()
            .filter(|(_, style)| *style == Style::Code)
            .map(|(range, _)| range.clone())
    }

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

    pub(crate) fn mark_broken(&mut self, link: Range<usize>) {
        let mark = self.put_in(link.end, BROKEN);
        self.broken.push((link, mark));
    }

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
        at..at + n
    }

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

pub(crate) fn shown(line: &str, marks: Marks) -> Shown {
    let mut hidden: Vec<Range<usize>> = Vec::new();
    let mut put: Vec<(usize, Cow<'static, str>, Option<Style>)> = Vec::new();
    let mut block: Vec<Range<usize>> = Vec::new();
    let mut styles: Vec<(Range<usize>, Style)> = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut task = None;
    let mut heading = None;
    let quote_marks = quote_prefix(line);
    let quote = quote_marks > 0;
    let mut footnote_def = false;
    let reveal_inline = |outer: &Range<usize>| match marks.inline {
        InlineMarks::Hidden => false,
        InlineMarks::Near(col) => outer.start <= col && col <= outer.end,
        InlineMarks::All => true,
    };
    let show_block_inline = marks.block == BlockMarks::Inline;
    let prefix = if quote {
        block.push(0..quote_marks);
        quote_marks
    } else if let Some((id_range, body_start)) = footnote_def_prefix(line) {
        footnote_def = true;
        match marks.block {
            BlockMarks::Hung => block.push(0..body_start),
            BlockMarks::Hidden => {
                hidden.push(0..id_range.start);
                hidden.push(id_range.end..id_range.end + 1);
                styles.push((id_range.clone(), Style::FootnoteDef));
                styles.push((id_range.end + 1..id_range.end + 2, Style::FootnoteDef));
            }
            BlockMarks::Inline => {
                styles.push((0..id_range.start, Style::Mark));
                styles.push((id_range.clone(), Style::FootnoteDef));
                styles.push((id_range.end..body_start, Style::Mark));
            }
        }
        body_start
    } else {
        0
    };
    let list_info = (!footnote_def)
        .then(|| list_prefix(&line[prefix..]))
        .flatten();
    let list_marker = list_info.map(|lp| lp.marker(&line[prefix..]));
    let parse_start = if let Some(lp) = &list_info {
        let marker_start = prefix + lp.ws_bytes;
        let marker_end = marker_start + lp.marker_bytes;
        let after_space = marker_end + lp.space_bytes;
        block.push(prefix..after_space);
        if show_block_inline {
            styles.push((marker_start..marker_end, Style::Mark));
        }
        marker_start
    } else {
        prefix
    };
    let body = &line[parse_start..];
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let may_have_footnotes = body.contains("[^");
    let mut excluded: Vec<Range<usize>> = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        let range = range.start + parse_start..range.end + parse_start;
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
                        if show_block_inline {
                            styles.push((outer.start..outer.start + marks + space, Style::Mark));
                        }
                        styles.push((inner.clone(), Style::Heading(level)));
                    }
                    Tag::Strong | Tag::Emphasis | Tag::Strikethrough => {
                        let style = match tag {
                            Tag::Strong => Style::Strong,
                            Tag::Emphasis => Style::Emphasis,
                            _ => Style::Strike,
                        };
                        if reveal_inline(&outer) {
                            styles.push((outer.start..inner.start, Style::Mark));
                            styles.push((inner.end..outer.end, Style::Mark));
                        } else {
                            hidden.push(outer.start..inner.start);
                            hidden.push(inner.end..outer.end);
                        }
                        styles.push((inner, style));
                    }
                    Tag::Link { dest_url, .. } => {
                        if may_have_footnotes {
                            excluded.push(outer.clone());
                        }
                        if reveal_inline(&outer) {
                            styles.push((outer.start..inner.start, Style::Mark));
                            styles.push((inner.end..outer.end, Style::Mark));
                        } else {
                            hidden.push(outer.start..inner.start);
                            hidden.push(inner.end..outer.end);
                        }
                        styles.push((inner.clone(), Style::Link));
                        links.push((inner, dest_url.to_string()));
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
                let end = if matches!(line.as_bytes().get(close), Some(b' ' | b'\t')) {
                    close + 1
                } else {
                    close
                };
                block.push(open..end);
                if show_block_inline {
                    styles.push((open..close, Style::Mark));
                }
                widen(&mut stack, &range);
            }
            Event::Code(_) => {
                if may_have_footnotes {
                    excluded.push(range.clone());
                }
                let ticks = line[range.start..]
                    .chars()
                    .take_while(|c| *c == '`')
                    .count();
                let inner = range.start + ticks..range.end - ticks;
                if reveal_inline(&range) {
                    styles.push((range.start..inner.start, Style::Mark));
                    styles.push((inner.end..range.end, Style::Mark));
                } else {
                    hidden.push(range.start..inner.start);
                    hidden.push(inner.end..range.end);
                }
                styles.push((inner, Style::Code));
                widen(&mut stack, &range);
            }
            _ => widen(&mut stack, &range),
        }
    }
    if may_have_footnotes {
        for range in footnote_refs(line, parse_start, &mut excluded) {
            let inner = range.start + 2..range.end - 1;
            let label = &line[inner.clone()];
            let revealed = reveal_inline(&range);
            if !revealed && label.bytes().all(|b| b.is_ascii_digit()) {
                hidden.push(range.clone());
                put.push((
                    range.start,
                    Cow::Owned(superscript(label)),
                    Some(Style::FootnoteSup),
                ));
            } else if !revealed {
                hidden.push(range.start + 1..range.start + 2);
                styles.push((range, Style::FootnoteRef));
            } else {
                styles.push((range.start..inner.start, Style::Mark));
                styles.push((inner.end..range.end, Style::Mark));
                styles.push((inner, Style::FootnoteRef));
            }
        }
    }
    let mut b = Builder {
        source: line,
        shown: Shown::default(),
        at: 0,
    };
    block.retain(|r| !r.is_empty());
    let block_end = if footnote_def {
        prefix
    } else {
        block.iter().map(|r| r.end).max().unwrap_or(0)
    };
    if marks == Marks::ALL {
        b.keep(line.len());
        b.shown.styles = styles;
        b.shown.links = links;
    } else {
        if marks.block != BlockMarks::Inline {
            hidden.extend(block.iter().cloned());
        }
        let hung = (marks.block == BlockMarks::Hung)
            .then(|| {
                let start = block.iter().map(|r| r.start).min()?;
                let end = block.iter().map(|r| r.end).max()?;
                Some(start..end)
            })
            .flatten();
        let mut cuts: Vec<_> = hidden
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r.start, r.end, None))
            .chain(
                put.iter()
                    .map(|(at, glyph, style)| (*at, *at, Some((glyph.as_ref(), *style)))),
            )
            .collect();
        cuts.sort_by_key(|(start, end, glyph)| (*start, glyph.is_none(), *end));
        let mut put_styles: Vec<(Range<usize>, Style)> = Vec::new();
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
            if let Some((glyph, style)) = glyph {
                let at = b.shown.text.len();
                if let Some(style) = style {
                    put_styles.push((at..at + glyph.len(), style));
                }
                b.put(glyph);
            }
            b.skip(end);
        }
        b.keep(line.len());
        if b.shown.runs.is_empty() && !line.is_empty() && b.shown.text.is_empty() {
            b.shown.runs.push((0, line.len(), 0));
        }
        let shown = &b.shown;
        let map = |r: &Range<usize>| shown.to_display(r.start)..shown.to_display(r.end);
        let mut styles: Vec<_> = styles
            .iter()
            .map(|(r, s)| (map(r), *s))
            .filter(|(r, _)| !r.is_empty())
            .collect();
        styles.extend(put_styles);
        let links: Vec<_> = links
            .iter()
            .map(|(r, href)| (map(r), href.clone()))
            .collect();
        b.shown.styles = styles;
        b.shown.links = links;
    }
    b.shown.task = task;
    b.shown.list = list_marker;
    b.shown.heading = heading;
    b.shown.quote = quote;
    b.shown.footnote_def = footnote_def;
    b.shown.block_prefix_end = block_end;
    b.shown
}

pub(crate) fn shown_inline(cell: &str) -> Shown {
    if !cell.bytes().any(|b| {
        matches!(
            b,
            b'*' | b'_' | b'~' | b'`' | b'[' | b']' | b'\\' | b'<' | b'&' | b'\n' | b'\r'
        )
    }) {
        return Shown {
            text: cell.to_owned(),
            ..Shown::default()
        };
    }
    let mut out = Shown::default();
    for (idx, line) in cell.split('\n').enumerate() {
        if idx > 0 {
            out.text.push('\n');
        }
        let base = out.text.len();
        let part = shown_inline_line(line);
        out.text.push_str(&part.text);
        out.styles.extend(
            part.styles
                .into_iter()
                .map(|(r, s)| (r.start + base..r.end + base, s)),
        );
    }
    out
}

fn shown_inline_line(line: &str) -> Shown {
    if !line.bytes().any(|b| {
        matches!(
            b,
            b'*' | b'_' | b'~' | b'`' | b'[' | b']' | b'\\' | b'<' | b'&'
        )
    }) {
        return Shown {
            text: line.to_owned(),
            ..Shown::default()
        };
    }
    let mut hidden: Vec<Range<usize>> = Vec::new();
    let mut styles: Vec<(Range<usize>, Style)> = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    for (event, range) in Parser::new_ext(line, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        match event {
            Event::Start(tag) => stack.push((tag, range, None)),
            Event::End(_) => {
                let Some((tag, outer, inner)) = stack.pop() else {
                    continue;
                };
                let inner = inner.unwrap_or(outer.end..outer.end);
                widen(&mut stack, &outer);
                match tag {
                    Tag::Strong | Tag::Emphasis | Tag::Strikethrough => {
                        let style = match tag {
                            Tag::Strong => Style::Strong,
                            Tag::Emphasis => Style::Emphasis,
                            _ => Style::Strike,
                        };
                        hidden.push(outer.start..inner.start);
                        hidden.push(inner.end..outer.end);
                        styles.push((inner, style));
                    }
                    Tag::Link { .. } => {
                        hidden.push(outer.start..inner.start);
                        hidden.push(inner.end..outer.end);
                        styles.push((inner, Style::Link));
                    }
                    _ => {}
                }
            }
            Event::Code(_) => {
                let ticks = line[range.start..]
                    .chars()
                    .take_while(|c| *c == '`')
                    .count();
                let inner = range.start + ticks..range.end - ticks;
                hidden.push(range.start..inner.start);
                hidden.push(inner.end..range.end);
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
    hidden.retain(|r| !r.is_empty());
    hidden.sort_by_key(|r| (r.start, r.end));
    for r in hidden {
        b.keep(r.start);
        b.skip(r.end);
    }
    b.keep(line.len());
    let shown = &b.shown;
    let map = |r: &Range<usize>| shown.to_display(r.start)..shown.to_display(r.end);
    let mapped_styles: Vec<_> = styles
        .iter()
        .map(|(r, s)| (map(r), *s))
        .filter(|(r, _)| !r.is_empty())
        .collect();
    b.shown.styles = mapped_styles;
    b.shown
}

type Element<'a> = (Tag<'a>, Range<usize>, Option<Range<usize>>);

fn widen(stack: &mut [Element], range: &Range<usize>) {
    if let Some((_, _, inner)) = stack.last_mut() {
        *inner = Some(match inner.take() {
            Some(r) => r.start.min(range.start)..r.end.max(range.end),
            None => range.clone(),
        });
    }
}

fn single_quote_prefix(line: &str) -> Option<usize> {
    let mut at = line.len() - line.trim_start_matches(' ').len();
    if at > 3 || !line[at..].starts_with('>') {
        return None;
    }
    at += 1;
    if line[at..].starts_with(' ') {
        at += 1;
    }
    (!line[at..].trim_start_matches(' ').starts_with('>')).then_some(at)
}

fn footnote_def_prefix(line: &str) -> Option<(Range<usize>, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 || !line[indent..].starts_with("[^") {
        return None;
    }
    let id_start = indent + 2;
    let id_end = id_start + line[id_start..].find("]:")?;
    let id = &line[id_start..id_end];
    if id.is_empty()
        || id
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return None;
    }
    let mut body_start = id_end + 2;
    if matches!(line.as_bytes().get(body_start), Some(b' ' | b'\t')) {
        body_start += 1;
    }
    Some((id_start..id_end, body_start))
}

fn footnote_refs(line: &str, start: usize, excluded: &mut [Range<usize>]) -> Vec<Range<usize>> {
    excluded.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(excluded.len());
    for range in excluded.iter() {
        if let Some(last) = merged.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range.clone());
        }
    }
    let mut out = Vec::new();
    let mut at = start;
    let mut ex = 0;
    while at < line.len() {
        while ex < merged.len() && merged[ex].end <= at {
            ex += 1;
        }
        if ex < merged.len() && merged[ex].start <= at {
            at = merged[ex].end;
            continue;
        }
        let rest = &line[at..];
        if let Some(after) = rest.strip_prefix('\\') {
            at += 1 + after.chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if let Some(after_open) = rest.strip_prefix("[^") {
            let limit = merged.get(ex).map_or(line.len(), |r| r.start);
            let mut scan = at + 2;
            let mut close = None;
            let mut stop_at = None;
            for (rel, ch) in after_open.char_indices() {
                let pos = at + 2 + rel;
                if pos >= limit {
                    stop_at = Some(limit);
                    break;
                }
                if ch == ']' {
                    close = Some(pos);
                    break;
                }
                if matches!(ch, '[' | '\\') {
                    stop_at = Some(pos);
                    break;
                }
                if ch.is_whitespace() {
                    stop_at = Some(pos + ch.len_utf8());
                    break;
                }
                scan = pos + ch.len_utf8();
            }
            if let Some(close) = close {
                let end = close + 1;
                if close > at + 2 {
                    let excluded_at_end = merged.get(ex).is_some_and(|r| r.start == end);
                    let followed_by_link = match line.as_bytes().get(end) {
                        Some(b'(') => true,
                        Some(b'[') => !line[end..].starts_with("[^") && !excluded_at_end,
                        _ => false,
                    };
                    if !followed_by_link {
                        out.push(at..end);
                    }
                }
                at = end;
                continue;
            }
            at = stop_at.unwrap_or(scan);
            continue;
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    out
}

fn superscript(digits: &str) -> String {
    digits
        .bytes()
        .map(|d| ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][usize::from(d - b'0')])
        .collect()
}

pub(crate) fn quote_prefix(line: &str) -> usize {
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
                LineKind::Text => {
                    let s = shown(line, Marks::HIDDEN);
                    let lead = match (&s.task, &s.list) {
                        (Some((_, true)), _) => "\u{2611} ".to_owned(),
                        (Some((_, false)), _) => "\u{2610} ".to_owned(),
                        (None, Some(ListMarker::Bullet)) => format!("{BULLET} "),
                        (None, Some(ListMarker::Ordered(n))) => format!("{n} "),
                        (None, None) => String::new(),
                    };
                    out.push(format!("{lead}{}", s.text));
                }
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
                vec!["", "tags:", "• one", "• item"],
            ),
        ] {
            assert_eq!(reads(content), lines, "{name}");
        }
    }

    #[test]
    fn the_caret_s_line_shows_its_source_styled_and_offsets_map_both_ways() {
        let deep = shown("    - Log (`host`, **epoch**) and ~~old~~.", Marks::HIDDEN);
        assert_eq!(deep.text, "Log (host, epoch) and old.");
        assert_eq!(deep.list, Some(ListMarker::Bullet));
        assert!(
            deep.styles
                .iter()
                .any(|(r, s)| *s == Style::Code && &deep.text[r.clone()] == "host")
        );
        assert!(
            deep.styles
                .iter()
                .any(|(r, s)| *s == Style::Strong && &deep.text[r.clone()] == "epoch")
        );
        assert!(
            deep.styles
                .iter()
                .any(|(r, s)| *s == Style::Strike && &deep.text[r.clone()] == "old")
        );

        let line = "x **bold** [a](/b.md)";
        let active = shown(line, Marks::ALL);
        assert_eq!(active.text, line);
        assert!(
            active
                .styles
                .iter()
                .any(|(r, s)| *s == Style::Strong && &line[r.clone()] == "bold")
        );
        let quiet = shown(line, Marks::HIDDEN);
        assert_eq!(quiet.text, "x bold a");
        assert_eq!(quiet.links, [(7..8, "/b.md".to_owned())]);
        assert_eq!(quiet.to_display(line.find("bold").unwrap()), 2);
        assert_eq!(quiet.to_source(2), line.find("bold").unwrap());
        assert_eq!(
            quiet.to_source(quiet.text.len()),
            line.len() - "](/b.md)".len()
        );
        let task = shown("- [ ] todo", Marks::HIDDEN);
        assert_eq!(task.task, Some((2..5, false)));
        assert_eq!(shown("## Title", Marks::ALL).heading, Some(2));
    }

    #[test]
    fn a_warning_after_a_broken_link_moves_what_follows_and_maps_to_no_source() {
        let line = "a [gone](g.md) b [x](x.md) c";
        for (links, text) in [
            (vec![0], "a gone ⚠ b x c"),
            (vec![1], "a gone b x ⚠ c"),
            (vec![0, 1], "a gone ⚠ b x ⚠ c"),
        ] {
            let mut quiet = shown(line, Marks::HIDDEN);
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

    #[test]
    fn github_callouts_parse_all_five_kinds_and_skip_nested_or_mid_quote() {
        let lines: Vec<String> = [
            "> [!NOTE]",
            "> First line.",
            ">",
            "> Second line.",
            "",
            "> [!tip]",
            "> Lowercase tip.",
            "",
            "> [!IMPORTANT]",
            "> [!WARNING]",
            "> [!CAUTION]",
            "",
            "> [!NOTE] trailing text",
            "> plain quote",
            "",
            "> > [!NOTE]",
            "> > nested quote",
            "",
            "> plain start",
            "> [!WARNING]",
            "",
            "```md",
            "> [!CAUTION]",
            "```",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let got = kinds(&lines);
        assert_eq!(
            got[0],
            LineKind::Callout {
                alert: Alert::Note,
                head: true
            }
        );
        assert_eq!(
            got[1],
            LineKind::Callout {
                alert: Alert::Note,
                head: false
            }
        );
        assert_eq!(
            got[2],
            LineKind::Callout {
                alert: Alert::Note,
                head: false
            }
        );
        assert_eq!(
            got[3],
            LineKind::Callout {
                alert: Alert::Note,
                head: false
            }
        );
        assert_eq!(
            got[5],
            LineKind::Callout {
                alert: Alert::Tip,
                head: true
            }
        );
        assert_eq!(
            got[8],
            LineKind::Callout {
                alert: Alert::Important,
                head: true
            }
        );
        assert_eq!(
            got[9],
            LineKind::Callout {
                alert: Alert::Important,
                head: false
            }
        );
        assert_eq!(got[12], LineKind::Text);
        assert_eq!(got[15], LineKind::Text);
        assert_eq!(got[18], LineKind::Text);
        assert_eq!(got[19], LineKind::Text);
        assert_eq!(got[22], LineKind::Code { lines: 21..24 });
        assert_eq!(parse_alert("[!WARNING]"), Some(Alert::Warning));
        assert_eq!(parse_alert("[!CAUTION]"), Some(Alert::Caution));
    }

    #[test]
    fn footnote_references_and_definitions_render_quietly_and_round_trip_offsets() {
        let numeric = "Alpha[^1] and beta[^12] plus `[^3]`.";
        let quiet = shown(numeric, Marks::HIDDEN);
        assert_eq!(quiet.text, "Alpha¹ and beta¹² plus [^3].");
        assert!(
            quiet
                .styles
                .iter()
                .any(|(r, s)| *s == Style::FootnoteSup && &quiet.text[r.clone()] == "¹")
        );
        assert!(
            quiet
                .styles
                .iter()
                .any(|(r, s)| *s == Style::FootnoteSup && &quiet.text[r.clone()] == "¹²")
        );
        for word in ["Alpha", "and", "beta", "plus"] {
            let src = numeric.find(word).unwrap();
            let disp = quiet.to_display(src);
            assert_eq!(&quiet.text[disp..disp + word.len()], word);
            assert_eq!(quiet.to_source(disp), src);
        }
        let active = shown(numeric, Marks::ALL);
        assert_eq!(active.text, numeric);
        assert!(
            active
                .styles
                .iter()
                .any(|(r, s)| *s == Style::FootnoteRef && &active.text[r.clone()] == "1")
        );

        let named = "See[^cache] and[^café].";
        let quiet_named = shown(named, Marks::HIDDEN);
        assert_eq!(quiet_named.text, "See[cache] and[café].");
        assert!(
            quiet_named
                .styles
                .iter()
                .any(|(r, s)| *s == Style::FootnoteRef && &quiet_named.text[r.clone()] == "[café]")
        );
        for word in ["See", "cache", "and", "café"] {
            let src = named.find(word).unwrap();
            let disp = quiet_named.to_display(src);
            assert_eq!(&quiet_named.text[disp..disp + word.len()], word);
            assert_eq!(quiet_named.to_source(disp), src);
        }

        let def = "[^café]: See **docs**[^2].";
        let quiet_def = shown(def, Marks::HIDDEN);
        assert!(quiet_def.footnote_def);
        assert_eq!(quiet_def.text, "café: See docs².");
        let src_see = def.find("See").unwrap();
        assert_eq!(quiet_def.to_source(quiet_def.to_display(src_see)), src_see);

        let hung_def = shown(
            def,
            Marks {
                block: BlockMarks::Hung,
                inline: InlineMarks::All,
            },
        );
        assert!(hung_def.footnote_def);
        assert_eq!(hung_def.text, "See **docs**[^2].");
        assert_eq!(
            hung_def.hung.as_ref().map(|h| &def[h.source.clone()]),
            Some("[^café]: ")
        );

        let bare = shown("[^1]:", Marks::HIDDEN);
        assert!(bare.footnote_def);
        assert_eq!(bare.text, "1:");

        assert_eq!(shown("Claim[^1][^2][^3].", Marks::HIDDEN).text, "Claim¹²³.");
        assert_eq!(
            shown("Claim[^alpha][^beta].", Marks::HIDDEN).text,
            "Claim[alpha][beta]."
        );
        assert_eq!(
            shown("Claim[^1][docs](https://example.com)", Marks::HIDDEN).text,
            "Claim¹docs"
        );
        assert_eq!(
            shown("Not[^1](https://example.com) and[^a][ref].", Marks::HIDDEN).text,
            "Not^1 and[^a][ref]."
        );
    }

    #[test]
    fn fence_lang_reads_first_token_before_whitespace_or_comma() {
        assert_eq!(fence_lang("```rust"), Some("rust"));
        assert_eq!(fence_lang("```ts title=\"app.ts\""), Some("ts"));
        assert_eq!(fence_lang("```rust,no_run"), Some("rust"));
        assert_eq!(fence_lang("~~~go"), Some("go"));
        assert_eq!(fence_lang("```"), None);
        assert_eq!(fence_lang("plain text"), None);
    }

    #[test]
    fn list_depths_step_one_per_indent_level_for_two_and_four_space_lists() {
        let lines: Vec<String> = [
            "- top",
            "  - two-mid",
            "    - two-deep",
            "  - back-mid",
            "paragraph resets",
            "1. ordered-top",
            "    - four-mid",
            "        - four-deep",
            "> - quoted-top",
            ">   - quoted-mid",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let k = kinds(&lines);
        assert_eq!(list_depths(&lines, &k), vec![0, 1, 2, 1, 0, 0, 1, 2, 0, 1]);
    }

    #[test]
    fn details_blocks_ignore_code_spans_indented_lines_and_unclosed_tags() {
        let with_code_span: Vec<String> = [
            "<details>",
            "<summary>Info</summary>",
            "Mention `</details>` inline.",
            "    </details>",
            "```html",
            "</details>",
            "```",
            "</details>",
            "After.",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let k = kinds(&with_code_span);
        assert_eq!(
            k[0],
            LineKind::Details {
                first: true,
                lines: 0..8
            }
        );
        assert_eq!(
            k[7],
            LineKind::Details {
                first: false,
                lines: 0..8
            }
        );
        assert_eq!(k[8], LineKind::Text);

        let unclosed: Vec<String> = ["<details>", "<details>", "Body", "More"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            kinds(&unclosed),
            vec![
                LineKind::Text,
                LineKind::Text,
                LineKind::Text,
                LineKind::Text
            ]
        );
    }

    #[test]
    fn inline_marks_near_reveals_only_touching_span_and_preserves_offsets() {
        let line = "Run `alpha`, **bold**, *em*, ~~old~~, [doc](a.md), and note[^1].";
        let near = |col: usize| {
            shown(
                line,
                Marks {
                    block: BlockMarks::Hidden,
                    inline: InlineMarks::Near(col),
                },
            )
        };
        assert_eq!(near(0).text, "Run alpha, bold, em, old, doc, and note¹.");
        let code_start = line.find("`alpha`").unwrap();
        let code_end = code_start + "`alpha`".len();
        assert_eq!(
            near(code_start - 1).text,
            "Run alpha, bold, em, old, doc, and note¹."
        );
        for col in [code_start, code_start + 2, code_end] {
            let s = near(col);
            assert_eq!(
                s.text, "Run `alpha`, bold, em, old, doc, and note¹.",
                "col {col}"
            );
            assert_eq!(s.to_source(s.to_display(col)), col);
        }
        assert_eq!(
            near(code_end + 1).text,
            "Run alpha, bold, em, old, doc, and note¹."
        );

        let bold_mid = line.find("bold").unwrap() + 1;
        assert_eq!(
            near(bold_mid).text,
            "Run alpha, **bold**, em, old, doc, and note¹."
        );
        let link_mid = line.find("doc").unwrap() + 1;
        assert_eq!(
            near(link_mid).text,
            "Run alpha, bold, em, old, [doc](a.md), and note¹."
        );
        let fn_start = line.find("[^1]").unwrap();
        assert_eq!(
            near(fn_start).text,
            "Run alpha, bold, em, old, doc, and note[^1]."
        );

        let nested = "See **outer `inner` end** and `other`.";
        let inner_mid = nested.find("inner").unwrap() + 1;
        let s = shown(
            nested,
            Marks {
                block: BlockMarks::Hidden,
                inline: InlineMarks::Near(inner_mid),
            },
        );
        assert_eq!(s.text, "See **outer `inner` end** and other.");

        assert_eq!(block_prefix_end("- [x] task"), 6);
        assert_eq!(block_prefix_end("## Heading"), 3);
        assert_eq!(block_prefix_end("> - item"), 4);
        assert_eq!(block_prefix_end("[^note]: body"), 9);
        assert_eq!(block_prefix_end("plain `code`"), 0);
    }
}
