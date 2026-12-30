use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::Seed;
use attn_ui::Tokens;
use rune::{El, Key, KeyEvent, Tx};

use super::BODY;
use super::view;
use crate::State;
use crate::markdown::find;
use crate::markdown::keys::{self as reading, Doc};
use crate::vim::{self, Command, Step};

/// The scroll view the open seed's page reads in while the garden lays its walk out in columns.
pub(crate) const READER: &str = "garden.reader";
/// The scroll view the walk reads in while it stacks in the dock.
pub(crate) const VIEWPORT: &str = "garden.viewport";
/// The surface the vim keys walk the garden's rows on.
const LIST: &str = "garden.list";

pub(crate) fn tile_view(leaf: &str) -> String {
    format!("seed-tile.{leaf}.viewport")
}

pub(crate) fn home_of(view: &str) -> Option<&'static str> {
    match view {
        READER => Some(READER),
        VIEWPORT => Some(BODY),
        _ => None,
    }
}

pub(crate) fn reads_in(view: &str) -> bool {
    view == READER || view == VIEWPORT
}

fn source(id: &str) -> find::Source {
    let id = id.to_owned();
    Rc::new(move |state: &State| {
        super::shown_seed(&state.window.profile.garden, super::seeds(state), &id)
            .map(|s| s.body.as_str())
    })
}

pub(crate) fn tile_doc(leaf: &str, id: &str) -> Doc {
    Doc {
        view: tile_view(leaf),
        source: source(id),
        headings_in: crate::markdown::annotating::root_key(leaf),
        sections: super::sheet::section_headings(&format!("seed-tile.{leaf}")),
    }
}

fn garden_doc(state: &State, wide: bool) -> Option<Doc> {
    let here = super::living_trail(state).pop()?;
    let view = if wide { READER } else { VIEWPORT };
    Some(Doc {
        view: view.to_owned(),
        source: source(&here),
        headings_in: super::sheet::plan_key("garden", &here),
        sections: super::sheet::section_headings("garden"),
    })
}

/// The seed the garden reads, the view it scrolls in, and what its plan is keyed.
pub(crate) fn read_here(state: &State) -> Option<(String, String, String)> {
    let garden = &state.window.profile.garden;
    if super::mode(state) == super::Mode::Closed {
        return None;
    }
    let seed = garden.trail.last()?.clone();
    let view = if view::columns(state) {
        READER
    } else {
        VIEWPORT
    };
    Some((seed, view.to_owned(), "garden.plan".to_owned()))
}

/// A seed as its page draws it: all of it once read, and until then as the garden lists it.
#[derive(Clone)]
pub(crate) enum SeedRead {
    Whole(Arc<super::SeedDocument>),
    Listed(Arc<Seed>),
}

impl SeedRead {
    pub(crate) fn body(&self) -> &str {
        match self {
            SeedRead::Whole(document) => &document.seed.body,
            SeedRead::Listed(seed) => &seed.body,
        }
    }
}

pub(crate) fn read_seed(state: &State, id: &str) -> Option<SeedRead> {
    let reading = state.window.profile.garden.readings.get(id);
    if let Some(document) = reading.and_then(|reading| reading.document.clone()) {
        return Some(SeedRead::Whole(document));
    }
    let listed = super::seeds(state).iter().find(|s| s.id == id)?;
    Some(SeedRead::Listed(listed.clone()))
}

pub(super) fn find_bar(
    readings: &crate::markdown::Readings,
    view: &str,
    (id, body): (&str, &str),
    t: &Tokens,
) -> Option<El> {
    let finding = find::finding(readings, view)?;
    let count = finding.matches(body).len();
    Some(find::bar(view, finding, count, source(id), t))
}

pub(super) fn finds(ev: &KeyEvent) -> bool {
    let accel = if attn_ui::platform() == rune::KeyPlatform::Mac {
        ev.mods.cmd
    } else {
        ev.mods.ctrl
    };
    accel && matches!(&ev.key, Key::Command(c) if c.eq_ignore_ascii_case(&'f'))
}

pub(super) fn key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let wide = view::columns(state);
    let doc = garden_doc(state, wide);
    let reads = if wide {
        tx.focused() == Some(READER)
    } else {
        !view::searching(state)
    };
    match doc {
        Some(doc) if reads => read_key(state, &doc, wide, ev, tx),
        doc => list_key(state, doc.filter(|_| wide), ev, tx),
    }
}

fn read_key(state: &mut State, doc: &Doc, wide: bool, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if finds(ev) {
        find::open(state, &doc.view, tx);
        return true;
    }
    let back = match reading::step(state, doc, ev, tx) {
        Step::Pending => return true,
        Step::Command(Command::Left) => true,
        Step::Command(command) => return reading::read(state, doc, command, tx),
        Step::None => ev.key == Key::Escape,
    };
    if !back {
        return false;
    }
    if find::close(state, &doc.view, tx) {
        return true;
    }
    if !wide || !vim::enabled(&state.facts.settings) {
        return false;
    }
    let shown = (super::living_trail(state).pop())
        .filter(|id| view::walkable_rows(state, Some(id)).contains(id));
    tx.focus_and_reveal(
        shown.map_or_else(|| BODY.to_owned(), |id| view::row_key(&id)),
        false,
    );
    true
}

fn list_key(state: &mut State, reader: Option<Doc>, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !vim::enabled(&state.facts.settings) {
        return false;
    }
    let on_open_row = reader.is_some()
        && match super::focused_row(tx) {
            Some(row) => super::living_trail(state).last() == Some(&row),
            None => tx.focused() == Some(BODY),
        };
    if ev.key == Key::Enter && on_open_row {
        tx.focus_and_reveal(READER, false);
        return true;
    }
    let command = match vim::step(&mut state.window.ephemeral.vim_prefix, LIST, ev, tx) {
        Step::Pending => return true,
        Step::Command(command) => command,
        Step::None => return false,
    };
    match (command, reader) {
        (Command::LineDown, _) => super::walk_rows(state, true, tx),
        (Command::LineUp, _) => super::walk_rows(state, false, tx),
        (Command::Top, _) => super::walk_to_end(state, false, tx),
        (Command::Bottom, _) => super::walk_to_end(state, true, tx),
        (Command::Search, _) => {
            super::focus_search(state, tx);
            true
        }
        (Command::HalfPageDown | Command::HalfPageUp, Some(reader)) => {
            reading::read(state, &reader, command, tx)
        }
        (Command::Right, Some(_)) if on_open_row => {
            tx.focus_and_reveal(READER, false);
            true
        }
        (Command::Right, _) if view::columns(state) => match super::focused_row(tx) {
            Some(id) => {
                view::press_row(state, &id, tx);
                true
            }
            None => false,
        },
        _ => false,
    }
}
