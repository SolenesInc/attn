use std::collections::BTreeMap;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingGroup, SettingItem};
use attn_ui::system::{Segment, Segmented};
use rune::Tx;

use super::autosave;
use crate::file_openers::{self, CHOSEN, EDITOR, FileType, SYSTEM};
use crate::{State, setting};

pub(super) fn section(state: &State, t: &Tokens) -> Option<Block> {
    if !setting::on(&state.facts.settings, file_openers::ENABLED)
        || !state.facts.profile_settings_ready
    {
        return None;
    }
    let types = file_openers::types(state);
    let mut group = SettingGroup::new("settings.block.file-openers", "File openers");
    if types.is_empty() {
        group = group.row(SettingItem::empty(
            "settings.file-openers.empty",
            "No module opens a file type.",
        ));
    }
    for (name, of) in &types {
        group = group.row(row(state, name, of, t));
    }
    Some(group.build(t))
}

fn row(state: &State, name: &str, of: &FileType, t: &Tokens) -> SettingItem {
    let gone = !of.chosen.is_empty() && of.chosen != of.default && !of.options.contains(&of.chosen);
    let chosen = if of.chosen == of.default {
        ""
    } else {
        of.chosen.as_str()
    };
    let choices = (of.options.iter())
        .map(String::as_str)
        .filter(|option| *option != of.default)
        .chain(gone.then_some(chosen));
    let segment = |opener: &str, label: String| {
        let (name, opener) = (name.to_owned(), opener.to_owned());
        Segment::new(segment_key(&name, &opener), label)
            .chosen(opener == chosen)
            .missing(gone && opener == chosen)
            .on_press(move |state: &mut State, tx: &mut Tx| choose(state, &name, &opener, tx))
    };
    let options = std::iter::once(segment("", "Default".into()))
        .chain(choices.map(|opener| segment(opener, label(state, of, opener))));
    let control = Segmented::new(
        format!("settings.file-opener.{name}"),
        format!("What opens .{name} files"),
    )
    .options(options)
    .build(t);
    let item = SettingItem::new(
        format!("settings.row.file-opener.{name}"),
        format!(".{name}"),
        control,
    );
    match said(state, of, gone) {
        Some(copy) => item.copy(copy),
        None => item,
    }
}

fn segment_key(name: &str, opener: &str) -> String {
    let opener = if opener.is_empty() { "default" } else { opener };
    format!("settings.file-opener.{name}.{opener}")
}

fn said(state: &State, of: &FileType, gone: bool) -> Option<String> {
    if gone {
        Some(format!("{} is gone.", of.chosen))
    } else if !of.default.is_empty() {
        Some(format!("Default: {}.", label(state, of, &of.default)))
    } else {
        None
    }
}

fn label(state: &State, of: &FileType, opener: &str) -> String {
    match opener {
        SYSTEM => return "System app".into(),
        EDITOR => return "Editor".into(),
        "markdown" => return "Markdown".into(),
        _ => {}
    }
    let screens = crate::module::screens(&state.facts);
    let title = |named: &str| {
        (screens.iter())
            .find(|s| s.named() == named)
            .map(|s| s.title.clone())
    };
    let Some(shown) = title(opener) else {
        return opener.to_owned();
    };
    let shared = (of.options.iter())
        .filter(|other| title(other).as_ref() == Some(&shown))
        .count();
    if shared > 1 { opener.to_owned() } else { shown }
}

fn choose(state: &mut State, name: &str, opener: &str, tx: &mut Tx) {
    let settings = &state.window.settings.autosave;
    let held = (settings.field(CHOSEN))
        .map(|field| field.draft.text.as_str())
        .or_else(|| state.facts.settings.get(CHOSEN).map(String::as_str))
        .unwrap_or_default();
    let mut chosen: BTreeMap<String, String> = serde_json::from_str(held).unwrap_or_default();
    if opener.is_empty() {
        chosen.remove(name);
    } else {
        chosen.insert(name.to_owned(), opener.to_owned());
    }
    let value = if chosen.is_empty() {
        String::new()
    } else {
        serde_json::json!(chosen).to_string()
    };
    autosave::apply(state, CHOSEN, &value, tx);
}
