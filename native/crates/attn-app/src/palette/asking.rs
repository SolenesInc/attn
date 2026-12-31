//! The palette while it asks for the one argument of a module's command: a text, or an item of the
//! module's own data.

use std::sync::Arc;

use attn_client::ModuleData;
use attn_protocol::{ModuleAsk, ModuleItemList};
use rune::{TextEdit, Tx};

use super::{
    FIELD, Icon, Listing, Look, Mode, Pick, Row, blocked_by_modal, commands, is_open,
    leave_for_action, view,
};
use crate::State;
use crate::module::offered::{self, Offer};
use crate::shell::{Layer, Palette};

pub(super) struct Asking {
    profile: String,
    module: String,
    command: String,
    from_commands: Option<TextEdit>,
}

impl Asking {
    pub(super) fn is_from_commands(&self) -> bool {
        self.from_commands.is_some()
    }
}

pub(crate) struct Question {
    pub(super) title: String,
    pub(super) words: String,
    pub(super) lists_items: bool,
    pub(super) from_commands: bool,
}

/// What the person picked: an item, or the text they typed for this command or the one that makes
/// an item.
pub(super) struct Answer {
    command: String,
    value: Option<String>,
}

fn asking_offer(state: &State, module: &str, command: &str) -> Option<(Offer, ModuleAsk)> {
    let offer = offered::offer(&state.facts, module, command)?;
    let ask = offer.command.ask.clone()?;
    Some((offer, ask))
}

pub(super) fn asks(state: &State, module: &str, command: &str) -> bool {
    asking_offer(state, module, command).is_some()
}

pub(super) fn asked(state: &State) -> Option<(Offer, ModuleAsk)> {
    let asking = state.window.search.asking.as_ref()?;
    if asking.profile != state.facts.profiles.selected {
        return None;
    }
    asking_offer(state, &asking.module, &asking.command)
}

/// Opens the palette at the question of a module's command.
pub(crate) fn ask(state: &mut State, module: &str, command: &str, tx: &mut Tx) {
    if blocked_by_modal(state) || !asks(state, module, command) {
        return;
    }
    let fresh = !is_open(state);
    state.window.open_layer(Layer::Palette(Palette::Search));
    if fresh {
        state.tick(tx);
        state.window.search.tile = state.window.acting_override().cloned();
        state.window.search.pointer = None;
    }
    turn_to(state, module, command, None, tx);
}

pub(super) fn ask_from_commands(state: &mut State, module: &str, command: &str, tx: &mut Tx) {
    let query = std::mem::take(&mut state.window.search.query);
    turn_to(state, module, command, Some(query), tx);
}

fn turn_to(
    state: &mut State,
    module: &str,
    command: &str,
    from_commands: Option<TextEdit>,
    tx: &mut Tx,
) {
    let profile = state.facts.profiles.selected.clone();
    let search = &mut state.window.search;
    search.query = TextEdit::default();
    search.highlight = None;
    search.snoozing = None;
    search.moving = None;
    search.routing = None;
    search.asking = Some(Asking {
        profile,
        module: module.to_owned(),
        command: command.to_owned(),
        from_commands,
    });
    attn_ui::finder::reveal(tx, view::LIST, None);
    tx.focus_and_reveal(FIELD, false);
}

pub(super) fn leave(state: &mut State) {
    let Some(asking) = state.window.search.asking.take() else {
        return;
    };
    if let Some(query) = asking.from_commands {
        let command = commands::module_command_id(&asking.module, &asking.command);
        state.window.search.query = query;
        state.window.search.highlight = Some(format!("command:{command}"));
    } else if is_open(state) {
        state.window.leave_layer(Layer::Palette(Palette::Search));
    }
}

pub(super) fn listing(state: &State) -> Option<Listing> {
    let (offer, ask) = asked(state)?;
    let typed = state.window.search.query.text.trim();
    let rows = match &ask.list {
        Some(list) => {
            let new = (offer.command.new.as_ref())
                .and_then(|new| asking_offer(state, &offer.module, new))
                .map(|(new, _)| text_row(&new, typed));
            let items = item_rows(state, &offer, list, typed);
            items.into_iter().chain(new).collect()
        }
        None => vec![text_row(&offer, typed)],
    };
    let asking = state.window.search.asking.as_ref()?;
    Some(Listing {
        mode: Mode::Ask(Question {
            title: offer.command.title,
            words: ask.words,
            lists_items: ask.list.is_some(),
            from_commands: asking.is_from_commands(),
        }),
        rows,
        count: None,
        loading: false,
    })
}

fn text_row(offer: &Offer, typed: &str) -> Row {
    let typed = (!typed.is_empty()).then(|| typed.to_owned());
    Row {
        key: format!("ask-text:{}", offer.command.name),
        label: offer.command.title.clone(),
        look: Look::Command {
            icon: Some(Icon::declared(offer.command.icon.as_deref())),
            description: typed.clone(),
            aside: None,
            shortcut: None,
        },
        pick: Some(Pick::Answer(Answer {
            command: offer.command.name.clone(),
            value: typed,
        })),
    }
}

struct Item {
    id: String,
    title: String,
    used_ms: Option<i64>,
}

fn field<'a>(data: &'a ModuleData, name: &str) -> Option<&'a ModuleData> {
    match data {
        ModuleData::Map(fields) => fields.get(name).map(Arc::as_ref),
        ModuleData::Value(_) => None,
    }
}

fn text_of<'a>(item: &'a ModuleData, name: &str) -> Option<&'a str> {
    match field(item, name)? {
        ModuleData::Value(value) => value.as_str(),
        ModuleData::Map(_) => None,
    }
}

/// The module's items that fit what is typed, the best fit first, and with nothing typed the last
/// used first.
fn items(state: &State, module: &str, list: &ModuleItemList, typed: &str) -> Vec<Item> {
    let data = state.facts.module_data.get(module);
    let Some(ModuleData::Map(kept)) = data.and_then(|data| field(data, &list.data)) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = (kept.iter())
        .map(|(id, item)| Item {
            id: id.clone(),
            title: (text_of(item, &list.title).filter(|title| !title.trim().is_empty()))
                .unwrap_or(id)
                .to_owned(),
            used_ms: (list.newest.as_ref())
                .and_then(|newest| text_of(item, newest))
                .and_then(crate::calendar::ms_of_rfc3339),
        })
        .collect();
    items.sort_by_cached_key(|item| (std::cmp::Reverse(item.used_ms), item.title.to_lowercase()));
    if typed.is_empty() {
        return items;
    }
    let mut fitting: Vec<(f64, Item)> = (items.into_iter())
        .map(|item| (crate::opener::rank::score(&item.title, typed), item))
        .filter(|(score, _)| *score > 0.0)
        .collect();
    fitting.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    fitting.into_iter().map(|(_, item)| item).collect()
}

/// How many items the list shows, the first of those that fit, so that typing finds the others. In a
/// debug build 1,000 rows take 400 ms to draw after each key, and 10 take 14 ms.
const SHOWN: usize = 200;

fn item_rows(state: &State, offer: &Offer, list: &ModuleItemList, typed: &str) -> Vec<Row> {
    let now_ms = state.window.now_ms;
    (items(state, &offer.module, list, typed).into_iter())
        .take(SHOWN)
        .map(|item| Row {
            key: format!("ask-item:{}", item.id),
            label: item.title,
            look: Look::Command {
                icon: Some(Icon::declared(offer.command.icon.as_deref())),
                description: None,
                aside: (item.used_ms).map(|at| crate::calendar::age(at, now_ms)),
                shortcut: None,
            },
            pick: Some(Pick::Answer(Answer {
                command: offer.command.name.clone(),
                value: Some(item.id),
            })),
        })
        .collect()
}

pub(super) fn answer(state: &mut State, answer: Answer, tx: &mut Tx) {
    let Some(asking) = &state.window.search.asking else {
        return;
    };
    let Some((offer, ask)) = asking_offer(state, &asking.module, &answer.command) else {
        return;
    };
    if answer.value.is_none() && !ask.optional {
        if answer.command != asking.command {
            let from_commands = asking.from_commands.clone();
            turn_to(state, &offer.module, &answer.command, from_commands, tx);
        }
        return;
    }
    let tile = state.window.search.tile.take();
    leave_for_action(state);
    let carry_out = |state: &mut State| offered::carry_out(state, offer, answer.value, tx);
    match tile {
        Some(tile) => crate::shell::with_acting_tile(state, tile, carry_out),
        None => carry_out(state),
    }
}
