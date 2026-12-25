//! Go's regexp syntax, for a pattern that the user types. The regex crate reads another one: there a "{" that repeats nothing
//! is an error, "&&" in a class is an operator, \d is every digit of Unicode, and \Q is unknown.

use regex::bytes::{Regex, RegexBuilder};

const MAX_REPEAT: u32 = 1000;
const MAX_NESTING: usize = 1000;

const INVALID_ESCAPE: &str = "invalid escape sequence";
const INVALID_NAMED_CAPTURE: &str = "invalid named capture";
const INVALID_PERL_OP: &str = "invalid or unsupported Perl syntax";
const INVALID_RANGE: &str = "invalid character class range";
const INVALID_REPEAT_OP: &str = "invalid nested repetition operator";
const INVALID_REPEAT_SIZE: &str = "invalid repeat count";
const LARGE: &str = "expression too large";
const MISSING_BRACKET: &str = "missing closing ]";
const MISSING_PAREN: &str = "missing closing )";
const MISSING_REPEAT_ARGUMENT: &str = "missing argument to repetition operator";
const NESTING_DEPTH: &str = "expression nests too deeply";
const TRAILING_BACKSLASH: &str = "trailing backslash at end of expression";
const UNEXPECTED_PAREN: &str = "unexpected )";

/// The first part keeps it out of the middle of a character.
const NOT_A_WORD_BOUNDARY: &str = r"(?:(?:\b|\B)(?-u:\B))";

const POSIX_CLASSES: &[&str] = &[
    "alnum", "alpha", "ascii", "blank", "cntrl", "digit", "graph", "lower", "print", "punct",
    "space", "upper", "word", "xdigit",
];

/// Go's regexp.Compile, with its errors, for asking whether a text matches. Give it text that is UTF-8.
pub fn compile(pattern: &str) -> Result<Regex, String> {
    let translated = Parser::new(pattern).parse()?;
    RegexBuilder::new(&translated)
        .size_limit(usize::MAX)
        .nest_limit(u32::MAX)
        .build()
        .map_err(|_| refused(LARGE, pattern))
}

fn refused(why: &str, expression: &str) -> String {
    format!("error parsing regexp: {why}: `{expression}`")
}

#[derive(Clone, Copy, Default)]
struct Flags {
    fold_case: bool,
    many_lines: bool,
    dot_newline: bool,
    non_greedy: bool,
}

/// What a repetition operator applies to.
struct Atom {
    text: String,
    /// How many copies its counted repetitions ask for, one inside another.
    copies: u32,
}

struct Group {
    flags_outside: Flags,
    branches: Vec<String>,
    branch: Vec<Atom>,
    copies: u32,
}

impl Group {
    fn new(flags_outside: Flags) -> Group {
        Group {
            flags_outside,
            branches: Vec::new(),
            branch: Vec::new(),
            copies: 1,
        }
    }

    fn end_branch(&mut self) {
        let mut text = String::new();
        for atom in self.branch.drain(..) {
            text.push_str(&atom.text);
            self.copies = self.copies.max(atom.copies);
        }
        self.branches.push(text);
    }

    fn end(mut self) -> Atom {
        self.end_branch();
        Atom {
            text: format!("(?:{})", self.branches.join("|")),
            copies: self.copies,
        }
    }
}

struct Parser<'a> {
    pattern: &'a str,
    rest: &'a str,
    flags: Flags,
    outer: Vec<Group>,
    group: Group,
    /// The pattern from the operator that was just read, which no other may follow.
    last_repeat: Option<&'a str>,
}

/// The part of from that was read when rest is left.
fn read<'a>(from: &'a str, rest: &str) -> &'a str {
    &from[..from.len() - rest.len()]
}

/// A character for the regex crate, or a class that matches nothing for half of a surrogate pair, which no text holds.
fn literal(c: u32) -> String {
    match range(c, c) {
        nothing if nothing.is_empty() => r"[^\s\S]".into(),
        one => format!("[{one}]"),
    }
}

fn range(from: u32, to: u32) -> String {
    let from = if (0xd800..0xe000).contains(&from) {
        0xe000
    } else {
        from
    };
    let to = if (0xd800..0xe000).contains(&to) {
        0xd7ff
    } else {
        to
    };
    match from <= to {
        true => format!(r"\x{{{from:x}}}-\x{{{to:x}}}"),
        false => String::new(),
    }
}

/// \d, \s and \w are those of ASCII. The answer is a class, which can also stand in another one.
fn perl_class(text: &str) -> Option<&'static str> {
    Some(match text.get(..2)? {
        r"\d" => "[0-9]",
        r"\D" => "[^0-9]",
        r"\s" => r"[\t\n\x0c\r\x20]",
        r"\S" => r"[^\t\n\x0c\r\x20]",
        r"\w" => "[0-9A-Za-z_]",
        r"\W" => "[^0-9A-Za-z_]",
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    fn new(pattern: &'a str) -> Parser<'a> {
        Parser {
            pattern,
            rest: pattern,
            flags: Flags::default(),
            outer: Vec::new(),
            group: Group::new(Flags::default()),
            last_repeat: None,
        }
    }

    fn parse(mut self) -> Result<String, String> {
        while let Some(first) = self.rest.chars().next() {
            let last_repeat = self.last_repeat.take();
            let after = &self.rest[first.len_utf8()..];
            match first {
                '(' if after.starts_with('?') => self.perl_group()?,
                '(' => {
                    self.open(self.flags);
                    self.rest = after;
                }
                '|' => {
                    self.group.end_branch();
                    self.rest = after;
                }
                ')' => {
                    if self.outer.len() > MAX_NESTING {
                        return Err(refused(NESTING_DEPTH, self.pattern));
                    }
                    let outside = self.outer.pop();
                    let outside = outside.ok_or_else(|| refused(UNEXPECTED_PAREN, self.pattern))?;
                    let group = std::mem::replace(&mut self.group, outside);
                    self.flags = group.flags_outside;
                    self.group.branch.push(group.end());
                    self.rest = after;
                }
                '^' if self.flags.many_lines => self.push("(?m:^)", after),
                '^' => self.push(r"\A", after),
                '$' if self.flags.many_lines => self.push("(?m:$)", after),
                '$' => self.push(r"\z", after),
                '.' if self.flags.dot_newline => self.push("(?s:.)", after),
                '.' => self.push(r"[^\n]", after),
                '[' => self.class()?,
                '*' | '+' | '?' => self.repeat(&first.to_string(), 1, after, last_repeat)?,
                '{' => match counts(self.rest) {
                    None => self.push(&literal('{'.into()), after),
                    Some((least, most, after)) => {
                        let most_or_least = most.unwrap_or(least);
                        if least > MAX_REPEAT || most_or_least > MAX_REPEAT || least > most_or_least
                        {
                            return Err(refused(INVALID_REPEAT_SIZE, read(self.rest, after)));
                        }
                        let operator = match most {
                            Some(most) => format!("{{{least},{most}}}"),
                            None => format!("{{{least},}}"),
                        };
                        self.repeat(&operator, most_or_least, after, last_repeat)?;
                    }
                },
                '\\' => self.backslash()?,
                c => self.push_folding(&literal(c.into()), after),
            }
        }
        if !self.outer.is_empty() {
            return Err(refused(MISSING_PAREN, self.pattern));
        }
        Ok(self.group.end().text)
    }

    fn push(&mut self, text: &str, after: &'a str) {
        self.group.branch.push(Atom {
            text: text.into(),
            copies: 1,
        });
        self.rest = after;
    }

    fn push_folding(&mut self, class: &str, after: &'a str) {
        match self.flags.fold_case {
            true => self.push(&format!("(?i:{class})"), after),
            false => self.push(class, after),
        }
    }

    fn open(&mut self, flags_outside: Flags) {
        let group = std::mem::replace(&mut self.group, Group::new(flags_outside));
        self.outer.push(group);
    }

    fn repeat(
        &mut self,
        operator: &str,
        copies: u32,
        after: &'a str,
        last_repeat: Option<&str>,
    ) -> Result<(), String> {
        let before = self.rest;
        let (after, turned) = match after.strip_prefix('?') {
            Some(after) => (after, true),
            None => (after, false),
        };
        if let Some(last) = last_repeat {
            return Err(refused(INVALID_REPEAT_OP, read(last, after)));
        }
        let Some(atom) = self.group.branch.last_mut() else {
            return Err(refused(MISSING_REPEAT_ARGUMENT, read(before, after)));
        };
        atom.copies = if copies == 0 && operator.ends_with(",0}") {
            1
        } else {
            atom.copies * copies.max(1)
        };
        if copies > 1 && atom.copies > MAX_REPEAT {
            return Err(refused(INVALID_REPEAT_SIZE, read(before, after)));
        }
        let lazy = if turned != self.flags.non_greedy {
            "?"
        } else {
            ""
        };
        atom.text = format!("(?:{}){operator}{lazy}", atom.text);
        self.last_repeat = Some(before);
        self.rest = after;
        Ok(())
    }

    /// "(?i)", "(?i:" or "(?P<name>".
    fn perl_group(&mut self) -> Result<(), String> {
        let start = self.rest;
        let named = start
            .strip_prefix("(?P<")
            .or_else(|| start.strip_prefix("(?<"));
        if let Some(named) = named.filter(|named| !named.is_empty()) {
            let Some((name, after)) = named.split_once('>') else {
                return Err(refused(INVALID_NAMED_CAPTURE, start));
            };
            if name.is_empty() || !name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()) {
                return Err(refused(INVALID_NAMED_CAPTURE, read(start, after)));
            }
            self.open(self.flags);
            self.rest = after;
            return Ok(());
        }
        let mut flags = self.flags;
        let (mut setting, mut saw_flag) = (true, false);
        let mut chars = start[2..].chars();
        for c in chars.by_ref() {
            match c {
                'i' => flags.fold_case = setting,
                'm' => flags.many_lines = setting,
                's' => flags.dot_newline = setting,
                'U' => flags.non_greedy = setting,
                '-' if setting => {
                    (setting, saw_flag) = (false, false);
                    continue;
                }
                ':' | ')' if setting || saw_flag => {
                    if c == ':' {
                        self.open(self.flags);
                    }
                    self.flags = flags;
                    self.rest = chars.as_str();
                    return Ok(());
                }
                _ => break,
            }
            saw_flag = true;
        }
        Err(refused(INVALID_PERL_OP, read(start, chars.as_str())))
    }

    fn backslash(&mut self) -> Result<(), String> {
        let start = self.rest;
        let after = start.get(2..).unwrap_or_default();
        match start.as_bytes().get(1) {
            Some(b'A') => self.push(r"\A", after),
            Some(b'b') => self.push(r"(?-u:\b)", after),
            Some(b'B') => self.push(NOT_A_WORD_BOUNDARY, after),
            Some(b'C') => return Err(refused(INVALID_ESCAPE, &start[..2])),
            Some(b'z') => self.push(r"\z", after),
            Some(b'Q') => {
                let (quoted, after) = after.split_once(r"\E").unwrap_or((after, ""));
                for c in quoted.chars() {
                    self.push_folding(&literal(c.into()), after);
                }
                self.rest = after;
            }
            Some(b'p' | b'P') => {
                let (class, after) = unicode_class(start)?;
                self.push_folding(&class, after);
            }
            _ => match perl_class(start) {
                Some(class) => self.push_folding(class, after),
                None => {
                    let (c, after) = escape(start)?;
                    self.push_folding(&literal(c), after);
                }
            },
        }
        Ok(())
    }

    fn class(&mut self) -> Result<(), String> {
        let whole = self.rest;
        let mut rest = &whole[1..];
        let mut class = String::from("[");
        if let Some(after) = rest.strip_prefix('^') {
            class.push('^');
            rest = after;
        }
        // A class of the regex crate needs an item: Go's may hold only halves of surrogate pairs.
        class.push_str(r"[^\s\S]");
        let mut first = true;
        while first || !rest.starts_with(']') {
            first = false;
            if let Some((name, after)) = rest
                .strip_prefix("[:")
                .and_then(|named| named.split_once(":]"))
            {
                let item = read(rest, after);
                if !POSIX_CLASSES.contains(&name.strip_prefix('^').unwrap_or(name)) {
                    return Err(refused(INVALID_RANGE, item));
                }
                class.push_str(item);
                rest = after;
                continue;
            }
            if rest.starts_with(r"\p") || rest.starts_with(r"\P") {
                let (item, after) = unicode_class(rest)?;
                class.push_str(&item);
                rest = after;
                continue;
            }
            if let Some(item) = perl_class(rest) {
                class.push_str(item);
                rest = &rest[2..];
                continue;
            }
            let start = rest;
            let (from, after) = class_character(rest, whole)?;
            let mut to = from;
            rest = after;
            if let Some(end) = rest.strip_prefix('-')
                && !end.is_empty()
                && !end.starts_with(']')
            {
                (to, rest) = class_character(end, whole)?;
                if to < from {
                    return Err(refused(INVALID_RANGE, read(start, rest)));
                }
            }
            class.push_str(&range(from, to));
        }
        class.push(']');
        self.push_folding(&class, &rest[1..]);
        Ok(())
    }
}

/// The numbers of "{2}", "{2,}" or "{2,5}", and what follows. None for a brace that is only a character.
fn counts(text: &str) -> Option<(u32, Option<u32>, &str)> {
    let (least, rest) = count(&text[1..])?;
    if let Some(after) = rest.strip_prefix('}') {
        return Some((least, Some(least), after));
    }
    let rest = rest.strip_prefix(',')?;
    if let Some(after) = rest.strip_prefix('}') {
        return Some((least, None, after));
    }
    let (most, rest) = count(rest)?;
    Some((least, Some(most), rest.strip_prefix('}')?))
}

fn count(text: &str) -> Option<(u32, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = text.split_at(digits);
    if number.is_empty() || number.len() > 1 && number.starts_with('0') {
        return None;
    }
    Some((number.parse().unwrap_or(u32::MAX), rest))
}

fn class_character<'a>(text: &'a str, whole: &str) -> Result<(u32, &'a str), String> {
    if text.starts_with('\\') {
        return escape(text);
    }
    let mut chars = text.chars();
    let c = chars
        .next()
        .ok_or_else(|| refused(MISSING_BRACKET, whole))?;
    Ok((c.into(), chars.as_str()))
}

/// "\pN" or "\p{Greek}" at the start of text, and what follows. It takes every name that the regex crate knows, which are
/// some more than Go's.
fn unicode_class(text: &str) -> Result<(String, &str), String> {
    let mut after = text[2..].chars();
    let (name, after) = match after.next() {
        Some('{') => {
            let end = text.find('}').ok_or_else(|| refused(INVALID_RANGE, text))?;
            (&text[3..end], &text[end + 1..])
        }
        _ => (read(&text[2..], after.as_str()), after.as_str()),
    };
    let mut negated = text.starts_with(r"\P");
    let mut plain = name;
    if let Some(name) = name.strip_prefix('^') {
        negated = !negated;
        plain = name;
    }
    let class = format!(r"\{}{{{plain}}}", if negated { 'P' } else { 'p' });
    let is_name = plain
        .bytes()
        .all(|b| matches!(b, b'_' | b'-' | b' ') || b.is_ascii_alphabetic());
    if plain.is_empty() || !is_name || Regex::new(&class).is_err() {
        return Err(refused(INVALID_RANGE, read(text, after)));
    }
    Ok((class, after))
}

/// The character that an escape at the start of text stands for, and what follows.
fn escape(text: &str) -> Result<(u32, &str), String> {
    let mut chars = text[1..].chars();
    let c = chars
        .next()
        .ok_or_else(|| refused(TRAILING_BACKSLASH, ""))?;
    let after = chars.as_str();
    let octal = |text: &str| text.starts_with(|c| ('0'..='7').contains(&c));
    let plain = match c {
        '0' => None,
        '1'..='7' if octal(after) => None,
        'x' => return hexadecimal(text, chars),
        'a' => Some(0x07),
        'f' => Some(0x0c),
        'n' => Some(0x0a),
        'r' => Some(0x0d),
        't' => Some(0x09),
        'v' => Some(0x0b),
        c if c.is_ascii() && !c.is_ascii_alphanumeric() => Some(c.into()),
        _ => return Err(refused(INVALID_ESCAPE, read(text, after))),
    };
    if let Some(c) = plain {
        return Ok((c, after));
    }
    let digits = text[1..]
        .bytes()
        .take(3)
        .take_while(|b| (b'0'..=b'7').contains(b));
    let digits = digits.fold((0, 0), |(count, value), b| {
        (count + 1, value * 8 + u32::from(b - b'0'))
    });
    let (count, value) = digits;
    Ok((value, &text[1 + count..]))
}

fn hexadecimal<'a>(
    text: &'a str,
    mut chars: std::str::Chars<'a>,
) -> Result<(u32, &'a str), String> {
    let digit = |c: Option<char>| c.and_then(|c| c.to_digit(16));
    let value = match chars.next() {
        None => None,
        Some('{') => {
            let mut value = None;
            loop {
                match chars.next() {
                    Some('}') => break value,
                    c => {
                        let next = digit(c).map(|digit| value.unwrap_or(0) * 16 + digit);
                        value = next.filter(|value| *value <= u32::from(char::MAX));
                        if value.is_none() {
                            break None;
                        }
                    }
                }
            }
        }
        first => {
            let second = digit(chars.next());
            digit(first).zip(second).map(|(high, low)| high * 16 + low)
        }
    };
    match value {
        Some(value) => Ok((value, chars.as_str())),
        None => Err(refused(INVALID_ESCAPE, read(text, chars.as_str()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_means_what_it_does_in_go() {
        let matching =
            |pattern: &str, text: &str| compile(pattern).unwrap().is_match(text.as_bytes());
        for (pattern, text, matches) in [
            ("a{,2}", "a{,2}", true),
            ("a{,2}", "aa", false),
            ("{", "{", true),
            ("x{01}", "x{01}", true),
            ("[a&&b]", "&", true),
            ("[+--]", ",", true),
            ("[[a]", "[", true),
            ("[]a]", "]", true),
            (r"\d", "٣", false),
            (r"\s", "\u{b}", false),
            (r"[[:space:]]", "\u{b}", true),
            (r"\w", "é", false),
            (r"(?i)\w", "ſ", true),
            (r"xé\b", "xé", false),
            (r"\B", "a\u{fffd}b", false),
            (r"\Qa.b*\E", "a.b*", true),
            (r"\Qa.b*", "axb", false),
            (r"\101", "A", true),
            (r"\x{e9}", "é", true),
            (r"\x{d800}", "\u{fffd}", false),
            ("a.b", "a\nb", false),
            ("(?s)a.b", "a\nb", true),
            ("a$", "a\n", false),
            ("(?i)k", "\u{212a}", true),
            ("(?i:a)b", "AB", false),
            ("(a(?i)b)c", "aBC", false),
        ] {
            assert_eq!(matching(pattern, text), matches, "{pattern:?} on {text:?}");
        }
    }

    #[test]
    fn a_pattern_is_refused_in_gos_words() {
        for (pattern, refusal) in [
            ("a**", "invalid nested repetition operator: `**`"),
            ("*a", "missing argument to repetition operator: `*`"),
            ("a|*", "missing argument to repetition operator: `*`"),
            ("a{2,1}", "invalid repeat count: `{2,1}`"),
            ("(a{100}){11}", "invalid repeat count: `{11}`"),
            ("(a", "missing closing ): `(a`"),
            ("a)b", "unexpected ): `a)b`"),
            ("x[a", "missing closing ]: `[a`"),
            ("[b-a]", "invalid character class range: `b-a`"),
            (r"[a-\d]", r"invalid escape sequence: `\d`"),
            ("[[:foo:]]", "invalid character class range: `[:foo:]`"),
            (r"\pX", r"invalid character class range: `\pX`"),
            (r"\8", r"invalid escape sequence: `\8`"),
            ("\\", "trailing backslash at end of expression: ``"),
            ("(?z)", "invalid or unsupported Perl syntax: `(?z`"),
            ("(?P<1-2>a)", "invalid named capture: `(?P<1-2>`"),
        ] {
            let expected = format!("error parsing regexp: {refusal}");
            assert_eq!(compile(pattern).err(), Some(expected), "{pattern:?}");
        }
    }
}
