//! What a script's `ui.form` hands its `onSubmit`: the value of each input drawn inside it.

use std::collections::BTreeMap;

use rune::El;
use rune_luau::Data;

use crate::choice::{self, Choice, Picks};
use crate::fields::Field;

/// An input a script drew, by the key the script gave it.
#[derive(Clone)]
pub(crate) enum Input {
    Field { key: String },
    Check { key: String, checked: bool },
    Choice(Choice),
}

impl Input {
    pub(crate) fn mark(self, el: El) -> El {
        el.data(self)
    }
}

/// The inputs an element stands for without drawing them: those in the steps not shown.
pub(crate) struct Undrawn(Vec<Input>);

impl Undrawn {
    pub(crate) fn mark(self, el: El) -> El {
        el.data(self)
    }
}

fn marked<T: 'static>(el: &El) -> Option<&T> {
    let marks = &el.cold.rare_get()?.data;
    marks.iter().find_map(|mark| mark.downcast_ref())
}

/// The elements `roots` and everything inside them, kept parts included, in the order drawn.
fn within<'a>(roots: impl DoubleEndedIterator<Item = &'a El>) -> impl Iterator<Item = &'a El> {
    let mut left: Vec<&El> = roots.rev().collect();
    std::iter::from_fn(move || {
        let el = left.pop()?;
        let inside = left.len();
        left.extend(el.all_children());
        left[inside..].reverse();
        Some(el)
    })
}

/// The inputs that `root` draws.
pub(crate) fn drawn(root: &El) -> Vec<Input> {
    within([root].into_iter())
        .filter_map(marked)
        .cloned()
        .collect()
}

/// The inputs among `roots` and everything inside them, those of steps not shown included.
pub(crate) fn inputs<'a>(roots: impl DoubleEndedIterator<Item = &'a El>) -> Vec<Input> {
    let mut found = Vec::new();
    for el in within(roots) {
        found.extend(marked::<Input>(el).cloned());
        found.extend(
            marked::<Undrawn>(el)
                .into_iter()
                .flat_map(|undrawn| undrawn.0.iter().cloned()),
        );
    }
    found
}

pub(crate) fn undrawn(hidden: &[&El]) -> Undrawn {
    Undrawn(inputs(hidden.iter().copied()))
}

/// The keys of the elements `roots` and everything inside them.
pub(crate) fn keys<'a>(roots: &[&'a El]) -> std::collections::HashSet<&'a str> {
    within(roots.iter().copied())
        .filter_map(El::key_ref)
        .collect()
}

/// What each of `inputs` holds now, given the text of the screen's `fields` and its `picks`. A
/// choice of one with nothing picked has no value.
pub(crate) fn values(inputs: &[Input], fields: &BTreeMap<String, Field>, picks: &Picks) -> Data {
    let held = inputs.iter().filter_map(|input| match input {
        Input::Field { key } => {
            let text = fields.get(key).map(Field::text);
            Some((
                key.clone(),
                Data::from(text.unwrap_or_default().into_owned()),
            ))
        }
        Input::Check { key, checked } => Some((key.clone(), Data::Bool(*checked))),
        Input::Choice(choice) => {
            let answer = choice::answer(picks.of(choice), choice.multiple)?;
            Some((choice.key.clone(), answer))
        }
    });
    Data::Map(held.collect())
}
