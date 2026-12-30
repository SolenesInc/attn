use std::collections::BTreeMap;

use attn_protocol::go_values::{
    DOCUMENT_FILE_TYPES, IMAGE_FILE_TYPES, MARKDOWN_FILE_TYPES, TEXT_FILE_TYPES, VIDEO_FILE_TYPES,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingGroup, SettingItem};
use attn_ui::system::{Segment, Segmented, Type, words};
use rune::{El, Tx};

use super::autosave;
use crate::State;
use crate::file_openers::{self, CHOSEN, EDITOR, FileType, Openers, SYSTEM, VIDEO_PLAYER};
use crate::files::With;

const READER: &str = "markdown";
const GALLERY: &str = "gallery";
const ITS_FOLDER: &str = "folder";
const SHOWN_IN_ITS_FOLDER: &str = "Shown in its folder";

struct Kind {
    title: &'static str,
    copy: Option<&'static str>,
    types: Vec<&'static str>,
}

fn kinds() -> [Kind; 6] {
    let (plain, code) =
        (TEXT_FILE_TYPES.iter()).partition(|file_type| DOCUMENT_FILE_TYPES.contains(file_type));
    let documents = (DOCUMENT_FILE_TYPES.iter().copied())
        .filter(|file_type| !TEXT_FILE_TYPES.contains(file_type))
        .collect();
    let kind = |title, types| Kind {
        title,
        copy: None,
        types,
    };
    [
        kind("Markdown", MARKDOWN_FILE_TYPES.to_vec()),
        kind("Plain text", plain),
        Kind {
            copy: Some("Source code, scripts, logs, .json, .csv and the like."),
            ..kind("Code and data", code)
        },
        kind("Pictures", IMAGE_FILE_TYPES.to_vec()),
        kind("Documents", documents),
        kind("Videos", VIDEO_FILE_TYPES.to_vec()),
    ]
}

#[derive(PartialEq, Eq)]
struct Choice {
    default: String,
    options: Vec<String>,
    chosen: String,
}

impl Choice {
    fn of(file_type: &str, told: Option<&FileType>) -> Choice {
        let told_default = told.map(|of| of.default.as_str());
        let default = (told_default.filter(|default| !default.is_empty()))
            .unwrap_or_else(|| without_a_module(file_type));
        let offered = match told {
            Some(of) => of.options.iter().map(String::as_str).collect(),
            None => offered_without_a_module(file_type),
        };
        let others = offered.into_iter().filter(|option| *option != default);
        Choice {
            options: (std::iter::once(default).chain(others))
                .map(str::to_owned)
                .collect(),
            chosen: (told.map(|of| of.chosen.as_str()))
                .filter(|chosen| !chosen.is_empty())
                .unwrap_or(default)
                .to_owned(),
            default: default.to_owned(),
        }
    }

    fn gone(&self) -> bool {
        !self.options.contains(&self.chosen)
    }

    fn is_attns_own(&self) -> bool {
        let of_a_module = |option: &String| option.contains('/') && option != VIDEO_PLAYER;
        !self.gone() && !self.options.iter().any(of_a_module)
    }
}

fn without_a_module(file_type: &str) -> &'static str {
    match With::of(&format!("file.{file_type}"), &Openers::default()) {
        With::Reader => READER,
        With::Gallery => GALLERY,
        With::Editor => EDITOR,
        With::SystemApp => SYSTEM,
        With::ItsFolder | With::Tile => ITS_FOLDER,
    }
}

fn offered_without_a_module(file_type: &str) -> Vec<&'static str> {
    let one_of = |lists: &[&[&str]]| lists.iter().any(|types| types.contains(&file_type));
    let editor = one_of(&[MARKDOWN_FILE_TYPES, TEXT_FILE_TYPES]);
    let system = one_of(&[IMAGE_FILE_TYPES, VIDEO_FILE_TYPES, DOCUMENT_FILE_TYPES]);
    (editor.then_some(EDITOR).into_iter())
        .chain(system.then_some(SYSTEM))
        .collect()
}

struct Row {
    title: String,
    copy: Option<String>,
    types: Vec<String>,
    choice: Choice,
}

fn rows(told: &BTreeMap<String, FileType>) -> Vec<Row> {
    let kinds = kinds();
    let of_no_kind: Vec<&str> = (told.keys().map(String::as_str))
        .filter(|file_type| !kinds.iter().any(|kind| kind.types.contains(file_type)))
        .collect();
    let mut rows = Vec::new();
    for kind in &kinds {
        for (types, choice) in alike(&kind.types, told) {
            let extensions = extensions(&types);
            let (title, copy) = if choice.is_attns_own() {
                let copy = kind.copy.map_or(extensions, str::to_owned);
                (kind.title.to_owned(), Some(copy))
            } else {
                (extensions, None)
            };
            rows.push(Row {
                title,
                copy,
                types,
                choice,
            });
        }
    }
    rows.extend(
        alike(&of_no_kind, told)
            .into_iter()
            .map(|(types, choice)| Row {
                title: extensions(&types),
                copy: None,
                types,
                choice,
            }),
    );
    rows
}

fn alike(types: &[&str], told: &BTreeMap<String, FileType>) -> Vec<(Vec<String>, Choice)> {
    let mut types = types.to_vec();
    types.sort_by_key(|file_type| (file_type.len(), *file_type));
    let mut groups: Vec<(Vec<String>, Choice)> = Vec::new();
    for file_type in types {
        let choice = Choice::of(file_type, told.get(file_type));
        match groups.iter_mut().find(|(_, of)| *of == choice) {
            Some((alike, _)) => alike.push(file_type.to_owned()),
            None => groups.push((vec![file_type.to_owned()], choice)),
        }
    }
    groups
}

fn extensions(types: &[String]) -> String {
    let dotted: Vec<String> = types.iter().map(|t| format!(".{t}")).collect();
    dotted.join(", ")
}

pub(super) fn section(state: &State, t: &Tokens) -> Option<Block> {
    if !crate::module::enabled(&state.facts) || !state.facts.profile_settings_ready {
        return None;
    }
    let rows = rows(&file_openers::types(state));
    let any_other = SettingItem::new(
        "settings.row.file-opener.any-other",
        "Any other file",
        fixed(SHOWN_IN_ITS_FOLDER.into(), t),
    );
    let group = SettingGroup::new("settings.block.file-openers", "Opening files")
        .description(
            "What opens a file when you click a link to it. The system app is the one your computer uses for that kind of file.",
        )
        .rows(rows.into_iter().map(|of| row(state, of, t)))
        .row(any_other);
    Some(group.build(t))
}

fn fixed(opener: String, t: &Tokens) -> El {
    words(opener, Type::Body, t.text_secondary)
}

fn row(state: &State, of: Row, t: &Tokens) -> SettingItem {
    let Row {
        title,
        copy,
        types,
        choice,
    } = of;
    let first = &types[0];
    let key = format!("settings.row.file-opener.{first}");
    let gone = choice.gone();
    let copy = match gone {
        true => Some(said_gone(state, &choice)),
        false => copy,
    };
    let item = if choice.options.len() == 1 && !gone {
        SettingItem::new(key, title, fixed(label(state, &choice, &choice.default), t))
    } else {
        let segments = (choice.options.iter())
            .chain(gone.then_some(&choice.chosen))
            .map(|opener| segment(state, &types, &choice, opener));
        let control = Segmented::new(
            format!("settings.file-opener.{first}"),
            format!("What opens {}", extensions(&types)),
        )
        .options(segments)
        .build(t);
        SettingItem::new(key, title, control)
    };
    match copy {
        Some(copy) => item.copy(copy),
        None => item,
    }
}

fn segment(state: &State, types: &[String], choice: &Choice, opener: &str) -> Segment {
    let key = format!("settings.file-opener.{}.{opener}", types[0]);
    let chosen = opener == choice.chosen;
    let segment = Segment::new(key, label(state, choice, opener))
        .chosen(chosen)
        .missing(chosen && choice.gone());
    let (types, opener) = (types.to_vec(), opener.to_owned());
    let is_default = opener == choice.default;
    segment.on_press(move |state: &mut State, tx: &mut Tx| {
        if !chosen {
            choose(state, &types, (!is_default).then_some(&opener), tx);
        }
    })
}

fn said_gone(state: &State, choice: &Choice) -> String {
    let opens = match choice.default.as_str() {
        READER => "these files open as a formatted page".into(),
        SYSTEM => "the system app opens these files".into(),
        ITS_FOLDER => "these files are shown in their folder".into(),
        opener => format!("{} opens these files", label(state, choice, opener)),
    };
    format!("{} is gone, so {opens}.", choice.chosen)
}

fn label(state: &State, choice: &Choice, opener: &str) -> String {
    match opener {
        SYSTEM => return "System app".into(),
        EDITOR => return "attn's editor".into(),
        READER => return "Formatted page".into(),
        GALLERY => return "attn's gallery".into(),
        VIDEO_PLAYER => return "attn's player".into(),
        ITS_FOLDER => return SHOWN_IN_ITS_FOLDER.into(),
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
    let shared = (choice.options.iter())
        .filter(|other| title(other).as_ref() == Some(&shown))
        .count();
    if shared > 1 { opener.to_owned() } else { shown }
}

fn choose(state: &mut State, types: &[String], opener: Option<&String>, tx: &mut Tx) {
    let settings = &state.window.settings.autosave;
    let held = (settings.field(CHOSEN))
        .map(|field| field.draft.text.as_str())
        .or_else(|| state.facts.settings.get(CHOSEN).map(String::as_str))
        .unwrap_or_default();
    let mut chosen: BTreeMap<String, String> = serde_json::from_str(held).unwrap_or_default();
    for file_type in types {
        match opener {
            Some(opener) => chosen.insert(file_type.clone(), opener.clone()),
            None => chosen.remove(file_type),
        };
    }
    let value = if chosen.is_empty() {
        String::new()
    } else {
        serde_json::json!(chosen).to_string()
    };
    autosave::apply(state, CHOSEN, &value, tx);
}
