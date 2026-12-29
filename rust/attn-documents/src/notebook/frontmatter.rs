use std::collections::{BTreeMap, HashMap};

use attn_rt::panics;
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use libyaml_safer::{EventData, Parser, ScalarStyle, Scanner, TokenData};

/// The fields at the top of a note. A value that is not text, such as a number or a list, is None.
pub type Frontmatter = BTreeMap<String, Option<String>>;

/// The fields of the mappings at the top of a note, by the field that holds the mapping.
pub type Nested = BTreeMap<String, Frontmatter>;

// yaml.v3 refuses more.
const MAX_DEPTH: usize = 10_000;

const TAG_PREFIX: &str = "tag:yaml.org,2002:";

#[derive(Clone)]
struct Node {
    key: String,
    text: Option<String>,
    is_mapping: bool,
    number: usize,
}

struct Reader<'r, 'b> {
    parser: Parser<&'r mut &'b [u8]>,
    anchors: HashMap<String, Node>,
    open: Vec<Open>,
    nodes: usize,
}

struct Open {
    number: usize,
    /// None for a list.
    key: Option<Option<String>>,
}

/// The YAML library panics on a tag with a comma behind it, such as `[!x, a]`, which yaml.v3 reads.
pub fn decode(text: &str) -> Result<Frontmatter, String> {
    decode_with_nested(text).map(|(fields, _)| fields)
}

pub fn decode_with_nested(text: &str) -> Result<(Frontmatter, Nested), String> {
    panics::catch(|| read(text))?
}

fn read(text: &str) -> Result<(Frontmatter, Nested), String> {
    let mut bytes = text.as_bytes();
    let mut reader = Reader {
        parser: Parser::new(),
        anchors: HashMap::new(),
        open: Vec::new(),
        nodes: 0,
    };
    reader.parser.set_input_string(&mut bytes);
    reader.first_document(text)
}

impl Reader<'_, '_> {
    fn first_document(mut self, text: &str) -> Result<(Frontmatter, Nested), String> {
        let mut fields = Frontmatter::new();
        let mut nested = Nested::new();
        loop {
            let event = self.parser.parse().map_err(|err| err.to_string())?;
            let node = match event.data {
                EventData::StreamStart { .. } | EventData::DocumentStart { .. } => continue,
                EventData::StreamEnd | EventData::DocumentEnd { .. } => {
                    return Err("frontmatter is not a mapping".to_owned());
                }
                EventData::Alias { anchor } => self.aliased(anchor)?,
                EventData::Scalar {
                    anchor,
                    tag,
                    value,
                    style,
                    ..
                } => {
                    let text = text_of(tag.as_deref(), &value, style);
                    self.node(anchor, value, text, false)
                }
                EventData::SequenceStart { anchor, .. } => {
                    self.enter(anchor, None)?;
                    continue;
                }
                EventData::MappingStart { anchor, .. } => {
                    self.enter(anchor, Some(None))?;
                    continue;
                }
                EventData::SequenceEnd | EventData::MappingEnd => {
                    let Some(ended) = self.open.pop() else {
                        continue;
                    };
                    Node {
                        key: String::new(),
                        text: None,
                        is_mapping: ended.key.is_some(),
                        number: ended.number,
                    }
                }
            };
            let depth = self.open.len();
            let above = match &self.open[..] {
                [top, _] => top.key.clone().flatten(),
                _ => None,
            };
            let Some(parent) = self.open.last_mut() else {
                let end = self.parser.parse().map_err(|err| err.to_string())?;
                can_look_ahead(text, end.start_mark.index)?;
                return if node.is_mapping {
                    Ok((fields, nested))
                } else {
                    Err("frontmatter is not a mapping".to_owned())
                };
            };
            let Some(key) = &mut parent.key else {
                continue;
            };
            match key.take() {
                None => *key = Some(node.key),
                Some(key) if depth == 1 => {
                    fields.insert(key, node.text);
                }
                Some(key) => {
                    if let Some(above) = above {
                        nested.entry(above).or_default().insert(key, node.text);
                    }
                }
            }
        }
    }

    fn aliased(&self, anchor: String) -> Result<Node, String> {
        let Some(node) = self.anchors.get(&anchor) else {
            return Err(format!("unknown anchor '{anchor}' referenced"));
        };
        if self.open.iter().any(|open| open.number == node.number) {
            return Err("frontmatter has recursive alias".to_owned());
        }
        Ok(Node {
            key: anchor,
            ..node.clone()
        })
    }

    fn enter(&mut self, anchor: Option<String>, key: Option<Option<String>>) -> Result<(), String> {
        if self.open.len() == MAX_DEPTH {
            return Err(format!("exceeded max depth of {MAX_DEPTH}"));
        }
        let number = self.node(anchor, String::new(), None, key.is_some()).number;
        self.open.push(Open { number, key });
        Ok(())
    }

    fn node(
        &mut self,
        anchor: Option<String>,
        key: String,
        text: Option<String>,
        is_mapping: bool,
    ) -> Node {
        self.nodes += 1;
        let node = Node {
            key,
            text,
            is_mapping,
            number: self.nodes,
        };
        if let Some(anchor) = anchor {
            self.anchors.insert(anchor, node.clone());
        }
        node
    }
}

/// Refuses what yaml.v3 stumbles over behind the end of the document, where it has read two tokens further.
fn can_look_ahead(text: &str, end: u64) -> Result<(), String> {
    let mut bytes = text.as_bytes();
    let mut scanner = Scanner::new();
    scanner.set_input_string(&mut bytes);
    let mut left = 3;
    for token in scanner {
        let token = token.map_err(|err| err.to_string())?;
        if token.start_mark.index >= end && (left < 3 || token.data != TokenData::BlockEnd) {
            left -= 1;
        }
        if left == 0 {
            break;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Plain {
    Null,
    Bool,
    Int,
    /// Past the signed 64 bits.
    Uint,
    Float,
    Text,
}

/// The value as yaml.v3 decodes it, when that is a string.
fn text_of(tag: Option<&str>, value: &str, style: ScalarStyle) -> Option<String> {
    let text = Some(value.to_owned());
    let Some(tag) = tag.filter(|&tag| !tag.is_empty() && tag != "!") else {
        let quoted = !matches!(style, ScalarStyle::Plain | ScalarStyle::Any);
        return text.filter(|_| quoted || value == "<<" || resolve(value) == Plain::Text);
    };
    let tag = tag
        .strip_prefix(TAG_PREFIX)
        .or(tag.strip_prefix("!!"))
        .unwrap_or("");
    let plain = resolve(value);
    let is_tagged = match tag {
        "null" => plain == Plain::Null,
        "bool" => plain == Plain::Bool,
        "int" => matches!(plain, Plain::Int | Plain::Uint),
        "float" => matches!(plain, Plain::Int | Plain::Float),
        "binary" => return Some(from_base64(value).unwrap_or(value.to_owned())),
        _ => false,
    };
    text.filter(|_| !is_tagged)
}

fn from_base64(value: &str) -> Option<String> {
    let config = GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical);
    let value = value.replace(['\r', '\n'], "");
    let bytes = GeneralPurpose::new(&STANDARD, config).decode(value).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn resolve(value: &str) -> Plain {
    match value {
        "" | "~" | "null" | "Null" | "NULL" => return Plain::Null,
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => return Plain::Bool,
        ".nan" | ".NaN" | ".NAN" | ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF"
        | "-.inf" | "-.Inf" | "-.INF" => return Plain::Float,
        _ => {}
    }
    match value.as_bytes()[0] {
        b'.' if is_float(value) => Plain::Float,
        b'0'..=b'9' | b'+' | b'-' => number(&value.replace('_', "")),
        _ => Plain::Text,
    }
}

fn number(plain: &str) -> Plain {
    let unsigned = plain.strip_prefix(['+', '-']).unwrap_or(plain);
    let sign = &plain[..plain.len() - unsigned.len()];
    let prefix = unsigned.get(..2).unwrap_or("").to_ascii_lowercase();
    let (radix, digits) = match prefix.as_str() {
        "0x" => (16, &unsigned[2..]),
        "0b" => (2, &unsigned[2..]),
        "0o" => (8, &unsigned[2..]),
        _ if unsigned.len() > 1 && unsigned.starts_with('0') => (8, &unsigned[1..]),
        _ => (10, unsigned),
    };
    let whole = |sign: &str, digits: &str, radix: u32| {
        let is_number = digits.starts_with(|c: char| c.is_ascii_alphanumeric());
        let signed = i64::from_str_radix(&format!("{sign}{digits}"), radix);
        match (is_number, signed) {
            (false, _) => None,
            (_, Ok(_)) => Some(Plain::Int),
            _ if !sign.is_empty() => None,
            _ => u64::from_str_radix(digits, radix).ok().map(|_| Plain::Uint),
        }
    };
    if let Some(number) = whole(sign, digits, radix) {
        return number;
    }
    if is_float(plain) {
        return Plain::Float;
    }
    let signed_after_prefix = ["0b", "0o"].iter().find_map(|&prefix| {
        let rest = plain.strip_prefix(prefix)?;
        let digits = rest.strip_prefix(['+', '-'])?;
        whole(&rest[..1], digits, if prefix == "0b" { 2 } else { 8 })
    });
    signed_after_prefix.unwrap_or(Plain::Text)
}

/// ^[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?$, and no more than a float holds.
fn is_float(text: &str) -> bool {
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let unsigned = |text: &str| text.strip_prefix(['+', '-']).unwrap_or(text).to_owned();
    let number = unsigned(text);
    let (mantissa, exponent) = match number.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, unsigned(exponent)),
        None => (number.as_str(), "0".to_owned()),
    };
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
    let has_digits = !whole.is_empty() || !part.is_empty();
    has_digits
        && digits(whole)
        && digits(part)
        && !exponent.is_empty()
        && digits(&exponent)
        && text.parse::<f64>().is_ok_and(f64::is_finite)
}
