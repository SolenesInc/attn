//! What yaml.v3 makes of a document: its tree, the types of plain values, and the errors that it gathers.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use libyaml_safer::{
    Error, ErrorKind, Event, EventData, Mark, Parser, ScalarStyle, Scanner, TokenData,
};

use crate::golang::{quote, tolerant_text};
use crate::panics;

/// Of the standard library's stack: how much a level takes at least, and how much to add when less is left.
const RED_ZONE: usize = 64 << 10;
const MORE_STACK: usize = 1 << 20;

// yaml.v3 refuses more.
const MAX_DEPTH: usize = 10_000;

const LONG_TAG: &str = "tag:yaml.org,2002:";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NodeId(usize);

enum Kind {
    Scalar,
    Alias(NodeId),
    Sequence(Vec<NodeId>),
    Mapping(Vec<(NodeId, NodeId)>),
}

struct Node {
    kind: Kind,
    tag: String,
    value: String,
    line: u64,
}

pub struct Document {
    nodes: Vec<Node>,
    root: NodeId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plain {
    Null,
    Bool(bool),
    Int(i64),
    /// Past the signed 64 bits.
    Uint(u64),
    Float(f64),
    Timestamp,
    Text,
}

impl Plain {
    fn tag(self) -> &'static str {
        match self {
            Plain::Null => "!!null",
            Plain::Bool(_) => "!!bool",
            Plain::Int(_) | Plain::Uint(_) => "!!int",
            Plain::Float(_) => "!!float",
            Plain::Timestamp => "!!timestamp",
            Plain::Text => "!!str",
        }
    }
}

pub fn is_break(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// The first document of the text, or None when it holds none.
pub fn parse(text: &str) -> Result<Option<Document>, String> {
    panics::catch(|| build(text)).map_err(|_| "yaml: cannot read this document".to_owned())?
}

enum Open {
    Sequence(Vec<NodeId>),
    Mapping(Vec<(NodeId, NodeId)>, Option<NodeId>),
}

fn build(text: &str) -> Result<Option<Document>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let last_line = text.rsplit(is_break).next().unwrap_or_default();
    let unended = !last_line.trim_matches([' ', '\t']).is_empty();
    // The library panics on a block text that the end of the document cuts off.
    let ended_text = format!("{text}{}", if unended { "\n" } else { "" });
    let mut bytes = ended_text.as_bytes();
    let mut parser = Parser::new();
    parser.set_input_string(&mut bytes);
    let mut nodes: Vec<Node> = Vec::new();
    let mut anchors: HashMap<String, NodeId> = HashMap::new();
    let mut open: Vec<(NodeId, Open)> = Vec::new();
    loop {
        let Event {
            data,
            start_mark,
            end_mark,
            ..
        } = match parser.parse() {
            Ok(event) => event,
            Err(err) => {
                if err.kind() == ErrorKind::Parser
                    && let Some(mark) = err.problem_mark()
                {
                    look_ahead(&ended_text, mark.index)?;
                }
                return Err(parser_error(&err));
            }
        };
        let id = NodeId(nodes.len());
        let line = start_mark.line + 1;
        let mut add = |kind, anchor: Option<String>, tag: String, value: String| {
            if let Some(anchor) = anchor {
                anchors.insert(anchor, id);
            }
            nodes.push(Node {
                kind,
                tag,
                value,
                line,
            });
        };
        let mut ended = id;
        match data {
            EventData::StreamStart { .. } | EventData::DocumentStart { .. } => continue,
            EventData::StreamEnd | EventData::DocumentEnd { .. } => return Ok(None),
            EventData::Alias { anchor } => {
                let Some(&named) = anchors.get(&anchor) else {
                    return Err(format!("yaml: unknown anchor '{anchor}' referenced"));
                };
                let node = Node {
                    kind: Kind::Alias(named),
                    tag: String::new(),
                    value: anchor,
                    line,
                };
                nodes.push(node);
            }
            EventData::Scalar {
                anchor,
                tag,
                mut value,
                style,
                ..
            } => {
                let in_block = matches!(style, ScalarStyle::Literal | ScalarStyle::Folded);
                if in_block && end_mark.index > text.len() as u64 && value.ends_with('\n') {
                    value.pop();
                }
                let quoted = !matches!(style, ScalarStyle::Plain | ScalarStyle::Any);
                let tag = given(tag).unwrap_or_else(|| {
                    let implied = match (quoted, &value[..]) {
                        (true, _) => "!!str",
                        (false, "<<") => "!!merge",
                        (false, value) => resolve_plain(value).tag(),
                    };
                    implied.to_owned()
                });
                add(Kind::Scalar, anchor, tag, value);
            }
            EventData::SequenceStart { anchor, tag, .. } => {
                let tag = given(tag).unwrap_or_else(|| "!!seq".to_owned());
                add(Kind::Sequence(Vec::new()), anchor, tag, String::new());
                open.push((id, Open::Sequence(Vec::new())));
                refuse_too_deep(&open)?;
                continue;
            }
            EventData::MappingStart { anchor, tag, .. } => {
                let tag = given(tag).unwrap_or_else(|| "!!map".to_owned());
                add(Kind::Mapping(Vec::new()), anchor, tag, String::new());
                open.push((id, Open::Mapping(Vec::new(), None)));
                refuse_too_deep(&open)?;
                continue;
            }
            EventData::SequenceEnd | EventData::MappingEnd => {
                let Some((id, held)) = open.pop() else {
                    continue;
                };
                nodes[id.0].kind = match held {
                    Open::Sequence(items) => Kind::Sequence(items),
                    Open::Mapping(pairs, _) => Kind::Mapping(pairs),
                };
                ended = id;
            }
        }
        match open.last_mut() {
            None => {
                let end = parser.parse().map_err(|err| parser_error(&err))?;
                look_ahead(&ended_text, end.start_mark.index)?;
                return Ok(Some(Document { nodes, root: ended }));
            }
            Some((_, Open::Sequence(items))) => items.push(ended),
            Some((_, Open::Mapping(pairs, key))) => match key.take() {
                Some(key) => pairs.push((key, ended)),
                None => *key = Some(ended),
            },
        }
    }
}

fn refuse_too_deep(open: &[(NodeId, Open)]) -> Result<(), String> {
    match open.len() > MAX_DEPTH {
        true => Err(format!("yaml: exceeded max depth of {MAX_DEPTH}")),
        false => Ok(()),
    }
}

/// Refuses what yaml.v3 stumbles over first: it has read two tokens past the one it looks at.
fn look_ahead(text: &str, end: u64) -> Result<(), String> {
    let mut input = text.as_bytes();
    let mut scanner = Scanner::new();
    scanner.set_input_string(&mut input);
    let mut left = 3;
    for token in scanner {
        let token = token.map_err(|err| parser_error(&err))?;
        if token.start_mark.index >= end && (left < 3 || token.data != TokenData::BlockEnd) {
            left -= 1;
        }
        if left == 0 {
            break;
        }
    }
    Ok(())
}

/// The line that yaml.v3 names: one short for an error that its parser found and not its scanner.
fn parser_error(err: &Error) -> String {
    let line = |mark: Option<Mark>| mark.map(|mark| mark.line).filter(|&at| at != 0);
    let line = line(err.context_mark()).or(line(err.problem_mark()));
    let place = match line {
        Some(line) if err.kind() == ErrorKind::Scanner => format!("line {}: ", line + 1),
        Some(line) => format!("line {line}: "),
        None => String::new(),
    };
    format!("yaml: {place}{}", err.problem())
}

fn given(tag: Option<String>) -> Option<String> {
    let tag = tag.filter(|tag| !tag.is_empty() && tag != "!")?;
    Some(match tag.strip_prefix(LONG_TAG) {
        Some(name) => format!("!!{name}"),
        None => tag,
    })
}

/// The type of a value that has no quotes and no tag. "<<" is a text here.
pub fn resolve_plain(value: &str) -> Plain {
    if timestamp(value).is_some() {
        return Plain::Timestamp;
    }
    resolve_untimed(value)
}

fn resolve_untimed(value: &str) -> Plain {
    match value {
        "" | "~" | "null" | "Null" | "NULL" => return Plain::Null,
        "true" | "True" | "TRUE" => return Plain::Bool(true),
        "false" | "False" | "FALSE" => return Plain::Bool(false),
        ".nan" | ".NaN" | ".NAN" => return Plain::Float(f64::NAN),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => {
            return Plain::Float(f64::INFINITY);
        }
        "-.inf" | "-.Inf" | "-.INF" => return Plain::Float(f64::NEG_INFINITY),
        _ => {}
    }
    match value.as_bytes()[0] {
        b'.' => float(value).map_or(Plain::Text, Plain::Float),
        b'0'..=b'9' | b'+' | b'-' => number(&value.replace('_', "")),
        _ => Plain::Text,
    }
}

fn number(plain: &str) -> Plain {
    let unsigned = plain.strip_prefix(['+', '-']).unwrap_or(plain);
    let sign = &plain[..plain.len() - unsigned.len()];
    let prefix = unsigned.get(..2).unwrap_or("").to_ascii_lowercase();
    let (radix, digits) = match &prefix[..] {
        "0x" => (16, &unsigned[2..]),
        "0b" => (2, &unsigned[2..]),
        "0o" => (8, &unsigned[2..]),
        _ if unsigned.len() > 1 && unsigned.starts_with('0') => (8, &unsigned[1..]),
        _ => (10, unsigned),
    };
    if let Some(whole) = whole(sign, digits, radix) {
        return whole;
    }
    if let Some(value) = float(plain) {
        return Plain::Float(value);
    }
    let signed_after_prefix = [("0b", 2), ("0o", 8)].iter().find_map(|&(prefix, radix)| {
        let rest = plain.strip_prefix(prefix)?;
        let digits = rest.strip_prefix(['+', '-'])?;
        whole(&rest[..1], digits, radix)
    });
    signed_after_prefix.unwrap_or(Plain::Text)
}

fn whole(sign: &str, digits: &str, radix: u32) -> Option<Plain> {
    if !digits.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    if let Ok(value) = i64::from_str_radix(&format!("{sign}{digits}"), radix) {
        return Some(Plain::Int(value));
    }
    let value = u64::from_str_radix(digits, radix).ok()?;
    sign.is_empty().then_some(Plain::Uint(value))
}

/// ^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$, and no more than a float holds.
fn float(text: &str) -> Option<f64> {
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    fn unsigned(text: &str) -> &str {
        text.strip_prefix(['+', '-']).unwrap_or(text)
    }
    let (mantissa, exponent) = match unsigned(text).split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, unsigned(exponent)),
        None => (unsigned(text), "0"),
    };
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
    let is_float = !(whole.is_empty() && part.is_empty())
        && digits(whole)
        && digits(part)
        && !exponent.is_empty()
        && digits(exponent);
    let value: f64 = text.parse().ok().filter(|_| is_float)?;
    value.is_finite().then_some(value)
}

/// One of the four layouts of yaml.v3's timestamps, as Go's JSON writes that time.
pub fn timestamp(text: &str) -> Option<String> {
    let mut rest = text;
    let mut number = |min: usize, max: usize, before: &str| {
        rest = rest.strip_prefix(before)?;
        let digits = rest
            .bytes()
            .take(max)
            .take_while(u8::is_ascii_digit)
            .count();
        if digits < min {
            return None;
        }
        let n: u32 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        Some(n)
    };
    let year = number(4, 4, "")?;
    let month = number(1, 2, "-")?;
    let day = number(1, 2, "-")?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if day == 0 || day > days {
        return None;
    }
    let date = format!("{year:04}-{month:02}-{day:02}");
    if rest.is_empty() {
        return Some(format!("{date}T00:00:00Z"));
    }
    let zoned = !rest.starts_with(' ');
    rest = if zoned {
        rest.strip_prefix(['T', 't'])?
    } else {
        rest.trim_start_matches(' ')
    };
    let mut number = |before: &str| {
        rest = rest.strip_prefix(before)?;
        let digits = rest.bytes().take(2).take_while(u8::is_ascii_digit).count();
        let n: u32 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        Some(n)
    };
    let hour = number("")?;
    let minute = number(":")?;
    let second = number(":")?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut fraction = String::new();
    if let Some(after) = rest.strip_prefix(['.', ',']) {
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            let nanos: String = after[..digits].chars().take(9).collect();
            let nanos = nanos.trim_end_matches('0');
            if !nanos.is_empty() {
                fraction = format!(".{nanos}");
            }
            rest = &after[digits..];
        }
    }
    let zone = if !zoned {
        rest.is_empty().then(|| "Z".to_string())?
    } else {
        zone(rest)?
    };
    Some(format!(
        "{date}T{hour:02}:{minute:02}:{second:02}{fraction}{zone}"
    ))
}

fn zone(text: &str) -> Option<String> {
    if text == "Z" {
        return Some("Z".to_string());
    }
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5].iter().all(|&i| bytes[i].is_ascii_digit());
    if !shaped {
        return None;
    }
    let hours: u32 = text[1..3].parse().ok()?;
    let minutes: u32 = text[4..].parse().ok()?;
    let offset = hours * 60 + minutes;
    if hours > 24 || minutes > 60 || offset >= 24 * 60 {
        return None;
    }
    Some(match offset {
        0 => "Z".to_string(),
        _ => format!("{}{:02}:{:02}", &text[..1], offset / 60, offset % 60),
    })
}

struct Pair<'a> {
    key: NodeId,
    name: &'a str,
    value: NodeId,
    /// Whether the mapping has had this name already, by an alias or in another spelling.
    again: bool,
}

/// Reads a document into a type, as yaml.v3 does with KnownFields: it goes on past a value of another type, and fails at
/// the end with all of them.
pub struct Decoder<'d> {
    document: &'d Document,
    errors: Vec<String>,
    inside: Vec<NodeId>,
    depth: usize,
    max_depth: usize,
    decoded: usize,
    aliased: usize,
}

/// Err ends the reading at once. Ok tells whether there was a value of the type.
pub type Decoded = Result<bool, String>;

pub fn read<'d>(
    document: &'d Document,
    into: impl FnOnce(&mut Decoder<'d>, NodeId) -> Decoded,
) -> Result<(), String> {
    read_to(document, usize::MAX, into)
}

/// Refuses a document whose values nest deeper, for a reader that calls itself for each level.
pub fn read_to<'d>(
    document: &'d Document,
    max_depth: usize,
    into: impl FnOnce(&mut Decoder<'d>, NodeId) -> Decoded,
) -> Result<(), String> {
    let mut decoder = Decoder {
        document,
        errors: Vec::new(),
        inside: Vec::new(),
        depth: 0,
        max_depth,
        decoded: 0,
        aliased: 0,
    };
    into(&mut decoder, document.root)?;
    match &decoder.errors[..] {
        [] => Ok(()),
        errors => Err(format!(
            "yaml: unmarshal errors:\n  {}",
            errors.join("\n  ")
        )),
    }
}

impl<'d> Decoder<'d> {
    fn node(&self, id: NodeId) -> &'d Node {
        &self.document.nodes[id.0]
    }

    fn target(&self, id: NodeId) -> &'d Node {
        match self.node(id).kind {
            Kind::Alias(named) => self.node(named),
            _ => self.node(id),
        }
    }

    pub fn line(&self, id: NodeId) -> u64 {
        self.node(id).line
    }

    pub fn is_null(&self, id: NodeId) -> bool {
        self.target(id).tag == "!!null"
    }

    pub fn is_sequence(&self, id: NodeId) -> bool {
        matches!(self.target(id).kind, Kind::Sequence(_))
    }

    pub fn is_mapping(&self, id: NodeId) -> bool {
        matches!(self.target(id).kind, Kind::Mapping(_))
    }

    /// Whether each key of the mapping is a text, so that a map from texts holds it.
    pub fn has_text_keys(&self, id: NodeId) -> bool {
        let Kind::Mapping(pairs) = &self.target(id).kind else {
            return false;
        };
        let mut tags = pairs.iter().map(|&(key, _)| &self.target(key).tag[..]);
        tags.all(|tag| tag == "!!str" || tag == "!!merge")
    }

    /// Follows an alias and refuses a document that is mostly made of them.
    fn entered(&mut self, id: NodeId, read: impl FnOnce(&mut Self, NodeId) -> Decoded) -> Decoded {
        self.decoded += 1;
        self.aliased += usize::from(!self.inside.is_empty());
        let share = self.aliased as f64 / self.decoded as f64;
        if self.aliased > 100 && self.decoded > 1000 && share > allowed_alias_share(self.decoded) {
            return Err("yaml: document contains excessive aliasing".into());
        }
        if self.depth == self.max_depth {
            return Err(format!("yaml: exceeded max depth of {}", self.max_depth));
        }
        self.depth += 1;
        let done = stacker::maybe_grow(RED_ZONE, MORE_STACK, || self.followed(id, read));
        self.depth -= 1;
        done
    }

    fn followed(&mut self, id: NodeId, read: impl FnOnce(&mut Self, NodeId) -> Decoded) -> Decoded {
        let Kind::Alias(named) = self.node(id).kind else {
            return read(self, id);
        };
        if self.inside.contains(&id) {
            let name = &self.node(id).value;
            return Err(format!("yaml: anchor '{name}' value contains itself"));
        }
        self.inside.push(id);
        let done = self.entered(named, read);
        self.inside.pop();
        done
    }

    fn mismatch(&mut self, id: NodeId, wanted: &str) -> Decoded {
        if let Kind::Mapping(pairs) = &self.node(id).kind
            && self.repeats(pairs)
        {
            return Ok(false);
        }
        let Node {
            tag, value, line, ..
        } = self.node(id);
        let value = match (&tag[..], value.len()) {
            ("!!seq" | "!!map", _) => value.clone(),
            (_, 11..) => format!(" `{}...`", tolerant_text(&value.as_bytes()[..7])),
            _ => format!(" `{value}`"),
        };
        let error = format!("line {line}: cannot unmarshal {tag}{value} into {wanted}");
        self.errors.push(error);
        Ok(false)
    }

    /// The value and its text, or None when it is no scalar.
    fn scalar(&self, id: NodeId) -> Result<Option<(Plain, String)>, String> {
        let Node {
            kind, tag, value, ..
        } = self.node(id);
        if !matches!(kind, Kind::Scalar) {
            return Ok(None);
        }
        let found = match &tag[..] {
            "!!null" | "!!bool" | "!!int" | "!!float" => resolve_untimed(value),
            "!!timestamp" => resolve_plain(value),
            "!!binary" => {
                let text = from_base64(value)
                    .ok_or("yaml: !!binary value contains invalid base64 data")?;
                return Ok(Some((Plain::Text, text)));
            }
            _ => Plain::Text,
        };
        let found = match (&tag[..], found) {
            ("!!float", Plain::Int(whole)) => Plain::Float(whole as f64),
            (tag, found) => {
                let resolvable = matches!(
                    tag,
                    "!!null" | "!!bool" | "!!int" | "!!float" | "!!timestamp"
                );
                if resolvable && found.tag() != tag {
                    let found = found.tag();
                    return Err(format!("yaml: cannot decode {found} `{value}` as a {tag}"));
                }
                found
            }
        };
        Ok(Some((found, value.clone())))
    }

    /// Hands over a value that is no list and no map, with its text.
    pub fn plain(
        &mut self,
        id: NodeId,
        wanted: &str,
        take: impl FnOnce(Plain, String) -> Decoded,
    ) -> Decoded {
        self.entered(id, |decoder, id| match decoder.scalar(id)? {
            Some((found, text)) => take(found, text),
            None => decoder.mismatch(id, wanted),
        })
    }

    pub fn text(&mut self, id: NodeId, into: &mut String) -> Decoded {
        self.entered(id, |decoder, id| match decoder.scalar(id)? {
            None => decoder.mismatch(id, "string"),
            Some((Plain::Null, _)) => Ok(false),
            Some((_, text)) => {
                *into = text;
                Ok(true)
            }
        })
    }

    pub fn int(&mut self, id: NodeId, into: &mut i64) -> Decoded {
        self.entered(id, |decoder, id| {
            *into = match decoder.scalar(id)? {
                Some((Plain::Null, _)) => return Ok(false),
                Some((Plain::Int(value), _)) => value,
                Some((Plain::Float(value), _)) if value <= i64::MAX as f64 => value as i64,
                _ => return decoder.mismatch(id, "int"),
            };
            Ok(true)
        })
    }

    pub fn flag(&mut self, id: NodeId, into: &mut Option<bool>) -> Decoded {
        self.entered(id, |decoder, id| {
            *into = match decoder.scalar(id)? {
                Some((Plain::Null, _)) => None,
                Some((Plain::Bool(value), _)) => Some(value),
                Some((Plain::Text, text)) => match &text[..] {
                    "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => Some(true),
                    "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => Some(false),
                    _ => return decoder.mismatch(id, "bool"),
                },
                _ => return decoder.mismatch(id, "bool"),
            };
            Ok(true)
        })
    }

    pub fn texts(&mut self, id: NodeId, into: &mut Vec<String>) -> Decoded {
        into.clear();
        self.items(id, "[]string", |decoder, item| {
            let mut text = String::new();
            if decoder.text(item, &mut text)? {
                into.push(text);
            }
            Ok(())
        })
    }

    /// The items of a list. A null is an empty one.
    pub fn items(
        &mut self,
        id: NodeId,
        wanted: &str,
        mut each: impl FnMut(&mut Self, NodeId) -> Result<(), String>,
    ) -> Decoded {
        self.entered(id, |decoder, id| {
            let Kind::Sequence(items) = &decoder.node(id).kind else {
                return match decoder.scalar(id)? {
                    Some((Plain::Null, _)) => Ok(true),
                    _ => decoder.mismatch(id, wanted),
                };
            };
            for &item in items {
                each(decoder, item)?;
            }
            Ok(true)
        })
    }

    /// The field tells whether the type has one of that name.
    pub fn structure(
        &mut self,
        id: NodeId,
        name: &str,
        mut field: impl FnMut(&mut Self, &str, NodeId) -> Decoded,
    ) -> Decoded {
        let mut unknown = HashSet::new();
        self.mapping(
            id,
            name,
            &mut None,
            &mut Self::name,
            &mut |decoder, pair| {
                let (found, line) = (pair.name, decoder.line(pair.key));
                let error = if unknown.contains(found) {
                    "not found"
                } else if pair.again {
                    "already set"
                } else if !field(decoder, found, pair.value)? {
                    unknown.insert(found.to_owned());
                    "not found"
                } else {
                    return Ok(());
                };
                let error = format!("line {line}: field {found} {error} in type {name}");
                decoder.errors.push(error);
                Ok(())
            },
        )
    }

    /// The pairs of a map from texts, and those that it merges and does not have itself. False for a null.
    pub fn pairs(
        &mut self,
        id: NodeId,
        wanted: &str,
        mut each: impl FnMut(&mut Self, &str, NodeId) -> Result<(), String>,
    ) -> Decoded {
        self.mapping(
            id,
            wanted,
            &mut None,
            &mut Self::name,
            &mut |decoder, pair| each(decoder, pair.name, pair.value),
        )
    }

    fn name(&mut self, key: NodeId) -> Result<Option<String>, String> {
        let mut name = String::new();
        Ok(self.text(key, &mut name)?.then_some(name))
    }

    fn mapping(
        &mut self,
        id: NodeId,
        wanted: &str,
        merged: &mut Option<HashSet<String>>,
        name: &mut dyn FnMut(&mut Self, NodeId) -> Result<Option<String>, String>,
        each: &mut dyn FnMut(&mut Self, Pair) -> Result<(), String>,
    ) -> Decoded {
        self.entered(id, |decoder, id| {
            let Kind::Mapping(pairs) = &decoder.node(id).kind else {
                return match decoder.scalar(id)? {
                    Some((Plain::Null, _)) => Ok(false),
                    _ => decoder.mismatch(id, wanted),
                };
            };
            if decoder.repeats(pairs) {
                return Ok(false);
            }
            let mut merge = None;
            let mut own = HashSet::new();
            for &(key, value) in pairs {
                if decoder.node(key).tag == "!!merge" && decoder.node(key).value == "<<" {
                    merge = Some(value);
                    continue;
                }
                let Some(name) = name(decoder, key)? else {
                    continue;
                };
                if merged
                    .as_mut()
                    .is_some_and(|seen| !seen.insert(name.clone()))
                {
                    continue;
                }
                let again = !own.insert(name.clone());
                let name = &name;
                each(
                    decoder,
                    Pair {
                        key,
                        name,
                        value,
                        again,
                    },
                )?;
            }
            let Some(merge) = merge else {
                return Ok(true);
            };
            // yaml.v3 compares the keys with their types, so 1 does not stand for "1".
            let mut named = HashSet::from(["<<".to_owned()]);
            for &(key, _) in pairs {
                let target = decoder.target(key);
                if !matches!(
                    &target.tag[..],
                    "!!null" | "!!bool" | "!!int" | "!!float" | "!!timestamp"
                ) {
                    named.insert(target.value.clone());
                }
            }
            let mut own = Some(named);
            let seen = match merged {
                Some(_) => merged,
                None => &mut own,
            };
            let sources = match &decoder.node(merge).kind {
                Kind::Sequence(sources) => &sources[..],
                _ => &[merge],
            };
            for &source in sources {
                if !decoder.is_mapping(source) {
                    return Err(
                        "yaml: map merge requires map or sequence of maps as the value".into(),
                    );
                }
                decoder.mapping(source, wanted, seen, name, each)?;
            }
            Ok(true)
        })
    }

    fn repeats(&mut self, pairs: &[(NodeId, NodeId)]) -> bool {
        let mut places: HashMap<_, Vec<usize>> = HashMap::new();
        let mut repeated = Vec::new();
        for (at, &(key, _)) in pairs.iter().enumerate() {
            let key = self.node(key);
            let same = (std::mem::discriminant(&key.kind), &key.value[..]);
            let earlier = places.entry(same).or_default();
            repeated.extend(earlier.iter().map(|&earlier| (earlier, at)));
            earlier.push(at);
        }
        repeated.sort_unstable();
        for &(earlier, at) in &repeated {
            let (earlier, key) = (self.node(pairs[earlier].0), self.node(pairs[at].0));
            self.errors.push(format!(
                "line {}: mapping key {} already defined at line {}",
                key.line,
                quote(&key.value),
                earlier.line
            ));
        }
        !repeated.is_empty()
    }

    /// Reads the value for its errors alone.
    pub fn anything(&mut self, id: NodeId) -> Decoded {
        if self.is_sequence(id) {
            return self.items(id, "", |decoder, item| decoder.anything(item).map(|_| ()));
        }
        if !self.is_mapping(id) {
            return self.plain(id, "", |_, _| Ok(true));
        }
        let mut key = |decoder: &mut Self, key| {
            decoder.anything(key)?;
            if decoder.is_sequence(key) || decoder.is_mapping(key) {
                return Err("yaml: invalid map key".into());
            }
            Ok(Some(decoder.target(key).value.clone()))
        };
        self.mapping(id, "", &mut None, &mut key, &mut |decoder, pair| {
            decoder.anything(pair.value).map(|_| ())
        })
    }
}

/// yaml.v3's: 99 % of a small document, less for a larger one, and 10 % from 4,000,000 values on.
fn allowed_alias_share(decoded: usize) -> f64 {
    let past = (decoded as f64 - 400_000.0) / 3_600_000.0;
    0.99 - 0.89 * past.clamp(0.0, 1.0)
}

fn from_base64(value: &str) -> Option<String> {
    let config = GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true);
    let value = value.replace(['\r', '\n'], "");
    let bytes = GeneralPurpose::new(&STANDARD, config).decode(value).ok()?;
    Some(tolerant_text(&bytes).into_owned())
}
