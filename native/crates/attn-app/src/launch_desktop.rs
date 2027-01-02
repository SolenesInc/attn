use std::collections::BTreeMap;

use attn_client::Desktop;
use attn_protocol::{
    LaunchDesktopGetMessage, LaunchDesktopKind, LaunchDesktopResultMessage, LaunchDesktopSetting,
};
use attn_tile::Data;
use attn_ui::Tokens;
use attn_ui::system::{Trigger, TriggerLook, Type, words};
use rune::{El, Tx};
use rune_kit::{Select, SelectAppearance};

use crate::State;
use crate::dialog::{self, Dialog};
use crate::focus::FocusReturn;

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

#[derive(Default)]
pub(crate) struct Picker {
    open: Option<(Field, Option<crate::Layer>)>,
    reading: Option<Field>,
    reads: BTreeMap<String, Read>,
}

impl Picker {
    pub(crate) fn is_active(&self) -> bool {
        self.open.is_some() || self.reading.is_some()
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
        .filter(|d| d.profile_id.as_str() == field.profile_id)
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
    if picker.open.is_none() {
        focus.leave_overlay(crate::focus::Overlay::LaunchDesktop);
    }
}

fn sync_overlay(state: &mut State) {
    if state.window.launch_desktop.open.is_some() {
        if !state
            .window
            .ephemeral
            .focus
            .has_overlay(crate::focus::Overlay::LaunchDesktop)
        {
            state.window.push_overlay(
                crate::focus::Overlay::LaunchDesktop,
                crate::focus::FocusReturn::None,
            );
        }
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
    let back = FocusReturn::Control {
        key: field.select_key(),
        ring: false,
    };
    let (layer, field) = (state.window.layer(), field.clone());
    let name = match field.default_name.as_str() {
        "" => "Agent".to_owned(),
        name => name.to_owned(),
    };
    dialog::open(
        state,
        back,
        move |state| (state.window.layer() == layer).then(|| naming(state, &name, slot)),
        move |state, answer, tx| {
            let Some(name) = answer.and_then(|a| a.value().as_str().map(str::to_owned)) else {
                return;
            };
            let setting = new_desktop(&field.profile_id, name, slot);
            (field.on_change)(state, &field.item_id, setting, tx);
        },
        tx,
    );
}

fn naming(state: &State, name: &str, slot: i64) -> Dialog {
    let shortcut = crate::Action::desktop_select(slot)
        .and_then(|action| state.keymap.binding(&action))
        .map(|binding| state.keymap.label(binding));
    let hint = match shortcut {
        Some(keys) => format!("On {keys}."),
        None => "No shortcut.".to_owned(),
    };
    Dialog::confirm("A new desktop", "Use this name").field([
        ("label", Data::from("Name")),
        ("value", Data::from(name)),
        ("hint", Data::from(hint)),
        ("required", Data::Bool(true)),
    ])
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
}
