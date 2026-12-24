//! The part of Go's encoding/xml that reads an icon: strict, with namespaces, and with the five entities of XML only.

use std::collections::HashMap;

use attn_rt::golang::quote;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Name {
    pub space: String,
    pub local: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub name: Name,
    pub value: String,
}

pub enum Token {
    Start { name: Name, attrs: Vec<Attr> },
    End { name: Name },
    Text(String),
}

const XMLNS: &str = "xmlns";
const XML_URL: &str = "http://www.w3.org/XML/1998/namespace";

struct Open {
    written: Name,
    /// The namespaces that the element changed, as they were before it.
    before: Vec<(String, Option<String>)>,
}

pub struct Decoder<'a> {
    text: &'a str,
    at: usize,
    open: Vec<Open>,
    spaces: HashMap<String, String>,
    /// The name of an element that closed itself, whose end is still to be told.
    closes: Option<Name>,
}

type Read<T> = Result<T, String>;

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | ':')
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | ':' | '.' | '-' | '\u{b7}')
}

fn ends_name(c: char) -> bool {
    c.is_ascii() && !is_name_char(c)
}

fn is_allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

impl<'a> Decoder<'a> {
    pub fn new(text: &'a str) -> Decoder<'a> {
        Decoder {
            text,
            at: 0,
            open: Vec::new(),
            spaces: HashMap::new(),
            closes: None,
        }
    }

    /// The next token, or None at the end of the text.
    pub fn token(&mut self) -> Read<Option<Token>> {
        loop {
            if let Some(name) = self.closes.take() {
                return self.close(name).map(Some);
            }
            match self.peek() {
                None if self.open.is_empty() => return Ok(None),
                None => return self.fail("unexpected EOF"),
                Some('<') => self.at += 1,
                Some(_) => return self.text(None).map(|text| Some(Token::Text(text))),
            }
            match self.must_peek()? {
                '/' => {
                    self.at += 1;
                    let name = self.name("expected element name after </")?;
                    self.skip_spaces();
                    if self.must_next()? != '>' {
                        let text = format!("invalid characters between </{} and >", name.local);
                        return self.fail(&text);
                    }
                    return self.close(name).map(Some);
                }
                '?' => {
                    self.at += 1;
                    self.instruction()?;
                }
                '!' => {
                    self.at += 1;
                    if let Some(text) = self.declaration()? {
                        return Ok(Some(Token::Text(text)));
                    }
                }
                _ => return self.start().map(Some),
            }
        }
    }

    fn fail<T>(&self, what: &str) -> Read<T> {
        let line = 1 + self.text[..self.at].matches('\n').count();
        Err(format!("XML syntax error on line {line}: {what}"))
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn must_peek(&self) -> Read<char> {
        match self.peek() {
            Some(c) => Ok(c),
            None => self.fail("unexpected EOF"),
        }
    }

    fn must_next(&mut self) -> Read<char> {
        let c = self.must_peek()?;
        self.at += c.len_utf8();
        Ok(c)
    }

    fn skip_spaces(&mut self) {
        let rest = self.rest();
        let kept = rest.trim_start_matches([' ', '\r', '\n', '\t']);
        self.at += rest.len() - kept.len();
    }

    /// Moves past the next of the marks and returns what stood before it.
    fn until(&mut self, mark: &str) -> Read<&'a str> {
        let rest = self.rest();
        let Some(found) = rest.find(mark) else {
            self.at = self.text.len();
            return self.fail("unexpected EOF");
        };
        self.at += found + mark.len();
        Ok(&rest[..found])
    }

    fn plain_name(&mut self, missing: &str) -> Read<&'a str> {
        self.must_peek()?;
        let rest = self.rest();
        let Some(end) = rest.find(ends_name) else {
            self.at = self.text.len();
            return self.fail("unexpected EOF");
        };
        let name = &rest[..end];
        if name.is_empty() {
            return self.fail(missing);
        }
        self.at += end;
        if !is_name(name) {
            return self.fail(&format!("invalid XML name: {name}"));
        }
        Ok(name)
    }

    fn name(&mut self, missing: &str) -> Read<Name> {
        let name = self.plain_name(missing)?;
        if name.matches(':').count() > 1 {
            return self.fail(missing);
        }
        let (space, local) = match name.split_once(':') {
            Some((space, local)) if !space.is_empty() && !local.is_empty() => (space, local),
            _ => ("", name),
        };
        Ok(Name {
            space: space.into(),
            local: local.into(),
        })
    }

    fn start(&mut self) -> Read<Token> {
        let written = self.name("expected element name after <")?;
        let mut attrs = Vec::new();
        loop {
            self.skip_spaces();
            match self.must_peek()? {
                '/' => {
                    self.at += 1;
                    if self.must_next()? != '>' {
                        return self.fail("expected /> in element");
                    }
                    self.closes = Some(written.clone());
                    break;
                }
                '>' => {
                    self.at += 1;
                    break;
                }
                _ => {}
            }
            let name = self.name("expected attribute name in element")?;
            self.skip_spaces();
            if self.must_next()? != '=' {
                return self.fail("attribute name without = in element");
            }
            self.skip_spaces();
            let value = match self.must_next()? {
                quote @ ('"' | '\'') => self.text(Some(quote))?,
                _ => return self.fail("unquoted or missing attribute value in element"),
            };
            attrs.push(Attr { name, value });
        }
        let mut before = Vec::new();
        for Attr { name, value } in &attrs {
            let prefix = match (&name.space[..], &name.local[..]) {
                (XMLNS, prefix) => prefix,
                ("", XMLNS) => "",
                _ => continue,
            };
            let held = self.spaces.insert(prefix.into(), value.clone());
            before.push((prefix.into(), held));
        }
        let name = self.translated(written.clone(), true);
        for attr in &mut attrs {
            attr.name = self.translated(std::mem::take(&mut attr.name), false);
        }
        self.open.push(Open { written, before });
        Ok(Token::Start { name, attrs })
    }

    fn close(&mut self, name: Name) -> Read<Token> {
        let Some(open) = self.open.pop() else {
            return self.fail(&format!("unexpected end element </{}>", name.local));
        };
        let was = &open.written;
        if was.local != name.local {
            return self.fail(&format!(
                "element <{}> closed by </{}>",
                was.local, name.local
            ));
        }
        if was.space != name.space {
            let space = match &name.space[..] {
                "" => r#""""#,
                space => space,
            };
            return self.fail(&format!(
                "element <{}> in space {} closed by </{}> in space {space}",
                was.local, was.space, name.local
            ));
        }
        let name = self.translated(name, true);
        for (prefix, held) in open.before.into_iter().rev() {
            match held {
                Some(space) => self.spaces.insert(prefix, space),
                None => self.spaces.remove(&prefix),
            };
        }
        Ok(Token::End { name })
    }

    /// The default namespace is for elements only.
    fn translated(&self, mut name: Name, element: bool) -> Name {
        let kept =
            name.space == XMLNS || name.space.is_empty() && (!element || name.local == XMLNS);
        if !kept {
            if name.space == "xml" {
                name.space = XML_URL.into();
            }
            if let Some(space) = self.spaces.get(&name.space) {
                name.space.clone_from(space);
            }
        }
        name
    }

    fn instruction(&mut self) -> Read<()> {
        let target = self.plain_name("expected target name after <?")?;
        self.skip_spaces();
        let content = self.until("?>")?;
        if target != "xml" {
            return Ok(());
        }
        let version = parameter("version", content);
        if !matches!(version, "" | "1.0") {
            return Err(format!(
                "xml: unsupported version {}; only version 1.0 is supported",
                quote(version)
            ));
        }
        let encoding = parameter("encoding", content);
        if !encoding.is_empty() && !encoding.eq_ignore_ascii_case("utf-8") {
            return Err(format!(
                "xml: encoding {} declared but Decoder.CharsetReader is nil",
                quote(encoding)
            ));
        }
        Ok(())
    }

    /// A comment or a directive, which are nothing here, or the text of a CDATA section.
    fn declaration(&mut self) -> Read<Option<String>> {
        match self.must_peek()? {
            '-' => {
                self.at += 1;
                if self.must_next()? != '-' {
                    return self.fail("invalid sequence <!- not part of <!--");
                }
                self.until("--")?;
                if self.must_next()? != '>' {
                    return self.fail(r#"invalid sequence "--" not allowed in comments"#);
                }
                Ok(None)
            }
            '[' => {
                self.at += 1;
                for expected in "CDATA[".chars() {
                    if self.must_next()? != expected {
                        return self.fail("invalid <![ sequence");
                    }
                }
                let Some(end) = self.rest().find("]]>") else {
                    self.at = self.text.len();
                    return self.fail("unexpected EOF in CDATA section");
                };
                let raw = &self.rest()[..end];
                self.at += end + "]]>".len();
                let text = raw.replace("\r\n", "\n").replace('\r', "\n");
                self.allowed(text).map(Some)
            }
            _ => self.directive().map(|()| None),
        }
    }

    fn directive(&mut self) -> Read<()> {
        let mut quoted = None;
        let mut depth = 0_i64;
        self.must_next()?;
        loop {
            match (quoted, self.must_next()?) {
                (Some(quote), c) if c == quote => quoted = None,
                (Some(_), _) => {}
                (None, quote @ ('"' | '\'')) => quoted = Some(quote),
                (None, '>') if depth == 0 => return Ok(()),
                (None, '>') => depth -= 1,
                (None, '<') if self.rest().starts_with("!--") => {
                    self.at += "!--".len();
                    self.until("-->")?;
                }
                (None, '<') => depth += 1,
                (None, _) => {}
            }
        }
    }

    /// The text up to the next tag, or up to the quote that ends an attribute's value.
    fn text(&mut self, quote: Option<char>) -> Read<String> {
        let mut text = String::new();
        // What stands right before the next character in the source, without what an entity stood for.
        let mut plain_from = self.at;
        loop {
            let Some(c) = self.peek() else {
                if quote.is_some() {
                    // Go gives an unfinished value back and then finds that the text has ended.
                    return self.fail("unexpected EOF");
                }
                break;
            };
            if c == '<' {
                if quote.is_some() {
                    self.at += 1;
                    return self.fail("unescaped < inside quoted string");
                }
                break;
            }
            self.at += c.len_utf8();
            if Some(c) == quote {
                break;
            }
            match c {
                '&' => {
                    text.push(self.entity()?);
                    plain_from = self.at;
                }
                '>' if quote.is_none() && self.text[plain_from..self.at].ends_with("]]>") => {
                    return self.fail("unescaped ]]> not in CDATA section");
                }
                '\r' => text.push('\n'),
                '\n' if self.text[plain_from..self.at].ends_with("\r\n") => {}
                c => text.push(c),
            }
        }
        self.allowed(text)
    }

    fn allowed(&self, text: String) -> Read<String> {
        match text.chars().find(|c| !is_allowed(*c)) {
            Some(c) => self.fail(&format!("illegal character code U+{:04X}", u32::from(c))),
            None => Ok(text),
        }
    }

    fn entity(&mut self) -> Read<char> {
        let from = self.at - 1;
        let stands_for = if self.must_peek()? == '#' {
            self.at += 1;
            let radix = match self.must_peek()? {
                'x' => {
                    self.at += 1;
                    16
                }
                _ => 10,
            };
            let digits = self.at;
            while self.must_peek()?.is_digit(radix) {
                self.at += 1;
            }
            let code = u32::from_str_radix(&self.text[digits..self.at], radix).ok();
            let code = code.filter(|code| *code <= u32::from(char::MAX));
            code.map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        } else {
            let rest = self.rest();
            let Some(end) = rest.find(ends_name) else {
                self.at = self.text.len();
                return self.fail("unexpected EOF");
            };
            self.at += end;
            match &rest[..end] {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "apos" => Some('\''),
                "quot" => Some('"'),
                _ => None,
            }
        };
        let ended = self.must_peek()? == ';';
        if ended {
            self.at += 1;
        }
        match stands_for.filter(|_| ended) {
            Some(c) => Ok(c),
            None => {
                let note = if ended { "" } else { " (no semicolon)" };
                let entity = &self.text[from..self.at];
                self.fail(&format!("invalid character entity {entity}{note}"))
            }
        }
    }
}

fn is_name(name: &str) -> bool {
    name.starts_with(is_name_start) && name.chars().all(is_name_char)
}

/// The value of a parameter of the XML declaration, or empty.
fn parameter<'a>(name: &str, content: &'a str) -> &'a str {
    let mut rest = content;
    while let Some((_, after)) = rest.split_once(&format!("{name}=")) {
        if let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            return after[1..].split_once(quote).map_or("", |(value, _)| value);
        }
        rest = after;
    }
    ""
}

pub fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            c if is_allowed(c) => out.push(c),
            _ => out.push(char::REPLACEMENT_CHARACTER),
        }
    }
}
