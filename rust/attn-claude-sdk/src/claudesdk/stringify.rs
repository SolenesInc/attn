use std::collections::HashMap;

use attn_rt::golang;
use serde::de::IgnoredAny;

pub fn js_number(f: f64) -> String {
    if f == 0.0 {
        return "0".to_string();
    }
    let a = f.abs();
    if !(1e-6..1e21).contains(&a) && f.is_finite() {
        let text = format!("{f:e}");
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let (sign, digits) = match exponent.strip_prefix('-') {
            Some(digits) => ('-', digits),
            None => ('+', exponent),
        };
        return format!("{mantissa}e{sign}{digits}");
    }
    format!("{f}")
}

/// JSON.stringify(JSON.parse(raw)): a text JSON.parse refuses comes back as it is.
pub fn json_stringify(raw: &str) -> String {
    let text = golang::tolerant_text(raw.as_bytes());
    if serde_json::from_str::<IgnoredAny>(&text).is_err() {
        return raw.to_string();
    }
    let mut writer = Writer {
        rest: &text,
        out: String::new(),
    };
    writer.value();
    writer.out
}

struct Writer<'a> {
    rest: &'a str,
    out: String,
}

struct Member {
    key: String,
    value: String,
    index: u64,
}

impl Writer<'_> {
    fn peek(&mut self) -> u8 {
        self.rest = self.rest.trim_start_matches([' ', '\t', '\r', '\n']);
        self.rest.as_bytes().first().copied().unwrap_or(0)
    }

    fn skip(&mut self, n: usize) {
        self.rest = self.rest.get(n..).unwrap_or("");
    }

    fn value(&mut self) {
        match self.peek() {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => self.string(),
            first @ (b't' | b'f' | b'n') => {
                let end = match first {
                    b'f' => "false".len(),
                    _ => "null".len(),
                };
                self.out.push_str(self.rest.get(..end).unwrap_or(""));
                self.skip(end);
            }
            _ => self.number(),
        }
    }

    fn array(&mut self) {
        self.out.push('[');
        self.skip(1);
        let mut first = true;
        while !matches!(self.peek(), b']' | 0) {
            if !first {
                self.skip(1);
                self.out.push(',');
            }
            first = false;
            self.value();
        }
        self.skip(1);
        self.out.push(']');
    }

    fn part(&mut self, write: fn(&mut Self)) -> String {
        let outer = std::mem::take(&mut self.out);
        write(self);
        std::mem::replace(&mut self.out, outer)
    }

    fn object(&mut self) {
        self.skip(1);
        let mut members: Vec<Member> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        while !matches!(self.peek(), b'}' | 0) {
            if !members.is_empty() {
                self.skip(1);
                self.peek();
            }
            let key = self.part(Self::string);
            self.peek();
            self.skip(1);
            let value = self.part(Self::value);
            if let Some(member) = at.get(&key).and_then(|i| members.get_mut(*i)) {
                member.value = value;
                continue;
            }
            at.insert(key.clone(), members.len());
            let index = array_index(key.get(1..key.len().saturating_sub(1)).unwrap_or(""));
            members.push(Member { key, value, index });
        }
        self.skip(1);
        members.sort_by_key(|member| member.index);
        self.out.push('{');
        for (i, member) in members.iter().enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.out.push_str(&member.key);
            self.out.push(':');
            self.out.push_str(&member.value);
        }
        self.out.push('}');
    }

    fn number(&mut self) {
        let end = self
            .rest
            .find(|c: char| !"+-.0123456789eE".contains(c))
            .unwrap_or(self.rest.len());
        let f: f64 = self
            .rest
            .get(..end)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0.0);
        self.skip(end);
        if f.is_infinite() {
            self.out.push_str("null");
            return;
        }
        self.out.push_str(&js_number(f));
    }

    fn string(&mut self) {
        self.out.push('"');
        self.skip(1);
        while let Some(c) = self.rest.chars().next() {
            match c {
                '"' => break,
                '\\' => self.escape(),
                _ => {
                    self.out.push(c);
                    self.skip(c.len_utf8());
                }
            }
        }
        self.skip(1);
        self.out.push('"');
    }

    fn escape(&mut self) {
        let c = self.rest.chars().nth(1).unwrap_or('"');
        if c != 'u' {
            self.skip(1 + c.len_utf8());
            if c != '/' {
                self.out.push('\\');
            }
            self.out.push(c);
            return;
        }
        let unit = self.hex();
        if (0xd800..0xdc00).contains(&unit) && self.rest.starts_with("\\u") {
            let after = self.rest;
            let low = self.hex();
            if (0xdc00..0xe000).contains(&low)
                && let Some(pair) =
                    char::from_u32(0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00))
            {
                self.out.push(pair);
                return;
            }
            self.rest = after;
        }
        match char::from_u32(unit) {
            Some('"') => self.out.push_str("\\\""),
            Some('\\') => self.out.push_str("\\\\"),
            Some('\u{8}') => self.out.push_str("\\b"),
            Some('\u{c}') => self.out.push_str("\\f"),
            Some('\n') => self.out.push_str("\\n"),
            Some('\r') => self.out.push_str("\\r"),
            Some('\t') => self.out.push_str("\\t"),
            Some(c) if unit >= 0x20 => self.out.push(c),
            _ => self.out.push_str(&format!("\\u{unit:04x}")),
        }
    }

    fn hex(&mut self) -> u32 {
        let n = self
            .rest
            .get(2..6)
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .unwrap_or(0);
        self.skip(6);
        n
    }
}

fn array_index(key: &str) -> u64 {
    match key.parse::<u32>() {
        Ok(n) if n != u32::MAX && n.to_string() == key => u64::from(n),
        _ => u64::MAX,
    }
}
