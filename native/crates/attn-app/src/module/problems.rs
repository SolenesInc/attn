use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};
use attn_ui::system::{Button, Size};
use rune::Tx;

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

fn folder(state: &State, module: &str, name: &str, beside: &Holder, t: &Tokens) -> Option<Block> {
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
    Some(opening(state, module, notice, &key, at, beside, t))
}

fn script(
    state: &State,
    module: &str,
    place: &TileKey,
    name: &str,
    beside: &Holder,
    t: &Tokens,
) -> Option<Block> {
    let raised = state.views.scripts.raised(place)?;
    let key = format!("tile.{name}.module.script");
    let at = At {
        file: raised.file,
        line: raised.line,
    };
    let notice = Notice::error(key.clone(), raised.text);
    Some(opening(state, module, notice, &key, at, beside, t))
}

/// `notice` with the button that opens the module's file it is about, when that file is known.
fn opening(
    state: &State,
    module: &str,
    notice: Notice,
    key: &str,
    at: At,
    beside: &Holder,
    t: &Tokens,
) -> Block {
    let folder = state.facts.module_folders.get(module);
    let Some((file, folder)) = at.file.zip(folder) else {
        return notice.build(t);
    };
    let label = match at.line {
        Some(line) => format!("{file}:{line}"),
        None => file.clone(),
    };
    let path = format!("{}/{file}", folder.path);
    let (line, beside) = (at.line, beside.clone());
    let button = Button::new(label)
        .size(Size::Compact)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            crate::terminal::open_path(state, path.clone(), line, &beside, tx);
        })
        .build(t)
        .key(format!("{key}.open"));
    notice.action(button).build(t)
}
