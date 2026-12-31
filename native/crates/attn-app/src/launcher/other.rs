//! The list that opens one of the notes of the profile, or makes a new one.

use rune::{Key, KeyEvent, Tx};

use super::note::{self, Note};
use crate::State;
use crate::picker::Which;

/// Which row Enter takes before the person types or moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    New,
    Latest,
}

pub(crate) struct Words {
    pub(crate) key: &'static str,
    pub(crate) list: &'static str,
    pub(crate) title: &'static str,
    pub(crate) new: &'static str,
    pub(crate) field: &'static str,
    pub(crate) placeholder: &'static str,
    pub(crate) mark: &'static rune::Icon,
}

/// What the launcher opens or makes when it starts neither an agent nor a terminal.
pub(crate) struct Other {
    pub(crate) note: Note,
    aim: Aim,
    highlight: Option<usize>,
    enter_waits: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OtherRow {
    New { name: String },
    Notebook,
    Existing(Kept),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Kept {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) folder: Option<String>,
    pub(crate) used_ms: Option<i64>,
    /// Whether what is typed is its whole name, so that Enter opens it instead of making a twin.
    pub(crate) is_named: bool,
}

impl OtherRow {
    fn is_same(&self, other: &OtherRow) -> bool {
        match (self, other) {
            (OtherRow::Existing(a), OtherRow::Existing(b)) => a.id == b.id,
            (OtherRow::New { .. }, OtherRow::New { .. })
            | (OtherRow::Notebook, OtherRow::Notebook) => true,
            _ => false,
        }
    }
}

impl Other {
    /// A new one, then those that `query` finds, the best match first.
    pub(crate) fn rows(&self, query: &str) -> Vec<OtherRow> {
        let name = query.trim();
        std::iter::once(OtherRow::New {
            name: name.to_owned(),
        })
        .chain(name.is_empty().then_some(OtherRow::Notebook))
        .chain(self.note.found().iter().cloned().map(OtherRow::Existing))
        .collect()
    }

    pub(crate) fn highlighted(&self, rows: &[OtherRow]) -> usize {
        let aimed = rows.iter().position(|row| match row {
            OtherRow::Existing(kept) => self.aim == Aim::Latest || kept.is_named,
            _ => false,
        });
        self.highlight
            .unwrap_or(aimed.unwrap_or(0))
            .min(rows.len() - 1)
    }

    pub(crate) fn cancel_enter(&mut self) {
        self.enter_waits = false;
    }

    fn is_waiting(&self, query: &str) -> bool {
        let opens_the_latest = self.aim == Aim::Latest && query.trim().is_empty();
        self.note.is_waiting(opens_the_latest)
    }
}

pub(crate) fn note_mut(state: &mut State, which: Which) -> Option<&mut Note> {
    Some(&mut other_mut(state, which)?.note)
}

fn other_mut(state: &mut State, which: Which) -> Option<&mut Other> {
    (state.window.launching.launcher_mut(which)?.other).as_mut()
}

pub(crate) fn show(state: &mut State, which: Which, note: Note, aim: Aim, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.problem = None;
    launcher.leave_steps();
    launcher.other = Some(Other {
        note,
        aim,
        highlight: None,
        enter_waits: false,
    });
    crate::picker::show_chosen(state, which, tx);
}

pub(crate) fn on_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let launcher = state.window.launching.launcher(which)?;
    let other = launcher.other.as_ref()?;
    let query = &launcher.query.text;
    let rows = other.rows(query);
    let on = other.highlighted(&rows);
    let plain = ev.mods == rune::Mods::default();
    let last = rows.len() - 1;
    let to = match ev.key {
        Key::Down if plain => (on + 1) % rows.len(),
        Key::Up if plain => on.checked_sub(1).unwrap_or(last),
        Key::Tab if !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt) => {
            note::step_folder(state, which, !ev.mods.shift);
            return Some(true);
        }
        Key::Right if plain => return Some(false),
        Key::Enter => {
            let row = rows[on].clone();
            if matches!(row, OtherRow::New { .. }) && other.is_waiting(query) {
                other_mut(state, which)?.enter_waits = true;
            } else {
                pick(state, which, row, tx);
            }
            return Some(true);
        }
        _ => return None,
    };
    let other = other_mut(state, which)?;
    other.highlight = Some(to);
    other.enter_waits = false;
    let (w, words) = (which.key(), &note::WORDS);
    tx.scroll_into_view_in(
        format!("{w}.{}", words.list),
        format!("{w}.{}.{to}", words.key),
    );
    Some(true)
}

pub(crate) fn edited(state: &mut State, which: Which) -> bool {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return false;
    };
    let Some(other) = &mut launcher.other else {
        return false;
    };
    other.highlight = None;
    other.enter_waits = false;
    other.note.find(&launcher.query.text);
    true
}

/// Takes in more of the notes that the launcher of `opening` asked for, with the same row
/// highlighted, and then the Enter that waited for them.
pub(crate) fn arrived(
    state: &mut State,
    which: Which,
    opening: u64,
    take_in: impl FnOnce(&mut Note),
    tx: &mut Tx,
) {
    let Some(launcher) =
        (state.window.launching.launcher_mut(which)).filter(|l| l.opening == opening)
    else {
        return;
    };
    let Some(other) = &mut launcher.other else {
        return;
    };
    let query = &launcher.query.text;
    let before = other.rows(query);
    take_in(&mut other.note);
    other.note.find(query);
    let rows = other.rows(query);
    other.highlight = (other.highlight)
        .and_then(|at| before.get(at))
        .and_then(|held| rows.iter().position(|row| row.is_same(held)));
    if other.enter_waits && !other.is_waiting(query) {
        other.enter_waits = false;
        let row = rows[other.highlighted(&rows)].clone();
        pick(state, which, row, tx);
    }
}

pub(crate) fn pick(state: &mut State, which: Which, row: OtherRow, tx: &mut Tx) {
    match row {
        OtherRow::Notebook => {
            leave(state, which, tx);
            crate::notebook::open_tile(state, tx);
        }
        OtherRow::New { name } => note::create(state, which, name, tx),
        OtherRow::Existing(kept) => note::open(state, which, kept.id, None, tx),
    }
}

/// Closes the dialog, or turns an empty desktop's launcher back to places.
pub(crate) fn leave(state: &mut State, which: Which, tx: &mut Tx) {
    match which {
        Which::Dialog => crate::picker::close(state, tx),
        Which::Inline => {
            if let Some(launcher) = state.window.launching.launcher_mut(which) {
                launcher.other = None;
                launcher.query = super::replaced(&launcher.query, String::new());
            }
        }
    }
}
