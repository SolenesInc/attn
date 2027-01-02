//! The text of the fields and editors screens draw, kept outside their scripts.

use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use attn_ui::system::LongText;
use rune::{ClipboardImage, TextEdit, Tx};
use rune_luau::Data;

use crate::editors::Language;

/// Where a host keeps its screens' [`Fields`], so a field's edits reach them.
pub type FieldsOf<S> = fn(&mut S) -> &mut Fields;

/// How a host keeps a picture pasted into a screen's field, given where the screen is drawn:
/// the event the field's `onPaste` hears.
pub type PastesOf<S, K> = fn(&mut S, &K, &ClipboardImage, &mut Tx) -> Vec<(&'static str, Data)>;

/// A screen's [`PastesOf`], bound to where the screen is drawn now.
pub(crate) type Paste<S> =
    std::rc::Rc<dyn Fn(&mut S, &ClipboardImage, &mut Tx) -> Vec<(&'static str, Data)>>;

/// The host's own editor holding the text of a `ui.editor`, with its selection and undo.
pub trait HostEditor: Any {
    fn text(&self) -> String;
    /// Moves when the text does.
    fn revision(&self) -> u64;
    fn focused(&self) -> bool;
    /// Whether a part of the editor that is open, such as its find bar, closes on Escape.
    fn holds_escape(&self) -> bool;
    fn copied(&self) -> Rc<dyn HostEditor>;
    /// The editor that takes this one's place when a script puts `text` in it.
    fn put(&self, text: &TextEdit) -> Rc<dyn HostEditor>;
}

/// A [`HostEditor`], shared with what a render drew until either changes. `heard` is the revision
/// of the text its screen heard of last, and `version` moves when any of the editor may have.
#[derive(Clone)]
struct Written {
    editor: Rc<dyn HostEditor>,
    language: Language,
    heard: u64,
    version: u64,
}

impl Written {
    fn new(editor: Rc<dyn HostEditor>, language: Language) -> Written {
        Written {
            heard: editor.revision(),
            editor,
            language,
            version: next_version(),
        }
    }
}

fn next_version() -> u64 {
    thread_local!(static LAST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    LAST.set(LAST.get() + 1);
    LAST.get()
}

impl Hash for Written {
    fn hash<H: Hasher>(&self, h: &mut H) {
        (self.language, self.version).hash(h);
    }
}

/// What holds a field's text: the one text there is of it.
#[derive(Clone, Hash)]
enum Held {
    Plain(Box<LongText>),
    Editor(Written),
}

impl Default for Held {
    fn default() -> Held {
        Held::Plain(Box::default())
    }
}

/// One field's text, selection and undo, and `typed`, how many times the person changed its
/// text: the person typed in the field since a moment when `typed` moved past what it was then.
#[derive(Clone, Default, Hash)]
pub(crate) struct Field {
    held: Held,
    pub(crate) typed: u64,
}

impl Field {
    pub(crate) fn text(&self) -> Cow<'_, str> {
        match &self.held {
            Held::Plain(edit) => Cow::Borrowed(&edit.text),
            Held::Editor(written) => Cow::Owned(written.editor.text()),
        }
    }

    pub(crate) fn focused(&self) -> bool {
        match &self.held {
            Held::Plain(edit) => edit.focused,
            Held::Editor(written) => written.editor.focused(),
        }
    }

    /// The text as a `ui.field` draws it.
    pub(crate) fn edit(&self) -> TextEdit {
        self.long_edit().into_edit()
    }

    /// The text as a field that a person can drag taller draws it.
    pub(crate) fn long_edit(&self) -> LongText {
        match &self.held {
            Held::Plain(edit) => (**edit).clone(),
            Held::Editor(written) => LongText::new(written.editor.text()),
        }
    }

    /// The text for a `ui.field` to edit, which it takes from the host's editor when that held it.
    pub(crate) fn edit_mut(&mut self) -> &mut LongText {
        if let Held::Editor(_) = &self.held {
            self.held = Held::Plain(Box::new(self.long_edit()));
        }
        match &mut self.held {
            Held::Plain(edit) => edit,
            Held::Editor(_) => unreachable!("the field took the text above"),
        }
    }

    /// Puts in the text that a script gave the field, which keeps the keyboard if it has it.
    pub(crate) fn put(&mut self, edit: TextEdit) {
        match &mut self.held {
            Held::Plain(held) => {
                let focused = held.focused;
                ***held = edit;
                held.focused = focused;
            }
            Held::Editor(written) => {
                *written = Written::new(written.editor.put(&edit), written.language);
            }
        }
    }

    /// The host's editor holding the text, written in `language`.
    pub(crate) fn editor_in(&self, language: Language) -> Option<&Rc<dyn HostEditor>> {
        match &self.held {
            Held::Editor(written) if written.language == language => Some(&written.editor),
            _ => None,
        }
    }

    /// Counts a change of the text in the host's editor since its screen last heard of one.
    pub(crate) fn heard_anew(&mut self) -> bool {
        let Held::Editor(written) = &mut self.held else {
            return false;
        };
        let now = written.editor.revision();
        let moved = std::mem::replace(&mut written.heard, now) != now;
        self.typed += u64::from(moved);
        moved
    }
}

/// A surface field's text as it was sent: whose field it is, its `typed` then, and whether the
/// field empties once the program takes the text.
pub(crate) struct Submitted {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) typed: u64,
    pub(crate) clears: bool,
}

/// Each `ui.field`'s and `ui.editor`'s [`Field`], by the name its screen draws under and the
/// field's key: a script that starts again, from the same source or a new one, finds its fields as
/// the person left them.
#[derive(Default, Hash)]
pub struct Fields(BTreeMap<(String, String), Field>);

impl Fields {
    pub(crate) fn field(&mut self, name: &str, key: &str) -> &mut Field {
        self.0.entry((name.to_owned(), key.to_owned())).or_default()
    }

    pub(crate) fn edit(&mut self, name: &str, key: &str) -> &mut TextEdit {
        self.field(name, key).edit_mut()
    }

    pub(crate) fn long_edit(&mut self, name: &str, key: &str) -> &mut LongText {
        self.field(name, key).edit_mut()
    }

    /// Gives the text of a field to the host's editor that `start` makes for it.
    pub(crate) fn start_editor(
        &mut self,
        name: &str,
        key: &str,
        language: Language,
        start: fn(&TextEdit, Language) -> Rc<dyn HostEditor>,
    ) {
        let field = self.field(name, key);
        field.held = Held::Editor(Written::new(start(&field.edit(), language), language));
    }

    pub(crate) fn editor(&self, name: &str, key: &str) -> Option<&dyn HostEditor> {
        match &self.0.get(&(name.to_owned(), key.to_owned()))?.held {
            Held::Editor(written) => Some(&*written.editor),
            Held::Plain(_) => None,
        }
    }

    pub(crate) fn editor_mut(&mut self, name: &str, key: &str) -> Option<&mut dyn HostEditor> {
        match &mut self.0.get_mut(&(name.to_owned(), key.to_owned()))?.held {
            Held::Editor(written) => {
                written.version = next_version();
                if Rc::get_mut(&mut written.editor).is_none() {
                    written.editor = written.editor.copied();
                }
                Rc::get_mut(&mut written.editor)
            }
            Held::Plain(_) => None,
        }
    }

    /// The field that has the keyboard.
    pub fn focused(&self) -> Option<&TextEdit> {
        self.0.values().find_map(|field| match &field.held {
            Held::Plain(edit) if edit.focused => Some(&***edit),
            _ => None,
        })
    }

    pub(crate) fn is_empty(&self, name: &str, key: &str) -> bool {
        self.0
            .get(&(name.to_owned(), key.to_owned()))
            .is_none_or(|field| field.text().is_empty())
    }

    pub(crate) fn holds_escape(&self, name: &str, key: &str) -> bool {
        (self.editor(name, key)).is_some_and(HostEditor::holds_escape)
    }

    pub(crate) fn blur(&mut self, name: &str, key: &str) {
        if let Some(field) = self.0.get_mut(&(name.to_owned(), key.to_owned())) {
            field.edit_mut().focused = false;
        }
    }

    /// Takes the text the program accepted for the person's own no longer, unless they typed since.
    pub(crate) fn settle(&mut self, submitted: &Submitted) -> bool {
        let at = (submitted.name.clone(), submitted.key.clone());
        match self.0.get_mut(&at) {
            Some(field) if field.typed != submitted.typed => false,
            Some(_) if submitted.clears => self.0.remove(&at).is_some(),
            Some(field) => std::mem::take(&mut field.typed) > 0,
            None => false,
        }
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
