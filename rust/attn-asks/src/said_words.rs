//! What a search for something said looks for.

use std::collections::HashSet;

const CARRY_NO_MEANING: &str = "a an and are as at be been but by can could did do does for from had has have how i if in into is it its me my of on or our should so that the their them then there they this to was we were what when where which who why will with would you your";

const ASK: [&str; 6] = ["why", "how", "when", "what", "who", "where"];

/// The verbs of a question about a decision, which its answer seldom has.
const ASKED_ABOUT: &str =
    "chose choose chosen decide decided pick picked use used uses do make made";

/// The letters after an apostrophe, as in "what's" and "we'll".
const ENDING_LETTERS: usize = 2;

const APOSTROPHES: [char; 2] = ['\'', '’'];

fn has_letters(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
}

fn words(text: &str) -> Vec<String> {
    let of_word = |c: char| c.is_alphanumeric() || c == '_' || APOSTROPHES.contains(&c);
    let mut words = Vec::new();
    for word in text.split(|c| !of_word(c)) {
        let mut pieces = word.split(APOSTROPHES).filter(|piece| has_letters(piece));
        words.extend(pieces.next().map(str::to_lowercase));
        let others = pieces.filter(|piece| piece.chars().count() > ENDING_LETTERS);
        words.extend(others.map(str::to_lowercase));
    }
    words
}

fn without(words: &[String], dropped: &str) -> Vec<String> {
    let dropped: HashSet<&str> = dropped.split(' ').collect();
    let kept = words.iter().filter(|word| !dropped.contains(word.as_str()));
    kept.cloned().collect()
}

/// The quoted phrases, and the words that carry meaning, each once. Words that carry none are left out unless nothing
/// else is there. Empty when the query has no letter and no digit.
pub fn terms(query: &str) -> Vec<String> {
    let (mut phrases, mut rest) = (Vec::new(), String::new());
    for (n, part) in query.split('"').enumerate() {
        if n % 2 == 0 {
            rest.push_str(part);
            rest.push(' ');
        } else if has_letters(part) {
            phrases.push(part.trim().to_lowercase());
        }
    }
    let all = words(&rest);
    let mut meant = without(&all, CARRY_NO_MEANING);
    if all.first().is_some_and(|first| ASK.contains(&&**first)) {
        let narrowed = without(&meant, ASKED_ABOUT);
        if !narrowed.is_empty() {
            meant = narrowed;
        }
    }
    if meant.is_empty() && phrases.is_empty() {
        meant = all;
    }
    let mut seen = HashSet::new();
    let terms = phrases.into_iter().chain(meant);
    terms.filter(|term| seen.insert(term.clone())).collect()
}
