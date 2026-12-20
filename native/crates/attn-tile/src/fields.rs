//! The text of the fields screens draw, kept outside their scripts.

use std::collections::BTreeMap;

use rune::TextEdit;

/// Where a host keeps its screens' [`Fields`], so a field's edits reach them.
pub type FieldsOf<S> = fn(&mut S) -> &mut Fields;

/// Each `ui.field`'s text, selection and undo, by the name its screen draws under and the
/// field's key: a script that starts again, from the same source or a new one, finds its fields
/// as the person left them.
#[derive(Default, Hash)]
pub struct Fields(BTreeMap<(String, String), TextEdit>);

impl Fields {
    pub(crate) fn edit(&mut self, name: &str, key: &str) -> &mut TextEdit {
        self.0.entry((name.to_owned(), key.to_owned())).or_default()
    }

    pub(crate) fn of(&self, name: &str) -> BTreeMap<String, TextEdit> {
        (self.0.iter())
            .filter(|((at, _), _)| at == name)
            .map(|((_, key), edit)| (key.clone(), edit.clone()))
            .collect()
    }

    pub(crate) fn forget(&mut self, name: &str) {
        self.0.retain(|(at, _), _| at != name);
    }
}
