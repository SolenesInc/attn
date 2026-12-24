use std::ops::Range;

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

use crate::{Splice, textdiff};

/// How many steps of the edit graph one diff of lines, or of words inside changed lines,
/// explores before it marks the rest of the passage replaced whole: the daemon's budget, where on
/// the largest Notebook file (651 KB, 1,478 lines) agent rewrites diff in 11-19 ms and 10M
/// steps gave the same splices (internal/livedoc/diff.go).
const DIFF_STEPS: usize = 1_000_000;

#[derive(Clone, Copy)]
enum Near {
    Joined,
    Apart,
}

pub fn diff(a: &str, b: &str) -> Vec<Splice> {
    in_turn(splices_of(a, b, Near::Joined))
}

pub fn word_changes(a: &str, b: &str) -> Vec<Splice> {
    splices_of(a, b, Near::Apart)
}

pub fn in_turn(changes: Vec<Splice>) -> Vec<Splice> {
    let mut shift = 0isize;
    changes
        .into_iter()
        .map(|mut s| {
            s.at = s.at.saturating_add_signed(shift);
            shift += s.ins.len() as isize - s.del as isize;
            s
        })
        .collect()
}

fn splices_of(a: &str, b: &str, near: Near) -> Vec<Splice> {
    let mut out = Vec::new();
    for lines in changed(a, b, &line_bounds(a), &line_bounds(b), near) {
        let (old, new) = (&a[lines.a.clone()], &b[lines.b.clone()]);
        for words in changed(old, new, &word_bounds(old), &word_bounds(new), near) {
            out.push(Splice {
                at: lines.a.start + words.a.start,
                del: words.a.len(),
                ins: new[words.b].to_owned(),
            });
        }
    }
    out
}

struct Hunk {
    a: Range<usize>,
    b: Range<usize>,
}

impl Hunk {
    fn size(&self) -> usize {
        self.a.len().max(self.b.len())
    }
}

fn changed(a: &str, b: &str, ab: &[usize], bb: &[usize], near: Near) -> Vec<Hunk> {
    let found = token_hunks(a, b, ab, bb);
    if matches!(near, Near::Apart) {
        return found;
    }
    let mut out: Vec<Hunk> = Vec::new();
    for hunk in found {
        match out.last_mut() {
            Some(last) if hunk.a.start - last.a.end <= last.size().min(hunk.size()) => {
                last.a.end = hunk.a.end;
                last.b.end = hunk.b.end;
            }
            _ => out.push(hunk),
        }
    }
    out
}

fn token_hunks(a: &str, b: &str, ab: &[usize], bb: &[usize]) -> Vec<Hunk> {
    let (a_changed, b_changed, _) = textdiff::changed(&tokens(a, ab), &tokens(b, bb), DIFF_STEPS);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    loop {
        let (i0, j0) = (i, j);
        while i < a_changed.len() && a_changed[i] {
            i += 1;
        }
        while j < b_changed.len() && b_changed[j] {
            j += 1;
        }
        if i > i0 || j > j0 {
            out.push(Hunk {
                a: ab[i0]..ab[i],
                b: bb[j0]..bb[j],
            });
        }
        if i >= a_changed.len() || j >= b_changed.len() {
            return out;
        }
        i += 1;
        j += 1;
    }
}

fn tokens<'a>(text: &'a str, bounds: &[usize]) -> Vec<&'a str> {
    bounds.windows(2).map(|w| &text[w[0]..w[1]]).collect()
}

fn line_bounds(text: &str) -> Vec<usize> {
    let mut bounds = vec![0];
    bounds.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    if bounds.last() != Some(&text.len()) {
        bounds.push(text.len());
    }
    bounds
}

fn word_class(c: char) -> u8 {
    if c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() && letter_or_digit(c) {
        1
    } else if c.is_whitespace() {
        2
    } else {
        0
    }
}

fn letter_or_digit(c: char) -> bool {
    matches!(
        c.general_category(),
        GeneralCategory::UppercaseLetter
            | GeneralCategory::LowercaseLetter
            | GeneralCategory::TitlecaseLetter
            | GeneralCategory::ModifierLetter
            | GeneralCategory::OtherLetter
            | GeneralCategory::DecimalNumber
    )
}

fn word_bounds(text: &str) -> Vec<usize> {
    let mut bounds = vec![0];
    let mut prev = None;
    for (i, c) in text.char_indices() {
        let k = word_class(c);
        if i > 0 && (Some(k) != prev || k == 0) {
            bounds.push(i);
        }
        prev = Some(k);
    }
    if !text.is_empty() {
        bounds.push(text.len());
    }
    bounds
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::word_class;

    #[derive(Deserialize)]
    struct Corpus {
        word_classes: Vec<ClassRange>,
    }

    #[derive(Deserialize)]
    struct ClassRange {
        from: u32,
        to: u32,
        class: u8,
    }

    #[test]
    fn every_character_has_the_word_class_the_daemon_gives_it() {
        let corpus: Corpus = serde_json::from_str(include_str!(
            "../../../internal/livedoc/testdata/transform-vectors.json"
        ))
        .expect("the corpus parses");
        let mut want = vec![0; char::MAX as usize + 1];
        for r in corpus.word_classes {
            want[r.from as usize..=r.to as usize].fill(r.class);
        }
        let differ: Vec<char> = (0..=char::MAX as u32)
            .filter_map(char::from_u32)
            .filter(|&c| word_class(c) != want[c as usize])
            .collect();
        assert!(
            differ.is_empty(),
            "{} characters differ, such as {:?}",
            differ.len(),
            &differ[..differ.len().min(12)]
        );
    }
}
