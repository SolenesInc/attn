use std::collections::BTreeMap;

use attn_client::Desktop;
use attn_protocol::{
    LaunchDesktopGetMessage, LaunchDesktopKind, LaunchDesktopResultMessage, LaunchDesktopSetting,
};
use attn_ui::blocks::{Actions, Field as FieldBlock};
use attn_ui::system::{Button, FieldState, Look, Trigger, TriggerLook, Type, line_box, words};
use attn_ui::{Dialog, Tokens};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::{Select, SelectAppearance, TextInput};

use crate::State;

const SLOTS: std::ops::RangeInclusive<i64> = 1..=9;

pub(crate) type Change = fn(&mut State, &str, LaunchDesktopSetting, &mut Tx);

#[derive(Clone)]
pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) kind: LaunchDesktopKind,
    pub(crate) item_id: String,
    pub(crate) profile_id: String,
    pub(crate) default_name: String,
    pub(crate) value: Option<LaunchDesktopSetting>,
    pub(crate) disabled: bool,
    pub(crate) on_change: Change,
}

impl Field {
    pub(crate) fn select_key(&self) -> String {
        format!("{}.desktop", self.key)
    }
}

struct Naming {
    field: Field,
    layer: Option<crate::Layer>,
    slot: i64,
    name: TextEdit,
}

#[derive(Default)]
pub(crate) struct Picker {
    open: Option<(Field, Option<crate::Layer>)>,
    reading: Option<Field>,
    reads: BTreeMap<String, Read>,
    naming: Option<Naming>,
}

impl Picker {
    pub(crate) fn is_active(&self) -> bool {
        self.open.is_some() || self.reading.is_some() || self.naming.is_some()
    }
}

#[derive(Default)]
struct Read {
    desktops: Option<Vec<Desktop>>,
    error: Option<String>,
}

#[derive(Clone, PartialEq)]
enum Choice {
    Saved,
    New(i64),
    Desktop(String),
}

pub(crate) fn choice_label(setting: &LaunchDesktopSetting) -> String {
    match &setting.label {
        Some(label) if !label.is_empty() => label.clone(),
        _ => format!(
            "{} (new)",
            setting.desktop_name.as_deref().unwrap_or_default()
        ),
    }
}

fn new_desktop(profile: &str, name: String, slot: i64) -> LaunchDesktopSetting {
    LaunchDesktopSetting {
        desktop_id: (slot > 0).then(|| format!("{profile}/desktop_{slot}")),
        desktop_name: Some(name),
        label: None,
    }
}

fn selected(value: Option<&LaunchDesktopSetting>) -> Choice {
    match value {
        Some(LaunchDesktopSetting {
            desktop_id: Some(id),
            desktop_name: None,
            ..
        }) => Choice::Desktop(id.clone()),
        _ => Choice::Saved,
    }
}

fn options(state: &State, field: &Field) -> Vec<(String, Choice)> {
    let read = state
        .window
        .launch_desktop
        .reads
        .get(&field.select_key())
        .and_then(|r| r.desktops.as_ref());
    let available: Vec<&Desktop> = read
        .unwrap_or(&state.facts.desktops)
        .iter()
        .filter(|d| d.profile_id == field.profile_id)
        .collect();
    let current = selected(field.value.as_ref());
    let mut options = Vec::new();
    if !available
        .iter()
        .any(|d| current == Choice::Desktop(d.id.clone()))
    {
        let label = field
            .value
            .as_ref()
            .map_or_else(|| "Its own desktop".to_owned(), choice_label);
        options.push((label, current));
    }
    options.push(("A new desktop…".to_owned(), Choice::New(0)));
    let mut alike: BTreeMap<String, usize> = BTreeMap::new();
    for desktop in &available {
        let name = if desktop.name.is_empty() {
            format!(
                "Desktop {}",
                desktop
                    .shortcut_slot
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            )
        } else {
            desktop.name.clone()
        };
        let label = match desktop.shortcut_slot {
            Some(slot) => format!("{slot} · {name}"),
            None => name,
        };
        let seen = alike.entry(label.clone()).or_insert(0);
        *seen += 1;
        let label = if *seen == 1 {
            label
        } else {
            format!("{label} ({seen})")
        };
        options.push((label, Choice::Desktop(desktop.id.clone())));
    }
    for slot in SLOTS.filter(|s| !available.iter().any(|d| d.shortcut_slot == Some(*s))) {
        options.push((format!("Empty slot {slot}…"), Choice::New(slot)));
    }
    options
}

fn is_open(state: &State, field: &Field) -> bool {
    state
        .window
        .launch_desktop
        .open
        .as_ref()
        .is_some_and(|(open, layer)| open.key == field.key && *layer == state.window.layer())
}

pub(crate) fn on_layer_changed(
    picker: &mut Picker,
    focus: &mut crate::focus::FocusStack,
    layer: Option<crate::shell::Layer>,
) {
    if picker.open.as_ref().is_some_and(|(_, l)| *l != layer) {
        picker.open = None;
    }
    if picker.naming.as_ref().is_some_and(|n| n.layer != layer) {
        picker.naming = None;
    }
    if picker.open.is_none() && picker.naming.is_none() {
        focus.leave_overlay(crate::focus::Overlay::LaunchDesktop);
    }
}

fn sync_overlay(state: &mut State) {
    if state.window.launch_desktop.open.is_some() || state.window.launch_desktop.naming.is_some() {
        state.window.push_overlay(
            crate::focus::Overlay::LaunchDesktop,
            crate::focus::FocusReturn::None,
        );
    } else {
        state
            .window
            .leave_overlay(crate::focus::Overlay::LaunchDesktop);
    }
}

fn select(state: &State, field: &Field) -> Select {
    let options = options(state, field);
    let labels: Vec<String> = options.iter().map(|(l, _)| l.clone()).collect();
    let current = selected(field.value.as_ref());
    let current = options
        .iter()
        .find(|(_, c)| *c == current)
        .map(|(l, _)| l.clone());
    let (toggled, closed) = (field.clone(), field.key.clone());
    let chosen = field.clone();
    Select::new(field.select_key(), &labels)
        .label("Desktop")
        .appearance(SelectAppearance::Field)
        .current(current.as_deref())
        .disabled(field.disabled)
        .open(is_open(state, field))
        .on_toggle(move |state: &mut State| toggle(state, &toggled))
        .on_close(move |state: &mut State| {
            let picker = &mut state.window.launch_desktop;
            if picker.open.as_ref().is_some_and(|(f, _)| f.key == closed) {
                picker.open = None;
                sync_overlay(state);
            }
        })
        .on_choose(move |state: &mut State, label: &str, tx: &mut Tx| {
            state.window.launch_desktop.open = None;
            sync_overlay(state);
            let Some((_, choice)) = options.iter().find(|(l, _)| l == label) else {
                return;
            };
            match choice {
                Choice::Saved => {}
                Choice::Desktop(id) => (chosen.on_change)(
                    state,
                    &chosen.item_id,
                    LaunchDesktopSetting {
                        desktop_id: Some(id.clone()),
                        ..LaunchDesktopSetting::default()
                    },
                    tx,
                ),
                Choice::New(slot) => name_new(state, &chosen, *slot, tx),
            }
        })
}

fn toggle(state: &mut State, field: &Field) {
    if is_open(state, field) {
        state.window.launch_desktop.open = None;
        sync_overlay(state);
        return;
    }
    state.window.launch_desktop.open = Some((field.clone(), state.window.layer()));
    state.window.launch_desktop.reading = Some(field.clone());
    sync_overlay(state);
}

pub(crate) fn poll(state: &mut State, tx: &mut Tx) -> bool {
    let layer = state.window.layer();
    let picker = &mut state.window.launch_desktop;
    if picker.open.as_ref().is_some_and(|(_, l)| *l != layer) {
        picker.open = None;
    }
    if picker.naming.as_ref().is_some_and(|n| n.layer != layer) {
        picker.naming = None;
    }
    sync_overlay(state);
    let Some(field) = state.window.launch_desktop.reading.take() else {
        return false;
    };
    let key = field.select_key();
    state.ask(
        |request_id| LaunchDesktopGetMessage {
            kind: field.kind.clone(),
            item_id: field.item_id.clone(),
            request_id,
            ..LaunchDesktopGetMessage::new()
        },
        move |state, answer, _| {
            let read = state.window.launch_desktop.reads.entry(key).or_default();
            match answer.outcome() {
                Ok(reply) => {
                    read.desktops = reply.parse::<LaunchDesktopResultMessage>().map(|r| {
                        let desktops = r.desktops.unwrap_or_default();
                        desktops.into_iter().map(Desktop::from).collect()
                    });
                    read.error = None;
                }
                Err(why) => read.error = Some(why),
            }
        },
        tx,
    );
    true
}

fn name_new(state: &mut State, field: &Field, slot: i64, tx: &mut Tx) {
    let name = if field.default_name.is_empty() {
        "Agent".to_owned()
    } else {
        field.default_name.clone()
    };
    let mut edit = TextEdit::new(name.clone());
    edit.set_selection(0, name.len());
    state.window.launch_desktop.naming = Some(Naming {
        field: field.clone(),
        layer: state.window.layer(),
        slot,
        name: edit,
    });
    state.window.open_overlay_focus(
        crate::focus::Overlay::LaunchDesktop,
        NAME_FIELD,
        true,
        crate::focus::FocusReturn::Control {
            key: field.select_key(),
            ring: false,
        },
        tx,
    );
}

const NAME_FIELD: &str = "launch-desktop.name";

fn use_name(state: &mut State, tx: &mut Tx) {
    let Some(naming) = state.window.launch_desktop.naming.take() else {
        return;
    };
    let name = naming.name.text.trim().to_owned();
    if name.is_empty() {
        state.window.launch_desktop.naming = Some(naming);
        return;
    }
    let field = naming.field;
    let setting = new_desktop(&field.profile_id, name, naming.slot);
    (field.on_change)(state, &field.item_id, setting, tx);
    state
        .window
        .pop_overlay(crate::focus::Overlay::LaunchDesktop, tx);
}

fn cancel_name(state: &mut State, tx: &mut Tx) {
    if state.window.launch_desktop.naming.take().is_some() {
        state
            .window
            .pop_overlay(crate::focus::Overlay::LaunchDesktop, tx);
    }
}

pub(crate) fn trigger(state: &State, t: &Tokens, field: &Field) -> (El, Option<String>) {
    let options = options(state, field);
    let current = selected(field.value.as_ref());
    let shown = options
        .iter()
        .find(|(_, c)| *c == current)
        .map(|(l, _)| l.clone())
        .unwrap_or_default();
    let toggled = field.clone();
    let trigger = Trigger::new(
        format!("{}-trigger", field.select_key()),
        "Desktop",
        words(shown.clone(), Type::Body, t.text_primary).truncate(),
    )
    .look(TriggerLook::Field)
    .value(shown)
    .open(is_open(state, field))
    .disabled(field.disabled)
    .build(t, move |state: &mut State, _: &mut Tx| {
        toggle(state, &toggled)
    });
    let error = state
        .window
        .launch_desktop
        .reads
        .get(&field.select_key())
        .and_then(|r| r.error.clone());
    (El::from(trigger).role("combobox"), error)
}

pub(crate) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let picker = &state.window.launch_desktop;
    if let Some((field, _)) = picker.open.as_ref().filter(|(f, _)| is_open(state, f)) {
        select(state, field).build(attn_ui::kit(t), layers);
    }
    let Some(naming) = &picker.naming else {
        return;
    };
    let empty = naming.name.text.trim().is_empty();
    let shortcut = crate::Action::desktop_select(naming.slot)
        .and_then(|action| state.keymap.binding(&action))
        .map(|binding| state.keymap.label(binding));
    let hint = match shortcut {
        Some(keys) => format!("On {keys}."),
        None => "No shortcut.".to_owned(),
    };
    let name = TextInput::new(&naming.name)
        .key(NAME_FIELD)
        .label("Name")
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .launch_desktop
                .naming
                .as_mut()
                .expect("the name field shows only while naming")
                .name
        })
        .on_submit(use_name)
        .on_key(|state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key != Key::Escape {
                return false;
            }
            cancel_name(state, tx);
            true
        });
    Dialog::new("launch-desktop.naming", "A new desktop")
        .on_close_tx(cancel_name)
        .push(
            FieldBlock::new("launch-desktop.naming", "Name")
                .control(line_box(name, FieldState::Ready, t))
                .hint(hint)
                .build(t),
        )
        .actions(
            Actions::new("launch-desktop.naming.actions")
                .then_end()
                .push(
                    Button::new("Cancel")
                        .on_press_tx(cancel_name)
                        .build(t)
                        .key("launch-desktop.naming.cancel"),
                )
                .push(
                    Button::new("Use this name")
                        .look(Look::Primary)
                        .disabled(empty)
                        .on_press_tx(use_name)
                        .build(t)
                        .key("launch-desktop.naming.use"),
                ),
        )
        .build(t, layers);
}
