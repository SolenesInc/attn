use attn_client::TileKey;
use rune::Tx;

use super::player;
use super::videos::Recording;
use crate::State;
use crate::asks::panel::{self, Reference, ScreenFile, TextFile};
use crate::markdown::links;
use crate::shell::Holder;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum From {
    Ask(String),
    Beside(TileKey),
    Desktop,
}

pub(crate) enum Thing {
    Seed(String),
    Markdown {
        host: Option<String>,
        path: String,
        session: Option<String>,
    },
    Text {
        host: Option<String>,
        path: String,
        line: Option<u32>,
    },
    Video {
        recording: Recording,
        start: Option<f64>,
    },
    ModuleScreen {
        file: ScreenFile,
        start: Option<f64>,
    },
    Web(String),
    Artifact {
        id: String,
        at: Option<String>,
    },
    Surface(String),
}

impl From {
    pub(crate) fn here(state: &State) -> From {
        panel::shown_ask(state).map_or(From::Desktop, From::Ask)
    }

    pub(crate) fn screen(state: &State, tile: &TileKey) -> From {
        if let Some(ask) = panel::ask_of_script(state, tile) {
            return From::Ask(ask);
        }
        if state.facts.desktops.iter().any(|d| d.id == tile.desktop) {
            return From::Beside(tile.clone());
        }
        From::Desktop
    }

    pub(crate) fn terminal(state: &State, tile: &Holder, session: &str) -> From {
        if !tile.desktop.is_empty() {
            let place = TileKey {
                desktop: tile.desktop.clone(),
                tile: tile.pane.clone(),
            };
            return panel::ask_of_script(state, &place).map_or(From::Beside(place), From::Ask);
        }
        (state.facts.held_terminals.iter())
            .find(|held| held.session_id == session)
            .and_then(|held| held.ask_id.clone())
            .map_or(From::Desktop, From::Ask)
    }

    pub(crate) fn in_ask(&self) -> bool {
        matches!(self, From::Ask(_))
    }

    pub(crate) fn is_gone(&self, state: &State) -> bool {
        match self {
            From::Ask(ask) => !state.facts.asks.iter().any(|a| a.id == *ask),
            From::Beside(_) | From::Desktop => false,
        }
    }

    pub(crate) fn is_out_of_sight(&self, state: &State) -> bool {
        match self {
            From::Ask(ask) => panel::shown_ask(state).as_ref() != Some(ask),
            From::Beside(_) | From::Desktop => false,
        }
    }
}

pub(crate) fn show(state: &mut State, thing: Thing, from: From, tx: &mut Tx) {
    if from.is_gone(state) {
        return;
    }
    match from {
        From::Ask(ask) => in_panel(state, &ask, thing, tx),
        From::Beside(tile) => dock(state, thing, Some(tile), tx),
        From::Desktop => dock(state, thing, None, tx),
    }
}

fn in_panel(state: &mut State, ask: &str, thing: Thing, tx: &mut Tx) {
    let hosts_pages = crate::browser::hosts_pages();
    let reference = match thing {
        Thing::Seed(id) => Reference::Seed(id),
        Thing::Markdown { host, path, .. } => Reference::Markdown { host, path },
        Thing::Surface(id) => {
            return panel::open_script(state, ask, Reference::Surface { id }, tx);
        }
        Thing::ModuleScreen { file, start } => {
            super::parts::open(state, file.place(ask), &file.path, start, tx);
            return panel::open_script(state, ask, Reference::Screen(file), tx);
        }
        Thing::Web(url) if hosts_pages => Reference::Web(url),
        Thing::Artifact { id, at } if hosts_pages => {
            return panel::open_artifact(state, ask, id, at, tx);
        }
        Thing::Video { recording, start } => {
            return player::open_in_ask(state, ask, recording, start, tx);
        }
        Thing::Text { host, path, line } => {
            return panel::open_text(state, ask, TextFile { host, path }, line, tx);
        }
        thing @ (Thing::Web(_) | Thing::Artifact { .. }) => {
            return dock(state, thing, None, tx);
        }
    };
    panel::open_in(state, ask, reference, tx);
}

pub(crate) fn move_out(state: &mut State, thing: Thing, tx: &mut Tx) {
    crate::shell::uncover_tiles(state, tx);
    let desktop = state.facts.current_desktop().map(|d| d.id.clone());
    match (thing, desktop) {
        (Thing::Web(url), _) => links::open_external(state, &url, true, tx),
        (Thing::Artifact { id, at }, Some(desktop)) => {
            crate::artifact::tile::open_beside(state, desktop, None, id, at, tx);
        }
        (thing, _) => dock(state, thing, None, tx),
    }
}

fn dock(state: &mut State, thing: Thing, beside: Option<TileKey>, tx: &mut Tx) {
    match thing {
        Thing::Seed(id) => crate::desktop::agent_card::open_seed(state, &id, None, tx),
        Thing::Markdown {
            host,
            path,
            session,
        } => crate::opener::open_markdown(state, path, host, session, tx),
        Thing::Text { host, path, line } => {
            crate::shell::uncover_tiles(state, tx);
            crate::notebook::open_file_tile(state, host, &path, line, tx);
        }
        Thing::Video { recording, start } => player::open(state, recording, start, beside, tx),
        Thing::ModuleScreen { file, start } => {
            let beside = beside.as_ref();
            crate::file_openers::show(state, &file.opener, &file.path, start, beside, tx)
        }
        Thing::Web(url) => links::open_external(state, &url, false, tx),
        Thing::Artifact { id, at } => match beside {
            Some(tile) => {
                crate::artifact::tile::open_beside(state, tile.desktop, Some(tile.tile), id, at, tx)
            }
            None => crate::artifact::open_in_browser(state, &id, at.as_deref(), tx),
        },
        Thing::Surface(id) => crate::surface::open_beside(state, beside.as_ref(), id, tx),
    }
}
