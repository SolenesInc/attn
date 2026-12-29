use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Notice};
use attn_ui::system::{Button, IconSize, Size, icon_button};
use rune::{El, Tx};

use crate::State;
use crate::shell::Holder;

/// A file of a module's folder and the line in it, where they are known.
struct At {
    file: Option<String>,
    line: Option<u32>,
}

/// The notices above the screen of `module` drawn at `place` under `name`: what keeps the module's
/// folder from running, then what the screen's running script raised.
pub(super) fn notices(
    state: &State,
    module: &str,
    place: &TileKey,
    name: &str,
    beside: &Holder,
    t: &Tokens,
) -> Vec<Block> {
    [
        folder(state, module, name, beside, t),
        script(state, module, place, name, beside, t),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn folder(
    state: &State,
    module: &str,
    name: &str,
    beside: &Holder,
    t: &Tokens,
) -> Option<Block> {
    let (first, others) = (state.facts.module_folders.get(module)?.problems).split_first()?;
    let said = match others.len() {
        0 => first.text.clone(),
        others => format!("{} +{others}", first.text),
    };
    let key = format!("tile.{name}.module.folder");
    let at = At {
        file: first.file.clone(),
        line: first.line.and_then(|line| line.try_into().ok()),
    };
    let notice = Notice::warn(key.clone(), said);
    let notice = match open(state, module, &key, at, beside, t) {
        Some(open) => notice.action(open),
        None => notice,
    };
    Some(notice.build(t))
}

fn script(
    state: &State,
    module: &str,
    place: &TileKey,
    name: &str,
    beside: &Holder,
    t: &Tokens,
) -> Option<Block> {
    let raised = state.scripts.raised(place)?;
    let key = format!("tile.{name}.module.script");
    let at = At {
        file: raised.file,
        line: raised.line,
    };
    let said = raised.text.lines().next().unwrap_or_default().to_owned();
    let notice = Notice::error(key.clone(), said);
    let actions = [
        open(state, module, &key, at, beside, t),
        raised.closes.then(|| close(&key, place, t)),
    ];
    let mut actions = actions.into_iter().flatten().peekable();
    let notice = match actions.peek() {
        Some(_) => notice.action(Inline::tight().children(actions)),
        None => notice,
    };
    Some(notice.build(t))
}

/// The button that takes the script's notice away until the script raises an error again.
fn close(key: &str, place: &TileKey, t: &Tokens) -> El {
    let place = place.clone();
    icon_button(
        format!("{key}.dismiss"),
        "Dismiss the script's error",
        attn_ui::glyph::TIMES,
        IconSize::Regular,
    )
    .on_press(move |state: &mut State| state.scripts.close_raised(&place))
    .build(t)
    .into()
}

/// The button that opens the module's file a notice is about, when that file is known.
fn open(state: &State, module: &str, key: &str, at: At, beside: &Holder, t: &Tokens) -> Option<El> {
    let (file, folder) = at.file.zip(state.facts.module_folders.get(module))?;
    if folder.path.is_empty() {
        return None;
    }
    let label = match at.line {
        Some(line) => format!("{file}:{line}"),
        None => file.clone(),
    };
    let path = format!("{}/{file}", folder.path);
    let (line, beside) = (at.line, beside.clone());
    let button = Button::new(label)
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::terminal::open_path(state, path.clone(), line, &beside, tx);
        })
        .build(t)
        .key(format!("{key}.open"));
    Some(button.into())
}
