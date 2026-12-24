//! The text of the fields screens draw, kept outside their scripts.

use std::collections::BTreeMap;

use rune::{ClipboardImage, TextEdit, Tx};
use rune_luau::Data;

/// Where a host keeps its screens' [`Fields`], so a field's edits reach them.
pub type FieldsOf<S> = fn(&mut S) -> &mut Fields;

/// How a host keeps a picture pasted into a screen's field, given where the screen is drawn:
/// the event the field's `onPaste` hears.
pub type PastesOf<S, K> = fn(&mut S, &K, &ClipboardImage, &mut Tx) -> Vec<(&'static str, Data)>;

/// A screen's [`PastesOf`], bound to where the screen is drawn now.
pub(crate) type Paste<S> =
    std::rc::Rc<dyn Fn(&mut S, &ClipboardImage, &mut Tx) -> Vec<(&'static str, Data)>>;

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

    /// The field that has the keyboard.
    pub fn focused(&self) -> Option<&TextEdit> {
        self.0
            .values()
            .map(|field| &field.edit)
            .find(|edit| edit.focused)
    }

    pub(crate) fn is_empty(&self, name: &str, key: &str) -> bool {
        self.0
            .get(&(name.to_owned(), key.to_owned()))
            .is_none_or(|field| field.edit.text.is_empty())
    }

    pub(crate) fn blur(&mut self, name: &str, key: &str) {
        if let Some(field) = self.0.get_mut(&(name.to_owned(), key.to_owned())) {
            field.edit.focused = false;
        }
    }

    pub(crate) fn settle(&mut self, name: &str, key: &str, typed: u64) -> bool {
        let Some(field) = self.0.get_mut(&(name.to_owned(), key.to_owned())) else {
            return false;
        };
        if field.typed == 0 || field.typed != typed {
            return false;
        }
        field.typed = 0;
        true
    }

    pub(crate) fn forget_one(&mut self, name: &str, key: &str) -> bool {
        self.0.remove(&(name.to_owned(), key.to_owned())).is_some()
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
