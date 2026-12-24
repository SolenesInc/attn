//! Go's `encoding/json` for the types that migrations decode: what it accepts, the errors it gives and how it writes
//! a value back. Values stay slices of the text they came from, as a `json.RawMessage` is.

use attn_rt::golang::{self, quote};

use crate::error::{Error, Result};

/// Go's maxNestingDepth.
const MAX_DEPTH: usize = 10_000;

pub(crate) type Members<'a> = Vec<(String, &'a [u8])>;

/// The one value of a text, after the check of the whole text that Go makes before it reads any of it.
pub(crate) fn valid(data: &[u8]) -> Result<&[u8]> {
    let mut scanner = Scanner { data, at: 0 };
    let value = scanner.value()?;
    scanner.space();
    match scanner.peek() {
        None => Ok(value),
        Some(_) => Err(scanner.invalid("after top-level value")),
    }
}

fn kind(value: &[u8]) -> &'static str {
    match value.first() {
        Some(b'"') => "string",
        Some(b'{') => "object",
        Some(b'[') => "array",
        Some(b't' | b'f') => "bool",
        Some(b'n') => "null",
        _ => "number",
    }
}

fn unquote(value: &[u8]) -> String {
    serde_json::from_str(&golang::tolerant_json(value)).unwrap_or_default()
}

fn members(object: &[u8]) -> Result<Members<'_>> {
    let mut scanner = Scanner {
        data: object,
        at: 1,
    };
    let mut found = Vec::new();
    loop {
        scanner.space();
        if scanner.peek() == Some(b'}') {
            return Ok(found);
        }
        let name = unquote(scanner.value()?);
        scanner.space();
        scanner.at += 1;
        found.push((name, scanner.value()?));
        scanner.space();
        if scanner.peek() == Some(b',') {
            scanner.at += 1;
        }
    }
}

fn elements(list: &[u8]) -> Result<Vec<&[u8]>> {
    let mut scanner = Scanner { data: list, at: 1 };
    let mut found = Vec::new();
    loop {
        scanner.space();
        if scanner.peek() == Some(b']') {
            return Ok(found);
        }
        found.push(scanner.value()?);
        scanner.space();
        if scanner.peek() == Some(b',') {
            scanner.at += 1;
        }
    }
}

/// Where in the Go value a decode stands, which is what a type error names.
#[derive(Clone)]
pub(crate) struct Target {
    root: &'static str,
    path: Vec<String>,
}

impl Target {
    /// `root` is the name of the struct that is decoded into, empty for a map, a list or a struct without one.
    pub(crate) fn of(root: &'static str) -> Target {
        Target {
            root,
            path: Vec::new(),
        }
    }

    pub(crate) fn at(&self, segment: impl ToString) -> Target {
        let mut inner = self.clone();
        let segment = segment.to_string();
        inner
            .path
            .push(segment.replace('~', "~0").replace('/', "~1"));
        inner
    }

    fn refuse(&self, found: &str, go_type: &str) -> Error {
        if self.path.is_empty() {
            return Error::new(format!(
                "json: cannot unmarshal {found} into Go value of type {go_type}"
            ));
        }
        let field = self.path.join(".").replace('/', ".");
        let last = field.rsplit('.').next().unwrap_or_default();
        let index = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
        let what = if index { "" } else { "Go struct field " };
        Error::new(format!(
            "json: cannot unmarshal {found} into {what}{}.{field} of type {go_type}",
            self.root
        ))
    }

    /// Nothing for a null, which leaves Go's value as it was.
    pub(crate) fn string(&self, value: &[u8]) -> Result<Option<String>> {
        self.named_string(value, "string")
    }

    pub(crate) fn named_string(&self, value: &[u8], go_type: &str) -> Result<Option<String>> {
        match kind(value) {
            "null" => Ok(None),
            "string" => Ok(Some(unquote(value))),
            found => Err(self.refuse(found, go_type)),
        }
    }

    pub(crate) fn boolean(&self, value: &[u8]) -> Result<Option<bool>> {
        match kind(value) {
            "null" => Ok(None),
            "bool" => Ok(Some(value == b"true")),
            found => Err(self.refuse(found, "bool")),
        }
    }

    pub(crate) fn int64(&self, value: &[u8]) -> Result<Option<i64>> {
        self.number(value, "int64", |literal| literal.parse().ok())
    }

    pub(crate) fn float64(&self, value: &[u8]) -> Result<Option<f64>> {
        self.number(value, "float64", |literal| {
            literal
                .parse()
                .ok()
                .filter(|number: &f64| number.is_finite())
        })
    }

    fn number<T>(
        &self,
        value: &[u8],
        go_type: &str,
        read: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>> {
        match kind(value) {
            "null" => Ok(None),
            "number" => {
                let literal = String::from_utf8_lossy(value);
                match read(&literal) {
                    Some(number) => Ok(Some(number)),
                    None => Err(self.refuse(&format!("number {literal}"), go_type)),
                }
            }
            found => Err(self.refuse(found, go_type)),
        }
    }

    /// The members of a map or a struct, or nothing for a null.
    pub(crate) fn object<'a>(&self, value: &'a [u8], go_type: &str) -> Result<Option<Members<'a>>> {
        match kind(value) {
            "null" => Ok(None),
            "object" => members(value).map(Some),
            found => Err(self.refuse(found, go_type)),
        }
    }

    pub(crate) fn list<'a>(&self, value: &'a [u8], go_type: &str) -> Result<Option<Vec<&'a [u8]>>> {
        match kind(value) {
            "null" => Ok(None),
            "array" => elements(value).map(Some),
            found => Err(self.refuse(found, go_type)),
        }
    }

    /// Decodes into `[]string`: a null element is an empty one.
    pub(crate) fn strings(&self, value: &[u8]) -> Result<Option<Vec<String>>> {
        let Some(items) = self.list(value, "[]string")? else {
            return Ok(None);
        };
        let items = items.iter().enumerate();
        items
            .map(|(at, item)| Ok(self.at(at).string(item)?.unwrap_or_default()))
            .collect::<Result<_>>()
            .map(Some)
    }

    /// Decodes into `any` and writes the value back as `json.Marshal` does: names in order, the last of a repeated one,
    /// and every number as a float64.
    pub(crate) fn rewritten(&self, value: &[u8]) -> Result<Vec<u8>> {
        Ok(match kind(value) {
            "object" => {
                let mut fields = std::collections::BTreeMap::new();
                for (name, inner) in members(value)? {
                    let written = self.at(&name).rewritten(inner)?;
                    fields.insert(name, written);
                }
                object(&fields)
            }
            "array" => {
                let items = elements(value)?.into_iter().enumerate();
                let written = items.map(|(at, item)| self.at(at).rewritten(item));
                list(&written.collect::<Result<Vec<_>>>()?)
            }
            "string" => write_string(&unquote(value)).into_bytes(),
            "number" => {
                let number = self.float64(value)?.unwrap_or_default();
                attn_rt::gojson::float(number).into_bytes()
            }
            _ => value.to_vec(),
        })
    }
}

pub(crate) fn write_string(text: &str) -> String {
    golang::json(&text).unwrap_or_default()
}

/// A value kept as JSON, as `json.Marshal` writes one: compact, with HTML escapes, and bytes that are not UTF-8 left as
/// they are.
pub(crate) fn raw_message(value: &[u8]) -> Vec<u8> {
    let (mut in_string, mut escaped) = (false, false);
    let mut written = Vec::with_capacity(value.len());
    let mut at = 0;
    while let Some(&byte) = value.get(at) {
        at += 1;
        if !in_string && matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ => {}
        }
        let escape: &[u8] = match (byte, value.get(at..at + 2)) {
            (b'<', _) => br"\u003c",
            (b'>', _) => br"\u003e",
            (b'&', _) => br"\u0026",
            (0xe2, Some([0x80, 0xa8])) => br"\u2028",
            (0xe2, Some([0x80, 0xa9])) => br"\u2029",
            _ => {
                written.push(byte);
                continue;
            }
        };
        written.extend_from_slice(escape);
        if byte == 0xe2 {
            at += 2;
        }
    }
    written
}

/// A map as `json.Marshal` writes it, from values that are written already.
pub(crate) fn object<'a, V: AsRef<[u8]> + 'a>(
    fields: impl IntoIterator<Item = (&'a String, &'a V)>,
) -> Vec<u8> {
    let written: Vec<Vec<u8>> = fields
        .into_iter()
        .map(|(name, value)| [write_string(name).as_bytes(), b":", value.as_ref()].concat())
        .collect();
    [b"{", written.join(&b',').as_slice(), b"}"].concat()
}

pub(crate) fn list<V: std::borrow::Borrow<[u8]>>(items: &[V]) -> Vec<u8> {
    [b"[", items.join(&b',').as_slice(), b"]"].concat()
}

struct Scanner<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn next_byte(&mut self) -> Result<u8> {
        self.space();
        self.peek().ok_or_else(end_of_input)
    }

    fn invalid(&self, place: &str) -> Error {
        let rest = &self.data[self.at..];
        Error::new(format!("invalid character {} {place}", quote_rune(rest)))
    }

    fn value(&mut self) -> Result<&'a [u8]> {
        self.space();
        let start = self.at;
        let mut open = Vec::new();
        loop {
            match self.next_byte()? {
                bracket @ (b'{' | b'[') => {
                    if open.len() == MAX_DEPTH {
                        return Err(Error::new("exceeded max depth"));
                    }
                    self.at += 1;
                    let closing = if bracket == b'{' { b'}' } else { b']' };
                    if self.next_byte()? == closing {
                        self.at += 1;
                    } else {
                        open.push(bracket);
                        if bracket == b'{' {
                            self.name()?;
                        }
                        continue;
                    }
                }
                b'"' => self.string()?,
                b'n' => self.literal("null")?,
                b't' => self.literal("true")?,
                b'f' => self.literal("false")?,
                b'-' | b'0'..=b'9' => self.number_literal()?,
                _ => return Err(self.invalid("looking for beginning of value")),
            }
            loop {
                let Some(&inside) = open.last() else {
                    return Ok(&self.data[start..self.at]);
                };
                match (self.next_byte()?, inside) {
                    (b',', _) => {
                        self.at += 1;
                        if inside == b'{' {
                            self.name()?;
                        }
                        break;
                    }
                    (b'}', b'{') | (b']', b'[') => {
                        self.at += 1;
                        open.pop();
                    }
                    (_, b'{') => return Err(self.invalid("after object key:value pair")),
                    _ => return Err(self.invalid("after array element")),
                }
            }
        }
    }

    fn name(&mut self) -> Result<()> {
        if self.next_byte()? != b'"' {
            return Err(self.invalid("looking for beginning of object key string"));
        }
        self.string()?;
        if self.next_byte()? != b':' {
            return Err(self.invalid("after object key"));
        }
        self.at += 1;
        Ok(())
    }

    fn literal(&mut self, literal: &str) -> Result<()> {
        for wanted in literal.bytes() {
            match self.peek() {
                None => return Err(end_of_input()),
                Some(found) if found != wanted => {
                    let place =
                        format!("in literal {literal} (expecting '{}')", char::from(wanted));
                    return Err(self.invalid(&place));
                }
                Some(_) => self.at += 1,
            }
        }
        Ok(())
    }

    fn string(&mut self) -> Result<()> {
        self.at += 1;
        loop {
            match self.peek().ok_or_else(end_of_input)? {
                b'"' => {
                    self.at += 1;
                    return Ok(());
                }
                b'\\' => self.escape()?,
                ..0x20 => return Err(self.invalid("in string")),
                _ => self.at += 1,
            }
        }
    }

    fn escape(&mut self) -> Result<()> {
        let rest = &self.data[self.at..];
        match rest.get(1) {
            None => Err(end_of_input()),
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                self.at += 2;
                Ok(())
            }
            Some(b'u') => match rest.get(2..6) {
                Some(digits) if digits.iter().all(u8::is_ascii_hexdigit) => {
                    self.at += 6;
                    Ok(())
                }
                Some(_) => Err(invalid_escape(&rest[..6])),
                None if rest[2..].iter().all(u8::is_ascii_hexdigit) => Err(end_of_input()),
                None => Err(invalid_escape(rest)),
            },
            Some(_) => Err(invalid_escape(&rest[..2])),
        }
    }

    fn digits(&mut self) -> Result<()> {
        match self.peek() {
            None => Err(end_of_input()),
            Some(b'0'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.at += 1;
                }
                Ok(())
            }
            Some(_) => Err(self.invalid("in numeric literal")),
        }
    }

    fn number_literal(&mut self) -> Result<()> {
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            _ => self.digits()?,
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        Ok(())
    }
}

fn end_of_input() -> Error {
    Error::new("unexpected end of JSON input")
}

fn quote_rune(rest: &[u8]) -> String {
    let first = rest.utf8_chunks().next();
    match first.and_then(|chunk| chunk.valid().chars().next()) {
        Some('\'') => r"'\''".to_string(),
        Some('"') => r#"'"'"#.to_string(),
        Some(c) => {
            let quoted = quote(&c.to_string());
            format!("'{}'", &quoted[1..quoted.len() - 1])
        }
        None => format!(r"'\x{:x}'", rest.first().copied().unwrap_or_default()),
    }
}

fn invalid_escape(what: &[u8]) -> Error {
    let plain = std::str::from_utf8(what).ok().filter(|text| {
        text.chars().all(|c| {
            let printable =
                matches!(c, '"' | '\\') || quote(&c.to_string()).len() == c.len_utf8() + 2;
            printable && c != '`' && !c.is_whitespace() && c != char::REPLACEMENT_CHARACTER
        })
    });
    let written = match plain {
        Some(text) => format!("`{text}`"),
        None => {
            let chunks = what.utf8_chunks().map(|chunk| {
                let quoted = quote(chunk.valid());
                let bytes = chunk.invalid().iter().map(|byte| format!(r"\x{byte:02x}"));
                quoted[1..quoted.len() - 1].to_string() + &bytes.collect::<String>()
            });
            format!("\"{}\"", chunks.collect::<String>())
        }
    };
    Error::new(format!("invalid escape sequence {written} in string"))
}
