use std::sync::LazyLock;

use regex::bytes::Regex;

use super::tables::{CASE_FOLDINGS, ENTITIES, PUNCT};

pub(super) const RUNE_ERROR: char = '\u{fffd}';

pub(super) fn sub(bytes: &[u8], start: isize, stop: isize) -> &[u8] {
    &bytes[start as usize..stop as usize]
}

pub(super) fn len(bytes: &[u8]) -> isize {
    bytes.len() as isize
}

pub(crate) fn decode_rune(bytes: &[u8]) -> (char, usize) {
    let Some(&first) = bytes.first() else {
        return (RUNE_ERROR, 0);
    };
    let size = match first {
        0..=0x7f => return (first as char, 1),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return (RUNE_ERROR, 1),
    };
    bytes
        .get(..size)
        .and_then(|rune| std::str::from_utf8(rune).ok())
        .and_then(|rune| rune.chars().next())
        .map_or((RUNE_ERROR, 1), |rune| (rune, size))
}

pub(super) fn rune_start(byte: u8) -> bool {
    byte & 0xc0 != 0x80
}

pub(super) fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| is_space(b))
}

pub(super) fn tab_width(current_pos: isize) -> isize {
    4 - current_pos % 4
}

pub(super) fn indent_position(bytes: &[u8], current_pos: isize, width: isize) -> (isize, isize) {
    indent_position_padding(bytes, current_pos, 0, width)
}

pub(super) fn indent_position_padding(
    bytes: &[u8],
    current_pos: isize,
    padding: isize,
    width: isize,
) -> (isize, isize) {
    if width == 0 {
        return (0, padding);
    }
    let mut w = 0;
    let mut i = 0;
    let mut p = padding;
    while i < len(bytes) {
        let byte = bytes[i as usize];
        if p > 0 {
            p -= 1;
            w += 1;
        } else if byte == b'\t' && w < width {
            w += tab_width(current_pos + w);
        } else if byte == b' ' && w < width {
            w += 1;
        } else {
            break;
        }
        i += 1;
    }
    if w >= width {
        (i - padding, w - width)
    } else {
        (-1, -1)
    }
}

pub(super) fn indent_width(bytes: &[u8], current_pos: isize) -> (isize, isize) {
    let (mut width, mut pos) = (0, 0);
    for byte in bytes {
        match byte {
            b' ' => width += 1,
            b'\t' => width += tab_width(current_pos + width),
            _ => break,
        }
        pos += 1;
    }
    (width, pos)
}

pub(super) fn first_non_space_position(bytes: &[u8]) -> isize {
    match bytes.iter().position(|&b| b != b' ' && b != b'\t') {
        Some(i) if bytes[i] != b'\n' => i as isize,
        _ => -1,
    }
}

pub(super) fn trim_left_length(bytes: &[u8], byte: u8) -> isize {
    bytes.iter().take_while(|&&b| b == byte).count() as isize
}

pub(super) fn trim_left_space_length(bytes: &[u8]) -> isize {
    bytes.iter().take_while(|&&b| is_space(b)).count() as isize
}

pub(super) fn trim_right_space_length(bytes: &[u8]) -> isize {
    bytes.iter().rev().take_while(|&&b| is_space(b)).count() as isize
}

fn full_case_folding(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let (rune, size) = decode_rune(&bytes[i..]);
        if rune.is_ascii() {
            out.push(bytes[i].to_ascii_lowercase());
        } else if let Ok(found) = CASE_FOLDINGS.binary_search_by_key(&rune, |entry| entry.0) {
            out.extend_from_slice(CASE_FOLDINGS[found].1.as_bytes());
        } else {
            out.extend_from_slice(&bytes[i..i + size]);
        }
        i += size;
    }
    out
}

pub(super) fn to_link_reference(label: &[u8]) -> Vec<u8> {
    let trimmed_space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let start = label.iter().take_while(|b| trimmed_space(b)).count();
    let end = label.len()
        - label[start..]
            .iter()
            .rev()
            .take_while(|b| trimmed_space(b))
            .count();
    let folded = full_case_folding(&label[start..end]);
    let mut out = Vec::with_capacity(folded.len());
    let mut in_space = false;
    for &byte in &folded {
        if is_space(byte) {
            in_space = true;
            continue;
        }
        if in_space {
            out.push(b' ');
            in_space = false;
        }
        out.push(byte);
    }
    if in_space {
        out.push(b' ');
    }
    out
}

pub(super) fn to_rune(source: &[u8], pos: isize) -> char {
    let mut i = pos;
    while i > 0 && !rune_start(source[i as usize]) {
        i -= 1;
    }
    decode_rune(&source[i as usize..]).0
}

pub(super) fn find_url_index(bytes: &[u8]) -> isize {
    let scheme = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-');
    if !bytes.first().is_some_and(u8::is_ascii_alphabetic) {
        return -1;
    }
    let i = bytes.iter().take_while(|&&b| scheme(b)).count();
    if i == 1 || i > 33 || bytes.get(i) != Some(&b':') {
        return -1;
    }
    let rest = bytes[i + 1..]
        .iter()
        .take_while(|&&b| b > 0x20 && b != b'<' && b != b'>')
        .count();
    (i + 1 + rest) as isize
}

pub(super) fn find_email_index(bytes: &[u8]) -> isize {
    static DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?-u)[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*")
            .expect("static domain regex literal is valid")
    });
    let local = |b: u8| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b);
    let i = bytes.iter().take_while(|&&b| local(b)).count();
    if i == 0 || bytes.get(i) != Some(&b'@') {
        return -1;
    }
    DOMAIN
        .find(&bytes[i + 1..])
        .map_or(-1, |found| (i + 1 + found.end()) as isize)
}

pub(crate) fn look_up_entity(name: &[u8]) -> Option<&'static str> {
    ENTITIES
        .binary_search_by(|entry| entry.0.as_bytes().cmp(name))
        .ok()
        .map(|found| ENTITIES[found].1)
}

/// The text without the backslashes that escape its punctuation.
pub fn unescape_punctuations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        let escapes = rest.as_bytes().get(at + 1).copied().is_some_and(is_punct);
        let next = at + 1 + usize::from(escapes);
        out.push_str(&rest[..at]);
        out.push_str(&rest[next - 1..next]);
        rest = &rest[next..];
    }
    out + rest
}

pub fn resolve_numeric_references(text: &str) -> String {
    resolve(text, |name| {
        let digits = name.strip_prefix('#')?;
        let (digits, radix) = match digits.strip_prefix(['x', 'X']) {
            Some(digits) => (digits, 16),
            None if digits.len() >= 8 => return None,
            None if digits.starts_with('0') => (digits, 8),
            None => (digits, 10),
        };
        let written = if radix == 16 { 16 } else { 10 };
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(written)) {
            return None;
        }
        let code = u32::from_str_radix(digits, radix).unwrap_or(0);
        let resolved = char::from_u32(code).filter(|&c| c != '\0');
        Some(resolved.unwrap_or(RUNE_ERROR).to_string())
    })
}

pub fn resolve_entity_names(text: &str) -> String {
    resolve(text, |name| {
        look_up_entity(name.as_bytes()).map(str::to_string)
    })
}

/// Replaces each `&name;` that stands for something.
fn resolve(text: &str, stands_for: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let in_name = |c: char| c.is_ascii_alphanumeric() || c == '#';
        let end = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
        let resolved = rest[end..]
            .starts_with(';')
            .then(|| stands_for(&rest[..end]));
        match resolved.flatten() {
            Some(resolved) => {
                out.push_str(&resolved);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out + rest
}

/// The address with an escape for each character that an address cannot hold. An escape in it stays.
pub fn escape_url(address: &str) -> String {
    let mut out = String::with_capacity(address.len());
    let bytes = address.as_bytes();
    for (i, c) in address.char_indices() {
        let hex = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_hexdigit);
        let keeps = match c {
            '%' => hex(i + 1) && hex(i + 2),
            c => c.is_ascii_alphanumeric() || "!#$&'()*+,-./:;=?@_~".contains(c),
        };
        if keeps {
            out.push(c);
        } else {
            let mut utf8 = [0; 4];
            for byte in c.encode_utf8(&mut utf8).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

pub(crate) fn is_punct(byte: u8) -> bool {
    byte.is_ascii_punctuation()
}

pub(super) fn is_punct_rune(rune: char) -> bool {
    let rune = rune as u32;
    PUNCT
        .binary_search_by(|&(start, stop)| {
            if stop < rune {
                std::cmp::Ordering::Less
            } else if start > rune {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

pub(super) fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

pub(super) fn is_space_rune(rune: char) -> bool {
    rune.is_whitespace()
}

pub(super) fn index_of(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
