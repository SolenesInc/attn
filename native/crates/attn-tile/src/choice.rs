//! What a pick in a choice does, for a surface's node and a script's `ui.choice` alike, and the
//! picks the person made in the choices a script drew.

use std::collections::HashMap;

use rune::KeyEvent;
use rune_luau::Data;

/// What is picked once the person picks `option` over `picked`: a second pick of an option takes it
/// back when the choice takes several, and otherwise it stays.
pub(crate) fn after(mut picked: Vec<String>, option: String, multiple: bool) -> Vec<String> {
    if !multiple {
        return vec![option];
    }
    match picked.iter().position(|one| *one == option) {
        Some(at) => {
            picked.remove(at);
        }
        None => picked.push(option),
    }
    picked
}

/// The answer that `picked` gives: a list when the choice takes several, otherwise the option, or
/// none while nothing is picked.
pub(crate) fn answer(picked: Vec<String>, multiple: bool) -> Option<Data> {
    if multiple {
        return Some(Data::List(picked.into_iter().map(Data::from).collect()));
    }
    picked.into_iter().next().map(Data::from)
}

/// What a choice's change event hears.
pub(crate) fn change(picked: Vec<String>, multiple: bool) -> Vec<(&'static str, Data)> {
    let name = if multiple { "values" } else { "value" };
    (answer(picked, multiple).map(|answer| (name, answer)))
        .into_iter()
        .collect()
}

/// The option that a digit key picks, counted from 1.
pub(crate) fn by_digit(options: &[String], k: &KeyEvent) -> Option<String> {
    if k.mods.cmd || k.mods.ctrl || k.mods.alt {
        return None;
    }
    let digit: usize = crate::nodes::key_name(k)?.parse().ok()?;
    options.get(digit.checked_sub(1)?).cloned()
}

/// A `ui.choice` as its script last drew it.
#[derive(Clone)]
pub(crate) struct Choice {
    pub(crate) key: String,
    pub(crate) options: Vec<String>,
    pub(crate) multiple: bool,
    pub(crate) value: Option<String>,
}

/// The picks the person made in one drawing of a screen, by the key of each `ui.choice`.
#[derive(Default)]
pub(crate) struct Picks(HashMap<String, Vec<String>>);

impl Picks {
    /// What `choice` shows: the person's picks that are still among its options, else its `value`.
    /// Picks made from options that are all gone answered another question.
    pub(crate) fn of(&self, choice: &Choice) -> Vec<String> {
        let offered = |pick: &&String| choice.options.contains(pick);
        match self.0.get(&choice.key) {
            Some(made) if made.is_empty() || made.iter().any(|pick| offered(&pick)) => {
                made.iter().filter(offered).cloned().collect()
            }
            _ => choice.value.iter().cloned().collect(),
        }
    }

    pub(crate) fn set(&mut self, key: &str, picked: Vec<String>) {
        self.0.insert(key.to_owned(), picked);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}
