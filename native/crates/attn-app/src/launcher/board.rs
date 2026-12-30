use std::cmp::Reverse;
use std::sync::Arc;

use attn_client::{Facts, ModuleData};
use rune::{Key, KeyEvent, Tx};

use super::Other;
use crate::picker::Which;
use crate::{Action, State};

const MODULE: &str = "draw";
const SCREEN: &str = "board";

/// Which row Enter takes before the person types or moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    New,
    Latest,
}

pub(crate) struct Boards {
    aim: Aim,
    highlight: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BoardRow {
    New { name: String },
    Existing(Board),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Board {
    id: String,
    pub(crate) name: String,
    /// When it was last opened, or made when it was not opened since attn keeps that.
    pub(crate) used: String,
}

impl Boards {
    pub(crate) fn highlighted(&self, rows: &[BoardRow]) -> usize {
        let aimed = match self.aim {
            Aim::New => 0,
            Aim::Latest => 1,
        };
        self.highlight.unwrap_or(aimed).min(rows.len() - 1)
    }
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

/// A new board, then the boards that `query` finds, the best match first.
pub(crate) fn rows(facts: &Facts, query: &str) -> Vec<BoardRow> {
    let name = query.trim();
    let mut found = kept(facts);
    if !name.is_empty() {
        let mut scored: Vec<(f64, Board)> = (found.into_iter())
            .map(|board| (crate::opener::rank::score(&board.name, name), board))
            .filter(|(score, _)| *score > 0.0)
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        found = scored.into_iter().map(|(_, board)| board).collect();
    }
    std::iter::once(BoardRow::New {
        name: name.to_owned(),
    })
    .chain(found.into_iter().map(BoardRow::Existing))
    .collect()
}

fn boards_mut(state: &mut State, which: Which) -> Option<&mut Boards> {
    match &mut state.window.launching.launcher_mut(which)?.other {
        Some(Other::Board(boards)) => Some(boards),
        _ => None,
    }
}

pub(crate) fn enter(state: &mut State, which: Which, aim: Aim, tx: &mut Tx) {
    if !is_offered(&state.facts) {
        return;
    }
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.problem = None;
    launcher.leave_steps();
    launcher.other = Some(Other::Board(Boards {
        aim,
        highlight: None,
    }));
    crate::picker::show_chosen(state, which, tx);
}

pub(crate) fn on_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let launcher = state.window.launching.launcher(which)?;
    let boards = launcher.board()?;
    let rows = rows(&state.facts, &launcher.query.text);
    let on = boards.highlighted(&rows);
    let plain = ev.mods == rune::Mods::default();
    let last = rows.len() - 1;
    let to = match ev.key {
        Key::Down if plain => (on + 1) % rows.len(),
        Key::Up if plain => on.checked_sub(1).unwrap_or(last),
        Key::Tab if plain => return Some(true),
        Key::Right if plain => return Some(false),
        Key::Enter => {
            pick(state, which, rows[on].clone(), tx);
            return Some(true);
        }
        _ => return None,
    };
    boards_mut(state, which)?.highlight = Some(to);
    tx.scroll_into_view_in(
        format!("{}.boards", which.key()),
        format!("{}.board.{to}", which.key()),
    );
    Some(true)
}

pub(crate) fn edited(state: &mut State, which: Which) -> bool {
    let Some(boards) = boards_mut(state, which) else {
        return false;
    };
    boards.highlight = None;
    true
}

/// Shows the Board, whose screen makes or opens the board that `row` names.
pub(crate) fn pick(state: &mut State, which: Which, row: BoardRow, tx: &mut Tx) {
    let action = match row {
        BoardRow::New { name } => format!("new:{name}"),
        BoardRow::Existing(board) => format!("open:{}", board.id),
    };
    match which {
        Which::Dialog => crate::picker::close(state, tx),
        Which::Inline => {
            if let Some(launcher) = state.window.launching.launcher_mut(which) {
                launcher.other = None;
                launcher.query = super::replaced(&launcher.query, String::new());
            }
        }
    }
    let shown =
        crate::module::show_tile_beside(state, MODULE, SCREEN, None, None, Some(&action), tx);
    if let Err(why) = shown {
        state.window.notify(why, tx);
    }
}
