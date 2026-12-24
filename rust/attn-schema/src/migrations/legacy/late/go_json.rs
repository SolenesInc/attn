//! Go's encoding/json over a stored value: what it refuses, in its words, and what it keeps of the text.

use std::collections::BTreeMap;

use attn_rt::golang;

/// Go's maxNestingDepth.
const MAX_DEPTH: usize = 10_000;

pub struct Value<'a> {
    pub raw: &'a [u8],
    pub kind: Kind<'a>,
}

pub enum Kind<'a> {
    Null,
    Bool(bool),
    Number,
    String,
    Array(Vec<Value<'a>>),
    Object(Vec<(String, Value<'a>)>),
}

impl Value<'_> {
    /// What Go calls this value when it cannot put it somewhere.
    pub fn word(&self) -> &'static str {
        match self.kind {
            Kind::Null => "null",
            Kind::Bool(_) => "bool",
            Kind::Number => "number",
            Kind::String => "string",
            Kind::Array(_) => "array",
            Kind::Object(_) => "object",
        }
    }

    /// The text of a string, as Go decodes it.
    pub fn string(&self) -> Option<String> {
        matches!(self.kind, Kind::String).then(|| unquote(self.raw))
    }

    /// The number as it is written.
    pub fn number(&self) -> Option<&str> {
        match self.kind {
            Kind::Number => std::str::from_utf8(self.raw).ok(),
            _ => None,
        }
    }
}

fn unquote(token: &[u8]) -> String {
    serde_json::from_str(&golang::tolerant_json(token)).unwrap_or_default()
}

fn quote_rune(text: &[u8]) -> String {
    let first = text.utf8_chunks().next();
    match first.and_then(|chunk| chunk.valid().chars().next()) {
        Some('\'') => r"'\''".to_string(),
        Some('"') => "'\"'".to_string(),
        Some(c) => {
            let quoted = golang::quote(c.encode_utf8(&mut [0; 4]));
            format!("'{}'", &quoted[1..quoted.len() - 1])
        }
        None => format!("'\\x{:x}'", text.first().copied().unwrap_or_default()),
    }
}

/// Go's %q of a string that need not be UTF-8.
pub fn quote_bytes(text: &[u8]) -> String {
    let mut quoted = String::from('"');
    for chunk in text.utf8_chunks() {
        let valid = golang::quote(chunk.valid());
        quoted.push_str(&valid[1..valid.len() - 1]);
        for byte in chunk.invalid() {
            quoted.push_str(&format!("\\x{byte:02x}"));
        }
    }
    quoted.push('"');
    quoted
}

fn unexpected_end() -> String {
    "unexpected end of JSON input".to_string()
}

fn invalid_escape(what: &[u8]) -> String {
    let plain = std::str::from_utf8(what).ok().filter(|what| {
        what.chars().all(|c| {
            let printable = matches!(c, '"' | '\\')
                || golang::quote(c.encode_utf8(&mut [0; 4])).len() == c.len_utf8() + 2;
            c != '`' && c != char::REPLACEMENT_CHARACTER && !c.is_whitespace() && printable
        })
    });
    match plain {
        Some(what) => format!("invalid escape sequence `{what}` in string"),
        None => format!("invalid escape sequence {} in string", quote_bytes(what)),
    }
}

enum Open<'a> {
    Array(usize, Vec<Value<'a>>),
    Object(usize, Vec<(String, Value<'a>)>, String),
}

struct Scanner<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Scanner<'a> {
    fn space(&mut self) {
        while matches!(self.text.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Result<u8, String> {
        self.space();
        self.text.get(self.at).copied().ok_or_else(unexpected_end)
    }

    fn invalid(&self, place: &str) -> String {
        let found = quote_rune(&self.text[self.at..]);
        format!("invalid character {found} {place}")
    }

    fn value_from(&self, start: usize, kind: Kind<'a>) -> Value<'a> {
        Value {
            raw: &self.text[start..self.at],
            kind,
        }
    }

    fn literal(&mut self, literal: &str) -> Result<(), String> {
        for expected in literal.bytes() {
            match self.text.get(self.at) {
                Some(&found) if found == expected => self.at += 1,
                Some(_) => {
                    let expected = char::from(expected);
                    let place = format!("in literal {literal} (expecting '{expected}')");
                    return Err(self.invalid(&place));
                }
                None => return Err(unexpected_end()),
            }
        }
        Ok(())
    }

    fn digits(&mut self) -> usize {
        let from = self.at;
        while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        self.at - from
    }

    fn some_digits(&mut self) -> Result<(), String> {
        match self.digits() {
            0 if self.at == self.text.len() => Err(unexpected_end()),
            0 => Err(self.invalid("in numeric literal")),
            _ => Ok(()),
        }
    }

    fn number(&mut self) -> Result<(), String> {
        if self.text.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        match self.text.get(self.at) {
            Some(b'0') => self.at += 1,
            _ => self.some_digits()?,
        }
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            self.some_digits()?;
        }
        if matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.some_digits()?;
        }
        Ok(())
    }

    fn string(&mut self) -> Result<(), String> {
        self.at += 1;
        loop {
            let rest = &self.text[self.at..];
            match rest {
                [] => return Err(unexpected_end()),
                [b'"', ..] => {
                    self.at += 1;
                    return Ok(());
                }
                [b'\\'] => return Err(unexpected_end()),
                [
                    b'\\',
                    b'/' | b'"' | b'\\' | b'b' | b'f' | b'n' | b'r' | b't',
                    ..,
                ] => self.at += 2,
                [b'\\', b'u', ..] => match rest.get(2..6) {
                    Some(hex) if hex.iter().all(u8::is_ascii_hexdigit) => self.at += 6,
                    Some(_) => return Err(invalid_escape(&rest[..6])),
                    None if rest[2..].iter().all(u8::is_ascii_hexdigit) => {
                        return Err(unexpected_end());
                    }
                    None => return Err(invalid_escape(rest)),
                },
                [b'\\', ..] => return Err(invalid_escape(&rest[..2])),
                [byte, ..] if *byte < b' ' => return Err(self.invalid("in string")),
                [byte, ..] if byte.is_ascii() => self.at += 1,
                _ => match std::str::from_utf8(&rest[..rest.len().min(4)]) {
                    Ok(found) => self.at += found.chars().next().map_or(1, char::len_utf8),
                    Err(err) if err.valid_up_to() > 0 => self.at += 1,
                    Err(err) if err.error_len().is_none() => return Err(unexpected_end()),
                    Err(_) => self.at += 1,
                },
            }
        }
    }

    fn name(&mut self) -> Result<String, String> {
        if self.peek()? != b'"' {
            return Err(self.invalid("looking for beginning of object key string"));
        }
        let start = self.at;
        self.string()?;
        let name = unquote(&self.text[start..self.at]);
        if self.peek()? != b':' {
            return Err(self.invalid("after object key"));
        }
        self.at += 1;
        Ok(name)
    }
}

/// Go's checkValid and what it then decodes, without its limit on the thread's stack.
pub fn parse(text: &[u8]) -> Result<Value<'_>, String> {
    let mut scan = Scanner { text, at: 0 };
    let mut open: Vec<Open<'_>> = Vec::new();
    loop {
        let first = scan.peek()?;
        let start = scan.at;
        let mut value = match first {
            b'{' | b'[' => {
                if open.len() == MAX_DEPTH {
                    return Err("exceeded max depth".to_string());
                }
                scan.at += 1;
                let next = scan.peek()?;
                if first == b'[' && next != b']' {
                    open.push(Open::Array(start, Vec::new()));
                    continue;
                }
                if first == b'{' && next != b'}' {
                    let name = scan.name()?;
                    open.push(Open::Object(start, Vec::new(), name));
                    continue;
                }
                scan.at += 1;
                match first {
                    b'[' => scan.value_from(start, Kind::Array(Vec::new())),
                    _ => scan.value_from(start, Kind::Object(Vec::new())),
                }
            }
            b'"' => {
                scan.string()?;
                scan.value_from(start, Kind::String)
            }
            b'-' | b'0'..=b'9' => {
                scan.number()?;
                scan.value_from(start, Kind::Number)
            }
            b'n' => {
                scan.literal("null")?;
                scan.value_from(start, Kind::Null)
            }
            b't' => {
                scan.literal("true")?;
                scan.value_from(start, Kind::Bool(true))
            }
            b'f' => {
                scan.literal("false")?;
                scan.value_from(start, Kind::Bool(false))
            }
            _ => return Err(scan.invalid("looking for beginning of value")),
        };
        loop {
            let Some(container) = open.pop() else {
                scan.space();
                return match scan.at == text.len() {
                    true => Ok(value),
                    false => Err(scan.invalid("after top-level value")),
                };
            };
            match container {
                Open::Array(start, mut items) => {
                    items.push(value);
                    match scan.peek()? {
                        b',' => {
                            scan.at += 1;
                            open.push(Open::Array(start, items));
                            break;
                        }
                        b']' => {
                            scan.at += 1;
                            value = scan.value_from(start, Kind::Array(items));
                        }
                        _ => return Err(scan.invalid("after array element")),
                    }
                }
                Open::Object(start, mut members, name) => {
                    members.push((name, value));
                    match scan.peek()? {
                        b',' => {
                            scan.at += 1;
                            let name = scan.name()?;
                            open.push(Open::Object(start, members, name));
                            break;
                        }
                        b'}' => {
                            scan.at += 1;
                            value = scan.value_from(start, Kind::Object(members));
                        }
                        _ => return Err(scan.invalid("after object key:value pair")),
                    }
                }
            }
        }
    }
}

/// Go's Unmarshal into a `[]string`: None for a null.
pub fn string_list(text: &[u8]) -> Result<Option<Vec<String>>, String> {
    let value = parse(text)?;
    match &value.kind {
        Kind::Null => Ok(None),
        Kind::Array(items) => items
            .iter()
            .enumerate()
            .map(|(at, item)| match item.kind {
                Kind::Null => Ok(String::new()),
                _ => item.string().ok_or_else(|| {
                    let word = item.word();
                    format!("json: cannot unmarshal {word} into .{at} of type string")
                }),
            })
            .collect::<Result<_, _>>()
            .map(Some),
        _ => Err(format!(
            "json: cannot unmarshal {} into Go value of type []string",
            value.word()
        )),
    }
}

/// Go's json.Compact of a RawMessage as Marshal writes it: bytes that are not UTF-8 stay as they are.
fn compact(raw: &[u8], to: &mut Vec<u8>) {
    let (mut in_string, mut escaped) = (false, false);
    let mut rest = raw;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' if !in_string => continue,
            b'<' | b'>' | b'&' => to.extend(format!("\\u{byte:04x}").bytes()),
            0xe2 if matches!(rest, [0x80, 0xa8 | 0xa9, ..]) => {
                to.extend(format!("\\u202{}", rest[1] - 0xa0).bytes());
                rest = &rest[2..];
            }
            _ => to.push(byte),
        }
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ => {}
        }
    }
}

/// Go's Marshal of a `map[string]json.RawMessage`.
pub fn raw_object(members: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, serde_json::Error> {
    let mut written = vec![b'{'];
    for (name, raw) in members {
        if written.len() > 1 {
            written.push(b',');
        }
        written.extend(golang::json(name)?.into_bytes());
        written.push(b':');
        compact(raw, &mut written);
    }
    written.push(b'}');
    Ok(written)
}
