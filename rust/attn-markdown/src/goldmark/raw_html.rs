use super::ast::{Kind, NodeId};
use super::parser::Context;
use super::text::{BlockReader, Segment};
use super::util::index_of;

pub(super) fn parse_raw_html(
    _: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    let (line, _) = block.peek_line()?;
    let letter = |i: usize| line.get(i).is_some_and(u8::is_ascii_alphanumeric);
    let segments = if letter(1) || (line.get(1) == Some(&b'/') && letter(2)) {
        parse_tag(block)
    } else if line.starts_with(b"<!--") {
        parse_comment(block)
    } else if line.starts_with(b"<?") {
        parse_until(block, 0, b"?>")
    } else if line.get(1) == Some(&b'!') && line.get(2).is_some_and(u8::is_ascii_uppercase) {
        parse_until(block, 0, b">")
    } else if line.starts_with(b"<![CDATA[") {
        parse_until(block, 0, b"]]>")
    } else {
        None
    }?;
    Some(pc.tree.add(Kind::RawHtml { segments }))
}

fn parse_comment(block: &mut BlockReader) -> Option<Vec<Segment>> {
    let (line, segment) = block.peek_line()?;
    for empty in [&b"<!-->"[..], b"<!--->"] {
        if line.starts_with(empty) {
            let length = empty.len() as isize;
            block.advance(length);
            return Some(vec![segment.with_stop(segment.start + length)]);
        }
    }
    parse_until(block, b"<!--".len(), b"-->")
}

fn parse_until(block: &mut BlockReader, mut skip: usize, closer: &[u8]) -> Option<Vec<Segment>> {
    let (saved_line, saved) = block.position();
    let mut segments = Vec::new();
    while let Some((line, segment)) = block.peek_line() {
        if let Some(index) = index_of(&line[skip..], closer) {
            let end = (skip + index + closer.len()) as isize;
            segments.push(segment.with_stop(segment.start + end));
            block.advance(end);
            return Some(segments);
        }
        skip = 0;
        segments.push(segment);
        block.advance_line();
    }
    block.set_position(saved_line, saved);
    None
}

fn parse_tag(block: &mut BlockReader) -> Option<Vec<Segment>> {
    let (start_line, start) = block.position();
    let matched = TagScanner::new(block).tag();
    block.set_position(start_line, start);
    block.advance(matched?);
    let (end_line, end) = block.position();
    block.set_position(start_line, start);
    let mut segments = Vec::new();
    while let Some((_, segment)) = block.peek_line() {
        let (line, _) = block.position();
        if line == end_line {
            segments.push(Segment::new(segment.start, end.start));
            block.advance(end.start - segment.start);
            break;
        }
        segments.push(Segment::new(segment.start, segment.stop));
        block.advance_line();
    }
    Some(segments)
}

struct TagScanner<'r, 'a> {
    block: &'r mut BlockReader<'a>,
    current: Option<char>,
    read: isize,
}

type Mark = ((isize, Segment), Option<char>, isize);

impl<'r, 'a> TagScanner<'r, 'a> {
    fn new(block: &'r mut BlockReader<'a>) -> Self {
        let current = block.read_rune();
        Self {
            block,
            current,
            read: 0,
        }
    }

    fn mark(&self) -> Mark {
        (self.block.position(), self.current, self.read)
    }

    fn rewind(&mut self, ((line, pos), current, read): Mark) {
        self.block.set_position(line, pos);
        self.current = current;
        self.read = read;
    }

    fn eat(&mut self, accepts: impl Fn(char) -> bool) -> bool {
        match self.current {
            Some(c) if accepts(c) => {
                self.read += c.len_utf8() as isize;
                self.current = self.block.read_rune();
                true
            }
            _ => false,
        }
    }

    fn eat_all(&mut self, accepts: impl Fn(char) -> bool) -> bool {
        let start = self.read;
        while self.eat(&accepts) {}
        self.read > start
    }

    fn tag(mut self) -> Option<isize> {
        self.eat(|c| c == '<');
        let closing = self.eat(|c| c == '/');
        if !self.eat(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        self.eat_all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !closing {
            while self.attribute() {}
        }
        loop {
            if self.eat(|c| matches!(c, ' ' | '\t' | '\n')) {
                continue;
            }
            let mark = self.mark();
            if !(self.eat(|c| c == '\r') && self.eat(|c| c == '\n')) {
                self.rewind(mark);
                break;
            }
        }
        if !closing {
            self.eat(|c| c == '/');
        }
        self.eat(|c| c == '>').then_some(self.read)
    }

    fn attribute(&mut self) -> bool {
        let space = |c| matches!(c, '\r' | '\n' | ' ' | '\t');
        let before = self.mark();
        if !(self.eat_all(space) && self.eat(|c| c.is_ascii_alphabetic() || matches!(c, '_' | ':')))
        {
            self.rewind(before);
            return false;
        }
        self.eat_all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-'));
        let name_only = self.mark();
        self.eat_all(space);
        if self.eat(|c| c == '=') {
            self.eat_all(space);
            if self.value() {
                return true;
            }
        }
        self.rewind(name_only);
        true
    }

    fn value(&mut self) -> bool {
        if self.eat_all(|c| c > '\x20' && !matches!(c, '"' | '\'' | '=' | '<' | '>' | '`')) {
            return true;
        }
        ['\'', '"'].into_iter().any(|quote| {
            self.eat(|c| c == quote) && {
                self.eat_all(|c| c != quote);
                self.eat(|c| c == quote)
            }
        })
    }
}
