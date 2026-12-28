//! What a note's tile holds beside its text, kept in memory while its desktop or profile is away.
use rune::Tx;

use super::agent::Agent;
use super::collab::CollabUi;
use super::editor::{Fit, Pos, find::Find};
use super::model::{Draft, Folds, History, Surface, SurfaceId};
use crate::State;
use crate::places::mark::{Mark, hash};

pub(crate) type Owner = (String, String);

pub(crate) struct Aside {
    document: String,
    history: History,
    folds: Folds,
    pub(super) gutter_w: Option<f32>,
    fit: Option<Fit>,
    find: Option<Find>,
    caret: Option<(Mark, usize)>,
    agent: Option<Agent>,
    collab: Option<CollabUi>,
}

pub(super) fn put(
    state: &mut State,
    (profile, desktop): Owner,
    tile: &str,
    document: String,
    surface: &mut Surface,
) {
    let (fit, find, caret) = match surface.open_mut().map(|open| &mut open.draft) {
        Some(Draft::Note(editor)) => {
            let caret = editor.doc.caret;
            let caret = (caret != Pos::default()).then(|| {
                let lines: Vec<_> = editor.doc.lines().iter().map(|line| hash(line)).collect();
                Some((Mark::of(&lines, caret.line)?, caret.col))
            });
            (editor.fit(), editor.find.clone(), caret.flatten())
        }
        _ => (None, None, None),
    };
    let (agent, collab) = if profile == state.facts.profiles.selected {
        (None, None)
    } else {
        let id = SurfaceId::Tile(tile.to_owned());
        super::agent::hide_popovers(state, &id, None);
        super::collab::stop_waiting(state, &id);
        (
            state.notebook.agents.remove(&id).map(Agent::set_aside),
            state.notebook.collab.remove(&id),
        )
    };
    let aside = Aside {
        document,
        history: std::mem::take(&mut surface.history),
        folds: surface.folds,
        gutter_w: surface.gutter_w,
        fit,
        find,
        caret,
        agent,
        collab,
    };
    let at = ((profile, desktop), tile.to_owned());
    state.notebook.aside.insert(at, aside);
}

pub(super) fn give_back(state: &mut State, tx: &mut Tx) -> bool {
    let returned: Vec<String> = (state.notebook.tiles.iter())
        .filter(|(_, surface)| surface.returning && surface.open().is_some())
        .map(|(tile, _)| tile.clone())
        .collect();
    for tile in &returned {
        let id = SurfaceId::Tile(tile.clone());
        let document = super::read_here(state, &id).map(|read| read.document);
        let at = owner_of(state, tile).map(|owner| (owner, tile.clone()));
        let aside = at.and_then(|at| state.notebook.aside.remove(&at));
        let Some(surface) = state.notebook.tiles.get_mut(tile) else {
            continue;
        };
        surface.returning = false;
        let Some(aside) = aside.filter(|aside| document.as_ref() == Some(&aside.document)) else {
            continue;
        };
        surface.history = aside.history;
        surface.folds = aside.folds;
        if let Some(Draft::Note(editor)) = surface.open_mut().map(|open| &mut open.draft) {
            if let Some(fit) = aside.fit.filter(|_| !editor.laid_out) {
                editor.fit_as(fit);
            }
            if editor.find.is_none() {
                editor.find = aside.find;
                if let Some(find) = &mut editor.find {
                    find.query.focused = false;
                }
            }
            if let Some((mark, col)) = aside.caret
                && editor.doc.caret == Pos::default()
            {
                let lines: Vec<_> = editor.doc.lines().iter().map(|line| hash(line)).collect();
                if let Some(at) = mark.find(&lines) {
                    let line = editor.doc.line(at.at());
                    let col = (0..=col.min(line.len())).rev();
                    let col = col.into_iter().find(|col| line.is_char_boundary(*col));
                    let caret = Pos::new(at.at(), col.unwrap_or(0));
                    editor.doc.select(caret, caret);
                }
            }
        }
        if let Some(collab) = aside.collab {
            state.notebook.collab.entry(id.clone()).or_insert(collab);
        }
        if let Some(mut agent) = aside.agent
            && !state.notebook.agents.contains_key(&id)
        {
            let comment = agent.comment.take();
            state.notebook.agents.insert(id.clone(), agent);
            if let Some(comment) = comment {
                super::agent::restore_comment(state, &id, comment);
                super::focus_comment(state, tile, tx);
            }
        }
    }
    !returned.is_empty()
}

fn owner_of(state: &State, tile: &str) -> Option<Owner> {
    let shared = state.shared.notebook.lock().unwrap();
    shared.tile_owners.get(tile).cloned()
}

/// Forgets what was kept for tiles that closed and for profiles that are gone.
pub(super) fn forget_closed(state: &mut State) {
    let facts = &state.facts;
    if facts.desktops.is_empty() {
        return;
    }
    state
        .notebook
        .aside
        .retain(|((profile, desktop), tile), _| {
            if *profile != facts.profiles.selected {
                return facts.profiles.all.iter().any(|p| p.id == *profile);
            }
            (facts.desktops.iter())
                .filter(|d| d.id == *desktop)
                .any(|d| d.leaves().iter().any(|leaf| leaf.id == *tile))
        });
}
