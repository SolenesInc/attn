//! Go's encoding/json as a migration reads and writes stored JSON: its error words, its reading of equal keys and of letter
//! case, and the bytes it writes.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;

use attn_markdown::nested::deep;
use attn_rt::golang;
use attn_rt::golang::text::equal_fold;

const MAX_DEPTH: usize = 10_000;

pub(crate) type Id = usize;

pub(crate) enum Value {
    Null,
    Bool(bool),
    Number,
    String(String),
    Array(Vec<Id>),
    Object(Vec<(String, Id)>),
}

struct Node {
    raw: Range<usize>,
    value: Value,
}

/// A JSON text that was read, with each value's own bytes.
pub(crate) struct Json<'a> {
    text: &'a [u8],
    nodes: Vec<Node>,
    root: Id,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Numbers {
    Float,
    AsWritten,
}

pub(crate) enum Refused {
    Syntax(String),
    Truncated,
}

impl Refused {
    pub fn words(self, truncated: &str) -> String {
        match self {
            Refused::Syntax(why) => why,
            Refused::Truncated => truncated.into(),
        }
    }
}

/// Go's json.Unmarshal up to where the target's type matters: one value and nothing after it.
pub(crate) fn unmarshal(text: &[u8]) -> Result<Json<'_>, String> {
    let mut parser = Parser::new(text, 0);
    let read = parser.value().and_then(|root| {
        parser.skip_space();
        match parser.peek() {
            None => Ok(root),
            Some(_) => Err(parser.unexpected("after top-level value")),
        }
    });
    match read {
        Ok(root) => Ok(parser.into_json(root)),
        Err(refused) => Err(refused.words("unexpected end of JSON input")),
    }
}

/// Go's Decoder.Decode: the first value of a stream, whatever follows it.
pub(crate) fn decode_first(text: &[u8]) -> Result<Json<'_>, String> {
    let mut parser = Parser::new(text, 0);
    parser.skip_space();
    if parser.peek().is_none() {
        return Err("EOF".into());
    }
    match parser.value() {
        Ok(root) => Ok(parser.into_json(root)),
        Err(refused) => Err(refused.words("unexpected EOF")),
    }
}

/// Go's json.Unmarshal into an 'any', which holds every number as a float64.
pub(crate) fn unmarshal_any(text: &[u8]) -> Result<Json<'_>, String> {
    let json = unmarshal(text)?;
    json.check_floats(json.root, &mut Vec::new())?;
    Ok(json)
}

/// Go's json.Unmarshal into a map[string]any, which a null leaves nil.
pub(crate) fn unmarshal_map(text: &[u8]) -> Result<Option<Json<'_>>, String> {
    let json = unmarshal(text)?;
    match json.value(json.root) {
        Value::Null => Ok(None),
        Value::Object(_) => {
            json.check_floats(json.root, &mut Vec::new())?;
            Ok(Some(json))
        }
        _ => Err(type_error(
            json.kind(json.root),
            "",
            &[],
            "map[string]interface {}",
        )),
    }
}

/// Go's json.Unmarshal into a []string, which a null leaves nil.
pub(crate) fn unmarshal_strings(text: &[u8]) -> Result<Option<Vec<String>>, String> {
    let json = unmarshal(text)?;
    let root = json.root;
    match json.value(root) {
        Value::Null => return Ok(None),
        Value::Array(_) => {}
        _ => return Err(type_error(json.kind(root), "", &[], "[]string")),
    }
    let strings = json.items(root).iter().enumerate();
    let strings = strings.map(|(at, &item)| match json.value(item) {
        Value::Null => Ok(String::new()),
        Value::String(text) => Ok(text.clone()),
        _ => Err(type_error(json.kind(item), "", &[at.to_string()], "string")),
    });
    strings.collect::<Result<_, _>>().map(Some)
}

/// Go's json.Marshal of a []string, where None is nil.
pub(crate) fn marshal_strings(strings: Option<&[String]>) -> String {
    let Some(strings) = strings else {
        return "null".into();
    };
    let mut out = String::from('[');
    for (at, text) in strings.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_string(&mut out, text, true);
    }
    out.push(']');
    out
}

impl<'a> Json<'a> {
    pub fn root(&self) -> Id {
        self.root
    }

    pub fn value(&self, id: Id) -> &Value {
        &self.nodes[id].value
    }

    pub fn raw(&self, id: Id) -> &'a [u8] {
        &self.text[self.nodes[id].raw.clone()]
    }

    pub fn raw_text(&self, id: Id) -> &'a str {
        std::str::from_utf8(self.raw(id)).unwrap_or_default()
    }

    pub fn kind(&self, id: Id) -> &'static str {
        match self.value(id) {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Number => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    pub fn members(&self, id: Id) -> &[(String, Id)] {
        match self.value(id) {
            Value::Object(members) => members,
            _ => &[],
        }
    }

    pub fn items(&self, id: Id) -> &[Id] {
        match self.value(id) {
            Value::Array(items) => items,
            _ => &[],
        }
    }

    /// The member of an object as a Go map holds it: the last of those with the name.
    pub fn get(&self, id: Id, name: &str) -> Option<Id> {
        let mut found = self.members(id).iter().rev();
        found.find(|(key, _)| key == name).map(|&(_, value)| value)
    }

    /// The members of an object as a Go map holds them: each name once, in the order of the names.
    pub fn entries(&self, id: Id) -> BTreeMap<&str, Id> {
        self.members(id)
            .iter()
            .map(|(name, member)| (name.as_str(), *member))
            .collect()
    }

    pub fn str(&self, id: Id) -> Option<&str> {
        match self.value(id) {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn str_at(&self, id: Id, name: &str) -> Option<&str> {
        self.get(id, name).and_then(|value| self.str(value))
    }

    pub fn remove(&mut self, id: Id, name: &str) {
        if let Value::Object(members) = &mut self.nodes[id].value {
            members.retain(|(key, _)| key != name);
        }
    }

    pub fn set_string(&mut self, id: Id, name: &str, text: String) {
        let added = self.nodes.len();
        self.nodes.push(Node {
            raw: 0..0,
            value: Value::String(text),
        });
        self.insert(id, name, added);
    }

    pub fn insert(&mut self, id: Id, name: &str, member: Id) {
        self.remove(id, name);
        if let Value::Object(members) = &mut self.nodes[id].value {
            members.push((name.to_string(), member));
        }
    }

    fn check_floats(&self, id: Id, path: &mut Vec<String>) -> Result<(), String> {
        deep(|| {
            match self.value(id) {
                Value::Number => {
                    let written = self.raw_text(id);
                    if !written.parse::<f64>().is_ok_and(f64::is_finite) {
                        let found = format!("number {written}");
                        return Err(type_error(&found, "", path, "float64"));
                    }
                }
                Value::Array(items) => {
                    for (at, &item) in items.iter().enumerate() {
                        path.push(at.to_string());
                        self.check_floats(item, path)?;
                        path.pop();
                    }
                }
                Value::Object(members) => {
                    for (name, member) in members {
                        path.push(name.replace('~', "~0").replace('/', "~1"));
                        self.check_floats(*member, path)?;
                        path.pop();
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Go's json.Marshal of the value as an 'any': object names sorted, the last of equal ones.
    pub fn write(&self, id: Id, numbers: Numbers, html: bool, out: &mut String) {
        deep(|| match self.value(id) {
            Value::Null => out.push_str("null"),
            Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Value::Number => {
                let written = self.raw_text(id);
                match numbers {
                    Numbers::AsWritten => out.push_str(written),
                    Numbers::Float => {
                        out.push_str(&attn_rt::gojson::float(written.parse().unwrap_or_default()))
                    }
                }
            }
            Value::String(text) => write_string(out, text, html),
            Value::Array(items) => {
                out.push('[');
                for (at, &item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    self.write(item, numbers, html, out);
                }
                out.push(']');
            }
            Value::Object(_) => {
                out.push('{');
                for (at, (name, member)) in self.entries(id).into_iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write_string(out, name, html);
                    out.push(':');
                    self.write(member, numbers, html, out);
                }
                out.push('}');
            }
        })
    }

    /// Go's json.Marshal of the value as a json.RawMessage: its own bytes without the space, with what HTML reads as markup
    /// escaped.
    pub fn write_raw(&self, id: Id, out: &mut Vec<u8>) {
        let raw = self.raw(id);
        let (mut in_string, mut escaped) = (false, false);
        let mut at = 0;
        while at < raw.len() {
            let byte = raw[at];
            at += 1;
            if !in_string {
                if !matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
                    in_string = byte == b'"';
                    out.push(byte);
                }
                continue;
            }
            match byte {
                b'<' | b'>' | b'&' => {
                    out.extend_from_slice(format!("\\u{byte:04x}").as_bytes());
                }
                0xe2 if matches!(raw.get(at..at + 2), Some([0x80, 0xa8 | 0xa9])) => {
                    let last = if raw[at + 1] == 0xa8 { '8' } else { '9' };
                    out.extend_from_slice(format!("\\u202{last}").as_bytes());
                    at += 2;
                }
                _ => out.push(byte),
            }
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
        }
    }
}

/// A string as Go's encoder writes it. 'html' is its EscapeForHTML.
pub(crate) fn write_string(out: &mut String, text: &str, html: bool) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' if html => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            '\u{2028}' | '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The words of Go's UnmarshalTypeError.
pub(crate) fn type_error(found: &str, root: &str, path: &[String], go_type: &str) -> String {
    let field = path.join(".");
    if field.is_empty() && (root.is_empty() || path.is_empty()) {
        return format!("json: cannot unmarshal {found} into Go value of type {go_type}");
    }
    let last = field.rsplit('.').next().unwrap_or_default();
    let indexed = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    let into = if indexed { "" } else { "Go struct field " };
    format!("json: cannot unmarshal {found} into {into}{root}.{field} of type {go_type}")
}

/// Which field of a struct a name fills: the one spelled so, or else one that differs only in case.
pub(crate) fn field(name: &str, fields: &[&'static str]) -> Option<&'static str> {
    let exact = fields.iter().find(|field| **field == name);
    exact
        .or_else(|| fields.iter().find(|field| equal_fold(field, name)))
        .copied()
}

pub(crate) struct Parser<'a> {
    text: &'a [u8],
    pub at: usize,
    nodes: Vec<Node>,
    depth: usize,
    /// jsontext's words for a ']' where a value of an object in a stream has to stand.
    pub in_streamed_object: bool,
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a [u8], at: usize) -> Parser<'a> {
        Parser {
            text,
            at,
            nodes: Vec::new(),
            depth: 0,
            in_streamed_object: false,
        }
    }

    pub fn into_json(self, root: Id) -> Json<'a> {
        Json {
            text: self.text,
            nodes: self.nodes,
            root,
        }
    }

    pub fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    pub fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    pub fn unexpected(&self, place: &str) -> Refused {
        let rest = self.text.get(self.at..).unwrap_or_default();
        Refused::Syntax(format!("invalid character {} {place}", quote_rune(rest)))
    }

    fn token_start(&mut self) -> Result<u8, Refused> {
        self.skip_space();
        self.peek().ok_or(Refused::Truncated)
    }

    pub fn value(&mut self) -> Result<Id, Refused> {
        let first = self.token_start()?;
        let start = self.at;
        let value = match first {
            b'n' => self.literal("null", Value::Null)?,
            b't' => self.literal("true", Value::Bool(true))?,
            b'f' => self.literal("false", Value::Bool(false))?,
            b'"' => Value::String(self.string()?),
            b'-' | b'0'..=b'9' => self.number()?,
            b'{' => deep(|| self.object())?,
            b'[' => deep(|| self.array())?,
            b']' if self.in_streamed_object => {
                return Err(self.unexpected("after object key:value pair"));
            }
            _ => return Err(self.unexpected("looking for beginning of value")),
        };
        self.nodes.push(Node {
            raw: start..self.at,
            value,
        });
        Ok(self.nodes.len() - 1)
    }

    pub fn literal(&mut self, word: &str, value: Value) -> Result<Value, Refused> {
        for wanted in word.bytes() {
            match self.peek() {
                None => return Err(Refused::Truncated),
                Some(found) if found == wanted => self.at += 1,
                Some(_) => {
                    let wanted = quote_rune(&[wanted]);
                    return Err(self.unexpected(&format!("in literal {word} (expecting {wanted})")));
                }
            }
        }
        Ok(value)
    }

    fn digits(&mut self) -> Result<(), Refused> {
        match self.peek() {
            None => Err(Refused::Truncated),
            Some(b'0'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.at += 1;
                }
                Ok(())
            }
            Some(_) => Err(self.unexpected("in numeric literal")),
        }
    }

    pub fn number(&mut self) -> Result<Value, Refused> {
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
        Ok(Value::Number)
    }

    fn deeper(&mut self) -> Result<(), Refused> {
        if self.depth == MAX_DEPTH {
            return Err(Refused::Syntax("exceeded max depth".into()));
        }
        self.depth += 1;
        self.at += 1;
        Ok(())
    }

    fn closes(&mut self, close: u8) -> bool {
        let closes = self.peek() == Some(close);
        if closes {
            self.at += 1;
            self.depth -= 1;
        }
        closes
    }

    fn object(&mut self) -> Result<Value, Refused> {
        self.deeper()?;
        let mut members = Vec::new();
        self.token_start()?;
        if self.closes(b'}') {
            return Ok(Value::Object(members));
        }
        loop {
            if self.token_start()? != b'"' {
                return Err(self.unexpected("looking for beginning of object key string"));
            }
            let name = self.string()?;
            if self.token_start()? != b':' {
                return Err(self.unexpected("after object key"));
            }
            self.at += 1;
            members.push((name, self.value()?));
            match self.token_start()? {
                b',' => self.at += 1,
                _ if self.closes(b'}') => return Ok(Value::Object(members)),
                _ => return Err(self.unexpected("after object key:value pair")),
            }
        }
    }

    fn array(&mut self) -> Result<Value, Refused> {
        self.deeper()?;
        let mut items = Vec::new();
        self.token_start()?;
        if self.closes(b']') {
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            match self.token_start()? {
                b',' => self.at += 1,
                _ if self.closes(b']') => return Ok(Value::Array(items)),
                _ => return Err(self.unexpected("after array element")),
            }
        }
    }

    fn escaped_unit(&self, at: usize) -> Option<u32> {
        match self.text.get(at..at + 6)? {
            [b'\\', b'u', hex @ ..] if hex.iter().all(u8::is_ascii_hexdigit) => {
                u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
            }
            _ => None,
        }
    }

    pub fn string(&mut self) -> Result<String, Refused> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.at..];
            let plain = rest
                .iter()
                .position(|&b| b == b'"' || b == b'\\' || b < b' ')
                .unwrap_or(rest.len());
            out.push_str(&golang::tolerant_text(&rest[..plain]));
            self.at += plain;
            match self.peek() {
                None => return Err(Refused::Truncated),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(self.unexpected("in string")),
            }
        }
    }

    fn escape(&mut self) -> Result<char, Refused> {
        let rest = &self.text[self.at..];
        let Some(&kind) = rest.get(1) else {
            return Err(Refused::Truncated);
        };
        let c = match kind {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\x08',
            b'f' => '\x0c',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(),
            _ => return Err(invalid_escape(&rest[..2])),
        };
        self.at += 2;
        Ok(c)
    }

    fn unicode_escape(&mut self) -> Result<char, Refused> {
        let rest = &self.text[self.at..];
        if rest.len() < 6 {
            return match rest[2..].iter().all(u8::is_ascii_hexdigit) {
                true => Err(Refused::Truncated),
                false => Err(invalid_escape(rest)),
            };
        }
        let Some(high) = self.escaped_unit(self.at) else {
            return Err(invalid_escape(&rest[..6]));
        };
        self.at += 6;
        if (0xd800..0xdc00).contains(&high)
            && let Some(low @ 0xdc00..0xe000) = self.escaped_unit(self.at)
        {
            self.at += 6;
            let joined = 0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00);
            return Ok(char::from_u32(joined).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        Ok(char::from_u32(high).unwrap_or(char::REPLACEMENT_CHARACTER))
    }
}

fn quote_rune(rest: &[u8]) -> String {
    let start = &rest[..rest.len().min(4)];
    let first = start.utf8_chunks().next();
    match first.and_then(|chunk| chunk.valid().chars().next()) {
        Some('\'') => r"'\''".into(),
        Some('"') => r#"'"'"#.into(),
        Some(c) => {
            let quoted = golang::quote(c.encode_utf8(&mut [0; 4]));
            format!("'{}'", &quoted[1..quoted.len() - 1])
        }
        None => format!("'\\x{:x}'", rest.first().copied().unwrap_or_default()),
    }
}

fn invalid_escape(what: &[u8]) -> Refused {
    let what = golang::tolerant_text(what);
    let label = if what.len() > 6 {
        "surrogate pair"
    } else {
        "escape sequence"
    };
    let needs_quotes = what.chars().any(|c| {
        let printable = c == '"' || c == '\\' || !golang::quote(&c.to_string()).starts_with("\"\\");
        c == '\u{60}' || c == char::REPLACEMENT_CHARACTER || c.is_whitespace() || !printable
    });
    let shown = if needs_quotes {
        golang::quote(&what)
    } else {
        format!("\u{60}{what}\u{60}")
    };
    Refused::Syntax(format!("invalid {label} {shown} in string"))
}
