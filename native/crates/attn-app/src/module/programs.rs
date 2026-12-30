use std::collections::{BTreeMap, HashMap};

use attn_client::{Facts, TileKey};
use attn_protocol::{ModuleProgramSetMessage, ModuleProgramSetResultEvent};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, machine_status};
use attn_ui::system::{Button, Part, Said, Size};
use rune::{El, Key, KeyEvent, Tx};

use crate::State;
use crate::outpost::{self, LinkNotice};

/// The home's refusal of the last start of a module's programs, by module. It shows until the next
/// press, or until a program of the module changes state.
#[derive(Default)]
pub(crate) struct Refusals {
    by_module: HashMap<String, Refused>,
    revision: u64,
}

impl Refusals {
    fn set(&mut self, module: &str, refused: Option<Refused>) {
        match refused {
            Some(refused) => _ = self.by_module.insert(module.to_owned(), refused),
            None if self.by_module.remove(module).is_some() => {}
            None => return,
        }
        self.revision += 1;
    }

    /// Drops each refusal whose module's programs changed state since, so it never shows again.
    pub(crate) fn forget_moved(&mut self, programs: &BTreeMap<String, BTreeMap<String, String>>) {
        let before = self.by_module.len();
        (self.by_module).retain(|module, refused| programs.get(module) == Some(&refused.states));
        if self.by_module.len() != before {
            self.revision += 1;
        }
    }
}

/// What a tile's notices read beside its script, for a host that keeps the tiles' elements between builds.
pub(crate) fn notices_read(state: &State) -> (usize, usize, u64) {
    (
        std::sync::Arc::as_ptr(&state.facts.module_programs) as usize,
        std::sync::Arc::as_ptr(&state.facts.module_problems) as usize,
        state.module_starts.revision,
    )
}

struct Refused {
    why: String,
    states: BTreeMap<String, String>,
}

/// The states that wait for the person, strongest first.
const WAITING: [&str; 3] = ["crashed", "changed", "stopped"];

fn waiting(states: &BTreeMap<String, String>) -> Vec<(&'static str, Vec<&str>)> {
    (WAITING.into_iter())
        .filter_map(|word| {
            let names: Vec<&str> = (states.iter())
                .filter(|(_, state)| state.as_str() == word)
                .map(|(name, _)| name.as_str())
                .collect();
            (!names.is_empty()).then_some((word, names))
        })
        .collect()
}

fn waits(state: &State, module: &str) -> bool {
    (state.facts.module_programs.get(module)).is_some_and(|states| !waiting(states).is_empty())
}

/// The notice above a module's screen in `tile` while a program of the module waits for the
/// person, with the button that starts them all.
pub(super) fn notice(state: &State, module: &str, tile: &str, t: &Tokens) -> Option<Block> {
    let states = state.facts.module_programs.get(module)?;
    let groups = waiting(states);
    let (strongest, _) = groups.first()?;
    let key = format!("tile.{tile}.module.programs");
    let refused =
        (state.module_starts.by_module.get(module)).filter(|refused| refused.states == *states);
    let shown = match refused {
        Some(refused) => Notice::error(key.clone(), refused.why.clone()),
        None => {
            let mut parts = Vec::new();
            for (at, (word, names)) in groups.iter().enumerate() {
                if at > 0 {
                    parts.push(Part::Text(" · ".to_owned()));
                }
                for (i, name) in names.iter().enumerate() {
                    if i > 0 {
                        parts.push(Part::Text(", ".to_owned()));
                    }
                    parts.push(Part::Code((*name).to_owned()));
                }
                parts.push(Part::Text(format!(" {word}")));
            }
            let said = Said::parts(parts);
            match *strongest {
                "crashed" => Notice::error(key.clone(), said),
                "changed" => Notice::warn(key.clone(), said),
                _ => Notice::info(key.clone(), said),
            }
        }
    };
    let module = module.to_owned();
    let start_button = Button::new("Start")
        .size(Size::Compact)
        .shortcut("r")
        .on_press(move |state: &mut State, tx: &mut Tx| start(state, &module, tx))
        .build(t)
        .key(format!("{key}.start"));
    Some(shown.action(start_button).build(t))
}

fn tagged_machines<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                tagged_machines(item, out);
            }
        }
        serde_json::Value::Object(fields) => {
            let is_tagged = fields
                .get("attn")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|kind| matches!(kind, "file" | "folder"))
                && fields
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|path| path.starts_with('/'));
            if is_tagged {
                if let Some(machine) = fields
                    .get("machine")
                    .and_then(serde_json::Value::as_str)
                    .filter(|machine| !machine.is_empty())
                {
                    out.push(machine);
                }
                return;
            }
            for child in fields.values() {
                tagged_machines(child, out);
            }
        }
        _ => {}
    }
}

/// What the tile of `module` says while the link to the outpost that has its `subject`, where the
/// module's programs run for it, is away.
pub(super) fn link_notice(
    facts: &Facts,
    module: &str,
    subject: Option<&serde_json::Value>,
) -> Option<LinkNotice> {
    let has_programs =
        (facts.module_programs.get(module)).is_some_and(|programs| !programs.is_empty());
    if !has_programs {
        return None;
    }
    let mut machines = Vec::new();
    tagged_machines(subject?, &mut machines);
    machines
        .into_iter()
        .filter(|machine| !facts.is_home_machine(machine))
        .find_map(|machine| outpost::link_notice(machine, &facts.outposts))
}

/// The strip under the screen in `tile` that says `notice`.
pub(super) fn strip(tile: &str, notice: LinkNotice, t: &Tokens) -> El {
    machine_status(
        format!("tile.{tile}.status"),
        notice.said.clone(),
        vec![(format!("tile.{tile}.reach"), notice.said)],
        notice.is_cut,
        t,
    )
}

fn start(state: &mut State, module: &str, tx: &mut Tx) {
    state.module_starts.set(module, None);
    let module = module.to_owned();
    let asked = module.clone();
    state.ask(
        |request_id| ModuleProgramSetMessage {
            module: asked,
            running: true,
            request_id: Some(request_id),
            ..ModuleProgramSetMessage::new()
        },
        move |state, answer, _| {
            let Some(ModuleProgramSetResultEvent {
                success: false,
                error,
                ..
            }) = answer.parse::<ModuleProgramSetResultEvent>()
            else {
                return;
            };
            let states = (state.facts.module_programs.get(&module))
                .cloned()
                .unwrap_or_default();
            let why = error.unwrap_or_default();
            (state.module_starts).set(&module, Some(Refused { why, states }));
        },
        tx,
    );
}

/// `drawn`, the screen at `place` in a tile, taking `r` before the screen hears it.
pub(super) fn keys(drawn: El, place: TileKey) -> El {
    drawn.on_key_preview(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
        key(state, &place, ev, tx)
    })
}

/// `r` while the module tile holding attn's keyboard has none of its parts focused.
pub(crate) fn unfocused(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(tile) = super::held(state) else {
        return false;
    };
    let Some(desktop) = state.window.keyboard.as_ref().map(|k| k.desktop.clone()) else {
        return false;
    };
    key(state, &TileKey { desktop, tile }, ev, tx)
}

fn key(state: &mut State, place: &TileKey, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain_r = matches!(&ev.key, Key::Text(text) if text == "r")
        && !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || tx.key_repeat());
    if !plain_r || tx.text_focused() {
        return false;
    }
    let Some(module) = super::module_of(state, place) else {
        return false;
    };
    if !waits(state, &module) {
        return false;
    }
    start(state, &module, tx);
    true
}
