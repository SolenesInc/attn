//! The module commands a person runs from the palette or on a key of their own.

use attn_client::{Facts, TileKey};
use attn_protocol::{ModulePersonCommand, ModuleRunTile, RunModuleCommandMessage};
use rune::Tx;
use serde_json::Value;

use super::Ended;
use crate::State;
use crate::action::Action;
use crate::keymap::{self, Keymap};

pub(crate) const KEYS: &str = "module.keys";

pub(crate) struct Offer {
    pub(crate) module: String,
    pub(crate) command: String,
    pub(crate) title: String,
    pub(crate) module_title: String,
    pub(crate) action: Action,
}

impl Offer {
    pub(crate) fn name(&self) -> String {
        format!("{}: {}", self.module_title, self.title)
    }
}

/// The tile a command acts on: the active tile when it shows the command's module, else the one
/// tile of the desktop that does.
pub(crate) struct Acted {
    pub(crate) tile: TileKey,
    pub(crate) active: bool,
}

pub(crate) fn offers(facts: &Facts) -> Vec<Offer> {
    if !super::enabled(facts) {
        return Vec::new();
    }
    let profile = &facts.profiles.selected;
    (facts.modules.iter())
        .flat_map(|(module, source)| {
            let run_by_a_program = |command: &&ModulePersonCommand| {
                command.screen.is_none() && command.data.is_none() && command.ask.is_none()
            };
            let commands = source.commands.iter().filter(run_by_a_program);
            commands.map(move |command| Offer {
                module: module.clone(),
                command: command.name.clone(),
                title: command.title.clone(),
                module_title: source.title.clone(),
                action: Action::RunModuleCommand {
                    profile: profile.clone(),
                    module: module.clone(),
                    command: command.name.clone(),
                },
            })
        })
        .collect()
}

/// The keymap of the stored shortcuts: attn's own in `own`, and those of the selected profile's
/// module commands in `keys`.
pub(crate) fn keymap(facts: &Facts, own: Option<&str>, keys: Option<&str>) -> Keymap {
    Keymap::from_setting(own, attn_ui::platform())
        .with_module_keys(keys, offers(facts).into_iter().map(|offer| offer.action))
}

pub(crate) fn stored_keymap(facts: &Facts) -> Keymap {
    let stored = |key: &str| facts.settings.get(key).map(String::as_str);
    keymap(facts, stored(keymap::SETTING), stored(KEYS))
}

pub(crate) fn acted(state: &State, module: &str) -> Option<Acted> {
    let window = &state.window;
    let in_view = window.view == crate::shell::View::Desktop
        || window.tile.is_some()
        || window.acting_for().is_some();
    let (desktop, active) = window.acting(&state.facts).filter(|_| in_view)?;
    let mut tiles = super::module_tiles(&state.facts)
        .filter(|(tile, params)| {
            tile.desktop == desktop.id
                && super::tile_screen(&state.facts, params).is_ok_and(|s| s.module == module)
        })
        .map(|(tile, _)| tile)
        .collect::<Vec<_>>();
    if let Some(at) = tiles.iter().position(|tile| tile.tile == active) {
        return Some(Acted {
            tile: tiles.swap_remove(at),
            active: true,
        });
    }
    let tile = tiles.pop().filter(|_| tiles.is_empty())?;
    Some(Acted {
        tile,
        active: false,
    })
}

/// Runs the command as the person's press, once for each press of a key they hold, and says how it
/// ended. False when the selected profile offers no such command.
pub(crate) fn run(
    state: &mut State,
    profile: &str,
    module: &str,
    command: &str,
    tx: &mut Tx,
) -> bool {
    if profile != state.facts.profiles.selected {
        return false;
    }
    let offered = offers(&state.facts);
    let Some(offer) = (offered.into_iter()).find(|o| o.module == module && o.command == command)
    else {
        return false;
    };
    if tx.key_repeat() {
        return true;
    }
    let run = RunModuleCommandMessage {
        tile: acted(state, module).map(|acted| ModuleRunTile {
            desktop_id: acted.tile.desktop,
            tile_id: acted.tile.tile,
            subject: None,
        }),
        module: offer.module,
        command: offer.command,
        run_id: state.next_request_id(),
        ..RunModuleCommandMessage::new()
    };
    let (profile, title) = (profile.to_owned(), offer.title);
    super::ask_home(
        state,
        run,
        move |state, ended, tx| tell(state, profile, title, ended, tx),
        tx,
    );
    true
}

fn tell(state: &mut State, profile: String, title: String, ended: Ended, tx: &mut Tx) {
    if state.facts.profiles.selected != profile {
        return;
    }
    let ok = matches!(ended, Ended::Ok(_));
    let more = match ended {
        Ended::Ok(result) => result.as_ref().map(line_of).unwrap_or_default(),
        Ended::Refused(why) | Ended::Lost(why) => why,
        Ended::Unknown(why) => {
            let why = why.map(|why| format!(": {why}")).unwrap_or_default();
            format!("attn cannot tell whether it ran{why}")
        }
    };
    let said = match more.is_empty() {
        true => title,
        false => format!("{title}: {more}"),
    };
    state.window.notify_ended(profile, said, ok, tx);
}

/// A command's result as one line: its text or number, the fields of a table, or how many items a
/// list has when they are not plain values.
fn line_of(result: &Value) -> String {
    let line = match result {
        Value::Null => String::new(),
        Value::Array(items) if items.iter().any(|i| i.is_array() || i.is_object()) => {
            counted(items.len())
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(plain).collect();
            items.join(", ")
        }
        Value::Object(fields) => {
            let fields: Vec<String> = (fields.iter())
                .map(|(name, value)| format!("{name} {}", plain(value)))
                .collect();
            fields.join(", ")
        }
        value => plain(value),
    };
    clipped(line)
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Array(items) => counted(items.len()),
        Value::Object(fields) => counted(fields.len()),
        value => value.to_string(),
    }
}

fn counted(items: usize) -> String {
    match items {
        1 => "1 item".to_owned(),
        n => format!("{n} items"),
    }
}

/// Two lines of a notice, whose card is 360 pt wide.
const LINE: usize = 90;

fn clipped(line: String) -> String {
    if line.chars().count() <= LINE {
        return line;
    }
    let mut kept: String = line.chars().take(LINE - 1).collect();
    kept.truncate(kept.trim_end().len());
    kept.push('…');
    kept
}
