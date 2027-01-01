use std::ops::Range;

use attn_ui::blocks::{Passage, PassageColumn, PassageLine, PassageLook, PassageMarker};
use pulldown_cmark::{CowStr, Event, LinkType, Parser, Tag, TagEnd};

/// How much stands before the first match, in characters: in lines that wrap, in a line that is
/// cut at its end, and in a table's cell.
const WRAPPED_LEAD: usize = 60;
const CUT_LEAD: usize = 24;
const CELL_LEAD: usize = 12;

/// The longest line to keep, in characters: past two lines of the list at its widest.
const LONGEST: usize = 400;

/// How far after a match another one still shows, in bytes: about two lines of a narrow list.
const IN_VIEW: usize = 160;

/// The part of `text`, a message in Markdown, that has the most words of `query` among its
/// `marks`: the first such part when several do, and the start of the message when none does.
pub(super) fn passage(text: &str, marks: &[Range<usize>], query: &str) -> Passage {
    let blocks = Reading::of(text, marks);
    let words = Words::of(query);
    let found = blocks.iter().map(|block| words.among(block.lines()));
    let at = first_with_most(found);
    let after = blocks.get(at + 1).and_then(Block::first_line);
    match blocks.into_iter().nth(at) {
        None => Passage::Prose(PassageLine::default()),
        Some(Block::Prose(line)) => Passage::Prose(words.in_view(&line, WRAPPED_LEAD)),
        Some(Block::Heading(line)) => Passage::Heading(words.in_view(&line, CUT_LEAD), after),
        Some(Block::Item(marker, line)) => {
            Passage::Item(marker, words.in_view(&line, WRAPPED_LEAD))
        }
        Some(Block::Code(code)) => code_found(&code, &words),
        Some(Block::Table(rows)) => row_found(&rows, &words),
    }
}

fn code_found(code: &PassageLine, words: &Words) -> Passage {
    let lines = lines_of(code);
    let at = first_with_most(lines.iter().map(|line| words.among([line])));
    let shown = lines.get(at..).unwrap_or_default();
    let shown = &shown[..shown.len().min(2)];
    let indent =
        |line: &PassageLine| line.text.len() - line.text.trim_start_matches([' ', '\t']).len();
    let common = shown.iter().map(indent).min().unwrap_or(0);
    let shown = shown.iter().map(|line| {
        let line = part(line, common..line.text.len());
        words.in_view(&line, CUT_LEAD)
    });
    Passage::Code(shown.collect())
}

fn row_found(rows: &[Vec<PassageLine>], words: &Words) -> Passage {
    let (head, body) = rows.split_first().map_or((&[][..], rows), |(h, b)| (h, b));
    let row = first_with_most(body.iter().map(|row| words.among(row)));
    let row = body.get(row).map_or(&[][..], Vec::as_slice);
    let searched = match words.among(row) {
        0 => head,
        _ => row,
    };
    let found = first_with_most(searched.iter().map(|cell| words.among([cell])));
    let columns = head.iter().enumerate().map(|(at, head)| PassageColumn {
        head: cut(head, 0),
        cell: match row.get(at) {
            Some(cell) if at == found => words.in_view(cell, CELL_LEAD),
            Some(cell) => cut(cell, 0),
            None => PassageLine::default(),
        },
    });
    Passage::Table {
        columns: columns.collect(),
        found,
    }
}

/// The place of the first set with the most words.
fn first_with_most(found: impl Iterator<Item = u64>) -> usize {
    let (mut most, mut first) = (0, 0);
    for (at, words) in found.enumerate() {
        if words.count_ones() > most {
            (most, first) = (words.count_ones(), at);
        }
    }
    first
}

/// The words of a search, whose places make a set of them: bit 0 is the first word.
struct Words(Vec<String>);

impl Words {
    fn of(query: &str) -> Words {
        let words = query.split(|c: char| !c.is_alphanumeric());
        let words = words.filter(|word| !word.is_empty());
        Words(words.map(str::to_lowercase).collect())
    }

    /// The word that found `said`, which the search may have matched in another form: the one
    /// with the same start for longest.
    fn that_found(&self, said: &str) -> u64 {
        let (mut longest, mut found) = (0, 0);
        for (at, word) in self.0.iter().enumerate() {
            let said = said.chars().flat_map(char::to_lowercase);
            let same = word.chars().zip(said).take_while(|(a, b)| a == b).count();
            if same > longest {
                (longest, found) = (same, at);
            }
        }
        1 << found.min(63)
    }

    fn marked(&self, line: &PassageLine, mark: &Range<usize>) -> u64 {
        let said = line.text[mark.clone()].split(|c: char| !c.is_alphanumeric());
        said.filter(|word| !word.is_empty())
            .fold(0, |found, word| found | self.that_found(word))
    }

    fn among<'a>(&self, lines: impl IntoIterator<Item = &'a PassageLine>) -> u64 {
        lines
            .into_iter()
            .flat_map(|line| line.marks.iter().map(move |mark| (line, mark)))
            .fold(0, |found, (line, mark)| found | self.marked(line, mark))
    }

    /// `line` from at most `lead` characters before the match with the most other words near it.
    fn in_view(&self, line: &PassageLine, lead: usize) -> PassageLine {
        let near = line.marks.iter().enumerate().map(|(at, first)| {
            let near = line.marks[at..].iter();
            near.take_while(|mark| mark.start <= first.start + IN_VIEW)
                .fold(0, |found, mark| found | self.marked(line, mark))
        });
        let Some(mark) = line.marks.get(first_with_most(near)) else {
            return cut(line, 0);
        };
        let before = &line.text[..mark.start];
        let from = match before.char_indices().rev().nth(lead) {
            None => 0,
            Some((at, _)) => before[at..].find(' ').map_or(at, |space| at + space + 1),
        };
        cut(line, from)
    }
}

/// `line` from the byte `from`, no longer than what can show.
fn cut(line: &PassageLine, from: usize) -> PassageLine {
    let mut ends = line.text[from..].char_indices();
    let end = ends
        .nth(LONGEST)
        .map_or(line.text.len(), |(at, _)| from + at);
    let shown = part(line, from..end);
    if from == 0 {
        return shown;
    }
    let ellipsis = "…";
    let moved = |at: Range<usize>| at.start + ellipsis.len()..at.end + ellipsis.len();
    PassageLine {
        text: format!("{ellipsis}{}", shown.text),
        looks: (shown.looks.into_iter())
            .map(|(at, look)| (moved(at), look))
            .collect(),
        marks: shown.marks.into_iter().map(moved).collect(),
    }
}

fn part(line: &PassageLine, at: Range<usize>) -> PassageLine {
    let inside = |of: &Range<usize>| {
        let clipped = of.start.max(at.start)..of.end.min(at.end);
        (clipped.start < clipped.end).then(|| clipped.start - at.start..clipped.end - at.start)
    };
    PassageLine {
        text: line.text[at.clone()].to_owned(),
        looks: (line.looks.iter())
            .filter_map(|(of, look)| Some((inside(of)?, *look)))
            .collect(),
        marks: overlapping(&line.marks, &at).filter_map(inside).collect(),
    }
}

/// Those of `marks`, which stand in order, that reach into `at`.
fn overlapping<'a>(
    marks: &'a [Range<usize>],
    at: &Range<usize>,
) -> impl Iterator<Item = &'a Range<usize>> {
    let (from, to) = (at.start, at.end);
    let first = marks.partition_point(|mark| mark.end <= from);
    marks[first..]
        .iter()
        .take_while(move |mark| mark.start < to)
}

/// The lines of `code` that are not blank.
fn lines_of(code: &PassageLine) -> Vec<PassageLine> {
    let mut from = 0;
    let lines = code.text.split_inclusive('\n').map(|line| {
        let at = from..from + line.trim_end().len();
        from += line.len();
        at
    });
    lines
        .filter(|at| !at.is_empty())
        .map(|at| part(code, at))
        .collect()
}

enum Block {
    Prose(PassageLine),
    Heading(PassageLine),
    Item(PassageMarker, PassageLine),
    Code(PassageLine),
    /// The cells of each row, the header first.
    Table(Vec<Vec<PassageLine>>),
}

impl Block {
    fn lines(&self) -> impl Iterator<Item = &PassageLine> {
        let (line, rows) = match self {
            Block::Prose(line)
            | Block::Heading(line)
            | Block::Item(_, line)
            | Block::Code(line) => (Some(line), None),
            Block::Table(rows) => (None, Some(rows)),
        };
        line.into_iter().chain(rows.into_iter().flatten().flatten())
    }

    fn first_line(&self) -> Option<PassageLine> {
        match self {
            Block::Code(code) => lines_of(code).first().map(|line| cut(line, 0)),
            _ => self.lines().next().map(|line| cut(line, 0)),
        }
    }
}

enum Kind {
    Prose,
    Heading,
    Item(PassageMarker),
    Code,
    Cell,
}

struct OpenLook {
    from: usize,
    look: PassageLook,
    address: Option<String>,
}

/// Reads Markdown into lines as they show, with the marks where they are then.
struct Reading<'a> {
    source: &'a str,
    marks: &'a [Range<usize>],
    blocks: Vec<Block>,
    kind: Option<Kind>,
    line: PassageLine,
    looks: Vec<OpenLook>,
    /// The number of the next item of each list around, when it has numbers.
    lists: Vec<Option<u64>>,
    marker: Option<PassageMarker>,
    rows: Vec<Vec<PassageLine>>,
    read_to: usize,
}

impl Reading<'_> {
    fn of(source: &str, marks: &[Range<usize>]) -> Vec<Block> {
        let mut reading = Reading {
            source,
            marks,
            blocks: Vec::new(),
            kind: None,
            line: PassageLine::default(),
            looks: Vec::new(),
            lists: Vec::new(),
            marker: None,
            rows: Vec::new(),
            read_to: 0,
        };
        let options = attn_ui::markdown::options();
        for (event, at) in Parser::new_ext(source, options).into_offset_iter() {
            reading.read(event, at);
        }
        reading.close();
        reading.blocks
    }

    fn read(&mut self, event: Event<'_>, at: Range<usize>) {
        match event {
            Event::Text(said) => self.say(&said, at),
            Event::Code(said) => {
                self.begin(PassageLook::Code, None);
                self.say(&said, at);
                self.end_look();
            }
            Event::InlineHtml(html) if html.get(..3).is_some_and(is_line_break) => {
                self.say(" ", at);
            }
            Event::InlineHtml(html) => {
                for shown in attn_ui::markdown::outside_drawn_tags(&html) {
                    self.say(&html[shown.clone()], within(&at, shown));
                }
            }
            Event::Html(html) => {
                for shown in attn_ui::markdown::outside_drawn_tags(&html) {
                    self.say(html[shown.clone()].trim(), within(&at, shown));
                    self.say(" ", at.clone());
                }
            }
            Event::SoftBreak | Event::HardBreak => self.say(" ", at),
            Event::TaskListMarker(done) => self.marker = Some(PassageMarker::Task { done }),
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag, at),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let address =
            |kind: LinkType, url: CowStr<'_>| (kind == LinkType::Inline).then(|| url.into_string());
        match tag {
            Tag::Strong => return self.begin(PassageLook::Strong, None),
            Tag::Emphasis => return self.begin(PassageLook::Emphasis, None),
            Tag::Strikethrough => return self.begin(PassageLook::Struck, None),
            Tag::Link {
                link_type,
                dest_url,
                ..
            }
            | Tag::Image {
                link_type,
                dest_url,
                ..
            } => return self.begin(PassageLook::Link, address(link_type, dest_url)),
            _ => self.close(),
        }
        match tag {
            Tag::Heading { .. } => self.kind = Some(Kind::Heading),
            Tag::CodeBlock(_) => self.kind = Some(Kind::Code),
            Tag::List(first) => self.lists.push(first),
            Tag::Item => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(next)) => {
                        *next += 1;
                        PassageMarker::Number(*next - 1)
                    }
                    _ => PassageMarker::Bullet,
                });
            }
            Tag::TableHead | Tag::TableRow => self.rows.push(Vec::new()),
            Tag::TableCell => self.kind = Some(Kind::Cell),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, at: Range<usize>) {
        match tag {
            TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough => {
                self.end_look();
            }
            TagEnd::Link | TagEnd::Image => self.end_link(at.end),
            TagEnd::TableCell => {
                let cell = self.take_line();
                self.kind = None;
                if let Some(row) = self.rows.last_mut() {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                let rows = std::mem::take(&mut self.rows);
                self.blocks.push(Block::Table(rows));
            }
            TagEnd::List(_) => {
                self.close();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.close();
                self.marker = None;
            }
            _ => self.close(),
        }
    }

    fn begin(&mut self, look: PassageLook, address: Option<String>) {
        self.looks.push(OpenLook {
            from: self.line.text.len(),
            look,
            address,
        });
    }

    fn end_look(&mut self) -> Option<OpenLook> {
        let ended = self.looks.pop()?;
        let at = ended.from..self.line.text.len();
        if !at.is_empty() {
            self.line.looks.push((at, ended.look));
        }
        Some(ended)
    }

    /// Ends a link, and shows where it goes when only that has words of the search.
    fn end_link(&mut self, end: usize) {
        let Some(link) = self.end_look() else {
            return;
        };
        let words_found = (self.line.marks.last()).is_some_and(|mark| mark.end > link.from);
        let Some(address) = link.address.filter(|_| !words_found) else {
            return;
        };
        let Some(offset) = self.source[self.read_to..end].find(&address) else {
            return;
        };
        let at = self.read_to + offset..self.read_to + offset + address.len();
        let Some(first) = overlapping(self.marks, &at).next() else {
            return;
        };
        let scheme = address.find("://").map_or(0, |scheme| scheme + 3);
        let hidden = match first.start < at.start + scheme {
            true => 0,
            false => scheme,
        };
        self.say(" ", at.start..at.start);
        self.begin(PassageLook::Address, None);
        self.say(&address[hidden..], at.start + hidden..at.end);
        self.end_look();
    }

    /// Adds `said`, which stands at `at` in the source, maybe written in another way there.
    fn say(&mut self, said: &str, at: Range<usize>) {
        self.read_to = at.end;
        if self.line.text.is_empty() && said.trim().is_empty() && !self.is_code() {
            return;
        }
        if self.kind.is_none() {
            self.kind = Some(self.marker.take().map_or(Kind::Prose, Kind::Item));
        }
        let from = self.line.text.len();
        if self.source[at.clone()] == *said {
            let marks = overlapping(self.marks, &at).map(|mark| {
                let (start, end) = (mark.start.max(at.start), mark.end.min(at.end));
                from + start - at.start..from + end - at.start
            });
            self.line.marks.extend(marks);
        } else {
            self.line.marks.extend(self.marks_of(said, at, from));
        }
        self.line.text.push_str(said);
    }

    /// The marks over `said`, whose characters stand in order among others at `at` in the source.
    fn marks_of(&self, said: &str, at: Range<usize>, from: usize) -> Vec<Range<usize>> {
        let mut marks: Vec<Range<usize>> = Vec::new();
        let mut read = at.start;
        for (place, c) in said.char_indices() {
            let written = self.source[read..at.end].char_indices();
            let same = |s: char| s == c || c == ' ' && s == '\n';
            let Some((offset, s)) = written.into_iter().find(|(_, s)| same(*s)) else {
                continue;
            };
            let char_at = read + offset..read + offset + s.len_utf8();
            read = char_at.end;
            if overlapping(self.marks, &char_at).next().is_none() {
                continue;
            }
            let shown = from + place..from + place + c.len_utf8();
            match marks.last_mut() {
                Some(mark) if mark.end == shown.start => mark.end = shown.end,
                _ => marks.push(shown),
            }
        }
        marks
    }

    fn is_code(&self) -> bool {
        matches!(self.kind, Some(Kind::Code))
    }

    fn take_line(&mut self) -> PassageLine {
        self.looks.clear();
        let line = std::mem::take(&mut self.line);
        let mut line = part(&line, 0..line.text.trim_end().len());
        line.marks = super::joined(&line.text, line.marks);
        line
    }

    fn close(&mut self) {
        let Some(kind) = self.kind.take() else {
            return;
        };
        let line = self.take_line();
        if line.text.is_empty() {
            return;
        }
        self.blocks.push(match kind {
            Kind::Prose | Kind::Cell => Block::Prose(line),
            Kind::Heading => Block::Heading(line),
            Kind::Item(marker) => Block::Item(marker, line),
            Kind::Code => Block::Code(line),
        });
    }
}

fn is_line_break(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("<br")
}

fn within(at: &Range<usize>, part: Range<usize>) -> Range<usize> {
    at.start + part.start..at.start + part.end
}
