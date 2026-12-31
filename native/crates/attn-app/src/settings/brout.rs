mod document;
mod editor;

use std::collections::BTreeMap;

use attn_protocol::{BroutApplyMessage, BroutResultMessage, BroutTestMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem};
use attn_ui::system::{
    Button, FieldState, IconSize, Look, Size, TextInput, Tone, Type, icon_button, words,
};
use rune::{El, FileDialogOptions, TextEdit, Tx};

use self::document::{Document, Part, Place, place};
use self::editor::Editor;
use super::autosave::Cause;
use super::controls;
use crate::State;
use crate::requests::Answer;

const ADD_PROVIDER: &str = "settings.brout.add-provider";
pub(crate) const STATE: &str = "brout.state";
pub(crate) const ENDPOINT_STATE: &str = "brout.endpoint_state";
const SECRETS: &str = "brout.secrets";
const ROUTE_ADD: &str = "settings.brout.route-add";
const REFUSAL: &str = "settings.brout.refusal";

#[derive(Default)]
pub(crate) struct Brout {
    editor: Option<Editor>,
    route: TextEdit,
    removing: Option<String>,
    applying: bool,
    refused: Option<Refused>,
    ignored: Vec<String>,
    tests: BTreeMap<String, Test>,
}

struct Refused {
    place: Spot,
    why: String,
}

#[derive(PartialEq)]
enum Spot {
    Route(String),
    AddRoute,
    Provider { name: String, part: Part },
    Page,
}

enum Test {
    Running,
    Answered {
        status: i64,
        millis: i64,
        error: Option<String>,
    },
    Refused(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Editor,
    Route,
    Moved { to: usize, up: bool },
    Unrouted,
    Removed,
    Import,
}

fn page_state(state: &mut State) -> &mut Brout {
    &mut state.window.settings.brout
}

fn document(state: &State) -> Document {
    Document::of(&crate::machine::settings(&state.facts))
}

pub(super) fn forget(state: &mut State) {
    let page = page_state(state);
    page.editor = None;
    page.route = TextEdit::default();
    page.removing = None;
    page.refused = None;
    page.ignored.clear();
}

fn apply(state: &mut State, doc: &Document, after: After, cause: Cause, tx: &mut Tx) {
    let routing = doc.routing.clone();
    send(
        state,
        doc.text(),
        attn_protocol::BroutFormat::Json,
        routing,
        after,
        cause,
        tx,
    );
}

fn send(
    state: &mut State,
    text: String,
    format: attn_protocol::BroutFormat,
    routing: Vec<String>,
    after: After,
    cause: Cause,
    tx: &mut Tx,
) {
    if page_state(state).applying {
        return;
    }
    let page = page_state(state);
    page.applying = true;
    page.refused = None;
    page.ignored.clear();
    tx.instant();
    state.ask(
        move |request_id| BroutApplyMessage {
            document: text,
            format,
            request_id: Some(request_id),
            ..BroutApplyMessage::new()
        },
        move |state, answer, tx| applied(state, answer, &routing, after, cause, tx),
        tx,
    );
}

fn applied(
    state: &mut State,
    answer: Answer,
    sent: &[String],
    after: After,
    cause: Cause,
    tx: &mut Tx,
) {
    page_state(state).applying = false;
    tx.instant();
    let result = answer.parse::<BroutResultMessage>();
    let stored = match (result, answer.outcome()) {
        (Some(result), Ok(_)) => result.apply,
        (result, Err(why)) => {
            let field = result.and_then(|r| r.field);
            let spot = spot(state, place(field.as_deref()), sent, after);
            refuse(state, spot, why, cause, tx);
            return;
        }
        (None, Ok(_)) => None,
    };
    let page = page_state(state);
    page.ignored = stored
        .as_ref()
        .and_then(|s| s.ignored.clone())
        .unwrap_or_default();
    match after {
        After::Editor => page.editor = None,
        After::Route => page.route = TextEdit::default(),
        After::Removed => page.removing = None,
        After::Moved { .. } | After::Unrouted | After::Import => {}
    }
    let routing = stored
        .and_then(|s| Document::parse(&s.document))
        .map_or_else(|| sent.to_vec(), |doc| doc.routing);
    tx.focus_and_reveal(next_focus(after, &routing), false);
    test_all(state, routing, tx);
}

fn next_focus(after: After, routing: &[String]) -> String {
    match after {
        After::Moved { to, up } => {
            let at_end = if up { to == 0 } else { to + 1 == routing.len() };
            let side = if up != at_end { "up" } else { "down" };
            format!("settings.brout.route.{to}.{side}")
        }
        After::Route | After::Unrouted => ROUTE_ADD.to_owned(),
        After::Editor | After::Import if routing.is_empty() => ROUTE_ADD.to_owned(),
        After::Editor | After::Import | After::Removed => ADD_PROVIDER.to_owned(),
    }
}

fn editing(state: &State, provider: &str) -> bool {
    state
        .window
        .settings
        .brout
        .editor
        .as_ref()
        .is_some_and(|e| e.is_for(provider))
}

fn spot(state: &State, at: Place, sent: &[String], after: After) -> Spot {
    match at {
        Place::Route(i) if after == After::Route && i + 1 == sent.len() => Spot::AddRoute,
        Place::Route(i) => sent.get(i).cloned().map_or(Spot::Page, Spot::Route),
        Place::Provider { name, part } => {
            if editing(state, &name) || document(state).providers.contains_key(&name) {
                Spot::Provider { name, part }
            } else {
                Spot::Page
            }
        }
        Place::Page => Spot::Page,
    }
}

fn refuse(state: &mut State, place: Spot, why: String, cause: Cause, tx: &mut Tx) {
    let shown = match &place {
        Spot::Route(entry) => {
            let i = document(state).routing.iter().position(|e| e == entry);
            i.map_or_else(
                || REFUSAL.to_owned(),
                |i| format!("settings.brout.route.{i}.error"),
            )
        }
        Spot::AddRoute => format!("{ROUTE_ADD}.error"),
        Spot::Provider { part, name } => {
            if editing(state, name) {
                format!("{}.error", editor::part_key(part))
            } else {
                format!("settings.brout.provider.{name}.error")
            }
        }
        Spot::Page => REFUSAL.to_owned(),
    };
    page_state(state).refused = Some(Refused { place, why });
    cause.show(shown, tx);
}

fn test_all(state: &mut State, routing: Vec<String>, tx: &mut Tx) {
    for model in routing {
        page_state(state).tests.insert(model.clone(), Test::Running);
        let asked = model.clone();
        state.ask(
            move |request_id| BroutTestMessage {
                model: asked,
                request_id: Some(request_id),
                ..BroutTestMessage::new()
            },
            move |state, answer, tx| {
                let test = match (answer.parse::<BroutResultMessage>(), answer.outcome()) {
                    (
                        Some(BroutResultMessage {
                            test: Some(test), ..
                        }),
                        Ok(_),
                    ) => Test::Answered {
                        status: test.status,
                        millis: test.duration_ms,
                        error: test.error,
                    },
                    (_, Err(why)) => Test::Refused(why),
                    (_, Ok(_)) => Test::Refused("brout answered no test".into()),
                };
                page_state(state).tests.insert(model, test);
                tx.instant();
            },
            tx,
        );
    }
}

fn test_routing(state: &mut State, tx: &mut Tx) {
    let routing = document(state).routing;
    test_all(state, routing, tx);
}

pub(super) fn save(state: &mut State, tx: &mut Tx) {
    if page_state(state).applying {
        return;
    }
    let doc = document(state);
    let Some(ed) = page_state(state).editor.as_mut() else {
        return;
    };
    match ed.take(&doc) {
        Ok((name, provider)) => {
            ed.unsent = None;
            let was = ed.was.clone();
            let next = doc.with(was.as_deref(), &name, provider);
            apply(state, &next, After::Editor, Cause::here(tx), tx);
        }
        Err((part, why)) => {
            let key = editor::part_key(&part);
            ed.unsent = why.map(|why| (part, why));
            tx.focus_and_reveal(key, false);
        }
    }
}

pub(super) fn cancel_editor(state: &mut State, tx: &mut Tx) {
    let was = page_state(state).editor.take().and_then(|e| e.was);
    if let Some(Refused {
        place: Spot::Provider { .. },
        ..
    }) = &page_state(state).refused
    {
        page_state(state).refused = None;
    }
    let focus = match was {
        Some(name) => format!("settings.brout.provider.{name}.edit"),
        None => ADD_PROVIDER.to_owned(),
    };
    tx.focus_and_reveal(focus, false);
}

fn edit_provider(state: &mut State, name: &str, tx: &mut Tx) {
    let doc = document(state);
    let Some(provider) = doc.providers.get(name) else {
        return;
    };
    let page = page_state(state);
    page.editor = Some(Editor::open(name, provider));
    page.removing = None;
    page.refused = None;
    tx.focus_and_reveal(editor::part_key(&Part::Name), false);
}

fn add_provider(state: &mut State, tx: &mut Tx) {
    let page = page_state(state);
    page.editor = Some(Editor::new());
    page.removing = None;
    page.refused = None;
    tx.focus_and_reveal(editor::part_key(&Part::Name), false);
}

fn remove_provider(state: &mut State, name: &str, tx: &mut Tx) {
    let doc = document(state);
    let confirming = page_state(state).removing.as_deref() == Some(name);
    if !doc.routed_to(name).is_empty() && !confirming {
        page_state(state).removing = Some(name.to_owned());
        return;
    }
    let cause = Cause::at(format!("settings.brout.provider.{name}.remove"), tx);
    apply(state, &doc.without(name), After::Removed, cause, tx);
}

fn add_route(state: &mut State, tx: &mut Tx) {
    let entry = page_state(state).route.text.trim().to_owned();
    if entry.is_empty() {
        return;
    }
    let doc = document(state);
    let mut routing = doc.routing.clone();
    routing.push(entry);
    apply(
        state,
        &doc.routing_with(routing),
        After::Route,
        Cause::at(ROUTE_ADD, tx),
        tx,
    );
}

fn move_route(state: &mut State, i: usize, up: bool, tx: &mut Tx) {
    let doc = document(state);
    let to = if up { i.checked_sub(1) } else { Some(i + 1) };
    let Some(to) = to.filter(|to| *to < doc.routing.len()) else {
        return;
    };
    let mut routing = doc.routing.clone();
    routing.swap(i, to);
    let side = if up { "up" } else { "down" };
    let cause = Cause::at(format!("settings.brout.route.{i}.{side}"), tx);
    apply(
        state,
        &doc.routing_with(routing),
        After::Moved { to, up },
        cause,
        tx,
    );
}

fn remove_route(state: &mut State, i: usize, tx: &mut Tx) {
    let doc = document(state);
    let mut routing = doc.routing.clone();
    if i >= routing.len() {
        return;
    }
    routing.remove(i);
    let cause = Cause::at(format!("settings.brout.route.{i}.remove"), tx);
    apply(
        state,
        &doc.routing_with(routing),
        After::Unrouted,
        cause,
        tx,
    );
}

fn import(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Import brout's config.toml".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, |state: &mut State, chosen, tx| {
        let cause = Cause::at("settings.brout.import", tx);
        match chosen {
            Ok(Some(path)) => match std::fs::read_to_string(&path) {
                Ok(text) => send(
                    state,
                    text,
                    attn_protocol::BroutFormat::Toml,
                    Vec::new(),
                    After::Import,
                    cause,
                    tx,
                ),
                Err(why) => {
                    let why = format!("Cannot read {}: {why}", path.display());
                    refuse(state, Spot::Page, why, cause, tx);
                }
            },
            Ok(None) => {}
            Err(why) => refuse(
                state,
                Spot::Page,
                format!("Cannot choose a file: {why}"),
                cause,
                tx,
            ),
        }
    });
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EndpointState {
    Serving { text: String },
    NoRouting {},
    ListenOff {},
    Error { detail: String },
}

fn machine_state(
    doc: &Document,
    structured: Option<&str>,
    raw: Option<&str>,
) -> Option<SettingItem> {
    if let Some(json) = structured.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(parsed) = serde_json::from_str::<EndpointState>(json)
    {
        return match parsed {
            EndpointState::Serving { text } => {
                let text = text.trim();
                (!text.is_empty()).then(|| {
                    SettingItem::code("settings.brout.state", "This machine", text.to_owned())
                })
            }
            EndpointState::NoRouting {} => (!doc.routing.is_empty()).then(|| {
                SettingItem::fact("settings.brout.state", "This machine", "Not serving yet")
                    .tone(Some(Tone::Neutral))
            }),
            EndpointState::ListenOff {} => Some(
                SettingItem::fact(
                    "settings.brout.state",
                    "This machine",
                    "Local API off (brout.listen is off)",
                )
                .tone(Some(Tone::Neutral)),
            ),
            EndpointState::Error { detail } => Some(
                SettingItem::fact(
                    "settings.brout.state",
                    "This machine",
                    format!("Not serving — {}", detail.trim()),
                )
                .tone(Some(Tone::Bad)),
            ),
        };
    }
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(SettingItem::code(
        "settings.brout.state",
        "This machine",
        trimmed.to_owned(),
    ))
}

fn status(
    state: &State,
    doc: &Document,
    settings: &BTreeMap<String, String>,
    t: &Tokens,
) -> Option<Block> {
    let mut rows = Vec::new();
    if doc.routing.is_empty() {
        rows.push(
            SettingItem::fact(
                "settings.brout.decides",
                "Decides with",
                "Agent's Standard tier (Settings → Models)",
            )
            .tone(Some(Tone::Neutral)),
        );
    }
    let home = crate::machine::Machines::of(&state.facts).home_place();
    if let Some(kept) = match settings.get(SECRETS).map(String::as_str) {
        None | Some("") => None,
        Some("set (keychain)") => Some(format!("In the keychain on {home}")),
        Some("set (attn database)") => Some(format!("In attn's database on {home}")),
        Some(_) => Some("Set".to_owned()),
    } {
        rows.push(SettingItem::fact("settings.brout.secrets", "Secrets", kept));
    }
    if let Some(row) = machine_state(
        doc,
        settings.get(ENDPOINT_STATE).map(String::as_str),
        settings.get(STATE).map(String::as_str),
    ) {
        rows.push(row);
    }
    if rows.is_empty() {
        return None;
    }
    Some(
        SettingGroup::new("settings.brout.facts", "Status")
            .rows(rows)
            .build(t),
    )
}

fn said(test: &Test) -> (String, bool) {
    match test {
        Test::Running => ("Testing…".into(), true),
        Test::Answered {
            status: 200,
            millis,
            ..
        } => (
            format!("✓ answered in {:.2} s", *millis as f64 / 1000.0),
            true,
        ),
        Test::Answered {
            error: Some(error), ..
        } => (format!("✗ {error}"), false),
        Test::Answered { status: 0, .. } => ("✗ no answer".into(), false),
        Test::Answered { status, .. } => (format!("✗ {status}"), false),
        Test::Refused(why) => (format!("✗ {why}"), false),
    }
}

fn routing(state: &State, doc: &Document, t: &Tokens) -> Block {
    let page = &state.window.settings.brout;
    let busy = page.applying;
    let n = doc.routing.len();
    let refused_at = |spot: &Spot| {
        page.refused
            .as_ref()
            .filter(|r| r.place == *spot)
            .map(|r| r.why.clone())
    };
    let mut group = SettingGroup::new("settings.brout.routing", "Routing").list("Routing");
    if n > 0 {
        group = group.control(
            Button::new("Test all")
                .size(Size::Compact)
                .disabled(busy)
                .on_press(test_routing)
                .build(t)
                .key("settings.brout.test-all"),
        );
    }
    for (i, entry) in doc.routing.iter().enumerate() {
        let key = format!("settings.brout.route.{i}");
        let mut row = SettingItem::item(key.clone(), entry.clone())
            .lead(words(format!("{}", i + 1), Type::Mono, t.text_tertiary).a11y_hidden());
        if let Some(test) = page.tests.get(entry) {
            let (text, good) = said(test);
            let ink = match test {
                Test::Running => t.text_tertiary,
                _ if good => t.success,
                _ => t.error,
            };
            row = row.subtitle_el(
                words(text.clone(), Type::Small, ink)
                    .role("status")
                    .label(text)
                    .wrap(),
            );
        }
        let up = icon_button(
            format!("{key}.up"),
            format!("Move {entry} up"),
            attn_ui::glyph::ARROW_UP,
            IconSize::Small,
        )
        .disabled(busy || i == 0)
        .on_press(move |state: &mut State, tx: &mut Tx| move_route(state, i, true, tx))
        .build(t);
        let down = icon_button(
            format!("{key}.down"),
            format!("Move {entry} down"),
            attn_ui::glyph::ARROW_DOWN,
            IconSize::Small,
        )
        .disabled(busy || i + 1 == n)
        .on_press(move |state: &mut State, tx: &mut Tx| move_route(state, i, false, tx))
        .build(t);
        let remove = Button::new("Remove")
            .look(Look::Danger)
            .size(Size::Compact)
            .disabled(busy)
            .on_press(move |state: &mut State, tx: &mut Tx| remove_route(state, i, tx))
            .build(t)
            .key(format!("{key}.remove"));
        row = row.actions([up.into(), down.into(), remove.into()]);
        if let Some(why) = refused_at(&Spot::Route(entry.clone())) {
            row = row.under_blocks([Notice::error(format!("{key}.error"), why).build(t)]);
        }
        group = group.row(row);
    }
    let add_error = refused_at(&Spot::AddRoute);
    let add_input = TextInput::new(&page.route)
        .key(ROUTE_ADD)
        .label("Add model")
        .placeholder("provider/model")
        .on_edit(|state: &mut State| &mut page_state(state).route)
        .on_submit(add_route);
    let add_state = if busy {
        FieldState::Disabled
    } else {
        FieldState::failed_if(add_error.is_some())
    };
    let add_button = Button::new("Add")
        .disabled(busy)
        .on_press(add_route)
        .build(t)
        .key(format!("{ROUTE_ADD}.button"));
    let add_control =
        controls::text_control(add_input, add_state, Some(add_button.into()), None, t);
    let add_err = add_error.map(|why| {
        words(why.clone(), Type::Small, t.error)
            .transition(rune::Transition::none())
            .key(format!("{ROUTE_ADD}.error"))
            .role("alert")
            .label(why)
            .wrap()
    });
    group
        .row(SettingItem::new(format!("{ROUTE_ADD}.row"), "Add model", add_control).under(add_err))
        .build(t)
}

fn secrets_set(provider: &document::Provider) -> String {
    let names: Vec<&str> = provider
        .api_key
        .iter()
        .map(|_| "key")
        .chain(provider.headers.keys().map(String::as_str))
        .collect();
    match names.as_slice() {
        [] => "no secrets".to_owned(),
        [one] => format!("{one} set"),
        [rest @ .., last] => format!("{} and {last} set", rest.join(", ")),
    }
}

fn providers(state: &State, doc: &Document, t: &Tokens) -> Block {
    let page = &state.window.settings.brout;
    let busy = page.applying;
    let editing = page.editor.as_ref();
    let refused = page.refused.as_ref();
    let mut group = SettingGroup::new("settings.brout.providers", "Providers").list("Providers");
    if editing.is_none() && !doc.providers.is_empty() {
        group = group.control(
            Button::new("Add provider")
                .size(Size::Compact)
                .disabled(busy)
                .on_press(add_provider)
                .build(t)
                .key(ADD_PROVIDER),
        );
    }
    let editor_blocks = |t: &Tokens| {
        let at = refused.and_then(|r| match &r.place {
            Spot::Provider { part, name } if editing.is_some_and(|e| e.is_for(name)) => {
                Some((part, r.why.as_str()))
            }
            _ => None,
        });
        editor::blocks(state, doc, at, busy, t)
    };
    for (name, provider) in &doc.providers {
        let key = format!("settings.brout.provider.{name}");
        let open = editing.is_some_and(|e| e.was.as_deref() == Some(name.as_str()));
        let protocol = provider.speaks(name).unwrap_or("no protocol");
        let base = if provider.base_url.is_empty() {
            "brout's own address".to_owned()
        } else {
            provider.base_url.clone()
        };
        let line = format!("{protocol}   {base}   {}", secrets_set(provider));
        let mut row = SettingItem::item(key.clone(), name.clone()).subtitle_keyed(
            format!("{key}.about"),
            line,
            t,
        );
        if open {
            row = row.under_panel(editor_blocks(t));
        } else {
            let routed = doc.routed_to(name);
            let confirming = page.removing.as_deref() == Some(name.as_str());
            let remove_label = if confirming {
                let noun = if routed.len() == 1 {
                    "entry"
                } else {
                    "entries"
                };
                format!("Remove with {} routing {noun}", routed.len())
            } else {
                "Remove".to_owned()
            };
            let editing_name = name.clone();
            let removing = name.clone();
            let mut controls: Vec<El> = vec![
                Button::new("Edit")
                    .size(Size::Compact)
                    .disabled(busy || editing.is_some())
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        edit_provider(state, &editing_name, tx)
                    })
                    .build(t)
                    .key(format!("{key}.edit"))
                    .into(),
                Button::new(remove_label)
                    .look(Look::Danger)
                    .size(Size::Compact)
                    .disabled(busy || editing.is_some())
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        remove_provider(state, &removing, tx)
                    })
                    .build(t)
                    .key(format!("{key}.remove"))
                    .into(),
            ];
            let mut under = Vec::new();
            if confirming {
                let focus = format!("{key}.remove");
                controls.push(
                    Button::new("Cancel")
                        .size(Size::Compact)
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            page_state(state).removing = None;
                            tx.focus_and_reveal(focus.clone(), false);
                        })
                        .build(t)
                        .key(format!("{key}.cancel"))
                        .into(),
                );
                under.push(
                    Notice::warn(
                        format!("{key}.confirm"),
                        format!(
                            "Removing {name} also removes the routing entries that name it: {}.",
                            routed.join(", ")
                        ),
                    )
                    .build(t),
                );
            }
            row = row.actions(controls);
            if let Some(r) = refused
                && matches!(&r.place, Spot::Provider { name: n, .. } if n == name)
            {
                under.push(Notice::error(format!("{key}.error"), r.why.clone()).build(t));
            }
            if !under.is_empty() {
                row = row.under_blocks(under);
            }
        }
        group = group.row(row);
    }
    let adding = editing.is_some_and(|e| e.was.is_none());
    if adding {
        group = group.row(
            SettingItem::item("settings.brout.provider-new", "New provider")
                .under_panel(editor_blocks(t)),
        );
    }
    if doc.providers.is_empty() && !adding {
        let mut actions: Vec<El> = vec![
            Button::new("Add provider")
                .disabled(busy)
                .on_press(add_provider)
                .build(t)
                .key(ADD_PROVIDER)
                .into(),
        ];
        if doc.is_empty() {
            actions.push(
                Button::new("Import config.toml…")
                    .disabled(busy)
                    .on_press(import)
                    .build(t)
                    .key("settings.brout.import")
                    .into(),
            );
        }
        group = group.row(
            SettingItem::empty("settings.brout.providers.empty", "No providers yet.")
                .actions(actions),
        );
    }
    group.build(t)
}

fn ignored(fields: &[String]) -> String {
    let named: Vec<String> = fields
        .iter()
        .map(|f| {
            if f == "log" {
                "[log]".to_owned()
            } else {
                f.clone()
            }
        })
        .collect();
    let verb = if named.len() == 1 {
        "belongs"
    } else {
        "belong"
    };
    format!(
        "Left out {}: {} to brout serve, not to the document.",
        named.join(" and "),
        if named.len() == 1 {
            format!("it {verb}")
        } else {
            format!("they {verb}")
        }
    )
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let page = &state.window.settings.brout;
    let settings = crate::machine::settings(&state.facts);
    let doc = Document::of(&settings);
    let mut blocks = Vec::new();
    if let Some(Refused {
        place: Spot::Page,
        why,
    }) = &page.refused
    {
        blocks.push(Notice::error(REFUSAL, why.clone()).build(t));
    }
    if !page.ignored.is_empty() {
        blocks.push(Notice::info("settings.brout.ignored", ignored(&page.ignored)).build(t));
    }
    if !doc.is_empty() {
        blocks.push(routing(state, &doc, t));
    }
    blocks.push(providers(state, &doc, t));
    if let Some(facts) = status(state, &doc, &settings, t) {
        blocks.push(facts);
    }
    blocks
}
