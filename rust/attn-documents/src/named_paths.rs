//! The files that a text may name by their paths, for whoever then looks which of them are there.

use std::collections::HashSet;

use attn_rt::golang::filepath;

/// A path in a program's own box may go on for this many rows.
const JOINED_ROWS: usize = 4;

const MAX_PATH: usize = 1024;

fn is_break(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '`' | '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | ',' | ';'
        )
        || ('\u{2500}'..='\u{259f}').contains(&c)
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(is_break).filter(|word| !word.is_empty())
}

/// Without the end of a sentence and a `:line` or `:line:col` suffix.
fn without_suffix(word: &str) -> &str {
    let mut path = word.trim_end_matches(['.', ':', '!', '?', '*']);
    for _ in 0..2 {
        let Some((before, number)) = path.rsplit_once(':') else {
            break;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            break;
        }
        path = before;
    }
    path
}

fn names_a_file(path: &str) -> bool {
    let is_extension = |ext: &str| {
        (1..=12).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let name = filepath::base(path);
    path.len() <= MAX_PATH
        && !path.contains("://")
        && !path.starts_with("//")
        && !path.ends_with('/')
        && (path.contains('/')
            || name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| is_extension(ext)))
}

fn resolve(word: &str, directory: &str, home: &str) -> Option<String> {
    let path = without_suffix(word.trim_start_matches('*'));
    if !names_a_file(path) {
        return None;
    }
    let full = match path.strip_prefix('~') {
        Some(rest) if rest.starts_with('/') && !home.is_empty() => filepath::join(&[home, rest]),
        Some(_) => return None,
        None if filepath::is_abs(path) => filepath::clean(path),
        None if directory.is_empty() => return None,
        None => filepath::join(&[directory, path]),
    };
    Some(full)
}

/// The full paths that `text` may name, the last named first, at most `limit`. A relative path is one of `directory`. A
/// word at the end of a line may go on in the next one, so both the word and the longer path are among them.
pub fn named_paths(text: &str, directory: &str, home: &str, limit: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let (mut found, mut known) = (Vec::new(), HashSet::new());
    let mut add = |word: &str| {
        if let Some(path) = resolve(word, directory, home)
            && known.insert(path.clone())
        {
            found.push(path);
        }
    };
    for (at, line) in lines.iter().enumerate().rev() {
        let inner = line.trim_end_matches(is_break);
        let is_last = |word: &str| inner.ends_with(word);
        let mut line_words: Vec<&str> = words(line).collect();
        line_words.reverse();
        for (from_end, word) in line_words.into_iter().enumerate() {
            add(word);
            if from_end > 0 || !is_last(word) {
                continue;
            }
            let mut joined = word.to_owned();
            for next in lines.iter().skip(at + 1).take(JOINED_ROWS - 1) {
                let mut next_words = words(next);
                let Some(first) = next_words.next() else {
                    break;
                };
                joined.push_str(first);
                add(&joined);
                if next_words.next().is_some() {
                    break;
                }
            }
        }
    }
    found.truncate(limit);
    found
}

/// The part of the path below the closest of the folders that it is in, from its slash on.
fn below<'a>(path: &'a str, folders: &[String]) -> Option<&'a str> {
    let folders = folders.iter().filter(|folder| !folder.is_empty());
    folders
        .filter_map(|folder| {
            let rest = path.strip_prefix(folder.trim_end_matches('/'))?;
            rest.starts_with('/').then_some(rest)
        })
        .min_by_key(|rest| rest.len())
}

/// Whether the path is below one of the folders.
pub fn is_within(path: &str, folders: &[String]) -> bool {
    below(path, folders).is_some()
}

/// Whether a step of the path below `folders` starts with a dot. Outside all of them, every step counts.
pub fn is_hidden(path: &str, folders: &[String]) -> bool {
    let steps = below(path, folders).unwrap_or(path);
    steps.split('/').any(|step| step.starts_with('.'))
}
