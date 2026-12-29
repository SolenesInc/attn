//! The Notebook's editor as a part of a module's screen, `ui.editor`: over a text that the screen
//! keeps, with no note behind it.

use std::rc::Rc;

use attn_tile::{EditorPart, EditorsOf, HostEditor, Language};
use attn_ui::blocks::Stack;
use attn_ui::system::{
    Reading, code_written_box, hears_press_outside, row_box, written_as, written_box,
};
use rune::{El, Key, KeyEvent, Phase, TextEdit, Tx, col};

use crate::State;
use crate::files::place::From;
use crate::markdown::links::Document;
use crate::notebook::EditorPlace;
use crate::notebook::editor::{
    CODE_BAND_INSET, CODE_BAND_TOP, Editor, find, press_outside, pressed, view,
};

pub(crate) const EDITORS: EditorsOf = EditorsOf { start, draw };

impl HostEditor for Editor {
    fn text(&self) -> String {
        Editor::text(self)
    }

    fn revision(&self) -> u64 {
        self.doc.revision
    }

    fn focused(&self) -> bool {
        self.focused
    }

    fn holds_escape(&self) -> bool {
        !self.focused && (self.find.is_some() || self.table_grid_active())
    }

    fn copied(&self) -> Rc<dyn HostEditor> {
        Rc::new(self.clone())
    }

    fn put(&self, text: &TextEdit) -> Rc<dyn HostEditor> {
        let mut editor = self.with_text(&text.text);
        editor.focused = self.focused;
        caret_where_it_begins(&mut editor, text);
        Rc::new(editor)
    }
}

/// A script's text comes selected, which in a long one is a key press from losing it.
fn caret_where_it_begins(editor: &mut Editor, put: &TextEdit) {
    let caret = editor.doc.pos(put.anchor.min(put.focus));
    editor.doc.select(caret, caret);
}

fn start(text: &TextEdit, language: Language) -> Rc<dyn HostEditor> {
    let mut editor = Editor::alone(&text.text, language);
    caret_where_it_begins(&mut editor, text);
    Rc::new(editor)
}

fn of(editor: &dyn HostEditor) -> Option<&Editor> {
    (editor as &dyn std::any::Any).downcast_ref()
}

pub(crate) fn editor<'a>(state: &'a State, part: &str) -> Option<&'a Editor> {
    of(state.scripts.editor(part)?)
}

pub(crate) fn editor_mut<'a>(state: &'a mut State, part: &str) -> Option<&'a mut Editor> {
    let editor: &mut dyn std::any::Any = state.scripts.editor_mut(part)?;
    editor.downcast_mut()
}

pub(crate) fn edited(state: &mut State, part: &str, tx: &mut Tx) {
    if let Some(heard) = state.scripts.editor_changed(part) {
        heard.run(state, tx);
    }
}

pub(crate) fn document(state: &State, part: &str) -> Option<Document> {
    let screen = state.scripts.editors_screen(part)?;
    Some(Document {
        path: String::new(),
        session: None,
        host: None,
        away: None,
        view: part.to_owned(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: state.readings.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: None,
        from: From::screen(state, &screen),
    })
}

/// Where the editor's pictures would lie: nowhere, so it names each instead.
pub(crate) fn place() -> EditorPlace {
    EditorPlace {
        doc_abs: Some(String::new()),
        ..EditorPlace::default()
    }
}

fn draw(editor: &dyn HostEditor, part: &EditorPart) -> El {
    let Some(editor) = of(editor) else {
        return col();
    };
    let t = part.tokens;
    let (key, code) = (part.key.to_owned(), editor.code_language().is_some());
    let text = view(
        editor,
        (part.key, part.key),
        (part.label, true),
        (self::editor, editor_mut),
        (None, None, None, None, false),
        0,
        t,
    );
    let hint = editor.is_empty().then(|| hint(part, code));
    let text = col().w_full().child(text).children(hint);
    let boxed: El = match code {
        true => code_written_box(text, editor.focused, t),
        false => written_box(text, editor.focused, t),
    }
    .into();
    let (outside, below) = (key.clone(), key);
    let boxed = hears_press_outside(boxed, move |state: &mut State, tx: &mut Tx| {
        press_outside(state, &outside, editor_mut, tx);
    })
    .on_drag(move |state: &mut State, drag, tx: &mut Tx| {
        if drag.phase != Phase::Down {
            return;
        }
        let Some(editor) = pressed(state, &below, editor_mut, tx) else {
            return;
        };
        let end = editor.doc.end();
        editor.move_to(end, tx.mods().shift);
        editor.focused = true;
        tx.focus(below.clone(), false);
    });
    let boxed = match part.submits {
        true => boxed.chain_on_key_preview(on_submit_key(part.key)),
        false => boxed,
    };
    Stack::loose()
        .w_full()
        .children(find::bar(editor, part.key, editor_mut, t))
        .child(boxed)
}

fn on_submit_key(part: &str) -> impl Fn(&mut State, &KeyEvent, &mut Tx) -> bool + 'static {
    let part = part.to_owned();
    move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
        if ev.key != Key::Enter || !(ev.mods.cmd || ev.mods.ctrl) {
            return false;
        }
        let heard = (!tx.key_repeat())
            .then(|| state.scripts.editor_submitted(&part))
            .flatten();
        if let Some(heard) = heard {
            heard.run(state, tx);
        }
        true
    }
}

fn hint(part: &EditorPart, code: bool) -> El {
    let role = match code {
        true => Reading::Code,
        false => Reading::Text,
    };
    let words =
        written_as(rune::text(part.placeholder.to_owned()), role).color(part.tokens.text_dimmed);
    let words = match code {
        true => row_box(col().child(words), CODE_BAND_TOP, 0.0, CODE_BAND_INSET),
        false => words,
    };
    words.absolute(0.0, 0.0)
}
