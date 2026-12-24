//! The text field of a screen that has the keyboard, mirrored in a hidden native field: the phone's
//! keyboard edits the native field, and the screen's field takes what changed.

use std::ops::Range;

use rune::{Ime, Key, KeyEvent, Mods, Runtime, TextEdit};
use serde_json::json;

/// The text and selection both fields hold, the selection in UTF-16 units as UIKit and Android
/// count them.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    text: String,
    start: usize,
    end: usize,
}

impl Editor {
    pub fn of(edit: &TextEdit) -> Editor {
        let units = |byte: usize| edit.text[..byte].encode_utf16().count();
        Editor {
            text: edit.text.clone(),
            start: units(edit.anchor.min(edit.focus)),
            end: units(edit.anchor.max(edit.focus)),
        }
    }

    pub fn new(text: &str, start: usize, end: usize) -> Editor {
        Editor {
            text: text.to_owned(),
            start,
            end,
        }
    }

    fn selection(&self) -> Range<usize> {
        byte_at(&self.text, self.start)..byte_at(&self.text, self.end)
    }

    pub fn json(&self) -> String {
        json!({ "text": self.text, "start": self.start, "end": self.end }).to_string()
    }
}

/// Changes the field that has the keyboard from `was` to `now`.
pub fn change<S: 'static>(rt: &mut Runtime<S>, was: &Editor, now: &Editor) {
    let (replaced, written) = difference(&was.text, &now.text);
    let mut selected = was.selection();
    if !replaced.is_empty() || !written.is_empty() {
        if selected != replaced {
            rt.ime(Ime::Select(replaced.clone()));
        }
        if written.is_empty() {
            rt.key(KeyEvent {
                key: Key::Backspace,
                mods: Mods::default(),
            });
        } else {
            rt.ime(Ime::Commit(written.to_owned()));
        }
        let caret = replaced.start + written.len();
        selected = caret..caret;
    }
    if selected != now.selection() {
        rt.ime(Ime::Select(now.selection()));
    }
}

/// The one range of `was` that `now` replaces, and what it writes there.
fn difference<'a>(was: &str, now: &'a str) -> (Range<usize>, &'a str) {
    let same = |a: (char, char)| a.0 == a.1;
    let head: usize = (was.chars().zip(now.chars()))
        .take_while(|pair| same(*pair))
        .map(|(c, _)| c.len_utf8())
        .sum();
    let tail: usize = (was[head..].chars().rev().zip(now[head..].chars().rev()))
        .take_while(|pair| same(*pair))
        .map(|(c, _)| c.len_utf8())
        .sum();
    (head..was.len() - tail, &now[head..now.len() - tail])
}

fn byte_at(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (byte, c) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += c.len_utf16();
    }
    text.len()
}
