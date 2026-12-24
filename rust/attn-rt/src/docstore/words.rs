use unicode_general_category::{GeneralCategory::*, get_general_category};

fn is_letter(c: char) -> bool {
    matches!(
        get_general_category(c),
        UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter
    )
}

fn is_digit(c: char) -> bool {
    get_general_category(c) == DecimalNumber
}

fn is_upper(c: char) -> bool {
    get_general_category(c) == UppercaseLetter
}

fn is_lower(c: char) -> bool {
    get_general_category(c) == LowercaseLetter
}

/// Go's strings.ToLower: each character by itself, and one for one.
fn lower(text: &str) -> String {
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

struct Identifier {
    start: usize,
    end: usize,
    parts: Vec<String>,
}

fn identifiers(text: &str) -> Vec<Identifier> {
    let mut found = Vec::new();
    let mut started = None;
    for (at, c) in text.char_indices() {
        if is_letter(c) || is_digit(c) || c == '_' {
            started.get_or_insert(at);
        } else if let Some(start) = started.take() {
            found.push(split_identifier(text, start, at));
        }
    }
    if let Some(start) = started {
        found.push(split_identifier(text, start, text.len()));
    }
    found
}

fn split_identifier(text: &str, start: usize, end: usize) -> Identifier {
    let mut parts = Vec::new();
    for word in text[start..end].split('_') {
        let chars: Vec<char> = word.chars().collect();
        let mut from = 0;
        for i in 1..chars.len() {
            let (before, here) = (chars[i - 1], chars[i]);
            let last_capital_of_a_run =
                is_upper(before) && chars.get(i + 1).copied().is_some_and(is_lower);
            if is_upper(here) && (is_lower(before) || is_digit(before) || last_capital_of_a_run) {
                parts.push(chars[from..i].iter().collect());
                from = i;
            }
        }
        if from < chars.len() {
            parts.push(chars[from..].iter().collect());
        }
    }
    Identifier { start, end, parts }
}

/// The words a search looks for, in lower case and each once. An identifier gives its words and the parts of them.
pub fn words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for id in identifiers(text) {
        let whole = text[id.start..id.end].split('_');
        for word in whole.chain(id.parts.iter().map(String::as_str)) {
            let word = lower(word);
            if !word.is_empty() && !found.contains(&word) {
                found.push(word);
            }
        }
    }
    found
}

/// Where a word that stands after the text in the index came from.
struct Alias {
    start: usize,
    end: usize,
    original: (usize, usize),
}

fn indexed_text(text: &str) -> (String, Vec<Alias>) {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '_' || !c.is_ascii() && !is_letter(c) && !is_digit(c) {
            out.extend(std::iter::repeat_n(' ', c.len_utf8()));
        } else {
            out.push(c);
        }
    }
    let mut aliases = Vec::new();
    for id in identifiers(text) {
        let whole: Vec<&str> = text[id.start..id.end]
            .split('_')
            .filter(|word| !word.is_empty())
            .collect();
        let mut words: Vec<String> = whole
            .iter()
            .filter(|word| !word.is_ascii())
            .map(|word| (word, lower(word)))
            .filter(|(word, lower)| lower != *word)
            .map(|(_, lower)| lower)
            .collect();
        if id.parts.len() > whole.len() {
            words.extend(id.parts);
        }
        if !words.is_empty() {
            out.push('\n');
            let start = out.len();
            out.push_str(&lower(&words.join(" ")));
            aliases.push(Alias {
                start,
                end: out.len(),
                original: (id.start, id.end),
            });
        }
    }
    (out, aliases)
}

/// The text as the index holds it: marks that are not words become spaces, and the parts of identifiers follow it.
pub fn index_text(text: &str) -> String {
    indexed_text(text).0
}

/// Turns spans of the indexed text into spans of the text itself.
pub fn original_spans(text: &str, spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let (_, aliases) = indexed_text(text);
    let mut out = Vec::with_capacity(spans.len());
    for &span in spans {
        let mut span = span;
        if span.0 >= text.len() {
            let at = aliases.partition_point(|alias| alias.end < span.1);
            if let Some(alias) = aliases.get(at).filter(|alias| span.0 >= alias.start) {
                span = alias.original;
            }
        }
        if span.0 < text.len() && !out.contains(&span) {
            out.push(span);
        }
    }
    out
}
