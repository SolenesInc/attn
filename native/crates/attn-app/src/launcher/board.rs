use std::cmp::Reverse;
use std::sync::Arc;

use attn_client::{Facts, ModuleData};
use rune::Tx;

use super::other::{self, Aim, Kept, Thing, Words};
use crate::picker::Which;
use crate::{Action, State};

const MODULE: &str = "draw";
const SCREEN: &str = "board";

pub(crate) const WORDS: Words = Words {
    key: "board",
    list: "boards",
    title: "Boards",
    new: "New board",
    field: "Board name",
    placeholder: "Find a board, or name a new one",
    mark: &attn_ui::icon::PENCIL,
};

struct Board {
    id: String,
    name: String,
    /// When it was last opened, or made when it was not opened since attn keeps that.
    used: String,
}

/// Whether this profile runs the Board, so that its actions show.
pub(crate) fn is_offered(facts: &Facts) -> bool {
    crate::module::screens(facts)
        .iter()
        .any(|screen| screen.module == MODULE && screen.name == SCREEN)
}

/// Whether `action` is one of the Board's while the Board is off.
pub(crate) fn hides(facts: &Facts, action: &Action) -> bool {
    matches!(action, Action::DrawingOpen | Action::NewDrawing) && !is_offered(facts)
}

fn at<'a>(data: &'a ModuleData, path: &[&str]) -> Option<&'a ModuleData> {
    path.iter().try_fold(data, |data, part| match data {
        ModuleData::Map(fields) => fields.get(*part).map(Arc::as_ref),
        ModuleData::Value(_) => None,
    })
}

fn text(data: &ModuleData, path: &[&str]) -> Option<String> {
    match at(data, path)? {
        ModuleData::Value(value) => value.as_str().map(str::to_owned),
        ModuleData::Map(_) => None,
    }
}

/// The boards of this profile, the one opened last first.
fn kept(facts: &Facts) -> Vec<Board> {
    let Some(data) = facts.module_data.get(MODULE) else {
        return Vec::new();
    };
    let Some(ModuleData::Map(boards)) = at(data, &["boards"]) else {
        return Vec::new();
    };
    let latest = text(data, &["last", "board"]);
    let mut kept: Vec<Board> = (boards.iter())
        .map(|(id, board)| Board {
            id: id.clone(),
            name: text(board, &["name"]).unwrap_or_else(|| id.clone()),
            used: text(data, &["last", "opened", id])
                .or_else(|| text(board, &["made"]))
                .unwrap_or_default(),
        })
        .collect();
    kept.sort_by_cached_key(|board| {
        let is_latest = latest.as_ref() == Some(&board.id);
        Reverse((is_latest, board.used.clone()))
    });
    kept
}

/// The boards that `name` finds, the best match first, or all of them when it is empty.
pub(crate) fn found(facts: &Facts, name: &str) -> Vec<Kept> {
    let mut found = kept(facts);
    if !name.is_empty() {
        let mut scored: Vec<(f64, Board)> = (found.into_iter())
            .map(|board| (crate::opener::rank::score(&board.name, name), board))
            .filter(|(score, _)| *score > 0.0)
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        found = scored.into_iter().map(|(_, board)| board).collect();
    }
    (found.into_iter())
        .map(|board| Kept {
            used_ms: crate::calendar::seconds_of_rfc3339(&board.used)
                .map(|seconds| (seconds * 1000.0) as i64),
            id: board.id,
            name: board.name,
            folder: None,
            is_named: false,
        })
        .collect()
}

pub(crate) fn enter(state: &mut State, which: Which, aim: Aim, tx: &mut Tx) {
    if is_offered(&state.facts) {
        other::show(state, which, Thing::Board, aim, tx);
    }
}

/// Shows the Board, whose screen makes or opens the board that `action` names.
pub(crate) fn show(state: &mut State, which: Which, action: &str, tx: &mut Tx) {
    other::leave(state, which, tx);
    let shown =
        crate::module::show_tile_beside(state, MODULE, SCREEN, None, None, Some(action), tx);
    if let Err(why) = shown {
        state.window.notify(why, tx);
    }
}
