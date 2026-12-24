use std::borrow::Cow;

use super::util::{
    RUNE_ERROR, decode_rune, is_blank, is_punct, is_space, rune_start, sub, tab_width,
};
use super::util::{trim_left_space_length, trim_right_space_length};

const INVALID: isize = -1;
pub(super) const EOF: u8 = 0xff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: isize,
    pub stop: isize,
    pub(super) padding: isize,
    pub(super) force_newline: bool,
}

impl Segment {
    pub(crate) fn new(start: isize, stop: isize) -> Self {
        Self::with_padding(start, stop, 0)
    }

    pub(super) fn with_padding(start: isize, stop: isize, padding: isize) -> Self {
        Self {
            start,
            stop,
            padding,
            force_newline: false,
        }
    }

    pub fn value<'a>(&self, source: &'a [u8]) -> Cow<'a, [u8]> {
        let text = sub(source, self.start, self.stop);
        let lacks_newline =
            |last: Option<&u8>| self.force_newline && last.is_some_and(|&b| b != b'\n');
        if self.padding == 0 {
            if !lacks_newline(text.last()) {
                return Cow::Borrowed(text);
            }
            return Cow::Owned([text, b"\n"].concat());
        }
        let mut out = vec![b' '; self.padding as usize];
        out.extend_from_slice(text);
        if lacks_newline(out.last()) {
            out.push(b'\n');
        }
        Cow::Owned(out)
    }

    /// The value in a source that is text.
    pub fn text(&self, source: &[u8]) -> String {
        String::from_utf8_lossy(&self.value(source)).into_owned()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.start >= self.stop && self.padding == 0
    }

    pub(super) fn between(&self, other: Segment) -> Segment {
        assert_eq!(self.stop, other.stop, "invalid state");
        Self::with_padding(self.start, other.start, self.padding - other.padding)
    }

    pub(super) fn trim_right_space(&self, source: &[u8]) -> Segment {
        let text = sub(source, self.start, self.stop);
        let trimmed = trim_right_space_length(text);
        if trimmed == text.len() as isize {
            return Self::new(self.start, self.start);
        }
        Self::with_padding(self.start, self.stop - trimmed, self.padding)
    }

    pub(super) fn trim_left_space(&self, source: &[u8]) -> Segment {
        let trimmed = trim_left_space_length(sub(source, self.start, self.stop));
        Self::new(self.start + trimmed, self.stop)
    }

    pub(super) fn trim_left_space_width(&self, width: isize, source: &[u8]) -> Segment {
        let from_padding = width.min(self.padding);
        let mut padding = self.padding - from_padding;
        let mut width = width - from_padding;
        if width == 0 {
            return Self::with_padding(self.start, self.stop, padding);
        }
        let mut start = self.start;
        for &byte in sub(source, self.start, self.stop) {
            if start >= self.stop - 1 || width <= 0 {
                break;
            }
            match byte {
                b' ' => width -= 1,
                b'\t' => width -= 4,
                _ => break,
            }
            start += 1;
        }
        if width < 0 {
            padding = -width;
        }
        Self::with_padding(start, self.stop, padding)
    }

    pub(super) fn with_start(&self, start: isize) -> Segment {
        Self::with_padding(start, self.stop, self.padding)
    }

    pub(super) fn with_stop(&self, stop: isize) -> Segment {
        Self::with_padding(self.start, stop, self.padding)
    }
}

fn line_offset(source: &[u8], head: isize, pos: Segment) -> isize {
    let mut width = 0;
    for i in head..pos.start {
        if source[i as usize] == b'\t' {
            width += tab_width(width);
        } else {
            width += 1;
        }
    }
    width - pos.padding
}

fn line_end(source: &[u8], start: isize) -> Option<isize> {
    source[start as usize..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| start + i as isize)
}

pub(super) struct Reader<'a> {
    pub(super) source: &'a [u8],
    line: isize,
    peeked: Option<Cow<'a, [u8]>>,
    pos: Segment,
    head: isize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(source: &'a [u8]) -> Self {
        let mut reader = Self {
            source,
            line: -1,
            peeked: None,
            pos: Segment::new(0, 0),
            head: 0,
        };
        reader.advance_line();
        reader
    }

    fn source_length(&self) -> isize {
        self.source.len() as isize
    }

    pub(super) fn peek_line(&mut self) -> Option<(Cow<'a, [u8]>, Segment)> {
        if self.pos.start < 0 || self.pos.start >= self.source_length() {
            return None;
        }
        let pos = self.pos;
        let source = self.source;
        let line = self.peeked.get_or_insert_with(|| pos.value(source));
        Some((line.clone(), pos))
    }

    pub(super) fn line_offset(&self) -> isize {
        line_offset(self.source, self.head, self.pos)
    }

    pub(super) fn advance(&mut self, mut n: isize) {
        let peeked = self.peeked.take().map_or(0, |line| line.len() as isize);
        if n < peeked && self.pos.padding == 0 {
            self.pos.start += n;
            return;
        }
        while n > 0 && self.pos.start < self.source_length() {
            n -= 1;
            if self.pos.padding != 0 {
                self.pos.padding -= 1;
            } else if self.source[self.pos.start as usize] == b'\n' {
                self.advance_line();
            } else {
                self.pos.start += 1;
            }
        }
    }

    pub(super) fn advance_and_set_padding(&mut self, n: isize, padding: isize) {
        self.advance(n);
        if padding > self.pos.padding {
            self.pos.padding = padding;
        }
    }

    pub(super) fn advance_to_eol(&mut self) {
        if self.pos.start >= self.source_length() {
            return;
        }
        if let Some(peeked) = self.peeked.take() {
            self.pos.start += peeked.len() as isize - self.pos.padding - 1;
        }
        self.pos.start = line_end(self.source, self.pos.start).unwrap_or(self.source_length());
        self.pos.padding = 0;
    }

    pub(super) fn advance_line(&mut self) {
        self.peeked = None;
        self.pos.start = self.pos.stop;
        self.head = self.pos.start;
        if self.pos.start < 0 || self.pos.start >= self.source_length() {
            return;
        }
        self.pos.stop =
            line_end(self.source, self.pos.start).map_or(self.source_length(), |end| end + 1);
        self.line += 1;
        self.pos.padding = 0;
    }

    pub(super) fn position(&self) -> (isize, Segment) {
        (self.line, self.pos)
    }

    pub(super) fn set_position(&mut self, line: isize, pos: Segment) {
        self.line = line;
        self.pos = pos;
    }

    pub(super) fn skip_blank_lines(&mut self) -> bool {
        while let Some((line, _)) = self.peek_line() {
            if !is_blank(&line) {
                return true;
            }
            self.advance_line();
        }
        false
    }
}

pub(super) struct BlockReader<'a> {
    pub(super) source: &'a [u8],
    segments: Vec<Segment>,
    line: isize,
    pos: Segment,
    last: isize,
}

impl<'a> BlockReader<'a> {
    pub(super) fn new(source: &'a [u8], segments: Vec<Segment>) -> Self {
        let mut reader = Self {
            source,
            last: segments.last().map_or(0, |last| last.stop),
            segments,
            line: -1,
            pos: Segment::new(-1, -1),
        };
        reader.advance_line();
        reader
    }

    fn segment_count(&self) -> isize {
        self.segments.len() as isize
    }

    fn at_end(&self) -> bool {
        self.line >= self.segment_count() || self.pos.start < 0 || self.pos.start >= self.last
    }

    pub(super) fn value(&self, seg: Segment) -> Vec<u8> {
        let mut line = self
            .segments
            .iter()
            .rposition(|s| seg.start >= s.start)
            .expect("segment starts before the block");
        let mut out = Vec::new();
        let mut from = seg.start;
        while line < self.segments.len() {
            let s = self.segments[line];
            if from < 0 {
                from = s.start;
            }
            out.resize(out.len() + s.padding as usize, b' ');
            let to = seg.stop.min(s.stop);
            if from < to {
                out.extend_from_slice(sub(self.source, from, to));
            }
            from = -1;
            if s.stop > seg.stop {
                break;
            }
            line += 1;
        }
        out
    }

    pub(super) fn preceding_character(&self) -> char {
        if self.pos.padding != 0 {
            return ' ';
        }
        let Some(first) = self.segments.first() else {
            return '\n';
        };
        if self.line == 0 && self.pos.start <= first.start {
            return '\n';
        }
        let mut i = self.pos.start - 1;
        while i >= 0 && i < self.source.len() as isize && !rune_start(self.source[i as usize]) {
            i -= 1;
        }
        if i < 0 || i >= self.source.len() as isize {
            return '\n';
        }
        decode_rune(&self.source[i as usize..]).0
    }

    pub(super) fn peek(&self) -> u8 {
        if self.at_end() {
            EOF
        } else if self.pos.padding != 0 {
            b' '
        } else {
            self.source[self.pos.start as usize]
        }
    }

    pub(super) fn peek_line(&self) -> Option<(Cow<'a, [u8]>, Segment)> {
        (!self.at_end()).then(|| (self.pos.value(self.source), self.pos))
    }

    pub(super) fn advance(&mut self, mut n: isize) {
        if n < self.pos.stop - self.pos.start && self.pos.padding == 0 {
            self.pos.start += n;
            return;
        }
        while n > 0 {
            n -= 1;
            if self.pos.padding != 0 {
                self.pos.padding -= 1;
            } else if self.pos.start >= self.pos.stop - 1 && self.pos.stop < self.last {
                self.advance_line();
            } else {
                self.pos.start += 1;
            }
        }
    }

    pub(super) fn advance_line(&mut self) {
        self.set_position(self.line + 1, Segment::new(INVALID, INVALID));
    }

    pub(super) fn position(&self) -> (isize, Segment) {
        (self.line, self.pos)
    }

    pub(super) fn set_position(&mut self, line: isize, pos: Segment) {
        self.line = line;
        if pos.start != INVALID {
            self.pos = pos;
        } else if line < self.segment_count() {
            self.pos = self.segments[line as usize];
        }
    }

    pub(super) fn skip_spaces(&mut self) -> usize {
        let mut skipped = 0;
        while let Some((line, _)) = self.peek_line() {
            for &byte in line.iter() {
                if !is_space(byte) {
                    return skipped;
                }
                skipped += 1;
                self.advance(1);
            }
        }
        skipped
    }

    pub(super) fn read_rune(&mut self) -> Option<char> {
        let (line, _) = self.peek_line()?;
        let (rune, size) = decode_rune(&line);
        if rune == RUNE_ERROR {
            return None;
        }
        self.advance(size as isize);
        Some(rune)
    }

    pub(super) fn find_closure(&mut self, opener: u8, closer: u8) -> Option<Vec<Segment>> {
        let mut found = Vec::new();
        loop {
            let (line, segment) = self.peek_line()?;
            let mut i = 0;
            while i < line.len() {
                let byte = line[i];
                if byte == b'\\' && i + 1 < line.len() && is_punct(line[i + 1]) {
                    i += 2;
                    continue;
                }
                if byte == closer {
                    found.push(segment.with_stop(segment.start + i as isize - segment.padding));
                    self.advance(i as isize + 1);
                    return Some(found);
                }
                if byte == opener {
                    return None;
                }
                i += 1;
            }
            self.advance_line();
            found.push(segment);
        }
    }

    pub(super) fn values(&self, segments: &[Segment]) -> Vec<u8> {
        segments.iter().flat_map(|&s| self.value(s)).collect()
    }
}
