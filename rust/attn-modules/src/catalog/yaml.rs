//! YAML into the catalog's types, as yaml.v3 decodes it with KnownFields on.

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_rt::golang::quote;
use attn_rt::panics;
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use libyaml_safer::{ErrorKind, EventData, Mark, Parser, ScalarStyle, Scanner, TokenData};
use serde_json::{Map, Number, Value};

use super::{
    Arg, Command, Effect, Error, FamilyFile, FamilyMap, Flag, Group, MapRow, Reference, Runs,
    ScriptTool, Section, Server, ServerFile, Type, TypesFile,
};

// types.yaml, the deepest file of internal/catalog/content, nests 11 levels (2026-12-24). yaml.v3 allows
// 10,000, which would overflow the stack of a thread that walks the values.
pub(super) const MAX_DEPTH: usize = 128;

// yaml.v3 allows no more.
const MAX_OPEN: usize = 10_000;

const TAG_PREFIX: &str = "tag:yaml.org,2002:";

const UNREADABLE: &str =
    "yaml: the reader stopped on this text, as it does on a tag that a comma follows";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Scalar,
    Sequence,
    Mapping,
    Alias,
}

struct Node {
    kind: Kind,
    /// Short, as !!str. Empty for an alias.
    tag: String,
    /// The anchor's name for an alias.
    value: String,
    line: u64,
    content: Vec<usize>,
    target: usize,
}

enum Resolved {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Text(String),
    /// Written as Go's JSON writes a time.
    Time(String),
}

impl Resolved {
    fn tag(&self) -> &'static str {
        match self {
            Resolved::Null => "!!null",
            Resolved::Bool(_) => "!!bool",
            Resolved::Int(_) | Resolved::Uint(_) => "!!int",
            Resolved::Float(_) => "!!float",
            Resolved::Text(_) => "!!str",
            Resolved::Time(_) => "!!timestamp",
        }
    }
}

pub(super) struct Scalar<'a> {
    resolved: Resolved,
    /// What a string takes: the scalar as it was written, or the bytes of a binary one.
    text: &'a str,
}

pub(super) trait Decode {
    /// As yaml.v3 names the type in an error.
    fn type_name(&self) -> &'static str;

    /// Whether a null sets the value.
    fn null(&mut self) -> bool {
        false
    }

    fn scalar(&mut self, _scalar: &Scalar<'_>) -> Result<bool, String> {
        Ok(false)
    }

    fn sequence(&mut self, _decoder: &mut Decoder, _node: usize) -> Result<bool, String> {
        Ok(false)
    }

    fn mapping(&mut self, _decoder: &mut Decoder, _node: usize) -> Result<bool, String> {
        Ok(false)
    }
}

trait Element: Decode + Default {
    const LIST: &'static str;
}

trait Record: Decode + Sized {
    fn field(&mut self, name: &str) -> Option<&mut dyn Decode>;
}

trait Table: Decode {
    type Value: Decode + Default;
    fn has(&self, key: &str) -> bool;
    fn put(&mut self, key: String, value: Self::Value);
}

pub(super) struct Decoder {
    nodes: Vec<Node>,
    errors: Vec<String>,
    expanding: HashSet<usize>,
    merged: Option<HashSet<String>>,
    decoded: usize,
    aliased: usize,
    alias_depth: usize,
    depth: usize,
}

pub(super) fn decode(data: &[u8], into: &mut dyn Decode) -> Result<(), String> {
    let (nodes, root) = panics::catch(|| compose(data)).map_err(|_| UNREADABLE.to_string())??;
    let mut decoder = Decoder {
        nodes,
        errors: Vec::new(),
        expanding: HashSet::new(),
        merged: None,
        decoded: 1,
        aliased: 0,
        alias_depth: 0,
        depth: 0,
    };
    decoder.unmarshal(root, into)?;
    if decoder.errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "yaml: unmarshal errors:\n  {}",
        decoder.errors.join("\n  ")
    ))
}

fn parse_failure(err: &libyaml_safer::Error) -> String {
    let scanner = u64::from(err.kind() == ErrorKind::Scanner);
    let line_of = |mark: Option<Mark>| mark.map(|mark| mark.line).filter(|&line| line != 0);
    match line_of(err.context_mark()).or_else(|| line_of(err.problem_mark())) {
        Some(line) => format!("yaml: line {}: {}", line + scanner, err.problem()),
        None => format!("yaml: {}", err.problem()),
    }
}

fn short_tag(tag: &str) -> String {
    match tag.strip_prefix(TAG_PREFIX) {
        Some(name) => format!("!!{name}"),
        None => tag.to_string(),
    }
}

fn explicit(tag: Option<&str>) -> Option<String> {
    let tag = tag.filter(|&tag| !tag.is_empty() && tag != "!")?;
    Some(short_tag(tag))
}

/// The nodes of the first document, and which of them is its root.
fn compose(data: &[u8]) -> Result<(Vec<Node>, usize), String> {
    let mut input = data;
    let mut parser = Parser::new();
    parser.set_input_string(&mut input);
    let mut nodes: Vec<Node> = Vec::new();
    let mut anchors: HashMap<String, usize> = HashMap::new();
    let mut open: Vec<usize> = Vec::new();
    loop {
        let event = match parser.parse() {
            Ok(event) => event,
            Err(err) => {
                if let Some(mark) = err
                    .problem_mark()
                    .filter(|_| err.kind() == ErrorKind::Parser)
                {
                    look_ahead(data, mark.index)?;
                }
                return Err(parse_failure(&err));
            }
        };
        let line = event.start_mark.line + 1;
        let number = nodes.len();
        let collection = |kind, tag: Option<String>, default: &str| Node {
            kind,
            tag: explicit(tag.as_deref()).unwrap_or_else(|| default.to_string()),
            value: String::new(),
            line,
            content: Vec::new(),
            target: 0,
        };
        let (node, anchor, opens) = match event.data {
            EventData::StreamStart { .. } | EventData::DocumentStart { .. } => continue,
            EventData::StreamEnd => return Err("EOF".to_string()),
            EventData::DocumentEnd { .. } => {
                look_ahead(data, event.start_mark.index)?;
                return Ok((nodes, 0));
            }
            EventData::SequenceEnd | EventData::MappingEnd => {
                open.pop();
                continue;
            }
            EventData::Alias { anchor } => {
                let Some(&target) = anchors.get(&anchor) else {
                    return Err(format!("yaml: unknown anchor '{anchor}' referenced"));
                };
                let node = Node {
                    target,
                    value: anchor,
                    ..collection(Kind::Alias, None, "")
                };
                (node, None, false)
            }
            EventData::Scalar {
                anchor,
                tag,
                value,
                style,
                ..
            } => {
                let plain = matches!(style, ScalarStyle::Plain | ScalarStyle::Any);
                let tag = match explicit(tag.as_deref()) {
                    Some(tag) => tag,
                    None if !plain => "!!str".to_string(),
                    None if value == "<<" => "!!merge".to_string(),
                    None => resolve("", &value)?.tag().to_string(),
                };
                let node = Node {
                    value,
                    ..collection(Kind::Scalar, Some(tag), "")
                };
                (node, anchor, false)
            }
            EventData::SequenceStart { anchor, tag, .. } => {
                (collection(Kind::Sequence, tag, "!!seq"), anchor, true)
            }
            EventData::MappingStart { anchor, tag, .. } => {
                (collection(Kind::Mapping, tag, "!!map"), anchor, true)
            }
        };
        if let Some(&parent) = open.last() {
            nodes[parent].content.push(number);
        }
        nodes.push(node);
        if let Some(anchor) = anchor {
            anchors.insert(anchor, number);
        }
        if opens {
            if open.len() == MAX_OPEN {
                return Err(format!("yaml: exceeded max depth of {MAX_OPEN}"));
            }
            open.push(number);
        }
    }
}

/// Refuses what yaml.v3 stumbles over first: it has read two tokens past the one it looks at.
fn look_ahead(data: &[u8], end: u64) -> Result<(), String> {
    let mut input = data;
    let mut scanner = Scanner::new();
    scanner.set_input_string(&mut input);
    let mut left = 3;
    for token in scanner {
        let token = token.map_err(|err| parse_failure(&err))?;
        if token.start_mark.index >= end && (left < 3 || token.data != TokenData::BlockEnd) {
            left -= 1;
        }
        if left == 0 {
            break;
        }
    }
    Ok(())
}

/// As yaml.v3 resolves a scalar under a tag, where an empty tag is a plain scalar without one.
fn resolve(tag: &str, value: &str) -> Result<Resolved, String> {
    let resolvable = [
        "",
        "!!str",
        "!!bool",
        "!!int",
        "!!float",
        "!!null",
        "!!timestamp",
    ];
    if tag == "!!str" || !resolvable.contains(&tag) {
        return Ok(Resolved::Text(value.to_string()));
    }
    let resolved = plain(tag, value);
    match resolved {
        _ if tag.is_empty() || tag == resolved.tag() => Ok(resolved),
        Resolved::Int(n) if tag == "!!float" => Ok(Resolved::Float(n as f64)),
        _ => Err(format!(
            "yaml: cannot decode {} `{value}` as a {tag}",
            resolved.tag()
        )),
    }
}

fn plain(tag: &str, value: &str) -> Resolved {
    let text = || Resolved::Text(value.to_string());
    match value {
        "" | "~" | "null" | "Null" | "NULL" => return Resolved::Null,
        "true" | "True" | "TRUE" => return Resolved::Bool(true),
        "false" | "False" | "FALSE" => return Resolved::Bool(false),
        ".nan" | ".NaN" | ".NAN" => return Resolved::Float(f64::NAN),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => {
            return Resolved::Float(f64::INFINITY);
        }
        "-.inf" | "-.Inf" | "-.INF" => return Resolved::Float(f64::NEG_INFINITY),
        _ => {}
    }
    match value.as_bytes()[0] {
        b'.' => finite(value).map_or_else(text, Resolved::Float),
        b'0'..=b'9' | b'+' | b'-' => {
            if (tag.is_empty() || tag == "!!timestamp")
                && let Some(time) = timestamp(value)
            {
                return Resolved::Time(time);
            }
            number(&value.replace('_', "")).unwrap_or_else(text)
        }
        _ => text(),
    }
}

fn finite(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn number(plain: &str) -> Option<Resolved> {
    let unsigned = plain.strip_prefix(['+', '-']).unwrap_or(plain);
    let negative = plain.starts_with('-');
    let prefixed = |letter: u8| {
        let bytes = unsigned.as_bytes();
        bytes.len() > 2 && bytes[0] == b'0' && bytes[1].to_ascii_lowercase() == letter
    };
    let (radix, digits) = if prefixed(b'x') {
        (16, &unsigned[2..])
    } else if prefixed(b'b') {
        (2, &unsigned[2..])
    } else if prefixed(b'o') {
        (8, &unsigned[2..])
    } else if unsigned.len() > 1 && unsigned.starts_with('0') {
        (8, &unsigned[1..])
    } else {
        (10, unsigned)
    };
    let signed = plain.len() != unsigned.len();
    if let Some(number) = whole(digits, radix, negative, signed) {
        return Some(number);
    }
    if is_yaml_float(plain)
        && let Some(n) = finite(plain)
    {
        return Some(Resolved::Float(n));
    }
    for (prefix, radix) in [("0b", 2), ("0o", 8)] {
        let Some(rest) = plain.strip_prefix(prefix) else {
            continue;
        };
        let after = rest.strip_prefix(['+', '-'])?;
        return whole(
            after,
            radix,
            rest.starts_with('-'),
            after.len() != rest.len(),
        );
    }
    None
}

/// An integer that fits an i64, or an unsigned one that fits a u64.
fn whole(digits: &str, radix: u32, negative: bool, signed: bool) -> Option<Resolved> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let magnitude = u64::from_str_radix(digits, radix).ok()?;
    if negative {
        return 0i64.checked_sub_unsigned(magnitude).map(Resolved::Int);
    }
    match i64::try_from(magnitude) {
        Ok(n) => Some(Resolved::Int(n)),
        Err(_) => (!signed).then_some(Resolved::Uint(magnitude)),
    }
}

fn is_yaml_float(text: &str) -> bool {
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => {
            let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            (mantissa, Some(exponent))
        }
        None => (unsigned, None),
    };
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    (!whole.is_empty() || !part.is_empty())
        && digits(whole)
        && digits(part)
        && exponent.is_none_or(|exponent| !exponent.is_empty() && digits(exponent))
}

/// One of the four layouts of yaml.v3's timestamps, as Go's JSON writes that time.
fn timestamp(text: &str) -> Option<String> {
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

fn from_base64(value: &str) -> Result<String, String> {
    let config = GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical);
    let value = value.replace(['\r', '\n'], "");
    let bytes = GeneralPurpose::new(&STANDARD, config)
        .decode(value)
        .map_err(|_| "yaml: !!binary value contains invalid base64 data".to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

// yaml.v3's bounds on the share of decodes that aliases may cause.
fn allowed_alias_ratio(decoded: usize) -> f64 {
    const LOW: usize = 400_000;
    const HIGH: usize = 4_000_000;
    match decoded {
        ..=LOW => 0.99,
        HIGH.. => 0.10,
        _ => 0.99 - 0.89 * ((decoded - LOW) as f64 / (HIGH - LOW) as f64),
    }
}

impl Decoder {
    fn unmarshal(&mut self, node: usize, out: &mut dyn Decode) -> Result<bool, String> {
        self.decoded += 1;
        if self.alias_depth > 0 {
            self.aliased += 1;
        }
        if self.aliased > 100
            && self.decoded > 1000
            && self.aliased as f64 / self.decoded as f64 > allowed_alias_ratio(self.decoded)
        {
            return Err("yaml: document contains excessive aliasing".to_string());
        }
        if self.depth == MAX_DEPTH {
            return Err(format!("yaml: exceeded max depth of {MAX_DEPTH}"));
        }
        self.depth += 1;
        let good = self.node(node, out);
        self.depth -= 1;
        good
    }

    fn node(&mut self, node: usize, out: &mut dyn Decode) -> Result<bool, String> {
        match self.nodes[node].kind {
            Kind::Alias => {
                if !self.expanding.insert(node) {
                    return Err(format!(
                        "yaml: anchor '{}' value contains itself",
                        self.nodes[node].value
                    ));
                }
                self.alias_depth += 1;
                let good = self.unmarshal(self.nodes[node].target, out);
                self.alias_depth -= 1;
                self.expanding.remove(&node);
                good
            }
            Kind::Scalar => self.scalar(node, out),
            Kind::Sequence => {
                let taken = out.sequence(self, node)?;
                Ok(taken || self.mismatch(node, out))
            }
            Kind::Mapping => {
                if self.has_repeated_keys(node) {
                    return Ok(false);
                }
                let taken = out.mapping(self, node)?;
                Ok(taken || self.mismatch(node, out))
            }
        }
    }

    fn scalar(&mut self, node: usize, out: &mut dyn Decode) -> Result<bool, String> {
        let Node { tag, value, .. } = &self.nodes[node];
        let binary;
        let (resolved, text) = match tag.as_str() {
            "!!str" => (Resolved::Text(value.clone()), value.as_str()),
            "!!binary" => {
                binary = from_base64(value)?;
                (Resolved::Text(binary.clone()), binary.as_str())
            }
            tag => (resolve(tag, value)?, value.as_str()),
        };
        if matches!(resolved, Resolved::Null) {
            return Ok(out.null());
        }
        let taken = out.scalar(&Scalar { resolved, text })?;
        Ok(taken || self.mismatch(node, out))
    }

    fn mismatch(&mut self, node: usize, out: &dyn Decode) -> bool {
        let Node {
            tag, value, line, ..
        } = &self.nodes[node];
        let value = match tag.as_str() {
            "!!seq" | "!!map" => value.clone(),
            _ if value.len() > 10 => {
                let start = String::from_utf8_lossy(&value.as_bytes()[..7]);
                format!(" `{start}...`")
            }
            _ => format!(" `{value}`"),
        };
        self.errors.push(format!(
            "line {line}: cannot unmarshal {tag}{value} into {}",
            out.type_name()
        ));
        false
    }

    fn has_repeated_keys(&mut self, node: usize) -> bool {
        let before = self.errors.len();
        let keys: Vec<&Node> = self.nodes[node]
            .content
            .iter()
            .step_by(2)
            .map(|&key| &self.nodes[key])
            .collect();
        let mut repeated = Vec::new();
        for (i, first) in keys.iter().enumerate() {
            for again in &keys[i + 1..] {
                if first.kind == again.kind && first.value == again.value {
                    repeated.push(format!(
                        "line {}: mapping key {} already defined at line {}",
                        again.line,
                        quote(&again.value),
                        first.line
                    ));
                }
            }
        }
        self.errors.append(&mut repeated);
        self.errors.len() > before
    }

    fn pairs(&self, node: usize) -> Vec<(usize, usize)> {
        let (pairs, _) = self.nodes[node].content.as_chunks::<2>();
        pairs.iter().map(|&[key, value]| (key, value)).collect()
    }

    fn target(&self, node: usize) -> &Node {
        let found = &self.nodes[node];
        match found.kind {
            Kind::Alias => &self.nodes[found.target],
            _ => found,
        }
    }

    fn is_merge(&self, node: usize) -> bool {
        let node = &self.nodes[node];
        node.kind == Kind::Scalar && node.value == "<<" && node.tag == "!!merge"
    }

    fn is_string_map(&self, node: usize) -> bool {
        let content = self.nodes[node].content.iter().step_by(2);
        content
            .map(|&key| self.target(key).tag.as_str())
            .all(|tag| tag == "!!str" || tag == "!!merge")
    }

    fn list<T: Element>(&mut self, node: usize, out: &mut Vec<T>) -> Result<bool, String> {
        out.clear();
        for child in self.nodes[node].content.clone() {
            let mut element = T::default();
            if self.unmarshal(child, &mut element)? {
                out.push(element);
            }
        }
        Ok(true)
    }

    fn record<T: Record>(&mut self, node: usize, out: &mut T) -> Result<bool, String> {
        let mut merged = self.merged.take();
        let mut merge = None;
        let mut done = HashSet::new();
        for (key, value) in self.pairs(node) {
            if self.is_merge(key) {
                merge = Some(value);
                continue;
            }
            let mut name = String::new();
            if !self.unmarshal(key, &mut name)? {
                continue;
            }
            if let Some(merged) = &mut merged
                && !merged.insert(name.clone())
            {
                continue;
            }
            let (line, type_name) = (self.nodes[key].line, out.type_name());
            let Some(field) = out.field(&name) else {
                self.errors.push(format!(
                    "line {line}: field {name} not found in type {type_name}"
                ));
                continue;
            };
            if !done.insert(name.clone()) {
                self.errors.push(format!(
                    "line {line}: field {name} already set in type {type_name}"
                ));
                continue;
            }
            self.unmarshal(value, field)?;
        }
        self.merged = merged;
        if let Some(merge) = merge {
            self.merge(node, merge, out)?;
        }
        Ok(true)
    }

    fn table<T: Table>(&mut self, node: usize, out: &mut T) -> Result<bool, String> {
        let mut merged = self.merged.take();
        let mut merge = None;
        for (key, value) in self.pairs(node) {
            if self.is_merge(key) {
                merge = Some(value);
                continue;
            }
            let mut name = String::new();
            if !self.unmarshal(key, &mut name)? {
                continue;
            }
            if let Some(merged) = &mut merged
                && !merged.insert(name.clone())
            {
                continue;
            }
            let mut element = T::Value::default();
            let null = self.target(value).tag == "!!null";
            if self.unmarshal(value, &mut element)? || null && !out.has(&name) {
                out.put(name, element);
            }
        }
        self.merged = merged;
        if let Some(merge) = merge {
            self.merge(node, merge, out)?;
        }
        Ok(true)
    }

    fn merge(&mut self, parent: usize, merge: usize, out: &mut dyn Decode) -> Result<(), String> {
        let wants_map =
            || "yaml: map merge requires map or sequence of maps as the value".to_string();
        let owns = self.merged.is_none();
        if owns {
            let mut keys = HashSet::new();
            for (key, _) in self.pairs(parent) {
                let mut decoded = Any::default();
                if self.unmarshal(key, &mut decoded)?
                    && let Value::String(key) = decoded.0
                {
                    keys.insert(key);
                }
            }
            self.merged = Some(keys);
        }
        let sources = match self.nodes[merge].kind {
            Kind::Sequence => self.nodes[merge].content.clone(),
            Kind::Mapping | Kind::Alias => vec![merge],
            Kind::Scalar => return Err(wants_map()),
        };
        for source in sources {
            if self.target(source).kind != Kind::Mapping {
                return Err(wants_map());
            }
            self.unmarshal(source, out)?;
        }
        if owns {
            self.merged = None;
        }
        Ok(())
    }
}

macro_rules! record {
    ($type:ident, $name:literal, { $($key:literal => $field:ident),+ }) => {
        impl Record for $type {
            fn field(&mut self, name: &str) -> Option<&mut dyn Decode> {
                match name {
                    $($key => Some(&mut self.$field),)+
                    _ => None,
                }
            }
        }

        impl Decode for $type {
            fn type_name(&self) -> &'static str {
                $name
            }

            fn mapping(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
                decoder.record(node, self)
            }
        }
    };
}

macro_rules! element {
    ($($type:ty => $list:literal),+) => {$(
        impl Element for $type {
            const LIST: &'static str = $list;
        }
    )+};
}

element!(
    String => "[]string",
    Group => "[]catalog.Group",
    Command => "[]catalog.Command",
    Flag => "[]catalog.Flag",
    Section => "[]catalog.Section",
    MapRow => "[]catalog.MapRow",
    Arg => "[]catalog.Arg",
    Error => "[]catalog.Error",
    Option<Map<String, Value>> => "[]map[string]interface {}",
    Any => "[]interface {}"
);

record!(FamilyFile, "catalog.familyFile", { "groups" => groups, "commands" => commands });
record!(TypesFile, "catalog.typesFile", { "types" => types });
record!(ServerFile, "catalog.serverFile", { "server" => server });
record!(Server, "catalog.Server", {
    "name" => name, "description" => description, "intro" => intro, "leads" => leads, "do" => act,
    "record" => record
});
record!(ScriptTool, "catalog.ScriptTool", { "title" => title, "text" => text, "script" => script });
record!(Type, "catalog.Type", {
    "json" => schema, "doc" => doc, "placeholder" => placeholder, "clears" => clears,
    "needs_doc" => needs_doc
});
record!(Group, "catalog.Group", {
    "name" => name, "summary" => summary, "usage" => usage, "doc" => doc, "flags" => flags,
    "sections" => sections, "reference" => reference, "map" => map, "setting" => setting
});
record!(FamilyMap, "catalog.FamilyMap", {
    "setting" => setting, "lead" => lead, "rows" => rows, "notes" => notes
});
record!(MapRow, "catalog.MapRow", {
    "need" => need, "tools" => tools, "references" => references, "guides" => guides,
    "cli_extra" => cli_extra, "cli_note" => cli_note
});
record!(Flag, "catalog.Flag", {
    "name" => name, "placeholder" => placeholder, "doc" => doc, "target" => target
});
record!(Section, "catalog.Section", { "title" => title, "text" => text, "commands" => commands });
record!(Reference, "catalog.Reference", { "name" => name, "title" => title, "intro" => intro });
record!(Command, "catalog.Command", {
    "name" => name, "summary" => summary, "tool" => tool, "upfront" => upfront, "runs" => runs,
    "grant" => grant, "may_need" => may_need, "doc" => doc, "args" => args, "effect" => effect,
    "needs_session" => needs_session, "anyone" => anyone, "caller" => caller,
    "runs_without_daemon" => runs_without_daemon, "result" => result, "returns" => returns,
    "receipt" => receipt, "picture" => picture, "errors" => errors, "examples" => examples,
    "offered" => offered, "reason" => reason, "usage" => usage, "hidden" => hidden, "map" => map
});
record!(Error, "catalog.Error", { "code" => code, "fix" => fix, "usage" => usage });
record!(Arg, "catalog.Arg", {
    "name" => name, "type" => type_name, "required" => required, "list" => list, "cli" => cli,
    "cli_name" => cli_name, "stdin" => stdin, "file" => file, "piped" => piped,
    "cli_only" => cli_only, "values" => values, "one_of" => one_of, "unless" => unless,
    "maxLength" => max_length, "placeholder" => placeholder, "doc" => doc, "setting" => setting
});

macro_rules! text_types {
    ($($type:ty => $name:literal, $set:expr),+) => {$(
        impl Decode for $type {
            fn type_name(&self) -> &'static str {
                $name
            }

            fn scalar(&mut self, scalar: &Scalar<'_>) -> Result<bool, String> {
                let set: fn(&mut $type, String) = $set;
                set(self, scalar.text.to_string());
                Ok(true)
            }
        }
    )+};
}

text_types!(
    String => "string", |out, text| *out = text,
    Runs => "catalog.Runs", |out, text| out.0 = text.into(),
    Effect => "catalog.Effect", |out, text| out.0 = text.into()
);

impl Decode for bool {
    fn type_name(&self) -> &'static str {
        "bool"
    }

    fn scalar(&mut self, scalar: &Scalar<'_>) -> Result<bool, String> {
        *self = match &scalar.resolved {
            Resolved::Bool(b) => *b,
            Resolved::Text(word) => match word.as_str() {
                "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => true,
                "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => false,
                _ => return Ok(false),
            },
            _ => return Ok(false),
        };
        Ok(true)
    }
}

impl Decode for i64 {
    fn type_name(&self) -> &'static str {
        "int"
    }

    fn scalar(&mut self, scalar: &Scalar<'_>) -> Result<bool, String> {
        *self = match scalar.resolved {
            Resolved::Int(n) => n,
            Resolved::Float(n) if n <= i64::MAX as f64 => n as i64,
            _ => return Ok(false),
        };
        Ok(true)
    }
}

impl<T: Decode + Default> Decode for Option<T> {
    fn type_name(&self) -> &'static str {
        T::default().type_name()
    }

    fn null(&mut self) -> bool {
        *self = None;
        true
    }

    fn scalar(&mut self, scalar: &Scalar<'_>) -> Result<bool, String> {
        self.get_or_insert_default().scalar(scalar)
    }

    fn sequence(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        self.get_or_insert_default().sequence(decoder, node)
    }

    fn mapping(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        self.get_or_insert_default().mapping(decoder, node)
    }
}

impl<T: Element> Decode for Vec<T> {
    fn type_name(&self) -> &'static str {
        T::LIST
    }

    fn null(&mut self) -> bool {
        self.clear();
        true
    }

    fn sequence(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        decoder.list(node, self)
    }
}

impl Decode for BTreeMap<String, Type> {
    fn type_name(&self) -> &'static str {
        "map[string]catalog.Type"
    }

    fn null(&mut self) -> bool {
        self.clear();
        true
    }

    fn mapping(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        decoder.table(node, self)
    }
}

impl Table for BTreeMap<String, Type> {
    type Value = Type;

    fn has(&self, key: &str) -> bool {
        self.contains_key(key)
    }

    fn put(&mut self, key: String, value: Type) {
        self.insert(key, value);
    }
}

impl Decode for Map<String, Value> {
    fn type_name(&self) -> &'static str {
        "map[string]interface {}"
    }

    fn mapping(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        decoder.table(node, self)?;
        self.sort_keys();
        Ok(true)
    }
}

impl Table for Map<String, Value> {
    type Value = Any;

    fn has(&self, key: &str) -> bool {
        self.contains_key(key)
    }

    fn put(&mut self, key: String, value: Any) {
        self.insert(key, value.0);
    }
}

/// A value of no given type, as far as JSON holds it.
#[derive(Default)]
struct Any(Value);

impl Decode for Any {
    fn type_name(&self) -> &'static str {
        "interface {}"
    }

    fn null(&mut self) -> bool {
        self.0 = Value::Null;
        true
    }

    fn scalar(&mut self, scalar: &Scalar<'_>) -> Result<bool, String> {
        self.0 = match &scalar.resolved {
            Resolved::Null => Value::Null,
            Resolved::Bool(b) => Value::Bool(*b),
            Resolved::Int(n) => Value::from(*n),
            Resolved::Uint(n) => Value::from(*n),
            Resolved::Float(n) => json_number(*n).ok_or_else(|| {
                format!("yaml: {} is a number that JSON cannot hold", scalar.text)
            })?,
            Resolved::Text(text) | Resolved::Time(text) => Value::String(text.clone()),
        };
        Ok(true)
    }

    fn sequence(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        let mut items: Vec<Any> = Vec::new();
        decoder.list(node, &mut items)?;
        self.0 = Value::Array(items.into_iter().map(|item| item.0).collect());
        Ok(true)
    }

    fn mapping(&mut self, decoder: &mut Decoder, node: usize) -> Result<bool, String> {
        if !self.0.is_object() {
            if !decoder.is_string_map(node) {
                return Err(format!(
                    "yaml: line {}: a map with a key that is not text, which JSON cannot hold",
                    decoder.nodes[node].line
                ));
            }
            self.0 = Value::Object(Map::new());
        }
        match &mut self.0 {
            Value::Object(object) => object.mapping(decoder, node),
            _ => Ok(false),
        }
    }
}

/// A float as Go's JSON writes it: a whole one without a fraction.
fn json_number(n: f64) -> Option<Value> {
    if n.fract() == 0.0 && n.abs() < i64::MAX as f64 {
        return Some(Value::from(n as i64));
    }
    Number::from_f64(n).map(Value::Number)
}
