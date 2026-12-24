//! What yaml.v3 makes of a document: its tree, the types of plain values, and the errors that it gathers.

use std::collections::{HashMap, HashSet};

use attn_rt::golang::{quote, tolerant_text};
use attn_rt::panics;
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use libyaml_safer::{Error, ErrorKind, Event, EventData, Parser, ScalarStyle};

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
        } = parser.parse().map_err(|err| parser_error(&err))?;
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
                let end = parser.parse();
                end.map_err(|err| parser_error(&err))?;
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

/// The line that yaml.v3 names: one short for an error that its parser found and not its scanner.
fn parser_error(err: &Error) -> String {
    let line = |mark: Option<libyaml_safer::Mark>| mark.map(|mark| mark.line).filter(|&at| at != 0);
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
    if is_timestamp(value) {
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

/// 2006-1-2, alone or with a time as RFC 3339 writes it, or with a space and no zone.
fn is_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 5 || !bytes[..4].iter().all(u8::is_ascii_digit) || bytes[4] != b'-' {
        return false;
    }
    fn short<'a>(text: &'a str, after: &str) -> Option<(i64, &'a str)> {
        let digits = text.bytes().take(2).take_while(u8::is_ascii_digit).count();
        let rest = text[digits..].strip_prefix(after)?;
        Some((text[..digits].parse().ok()?, rest))
    }
    let read = || {
        let (month, rest) = short(&text[5..], "-")?;
        let (day, rest) = short(rest, "")?;
        let year = text[..4].parse().ok()?;
        let month = i8::try_from(month).ok()?;
        jiff::civil::Date::new(year, month, i8::try_from(day).ok()?).ok()?;
        let Some(mark) = rest.chars().next() else {
            return Some(());
        };
        let rest = rest.strip_prefix(['T', 't', ' '])?;
        let (hour, rest) = short(rest, ":")?;
        let (minute, rest) = short(rest, ":")?;
        let (second, mut rest) = short(rest, "")?;
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        if let Some(fraction) = rest.strip_prefix(['.', ',']) {
            let after = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
            if after.len() == fraction.len() {
                return None;
            }
            rest = after;
        }
        let zone = rest.as_bytes();
        let zoned = match zone {
            b"Z" => true,
            [b'+' | b'-', a, b, b':', c, d] => {
                let digits = [a, b, c, d].iter().all(|b| b.is_ascii_digit());
                let two = |a: &u8, b: &u8| (a - b'0') * 10 + (b - b'0');
                digits && two(a, b) <= 24 && two(c, d) <= 60
            }
            _ => false,
        };
        let fits = if mark == ' ' { zone.is_empty() } else { zoned };
        fits.then_some(())
    };
    read().is_some()
}

/// Reads a document into a type, as yaml.v3 does with KnownFields: it goes on past a value of another type, and fails at
/// the end with all of them.
pub struct Decoder<'d> {
    document: &'d Document,
    errors: Vec<String>,
    inside: Vec<NodeId>,
    decoded: usize,
    aliased: usize,
}

/// Err ends the reading at once. Ok tells whether there was a value of the type.
type Decoded = Result<bool, String>;

pub fn read<'d>(
    document: &'d Document,
    into: impl FnOnce(&mut Decoder<'d>, NodeId) -> Decoded,
) -> Result<(), String> {
    let mut decoder = Decoder {
        document,
        errors: Vec::new(),
        inside: Vec::new(),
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

/// The names at the top of the document, which is read as a map of anything.
pub fn top_fields(document: Option<&Document>) -> Result<HashSet<String>, String> {
    let mut names = HashSet::new();
    let Some(document) = document else {
        return Ok(names);
    };
    read(document, |decoder, root| {
        decoder.pairs(root, "map[string]interface {}", |decoder, key, value| {
            let mut name = String::new();
            if decoder.text(key, &mut name)? {
                names.insert(name);
                decoder.anything(value)?;
            }
            Ok(())
        })
    })?;
    Ok(names)
}

impl<'d> Decoder<'d> {
    fn node(&self, id: NodeId) -> &'d Node {
        &self.document.nodes[id.0]
    }

    /// Follows an alias and refuses a document that is mostly made of them.
    fn entered(&mut self, id: NodeId, read: impl FnOnce(&mut Self, NodeId) -> Decoded) -> Decoded {
        self.decoded += 1;
        self.aliased += usize::from(!self.inside.is_empty());
        let share = self.aliased as f64 / self.decoded as f64;
        if self.aliased > 100 && self.decoded > 1000 && share > allowed_alias_share(self.decoded) {
            return Err("yaml: document contains excessive aliasing".into());
        }
        let Kind::Alias(named) = self.node(id).kind else {
            return stacker::maybe_grow(RED_ZONE, MORE_STACK, || read(self, id));
        };
        if self.inside.contains(&id) {
            let name = &self.node(id).value;
            return Err(format!("yaml: anchor '{name}' value contains itself"));
        }
        self.inside.push(id);
        let done = stacker::maybe_grow(RED_ZONE, MORE_STACK, || self.entered(named, read));
        self.inside.pop();
        done
    }

    fn mismatch(&mut self, id: NodeId, wanted: &str) -> Decoded {
        let Node {
            tag, value, line, ..
        } = self.node(id);
        let value = match (&tag[..], value.len()) {
            ("!!seq" | "!!map", _) => String::new(),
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
        self.entered(id, |decoder, id| {
            into.clear();
            let Kind::Sequence(items) = &decoder.node(id).kind else {
                return match decoder.scalar(id)? {
                    Some((Plain::Null, _)) => Ok(true),
                    _ => decoder.mismatch(id, "[]string"),
                };
            };
            for &item in items {
                let mut text = String::new();
                if decoder.text(item, &mut text)? {
                    into.push(text);
                }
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
        self.pairs(id, name, |decoder, key, value| {
            let mut found = String::new();
            if decoder.text(key, &mut found)? && !field(decoder, &found, value)? {
                let line = decoder.node(key).line;
                let error = format!("line {line}: field {found} not found in type {name}");
                decoder.errors.push(error);
            }
            Ok(())
        })
    }

    /// The pairs of a mapping, and those that it merges and does not have itself. False for a null.
    pub fn pairs(
        &mut self,
        id: NodeId,
        wanted: &str,
        mut each: impl FnMut(&mut Self, NodeId, NodeId) -> Result<(), String>,
    ) -> Decoded {
        self.pairs_except(id, wanted, &mut None, &mut each)
    }

    fn pairs_except(
        &mut self,
        id: NodeId,
        wanted: &str,
        merged: &mut Option<HashSet<String>>,
        each: &mut dyn FnMut(&mut Self, NodeId, NodeId) -> Result<(), String>,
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
            for &(key, value) in pairs {
                if decoder.node(key).tag == "!!merge" {
                    merge = Some(value);
                    continue;
                }
                let name = &decoder.node(key).value;
                if merged.as_mut().is_none_or(|seen| seen.insert(name.clone())) {
                    each(decoder, key, value)?;
                }
            }
            let Some(merge) = merge else {
                return Ok(true);
            };
            let named = pairs
                .iter()
                .map(|&(key, _)| decoder.node(key).value.clone());
            let named: HashSet<String> = named.collect();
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
                let named = match decoder.node(source).kind {
                    Kind::Alias(named) => named,
                    _ => source,
                };
                if !matches!(decoder.node(named).kind, Kind::Mapping(_)) {
                    return Err(
                        "yaml: map merge requires map or sequence of maps as the value".into(),
                    );
                }
                decoder.pairs_except(source, wanted, seen, each)?;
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

    fn anything(&mut self, id: NodeId) -> Decoded {
        self.entered(id, |decoder, id| match &decoder.node(id).kind {
            Kind::Sequence(items) => {
                for &item in items {
                    decoder.anything(item)?;
                }
                Ok(true)
            }
            Kind::Mapping(_) => decoder.pairs(id, "", |decoder, key, value| {
                decoder.anything(key)?;
                let named = match decoder.node(key).kind {
                    Kind::Alias(named) => named,
                    _ => key,
                };
                if matches!(
                    decoder.node(named).kind,
                    Kind::Sequence(_) | Kind::Mapping(_)
                ) {
                    return Err("yaml: invalid map key".into());
                }
                decoder.anything(value)?;
                Ok(())
            }),
            _ => decoder.scalar(id).map(|_| true),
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
