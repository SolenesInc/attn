//! `ui.editor`: markdown that is formatted as the person writes it, and code in the colours of its
//! language. The host draws the editor that the person writes in with its own, and keeps the text in
//! the screen's [`Fields`](crate::Fields); what is read only draws the same on every host.

use std::rc::Rc;

use attn_ui::Tokens;
use rune::{El, TextEdit, Tx, el};
use rune_kit::markdown::Markdown;
use rune_kit::syntax::lang_for_path;
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::doors::SharedDoors;
use crate::fields::{FieldsOf, HostEditor, Paste};
use crate::form::Input;
use crate::nodes::{FieldEscape, attn_part, written_field};
use crate::parts;

/// What the text of a `ui.editor` is written in: markdown, or code in a language that attn
/// colours, none for text that it does not.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Language {
    Markdown,
    Code(Option<&'static str>),
}

impl Language {
    /// The language a script names by its name or by the extension of its files.
    fn named(name: Option<&str>) -> Language {
        name.map_or(Language::Markdown, |name| {
            Language::Code(lang_for_path(&format!("file.{name}")).filter(|lang| *lang != "auto"))
        })
    }
}

/// A script's `ui.editor` that the person writes in: the key of the element that takes the
/// keyboard, and what the script says of it.
pub struct EditorPart<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub placeholder: &'a str,
    pub submits: bool,
    pub tokens: &'a Tokens,
}

/// How a host makes the editor that holds the text of a `ui.editor`, and draws it.
#[derive(Clone, Copy)]
pub struct EditorsOf {
    pub start: fn(&TextEdit, Language) -> Rc<dyn HostEditor>,
    pub draw: fn(&dyn HostEditor, &EditorPart) -> El,
}

/// The `ui.editor` drawn under an element's key: the script's key for it, and its handlers.
#[derive(Clone)]
pub(crate) struct Drawn {
    pub(crate) key: String,
    pub(crate) on_change: Option<Press>,
    pub(crate) on_submit: Option<Press>,
}

/// A handler of a `ui.editor` with the text it hears.
pub struct Heard {
    pub(crate) handler: Press,
    pub(crate) text: String,
    pub(crate) submitted: bool,
}

impl Heard {
    pub fn run<S: 'static>(self, state: &mut S, tx: &mut Tx) {
        let event = vec![("text", Data::from(self.text))];
        if self.submitted {
            self.handler.run(state, tx, event);
        } else {
            self.handler.hear(state, tx, event);
        }
    }
}

const WRITTEN_IN: &str = "\u{1}editor";

/// Whether `key` is that of an element a `ui.editor` takes the keyboard in.
pub fn is_editor_part(key: &str) -> bool {
    key.ends_with(WRITTEN_IN)
}

/// A script's `ui.editor({ key = "steps", onSubmit = f })`: a text of any length that the person
/// writes, markdown or with `language = "py"` code, kept as a `ui.field`'s text is. With
/// `readOnly = true` it draws `text` instead. A host without an editor of its own gives it a
/// `ui.field` of several lines.
pub(crate) fn node<S: 'static>(
    doors: SharedDoors,
    fields: Option<FieldsOf<S>>,
    pastes: Option<Paste<S>>,
    editors: Option<EditorsOf>,
) -> HostNode {
    attn_part("editor", &[], move |args| {
        let key = parts::key_of(args)?;
        let language = Language::named(args.string("language"));
        match (args.flag("readOnly"), args.string("text")) {
            (true, Some(text)) => return Ok(read_only::<S>(text, language, &key, &doors, args)),
            (true, None) => return Err("needs text = what it draws, with readOnly = true".into()),
            (false, Some(_)) => {
                return Err(
                    "takes text only with readOnly = true: to put text in one that the \
                            person writes in, call attn.setText"
                        .into(),
                );
            }
            (false, None) => {}
        }
        if doors.borrow().entry.is_some() {
            return Err("cannot be written in inside a list: draw it from render".into());
        }
        match (fields, editors) {
            (Some(fields), Some(editors)) => {
                Ok(written(args, key, language, &doors, fields, editors))
            }
            _ => written_field(args, Some(LEAST_LINES), &doors, fields, pastes.as_ref()),
        }
    })
    .props(|name| {
        matches!(
            name,
            "label" | "placeholder" | "language" | "readOnly" | "text" | "onChange" | "onSubmit"
        )
    })
}

/// How many lines tall an empty editor is: as many as attn's own text areas.
const LEAST_LINES: f64 = 3.0;

fn written<S: 'static>(
    args: &mut NodeArgs,
    key: String,
    language: Language,
    doors: &SharedDoors,
    fields: FieldsOf<S>,
    editors: EditorsOf,
) -> El {
    let shown_as = doors.borrow().part(&key);
    let drawn_as = format!("{shown_as}{WRITTEN_IN}");
    let on_submit = args.press_later("onSubmit");
    let submits = on_submit.is_some();
    let (name, held) = {
        let mut d = doors.borrow_mut();
        d.takes_text(FieldEscape::none(&shown_as, &key));
        let drawn = Drawn {
            key: key.clone(),
            on_change: args.press_later("onChange"),
            on_submit,
        };
        d.editors.insert(drawn_as.clone(), drawn);
        (d.name.clone(), d.fields.get(&key).cloned())
    };
    let input = Input::Field { key: key.clone() };
    let drawn = match held.as_ref().and_then(|field| field.editor_in(language)) {
        Some(editor) => (editors.draw)(
            &**editor,
            &EditorPart {
                key: &drawn_as,
                label: args.string("label").unwrap_or(&key),
                placeholder: args.string("placeholder").unwrap_or_default(),
                submits,
                tokens: &doors.borrow().tokens(args.dark()),
            },
        ),
        None => {
            el().key(format!("{drawn_as}:{language:?}"))
                .on_mount(move |s: &mut S, _: &mut Tx| {
                    fields(s).start_editor(&name, &key, language, editors.start);
                })
        }
    };
    input.mark(el().w_full().child(drawn).key(shown_as))
}

fn read_only<S: 'static>(
    text: &str,
    language: Language,
    key: &str,
    doors: &SharedDoors,
    args: &NodeArgs,
) -> El {
    let t = doors.borrow().tokens(args.dark());
    let drawn = match language {
        Language::Markdown => read::<S>(text, attn_ui::system::document_style(&t), doors, &t),
        Language::Code(lang) => read::<S>(
            &fenced(text, lang),
            attn_ui::system::document_style(&t),
            doors,
            &t,
        ),
    };
    drawn.key(doors.borrow().part(key))
}

/// `source` drawn formatted as attn's markdown is, its links opened as the screen opens them and the
/// ids in it acting as those in the screen's words do.
pub(crate) fn read<S: 'static>(
    source: &str,
    style: rune_kit::markdown::MarkdownStyle,
    doors: &SharedDoors,
    t: &Tokens,
) -> El {
    let (doors, references) = (doors.clone(), doors.borrow().references.clone());
    let read = Markdown::new(source)
        .dialect(attn_ui::markdown::DIALECT)
        .streaming(true)
        .input_transform(attn_ui::markdown::as_written(source))
        .style(style);
    let opens = move |url: &str| doors.borrow_mut().open_link(url);
    let drawn = |read| attn_ui::system::dress(read, t).build(attn_ui::kit(t));
    match references {
        Some(ids) => ids.document(drawn(ids.markdown(read, Rc::new(opens)))),
        None => drawn(read.on_link(move |_: &mut S, url: &str| opens(url))),
    }
}

/// `code` as the one code block of a markdown text, in a fence that none of its lines closes.
fn fenced(code: &str, lang: Option<&str>) -> String {
    let longest = (code.split(|c| c != '`')).map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let end = if code.ends_with('\n') { "" } else { "\n" };
    format!("{fence}{}\n{code}{end}{fence}", lang.unwrap_or("text"))
}
