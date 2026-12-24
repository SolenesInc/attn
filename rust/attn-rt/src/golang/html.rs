//! The tokenizer of golang.org/x/net/html, as far as attn needs it: where each token is, and what a tag holds.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    StartTag,
    EndTag,
    SelfClosingTag,
    Comment,
    Doctype,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: Vec<u8>,
    pub attributes: Vec<Attribute>,
    pub closes_itself: bool,
}

pub struct Tokenizer<'a> {
    page: &'a [u8],
    raw: Range<usize>,
    data: Range<usize>,
    ended: bool,
    attributes: Vec<(Range<usize>, Range<usize>)>,
    /// The element whose content is not markup, while the tokenizer is about to read that content.
    raw_tag: Vec<u8>,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\r' | b'\t' | 0x0c)
}

fn ends_name(byte: u8) -> bool {
    is_space(byte) || matches!(byte, b'/' | b'>')
}

const RAW_ELEMENTS: [&[u8]; 10] = [
    b"iframe",
    b"noembed",
    b"noframes",
    b"noscript",
    b"plaintext",
    b"script",
    b"style",
    b"textarea",
    b"title",
    b"xmp",
];

enum Script {
    Data,
    EscapeStart,
    Escaped { dashes: usize },
    DoubleEscaped { dashes: usize },
}

impl<'a> Tokenizer<'a> {
    pub fn new(page: &'a [u8]) -> Tokenizer<'a> {
        Tokenizer {
            page,
            raw: 0..0,
            data: 0..0,
            ended: false,
            attributes: Vec::new(),
            raw_tag: Vec::new(),
        }
    }

    /// The next token, or nothing at the end of the page and for a tag that the page ends in.
    pub fn next_token(&mut self) -> Option<Kind> {
        self.raw.start = self.raw.end;
        self.data = self.raw.end..self.raw.end;
        if self.ended {
            return None;
        }
        if !self.raw_tag.is_empty() {
            if self.raw_tag == b"plaintext" {
                while self.read().is_some() {}
            } else {
                self.read_raw_text();
            }
            if self.raw.end > self.raw.start {
                return Some(Kind::Text);
            }
        }
        self.read_markup().unwrap_or_else(|| {
            let has_text = self.raw.start < self.raw.end;
            has_text.then_some(Kind::Text)
        })
    }

    pub fn raw(&self) -> &'a [u8] {
        &self.page[self.raw.clone()]
    }

    /// What the tag holds that `next_token` has just read.
    pub fn tag(&self, kind: Kind) -> Tag {
        let attributes = self.attributes.iter().map(|(key, value)| Attribute {
            key: lower(&without_nul(&self.page[key.clone()])),
            value: unescape_attribute(&with_newlines(without_nul(&self.page[value.clone()]))),
        });
        Tag {
            name: lower(&without_nul(&self.page[self.data.clone()])),
            attributes: attributes.collect(),
            closes_itself: kind == Kind::SelfClosingTag,
        }
    }

    fn read(&mut self) -> Option<u8> {
        let byte = self.page.get(self.raw.end).copied();
        match byte {
            Some(_) => self.raw.end += 1,
            None => self.ended = true,
        }
        byte
    }

    fn unread(&mut self) {
        self.raw.end -= 1;
    }

    /// Nothing at the end of the page, where what is left is text. A tag that the page ends in is no token at all.
    fn read_markup(&mut self) -> Option<Option<Kind>> {
        loop {
            if self.read()? != b'<' {
                continue;
            }
            let after = self.read()?;
            if !(after.is_ascii_alphabetic() || matches!(after, b'/' | b'!' | b'?')) {
                self.unread();
                continue;
            }
            let opened = self.raw.end - 2;
            if self.raw.start < opened {
                self.raw.end = opened;
                return Some(Some(Kind::Text));
            }
            return Some(match after {
                b'!' => Some(self.read_declaration()),
                b'?' => {
                    self.unread();
                    self.read_until_close();
                    Some(Kind::Comment)
                }
                b'/' => {
                    let first = self.read()?;
                    if first == b'>' {
                        return Some(Some(Kind::Comment));
                    }
                    if first.is_ascii_alphabetic() {
                        self.read_tag();
                        (!self.ended).then_some(Kind::EndTag)
                    } else {
                        self.unread();
                        self.read_until_close();
                        Some(Kind::Comment)
                    }
                }
                _ => self.read_start_tag(),
            });
        }
    }

    fn read_until_close(&mut self) {
        while self.read().is_some_and(|byte| byte != b'>') {}
    }

    fn read_declaration(&mut self) -> Kind {
        let begins = self.raw.end;
        for _ in 0..2 {
            if self.read().is_none() {
                return Kind::Comment;
            }
        }
        if self.page[begins..].starts_with(b"--") {
            self.read_comment();
            return Kind::Comment;
        }
        self.raw.end = begins;
        let word = b"DOCTYPE";
        let named = self.page.get(begins..begins + word.len());
        let is_doctype = named.is_some_and(|named| named.eq_ignore_ascii_case(word));
        if is_doctype {
            self.raw.end += word.len();
        }
        self.read_until_close();
        if is_doctype {
            Kind::Doctype
        } else {
            Kind::Comment
        }
    }

    fn read_comment(&mut self) -> Option<()> {
        let (mut dashes, mut beginning) = (0, true);
        loop {
            match self.read()? {
                b'-' => {
                    dashes += 1;
                    continue;
                }
                b'>' if dashes >= 2 || beginning => return Some(()),
                b'!' if dashes >= 2 => match self.read()? {
                    b'>' => return Some(()),
                    b'-' => {
                        dashes = 1;
                        beginning = false;
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }
            dashes = 0;
            beginning = false;
        }
    }

    fn read_start_tag(&mut self) -> Option<Kind> {
        self.read_tag();
        if self.ended {
            return None;
        }
        let name = lower(&self.page[self.data.clone()]);
        if RAW_ELEMENTS.contains(&&name[..]) {
            self.raw_tag = name;
        }
        let slash = self.raw.end - 2;
        let ends_value = self
            .attributes
            .last()
            .is_some_and(|(_, value)| value.end == slash + 1);
        if self.page[slash] == b'/' && !ends_value {
            return Some(Kind::SelfClosingTag);
        }
        Some(Kind::StartTag)
    }

    fn read_tag(&mut self) -> Option<()> {
        self.attributes.clear();
        let mut seen = HashSet::new();
        self.read_tag_name();
        self.skip_space()?;
        while self.read()? != b'>' {
            self.unread();
            let key = self.read_key();
            let value = self.read_value();
            if !key.is_empty() && seen.insert(lower(&self.page[key.clone()])) {
                self.attributes.push((key, value));
            }
            self.skip_space()?;
        }
        Some(())
    }

    fn skip_space(&mut self) -> Option<()> {
        if self.ended {
            return None;
        }
        while is_space(self.read()?) {}
        self.unread();
        Some(())
    }

    fn read_tag_name(&mut self) {
        self.data.start = self.raw.end - 1;
        while let Some(byte) = self.read() {
            if ends_name(byte) {
                self.unread();
                break;
            }
        }
        self.data.end = self.raw.end;
    }

    fn read_key(&mut self) -> Range<usize> {
        let start = self.raw.end;
        while let Some(byte) = self.read() {
            let is_equals = byte == b'=' && self.raw.end != start + 1;
            if is_equals || ends_name(byte) {
                self.unread();
                break;
            }
        }
        start..self.raw.end
    }

    fn read_value(&mut self) -> Range<usize> {
        let none = self.raw.end..self.raw.end;
        self.try_value().unwrap_or(none)
    }

    fn try_value(&mut self) -> Option<Range<usize>> {
        self.skip_space()?;
        match self.read()? {
            b'=' => {}
            b'/' => return None,
            _ => {
                self.unread();
                return None;
            }
        }
        self.skip_space()?;
        let quote = self.read()?;
        match quote {
            b'>' => {
                self.unread();
                None
            }
            b'\'' | b'"' => {
                let start = self.raw.end;
                while let Some(byte) = self.read() {
                    if byte == quote {
                        return Some(start..self.raw.end - 1);
                    }
                }
                Some(start..self.raw.end)
            }
            _ => {
                let start = self.raw.end - 1;
                while let Some(byte) = self.read() {
                    if is_space(byte) || byte == b'>' {
                        self.unread();
                        break;
                    }
                }
                Some(start..self.raw.end)
            }
        }
    }

    fn read_raw_text(&mut self) {
        if self.raw_tag == b"script" {
            self.read_script();
        } else {
            self.read_until_raw_end_tag();
        }
        self.raw_tag.clear();
    }

    fn read_until_raw_end_tag(&mut self) -> Option<()> {
        loop {
            if self.read()? != b'<' {
                continue;
            }
            if self.read()? != b'/' {
                self.unread();
                continue;
            }
            if self.at_raw_end_tag()? {
                return Some(());
            }
        }
    }

    /// After "</": whether the element's name and the end of a name follow. Then the end tag is left for the next token.
    fn at_raw_end_tag(&mut self) -> Option<bool> {
        for at in 0..self.raw_tag.len() {
            if self.read()?.to_ascii_lowercase() != self.raw_tag[at] {
                self.unread();
                return Some(false);
            }
        }
        if ends_name(self.read()?) {
            self.raw.end -= 3 + self.raw_tag.len();
            return Some(true);
        }
        self.unread();
        Some(false)
    }

    fn read_script(&mut self) -> Option<()> {
        let mut state = Script::Data;
        loop {
            state = match state {
                Script::Data => match self.read()? {
                    b'<' => match self.read()? {
                        b'/' if self.at_raw_end_tag()? => return Some(()),
                        b'/' => Script::Data,
                        b'!' => Script::EscapeStart,
                        _ => {
                            self.unread();
                            Script::Data
                        }
                    },
                    _ => Script::Data,
                },
                Script::EscapeStart => {
                    let mut dashes = 0;
                    while dashes < 2 && self.read()? == b'-' {
                        dashes += 1;
                    }
                    if dashes == 2 {
                        Script::Escaped { dashes }
                    } else {
                        self.unread();
                        Script::Data
                    }
                }
                Script::Escaped { dashes } => match self.read()? {
                    b'-' => Script::Escaped { dashes: dashes + 1 },
                    b'>' if dashes >= 2 => Script::Data,
                    b'<' => match self.read()? {
                        b'/' if self.at_raw_end_tag()? => return Some(()),
                        b'/' => Script::Escaped { dashes: 0 },
                        byte => {
                            self.unread();
                            if byte.is_ascii_alphabetic() && self.at_nested_script()? {
                                Script::DoubleEscaped { dashes: 0 }
                            } else {
                                Script::Escaped { dashes: 0 }
                            }
                        }
                    },
                    _ => Script::Escaped { dashes: 0 },
                },
                Script::DoubleEscaped { dashes } => match self.read()? {
                    b'-' => Script::DoubleEscaped { dashes: dashes + 1 },
                    b'>' if dashes >= 2 => Script::Data,
                    b'<' => {
                        if self.read()? != b'/' {
                            self.unread();
                            Script::DoubleEscaped { dashes: 0 }
                        } else if self.at_raw_end_tag()? {
                            self.raw.end += b"</script>".len();
                            Script::Escaped { dashes: 0 }
                        } else {
                            Script::DoubleEscaped { dashes: 0 }
                        }
                    }
                    _ => Script::DoubleEscaped { dashes: 0 },
                },
            };
        }
    }

    fn at_nested_script(&mut self) -> Option<bool> {
        for want in b"script" {
            if self.read()?.to_ascii_lowercase() != *want {
                self.unread();
                return Some(false);
            }
        }
        if ends_name(self.read()?) {
            return Some(true);
        }
        self.unread();
        Some(false)
    }
}

impl Tag {
    /// The tag as Go writes it back.
    pub fn write(&self) -> Vec<u8> {
        let mut out = b"<".to_vec();
        out.extend(&self.name);
        for Attribute { key, value } in &self.attributes {
            out.push(b' ');
            out.extend(key);
            out.extend(b"=\"");
            out.extend(escape(value));
            out.push(b'"');
        }
        out.extend(if self.closes_itself { &b"/>"[..] } else { b">" });
        out
    }
}

pub fn escape(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for byte in text {
        match byte {
            b'&' => out.extend(b"&amp;"),
            b'\'' => out.extend(b"&#39;"),
            b'<' => out.extend(b"&lt;"),
            b'>' => out.extend(b"&gt;"),
            b'"' => out.extend(b"&#34;"),
            b'\r' => out.extend(b"&#13;"),
            byte => out.push(*byte),
        }
    }
    out
}

fn lower(text: &[u8]) -> Vec<u8> {
    text.to_ascii_lowercase()
}

fn without_nul(text: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = text.split(|byte| *byte == 0).collect();
    parts.join("\u{fffd}".as_bytes())
}

fn with_newlines(text: Vec<u8>) -> Vec<u8> {
    if !text.contains(&b'\r') {
        return text;
    }
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.into_iter().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'\r' {
            bytes.next_if_eq(&b'\n');
            out.push(b'\n');
        } else {
            out.push(byte);
        }
    }
    out
}

/// By name, without its ampersand and with its semicolon when it has one.
static ENTITIES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let known = entities::ENTITIES.iter();
    known
        .filter_map(|known| Some((known.entity.strip_prefix('&')?, known.characters)))
        .collect()
});

/// What browsers read for the codes 0x80 to 0x9F.
const WINDOWS_1252: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

pub fn unescape_attribute(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.iter().position(|byte| *byte == b'&') {
        out.extend(&rest[..at]);
        rest = &rest[at + 1..];
        let read = if let Some(digits) = rest.strip_prefix(b"#") {
            numbered(digits).map(|(c, length)| (c.to_string(), length + 1))
        } else {
            named(rest).map(|(characters, length)| (characters.to_string(), length))
        };
        match read {
            Some((characters, length)) => {
                out.extend(characters.as_bytes());
                rest = &rest[length..];
            }
            None => out.push(b'&'),
        }
    }
    out.extend(rest);
    out
}

fn numbered(text: &[u8]) -> Option<(char, usize)> {
    let (radix, begins) = match text.first()? {
        b'x' | b'X' => (16, 1),
        _ => (10, 0),
    };
    let digits = text[begins..].iter();
    let digits = digits.map_while(|byte| char::from(*byte).to_digit(radix));
    let (mut code, mut length) = (0, begins);
    for digit in digits {
        if code <= 0x10_FFFF {
            code = code * radix + digit;
        }
        length += 1;
    }
    if length == begins {
        return None;
    }
    if text.get(length) == Some(&b';') {
        length += 1;
    }
    let read = match code {
        0x80..=0x9F => WINDOWS_1252[(code - 0x80) as usize],
        0 => char::REPLACEMENT_CHARACTER,
        code => char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER),
    };
    Some((read, length))
}

/// In an attribute only a whole name counts, and one without a semicolon does not count before an equals sign.
fn named(text: &[u8]) -> Option<(&'static str, usize)> {
    let is_letter = |byte: &&u8| byte.is_ascii_alphanumeric();
    let mut length = text.iter().take_while(is_letter).count();
    match text.get(length) {
        Some(b';') => length += 1,
        Some(b'=') => return None,
        _ => {}
    }
    let name = std::str::from_utf8(&text[..length]).ok()?;
    ENTITIES.get(name).map(|characters| (*characters, length))
}
