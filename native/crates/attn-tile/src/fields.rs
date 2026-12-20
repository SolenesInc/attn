//! The text of the fields screens draw, kept outside their scripts.

use std::collections::BTreeMap;

use rune::{ClipboardImage, TextEdit};
use rune_luau::Data;

/// Where a host keeps its screens' [`Fields`], so a field's edits reach them.
pub type FieldsOf<S> = fn(&mut S) -> &mut Fields;

/// How a host keeps a picture pasted into a screen's field, given the name the screen draws
/// under: the event the field's `onPaste` hears, as a view's `onPaste` does.
pub type PastesOf<S> = fn(&mut S, &str, &ClipboardImage) -> Vec<(&'static str, Data)>;

/// One field's text, selection and undo, and `typed`, how many times the person changed its
/// text: the person typed in the field since a moment when `typed` moved past what it was then.
#[derive(Clone, Default, Hash)]
pub(crate) struct Field {
    pub(crate) edit: TextEdit,
    pub(crate) typed: u64,
}

/// Each `ui.field`'s [`Field`], by the name its screen draws under and the field's key: a script
/// that starts again, from the same source or a new one, finds its fields as the person left them.
#[derive(Default, Hash)]
pub struct Fields(BTreeMap<(String, String), Field>);

impl Fields {
    pub(crate) fn field(&mut self, name: &str, key: &str) -> &mut Field {
        self.0.entry((name.to_owned(), key.to_owned())).or_default()
    }

    pub(crate) fn edit(&mut self, name: &str, key: &str) -> &mut TextEdit {
        &mut self.field(name, key).edit
    }

    pub(crate) fn forget_one(&mut self, name: &str, key: &str) {
        self.0.remove(&(name.to_owned(), key.to_owned()));
    }

    pub(crate) fn of(&self, name: &str) -> BTreeMap<String, Field> {
        (self.0.iter())
            .filter(|((at, _), _)| at == name)
            .map(|((_, key), edit)| (key.clone(), edit.clone()))
            .collect()
    }

    pub(crate) fn forget(&mut self, name: &str) {
        self.0.retain(|(at, _), _| at != name);
    }
}
