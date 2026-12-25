//! What a script's `ui.form` hands its `onSubmit`: the value of each input drawn inside it.

use std::collections::BTreeMap;

use rune::El;
use rune_luau::Data;

use crate::fields::Field;

/// An input a script drew, by the key the script gave it.
#[derive(Clone)]
pub(crate) enum Input {
    Field { key: String },
    Check { key: String, checked: bool },
}

impl Input {
    pub(crate) fn mark(self, el: El) -> El {
        el.data(self)
    }

    fn of(el: &El) -> Option<&Input> {
        let marks = &el.cold.rare_get()?.data;
        marks.iter().find_map(|mark| mark.downcast_ref())
    }
}

/// The inputs among `drawn` and everything inside it, kept parts included.
pub(crate) fn inputs(drawn: &[El]) -> Vec<Input> {
    let mut found = Vec::new();
    let mut left: Vec<&El> = drawn.iter().rev().collect();
    while let Some(el) = left.pop() {
        found.extend(Input::of(el).cloned());
        left.extend(el.all_children());
    }
    found
}

/// What each of `inputs` holds now, given the text of the screen's `fields`.
pub(crate) fn values(inputs: &[Input], fields: &BTreeMap<String, Field>) -> Data {
    let held = inputs.iter().map(|input| match input {
        Input::Field { key } => {
            let text = fields.get(key).map(|field| field.edit.text.clone());
            (key.clone(), Data::from(text.unwrap_or_default()))
        }
        Input::Check { key, checked } => (key.clone(), Data::Bool(*checked)),
    });
    Data::Map(held.collect())
}
