//! The part of Go's encoding/json that a surface's input goes through: fields are matched in the order they are written, a
//! field name in any case, and a program reads Go's words for what is wrong.

use attn_markdown::json::Value;
use attn_markdown::nested::{Nested, deep};
use attn_rt::golang::{quote, tolerant_text};

// Go's encoding/json refuses more than this.
const MAX_DEPTH: usize = 10_000;

pub(super) const UNEXPECTED_EOF: &str = "unexpected EOF";

pub(super) struct Json<'a> {
    pub(super) raw: &'a [u8],
    pub(super) kind: Kind<'a>,
}

pub(super) enum Kind<'a> {
    Null,
    Bool,
    Number,
    String(String),
    Array(Nested<Vec<Json<'a>>>),
    Object(Nested<Vec<(String, Json<'a>)>>),
}

impl Json<'_> {
    pub(super) fn value(&self) -> Result<Value, String> {
        Value::parse(&tolerant_text(self.raw))
    }

    fn what(&self) -> &'static str {
        match self.kind {
            Kind::Null => "null",
            Kind::Bool => "bool",
            Kind::Number => "number",
            Kind::String(_) => "string",
            Kind::Array(_) => "array",
            Kind::Object(_) => "object",
        }
    }
}

/// Go's UnmarshalTypeError. The path holds the names as the input writes them, and the index of an array element.
pub(super) fn mismatch(found: &Json<'_>, root: &str, path: &str, target: &str) -> String {
    mismatch_of(found.what(), root, path, target)
}

pub(super) fn mismatch_of(found: &str, root: &str, path: &str, target: &str) -> String {
    if path.is_empty() {
        return format!("json: cannot unmarshal {found} into Go value of type {target}");
    }
    let last = path.rsplit('.').next().unwrap_or_default();
    let element = !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit());
    let field = if element { "" } else { "Go struct field " };
    format!("json: cannot unmarshal {found} into {field}{root}.{path} of type {target}")
}

/// Whether Go decodes the key into the field of this name, which is in lower case ASCII.
pub(super) fn names(key: &str, field: &str) -> bool {
    let folded = key.chars().map(|c| match c {
        '\u{17f}' => 's',
        '\u{212a}' => 'k',
        c => c.to_ascii_lowercase(),
    });
    folded.eq(field.chars())
}

/// Reads one value and nothing after it, as Go's json.Unmarshal does.
pub(super) fn whole(text: &[u8]) -> Option<Json<'_>> {
    let mut reader = Reader::new(text);
    let value = reader.value(0).ok()?;
    reader.skip_space();
    (reader.at == text.len()).then_some(value)
}

/// Reads the value at the start of the text, as Go's Decoder does, and says whether its More would be true after it.
pub(super) fn first(text: &[u8]) -> Result<(Json<'_>, bool), String> {
    let mut reader = Reader::new(text);
    let value = reader.value(0)?;
    reader.skip_space();
    let more = !matches!(reader.peek(), None | Some(b']' | b'}'));
    Ok((value, more))
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a [u8]) -> Self {
        Reader { text, at: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn next(&self) -> Result<u8, String> {
        self.peek().ok_or_else(|| UNEXPECTED_EOF.to_string())
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn invalid(&self, place: &str) -> String {
        let rest = &self.text[self.at..];
        let head = &rest[..rest.len().min(4)];
        let found = match head.utf8_chunks().next() {
            Some(chunk) => match chunk.valid().chars().next() {
                Some(c) => quote_rune(c),
                None => format!("'\\x{:x}'", rest[0]),
            },
            None => return UNEXPECTED_EOF.to_string(),
        };
        format!("invalid character {found} {place}")
    }

    fn value(&mut self, depth: usize) -> Result<Json<'a>, String> {
        self.skip_space();
        let start = self.at;
        let kind = match self.next()? {
            b'{' | b'[' if depth == MAX_DEPTH => return Err("exceeded max depth".into()),
            b'{' => deep(|| self.object(depth + 1))?,
            b'[' => deep(|| self.array(depth + 1))?,
            b'"' => {
                self.string()?;
                let quoted = tolerant_text(&self.text[start..self.at]);
                let read = Value::parse(&quoted)?;
                Kind::String(read.as_str().unwrap_or_default().to_string())
            }
            b'-' | b'0'..=b'9' => {
                self.number()?;
                Kind::Number
            }
            b'n' => self.literal("null", Kind::Null)?,
            b't' => self.literal("true", Kind::Bool)?,
            b'f' => self.literal("false", Kind::Bool)?,
            _ => return Err(self.invalid("looking for beginning of value")),
        };
        Ok(Json {
            raw: &self.text[start..self.at],
            kind,
        })
    }

    fn literal(&mut self, word: &str, kind: Kind<'a>) -> Result<Kind<'a>, String> {
        for wanted in word.bytes() {
            if self.next()? != wanted {
                let wanted = char::from(wanted);
                return Err(self.invalid(&format!("in literal {word} (expecting '{wanted}')")));
            }
            self.at += 1;
        }
        Ok(kind)
    }

    fn object(&mut self, depth: usize) -> Result<Kind<'a>, String> {
        self.at += 1;
        let mut fields = Nested::<Vec<(String, Json<'a>)>>::new();
        self.skip_space();
        if self.next()? == b'}' {
            self.at += 1;
            return Ok(Kind::Object(fields));
        }
        loop {
            self.skip_space();
            if self.next()? != b'"' {
                return Err(self.invalid("looking for beginning of object key string"));
            }
            let Kind::String(name) = self.value(depth)?.kind else {
                return Err(self.invalid("looking for beginning of object key string"));
            };
            self.skip_space();
            if self.next()? != b':' {
                return Err(self.invalid("after object key"));
            }
            self.at += 1;
            fields.push((name, self.value(depth)?));
            self.skip_space();
            match self.next()? {
                b',' => self.at += 1,
                b'}' => {
                    self.at += 1;
                    return Ok(Kind::Object(fields));
                }
                _ => return Err(self.invalid("after object key:value pair")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Kind<'a>, String> {
        self.at += 1;
        let mut items = Nested::<Vec<Json<'a>>>::new();
        self.skip_space();
        if self.next()? == b']' {
            self.at += 1;
            return Ok(Kind::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.skip_space();
            match self.next()? {
                b',' => self.at += 1,
                b']' => {
                    self.at += 1;
                    return Ok(Kind::Array(items));
                }
                _ => return Err(self.invalid("after array element")),
            }
        }
    }

    fn digits(&mut self) -> Result<(), String> {
        if !self.next()?.is_ascii_digit() {
            return Err(self.invalid("in numeric literal"));
        }
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        Ok(())
    }

    fn number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else {
            self.digits()?;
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

    fn string(&mut self) -> Result<(), String> {
        self.at += 1;
        loop {
            match self.next()? {
                b'"' => {
                    self.at += 1;
                    return Ok(());
                }
                b'\\' => self.escape()?,
                byte if byte < b' ' => return Err(self.invalid("in string")),
                _ => self.at += 1,
            }
        }
    }

    fn escape(&mut self) -> Result<(), String> {
        let rest = &self.text[self.at..];
        let length = match rest.get(1) {
            None => return Err(UNEXPECTED_EOF.into()),
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => 2,
            Some(b'u') if rest.len() < 6 => {
                if rest[2..].iter().all(u8::is_ascii_hexdigit) {
                    return Err(UNEXPECTED_EOF.into());
                }
                return Err(bad_escape(rest));
            }
            Some(b'u') if rest[2..6].iter().all(u8::is_ascii_hexdigit) => 6,
            Some(b'u') => return Err(bad_escape(&rest[..6])),
            Some(_) => return Err(bad_escape(&rest[..2])),
        };
        self.at += length;
        Ok(())
    }
}

/// Go's strconv.QuoteRune.
fn quote_rune(c: char) -> String {
    match c {
        '\'' => r"'\''".into(),
        '"' => r#"'"'"#.into(),
        c => {
            let quoted = quote(&c.to_string());
            format!("'{}'", &quoted[1..quoted.len() - 1])
        }
    }
}

fn bad_escape(text: &[u8]) -> String {
    let label = if text.len() > 6 {
        "surrogate pair"
    } else {
        "escape sequence"
    };
    let escaped = |c: char| {
        c == '`'
            || c == char::REPLACEMENT_CHARACTER
            || c.is_whitespace()
            || !matches!(c, '"' | '\\') && quote(&c.to_string()) != format!("\"{c}\"")
    };
    let what = match std::str::from_utf8(text) {
        Ok(valid) if !valid.chars().any(escaped) => format!("`{valid}`"),
        _ => {
            let mut quoted = String::from("\"");
            for chunk in text.utf8_chunks() {
                let valid = quote(chunk.valid());
                quoted.push_str(&valid[1..valid.len() - 1]);
                for byte in chunk.invalid() {
                    quoted.push_str(&format!("\\x{byte:02x}"));
                }
            }
            quoted + "\""
        }
    };
    format!("invalid {label} {what} in string")
}
