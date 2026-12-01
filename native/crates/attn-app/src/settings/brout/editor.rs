//! The editor that opens in place of a provider's row: its name, protocol, base URL, API key and
//! headers. A secret the home stores shows as set and stays kept unless a new value is typed;
//! once the name, protocol or base URL changes, the editor asks for every kept one again (D3).

use std::collections::BTreeMap;

use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Field, Inline};
use attn_ui::system::{Button, FieldState, Look, Segment, Segmented, Size, line_box};
use rune::{El, TextEdit, Tx};
use rune_kit::TextInput;

use super::document::{Document, PROTOCOLS, Part, Provider, SYSTEMONE, Secret, built_in};
use crate::State;

pub(super) const KEY: &str = "settings.brout.editor";

pub(super) struct Editor {
    /// The provider's name in the document; none for a new provider.
    pub(super) was: Option<String>,
    name: TextEdit,
    protocol: Option<&'static str>,
    base_url: TextEdit,
    api_key: Kept,
    headers: Vec<Header>,
    header_name: TextEdit,
    header_value: TextEdit,
    /// Why Save sent nothing, and the part it is about.
    pub(super) unsent: Option<(Part, String)>,
}

#[derive(Default)]
struct Kept {
    stored: bool,
    typed: TextEdit,
}

struct Header {
    name: String,
    value: Kept,
}

/// What changed of a provider whose secrets the home keeps: they then go nowhere until given
/// again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moved {
    Name,
    Protocol,
    BaseUrl,
}

impl Moved {
    fn part(self) -> Part {
        match self {
            Moved::Name => Part::Name,
            Moved::Protocol => Part::Protocol,
            Moved::BaseUrl => Part::BaseUrl,
        }
    }

    fn ask(self) -> &'static str {
        match self {
            Moved::Name => "The name changed. Paste this provider's secrets again.",
            Moved::Protocol => "The protocol changed. Paste this provider's secrets again.",
            Moved::BaseUrl => "The base URL changed. Paste this provider's secrets again.",
        }
    }
}

pub(super) fn part_key(part: &Part) -> String {
    match part {
        Part::Name => format!("{KEY}.name"),
        Part::Protocol => format!("{KEY}.protocol"),
        Part::BaseUrl => format!("{KEY}.base-url"),
        Part::ApiKey => format!("{KEY}.api-key"),
        Part::Header(name) => format!("{KEY}.header.{name}"),
    }
}

fn protocol_of(name: &str) -> Option<&'static str> {
    PROTOCOLS.into_iter().find(|p| *p == name)
}

impl Editor {
    pub(super) fn new() -> Editor {
        Editor {
            was: None,
            name: TextEdit::default(),
            protocol: None,
            base_url: TextEdit::default(),
            api_key: Kept::default(),
            headers: Vec::new(),
            header_name: TextEdit::default(),
            header_value: TextEdit::default(),
            unsent: None,
        }
    }

    pub(super) fn open(name: &str, provider: &Provider) -> Editor {
        Editor {
            was: Some(name.to_owned()),
            name: TextEdit::new(name),
            protocol: provider.speaks(name).and_then(protocol_of),
            base_url: TextEdit::new(provider.base_url.clone()),
            api_key: Kept {
                stored: provider.api_key.is_some(),
                typed: TextEdit::default(),
            },
            headers: provider
                .headers
                .keys()
                .map(|name| Header {
                    name: name.clone(),
                    value: Kept {
                        stored: true,
                        typed: TextEdit::default(),
                    },
                })
                .collect(),
            ..Editor::new()
        }
    }

    fn name(&self) -> &str {
        self.name.text.trim()
    }

    /// Whether the editor is open on the provider `name` names, before or after its edit.
    pub(super) fn is_for(&self, name: &str) -> bool {
        self.was.as_deref() == Some(name) || self.name() == name
    }

    fn chosen(&self) -> Option<&'static str> {
        self.protocol.or_else(|| built_in(self.name()))
    }

    /// The protocol as the document says it: none for the one brout knows the name by, unless
    /// the stored provider said it.
    fn protocol_sent(&self, stored: Option<&Provider>) -> String {
        let name = self.name();
        let Some(chosen) = self.chosen() else {
            return String::new();
        };
        if let Some(stored) = stored
            && self.was.as_deref() == Some(name)
            && stored.speaks(name) == Some(chosen)
        {
            return stored.protocol.clone();
        }
        if built_in(name) == Some(chosen) {
            String::new()
        } else {
            chosen.to_owned()
        }
    }

    fn moved(&self, stored: Option<&Provider>) -> Option<Moved> {
        let stored = stored?;
        if self.was.as_deref() != Some(self.name()) {
            Some(Moved::Name)
        } else if self.protocol_sent(Some(stored)) != stored.protocol {
            Some(Moved::Protocol)
        } else if self.base_url.text.trim() != stored.base_url {
            Some(Moved::BaseUrl)
        } else {
            None
        }
    }

    fn kept(&self) -> impl Iterator<Item = (Part, &Kept)> {
        std::iter::once((Part::ApiKey, &self.api_key))
            .chain(
                self.headers
                    .iter()
                    .map(|h| (Part::Header(h.name.clone()), &h.value)),
            )
            .filter(|(_, k)| k.stored)
    }

    /// The first kept secret that must be given again, with why.
    fn asks_again(&self, stored: Option<&Provider>) -> Option<(Moved, Part)> {
        let moved = self.moved(stored)?;
        self.kept()
            .find(|(_, k)| k.typed.text.trim().is_empty())
            .map(|(part, _)| (moved, part))
    }

    /// The provider's name and the provider to apply, taking every typed secret out of the
    /// editor; or, sending nothing, the part to fix and why.
    /// A part to fix comes with why, unless the editor already asks for it.
    pub(super) fn take(
        &mut self,
        doc: &Document,
    ) -> Result<(String, Provider), (Part, Option<String>)> {
        let name = self.name().to_owned();
        let stored = self.was.as_deref().and_then(|was| doc.providers.get(was));
        if name.is_empty() {
            return Err((Part::Name, Some("Name the provider.".into())));
        }
        if self.was.as_deref() != Some(name.as_str()) && doc.providers.contains_key(&name) {
            return Err((
                Part::Name,
                Some(format!("A provider named {name} already exists.")),
            ));
        }
        if let Some((_, missing)) = self.asks_again(stored) {
            return Err((missing, None));
        }
        let protocol = self.protocol_sent(stored);
        let take = |kept: &mut Kept| {
            let typed = std::mem::take(&mut kept.typed).text.trim().to_owned();
            if !typed.is_empty() {
                Some(Secret::Given(typed))
            } else if kept.stored {
                Some(Secret::Kept)
            } else {
                None
            }
        };
        let api_key = take(&mut self.api_key);
        let headers: BTreeMap<String, Secret> = self
            .headers
            .iter_mut()
            .filter_map(|h| take(&mut h.value).map(|s| (h.name.clone(), s)))
            .collect();
        let provider = Provider::edited(
            stored,
            protocol,
            self.base_url.text.trim().to_owned(),
            api_key,
            headers,
        );
        Ok((name, provider))
    }

    fn add_header(&mut self) -> Result<(), (Part, String)> {
        let name = self.header_name.text.trim().to_owned();
        if name.is_empty() {
            return Err((Part::Header(String::new()), "Name the header.".into()));
        }
        if self
            .headers
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case(&name))
        {
            return Err((
                Part::Header(String::new()),
                format!("The header {name} is already here."),
            ));
        }
        self.headers.push(Header {
            name,
            value: Kept {
                stored: false,
                typed: std::mem::take(&mut self.header_value),
            },
        });
        self.header_name = TextEdit::default();
        Ok(())
    }
}

fn editor(state: &mut State) -> &mut Editor {
    state
        .window
        .settings
        .brout
        .editor
        .get_or_insert_with(Editor::new)
}

fn header_at(state: &mut State, i: usize) -> &mut TextEdit {
    let editor = editor(state);
    &mut editor.headers[i].value.typed
}

fn add_header(state: &mut State, tx: &mut Tx) {
    let editor = editor(state);
    editor.unsent = editor.add_header().err();
    if editor.unsent.is_none() {
        tx.focus(format!("{KEY}.header-name"), false);
    }
}

/// The editor's fields and its Cancel and Save, with `refused`, the daemon's refusal of the
/// part it names, under that part.
pub(super) fn blocks(
    state: &State,
    doc: &Document,
    refused: Option<(&Part, &str)>,
    busy: bool,
    t: &Tokens,
) -> Vec<Block> {
    let Some(ed) = state.window.settings.brout.editor.as_ref() else {
        return Vec::new();
    };
    let stored = ed.was.as_deref().and_then(|was| doc.providers.get(was));
    let asks = ed.asks_again(stored);
    let error_for = |part: &Part| -> Option<String> {
        if let Some((p, why)) = &ed.unsent
            && p == part
        {
            return Some(why.clone());
        }
        if let Some((p, why)) = refused
            && p == part
        {
            return Some(why.to_owned());
        }
        asks.as_ref()
            .filter(|(moved, _)| moved.part() == *part)
            .map(|(moved, _)| moved.ask().to_owned())
    };
    let input_state = |part: &Part| {
        if busy {
            FieldState::Disabled
        } else {
            FieldState::failed_if(error_for(part).is_some())
        }
    };
    let must_give = asks.is_some();
    let mut blocks = Vec::new();

    let name_key = part_key(&Part::Name);
    blocks.push(
        Field::new(name_key.clone(), "Name")
            .control(line_box(
                TextInput::new(&ed.name)
                    .key(name_key.clone())
                    .label("Name")
                    .placeholder("gateway")
                    .on_edit(|state: &mut State| &mut editor(state).name)
                    .on_submit(super::save),
                input_state(&Part::Name),
                t,
            ))
            .error(error_for(&Part::Name))
            .build(t),
    );

    let chosen = ed.chosen();
    let protocol_key = part_key(&Part::Protocol);
    blocks.push(
        Field::new(protocol_key.clone(), "Protocol")
            .control(
                Segmented::new(protocol_key.clone(), "Protocol")
                    .disabled(busy)
                    .options(PROTOCOLS.into_iter().map(|protocol| {
                        Segment::new(format!("{protocol_key}.{protocol}"), protocol)
                            .chosen(chosen == Some(protocol))
                            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                                editor(state).protocol = Some(protocol);
                            })
                    }))
                    .build(t),
            )
            .error(error_for(&Part::Protocol))
            .build(t),
    );

    let base_key = part_key(&Part::BaseUrl);
    blocks.push(
        Field::new(base_key.clone(), "Base URL")
            .control(line_box(
                TextInput::new(&ed.base_url)
                    .key(base_key.clone())
                    .label("Base URL")
                    .placeholder(
                        if built_in(ed.name()).is_none() && chosen == Some(SYSTEMONE) {
                            "Required: https://…"
                        } else {
                            "Leave empty for brout's own address"
                        },
                    )
                    .on_edit(|state: &mut State| &mut editor(state).base_url)
                    .on_submit(super::save),
                input_state(&Part::BaseUrl),
                t,
            ))
            .error(error_for(&Part::BaseUrl))
            .build(t),
    );

    let placeholder = |kept: &Kept, what: &str| match (kept.stored, must_give) {
        (true, false) => "Set. Paste to replace".to_owned(),
        (true, true) => format!("Paste the {what}"),
        (false, _) => format!(
            "Not set. Paste {}",
            if what == "key" { "a key" } else { "a value" }
        ),
    };
    let note = |kept: &Kept| match (kept.stored, must_give) {
        (true, false) => "Set",
        (true, true) => "Paste it again",
        (false, _) => "Not set",
    };
    let key_key = part_key(&Part::ApiKey);
    let clear = ed.api_key.stored.then(|| {
        Button::new("Clear")
            .disabled(busy)
            .on_press_tx(|state: &mut State, _: &mut Tx| {
                let editor = editor(state);
                editor.api_key = Kept::default();
            })
            .build(t)
            .key(format!("{key_key}.clear"))
    });
    let mut api_key = Field::new(key_key.clone(), "API key")
        .note(note(&ed.api_key))
        .control(line_box(
            TextInput::new(&ed.api_key.typed)
                .secure()
                .key(key_key.clone())
                .label("API key")
                .placeholder(placeholder(&ed.api_key, "key"))
                .on_edit(|state: &mut State| &mut editor(state).api_key.typed)
                .on_submit(super::save),
            input_state(&Part::ApiKey),
            t,
        ))
        .error(error_for(&Part::ApiKey));
    if let Some(clear) = clear {
        api_key = api_key.action(clear);
    }
    blocks.push(api_key.build(t));

    for (i, header) in ed.headers.iter().enumerate() {
        let part = Part::Header(header.name.clone());
        let key = part_key(&part);
        blocks.push(
            Field::new(key.clone(), format!("Header {}", header.name))
                .note(note(&header.value))
                .control(line_box(
                    TextInput::new(&header.value.typed)
                        .secure()
                        .key(key.clone())
                        .label(format!("Header {}", header.name))
                        .placeholder(placeholder(&header.value, "value"))
                        .on_edit(move |state: &mut State| header_at(state, i))
                        .on_submit(super::save),
                    input_state(&part),
                    t,
                ))
                .action(
                    Button::new("Remove")
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, _: &mut Tx| {
                            editor(state).headers.remove(i);
                        })
                        .build(t)
                        .key(format!("{key}.remove")),
                )
                .error(error_for(&part))
                .build(t),
        );
    }

    let new_header = Part::Header(String::new());
    let new_key = format!("{KEY}.header-name");
    let pair = Inline::tight()
        .child(
            El::from(line_box(
                TextInput::new(&ed.header_name)
                    .key(new_key.clone())
                    .label("New header's name")
                    .placeholder("x-api-key")
                    .on_edit(|state: &mut State| &mut editor(state).header_name)
                    .on_submit(add_header),
                input_state(&new_header),
                t,
            ))
            .w(160.0),
        )
        .child(
            El::from(line_box(
                TextInput::new(&ed.header_value)
                    .secure()
                    .key(format!("{KEY}.header-value"))
                    .label("New header's value")
                    .placeholder("value")
                    .on_edit(|state: &mut State| &mut editor(state).header_value)
                    .on_submit(add_header),
                FieldState::disabled_if(busy),
                t,
            ))
            .grow(1.0)
            .min_w(0.0),
        );
    blocks.push(
        Field::new(new_key, "Add a header")
            .control(pair.w_full())
            .action(
                Button::new("Add")
                    .disabled(busy)
                    .on_press_tx(add_header)
                    .build(t)
                    .key(format!("{KEY}.header-add")),
            )
            .error(error_for(&new_header))
            .build(t),
    );

    blocks.push(
        Actions::new(format!("{KEY}.actions"))
            .then_end()
            .push(
                Button::new("Cancel")
                    .size(Size::Regular)
                    .disabled(busy)
                    .on_press_tx(super::cancel_editor)
                    .build(t)
                    .key(format!("{KEY}.cancel")),
            )
            .push(
                Button::new("Save")
                    .look(Look::Primary)
                    .disabled(busy)
                    .on_press_tx(super::save)
                    .build(t)
                    .key(format!("{KEY}.save")),
            )
            .build(),
    );
    blocks
}
