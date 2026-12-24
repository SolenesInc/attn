//! Go's strings and error texts, where Rust's own answer differs.

use std::io::Error;

use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

/// Go lowers each character by itself: a capital sigma at the end of a word, and a capital I with a dot, come out
/// differently in str::to_lowercase.
pub fn to_lower(text: &str) -> String {
    text.chars().map(lower).collect()
}

fn lower(c: char) -> char {
    let lowered = c.to_lowercase().next();
    lowered.filter(|_| known_to_go(c)).unwrap_or(c)
}

pub fn is_letter(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Letter
}

pub fn is_digit(c: char) -> bool {
    c.general_category() == GeneralCategory::DecimalNumber
}

pub fn is_upper(c: char) -> bool {
    c.general_category() == GeneralCategory::UppercaseLetter
}

pub fn is_lower(c: char) -> bool {
    c.general_category() == GeneralCategory::LowercaseLetter
}

/// Rust's case mappings are those of a newer Unicode than Go's: a character Go does not know keeps its case.
fn known_to_go(c: char) -> bool {
    c.general_category() != GeneralCategory::Unassigned
}

/// Go's strings.EqualFold.
pub fn equal_fold(a: &str, b: &str) -> bool {
    a.chars().map(fold).eq(b.chars().map(fold))
}

/// One character for all that differ only in case. A dotless i, and a capital I with a dot, equal only themselves.
pub fn fold(c: char) -> char {
    match c {
        'ı' | 'İ' => return c,
        '\u{1fd3}' => return '\u{390}',
        '\u{1fe3}' => return '\u{3b0}',
        '\u{fb05}' => return '\u{fb06}',
        _ => {}
    }
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) if known_to_go(upper) => lower(upper),
        _ => lower(c),
    }
}

/// What Go prints for an error of the system, such as "no such file or directory".
pub fn os_error(err: &Error) -> String {
    let text = err.to_string();
    let Some(code) = err.raw_os_error() else {
        return match text.as_str() {
            "file name contained an unexpected NUL byte" => "invalid argument".into(),
            _ => text,
        };
    };
    let text = text
        .strip_suffix(&format!(" (os error {code})"))
        .unwrap_or(&text);
    let mut letters = text.chars();
    match (letters.next(), letters.next()) {
        (Some(first), Some(second)) if second.is_ascii_lowercase() => {
            format!("{}{}", lower(first), &text[first.len_utf8()..])
        }
        _ => text.into(),
    }
}

/// Go's fs.PathError, printed in its words.
#[derive(Debug)]
pub struct PathError {
    at: Option<(&'static str, String)>,
    pub err: Error,
}

impl PathError {
    pub fn new(op: &'static str, path: &str, err: Error) -> PathError {
        PathError {
            at: Some((op, path.to_string())),
            err,
        }
    }
}

impl From<Error> for PathError {
    fn from(err: Error) -> PathError {
        PathError { at: None, err }
    }
}

impl std::fmt::Display for PathError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some((op, path)) = &self.at {
            write!(to, "{op} {path}: ")?;
        }
        to.write_str(&os_error(&self.err))
    }
}

impl std::error::Error for PathError {}
