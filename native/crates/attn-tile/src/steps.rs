//! How a person goes through a set of steps, for a surface's node and a script's `ui.steps` alike:
//! the item shown, what they decided about each, what a key asks for, and the answers they send.

use std::collections::{BTreeMap, HashMap};

use rune::KeyEvent;
use rune_luau::Data;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Kept,
    Skipped,
}

/// The word for `verdict`, on the summary and in the answers.
pub(crate) fn word(verdict: Option<Verdict>) -> &'static str {
    match verdict {
        Some(Verdict::Kept) => "kept",
        Some(Verdict::Skipped) => "skipped",
        None => "unseen",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    Back,
    Forward,
    /// Decides about the item shown, and goes on.
    Decide(Verdict),
    To(usize),
}

/// What a key asks of the steps.
pub(crate) enum Act {
    Go(Move),
    Submit,
    /// The keyboard goes to the first field of the item shown.
    Edit,
    /// The first choice of the item shown takes the key.
    Pick,
}

pub(crate) fn act(k: &KeyEvent, at_summary: bool) -> Option<Act> {
    if k.mods.cmd || k.mods.ctrl || k.mods.alt {
        return None;
    }
    Some(match crate::nodes::key_name(k)?.as_str() {
        "Left" => Act::Go(Move::Back),
        "Right" => Act::Go(Move::Forward),
        "Enter" if at_summary => Act::Submit,
        "Enter" => Act::Go(Move::Decide(Verdict::Kept)),
        "s" => Act::Go(Move::Decide(Verdict::Skipped)),
        "e" => Act::Edit,
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => Act::Pick,
        _ => return None,
    })
}

/// How far the person is through a set of steps, whose items each have an id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    at: usize,
    shown: Option<String>,
    verdicts: HashMap<String, Verdict>,
}

impl Progress {
    /// The place among `items` of the one shown, which stays shown when others come or go before
    /// it, or their number on the summary.
    pub(crate) fn index(&self, items: &[String]) -> usize {
        (self.shown.as_ref())
            .and_then(|shown| items.iter().position(|item| item == shown))
            .unwrap_or(self.at.min(items.len()))
    }

    pub(crate) fn verdict(&self, item: &str) -> Option<Verdict> {
        self.verdicts.get(item).copied()
    }

    /// Stays with the item that `items` show now.
    pub(crate) fn hold(&mut self, items: &[String]) {
        self.show(self.index(items), items);
    }

    pub(crate) fn go(&mut self, to: Move, items: &[String]) {
        let at = self.index(items);
        let next = match to {
            Move::Back => at.saturating_sub(1),
            Move::Forward => at + 1,
            Move::Decide(verdict) => {
                if let Some(item) = items.get(at) {
                    self.verdicts.insert(item.clone(), verdict);
                }
                at + 1
            }
            Move::To(at) => at,
        };
        self.show(next.min(items.len()), items);
    }

    fn show(&mut self, at: usize, items: &[String]) {
        self.at = at;
        self.shown = items.get(at).cloned();
    }

    /// Each of `items` with its verdict and the `values` of the inputs in it, by id.
    pub(crate) fn answers(&self, items: &[String], values: impl Fn(&str) -> Data) -> Data {
        let answer = |item: &String| {
            let answer = BTreeMap::from([
                ("verdict".to_owned(), Data::from(word(self.verdict(item)))),
                ("values".to_owned(), values(item)),
            ]);
            (item.clone(), Data::Map(answer))
        };
        Data::Map(items.iter().map(answer).collect())
    }
}
