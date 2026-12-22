use std::collections::BTreeMap;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Prose, Section, SettingRow};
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
    let mut section = Section::new("settings.block.file-openers", "File openers").description(
        "What opens a file of each type in this profile, from attn open, a link or a module. A type is here when a module's screen opens it or you chose an opener for it. Files on an outpost open as before.",
    );
    if types.is_empty() {
        section = section.push(
            Prose::hint(
                "settings.file-openers.empty",
                "No module in this profile opens a file type.",
            )
            .build(t),
        );
    }
    for (name, of) in &types {
        section = section.push(row(state, name, of, t));
    }
    Some(section.build(t))
}

fn row(state: &State, name: &str, of: &FileType, t: &Tokens) -> Block {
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
            .on_press_tx(move |state: &mut State, tx: &mut Tx| choose(state, &name, &opener, tx))
    };
    let options = std::iter::once(segment("", "Default".into()))
        .chain(choices.map(|opener| segment(opener, label(state, of, opener))));
    let control = Segmented::new(
        format!("settings.file-opener.{name}"),
        format!("What opens .{name} files"),
    )
    .options(options)
    .build(t);
    SettingRow::new(
        format!("settings.row.file-opener.{name}"),
        format!(".{name}"),
        said(state, name, of, gone),
        control,
    )
    .build(t)
}

fn segment_key(name: &str, opener: &str) -> String {
    let opener = if opener.is_empty() { "default" } else { opener };
    format!("settings.file-opener.{name}.{opener}")
}

fn said(state: &State, name: &str, of: &FileType, gone: bool) -> String {
    let default = if of.default.is_empty() {
        format!(".{name} files open as they do without a module")
    } else {
        format!("the default is {}", label(state, of, &of.default))
    };
    if gone {
        format!("{} is gone: {default}.", of.chosen)
    } else {
        let mut said = default;
        said[..1].make_ascii_uppercase();
        format!("{said}.")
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
