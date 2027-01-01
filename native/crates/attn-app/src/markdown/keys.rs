use std::rc::Rc;

use attn_ui::system::Reading;
use rune::{Key, KeyEvent, Tx};

use super::find;
use crate::State;
use crate::scroll;
use crate::vim::{self, Command, Step};

pub(crate) struct Doc {
    pub(crate) view: String,
    pub(crate) source: find::Source,
    pub(crate) headings_in: String,
    pub(crate) sections: Vec<String>,
}

impl Doc {
    fn headings(&self, source: &str) -> Vec<String> {
        (super::anchors::heading_keys(source).into_iter())
            .map(|(_, slug)| format!("{}/{slug}", self.headings_in))
            .chain(self.sections.iter().cloned())
            .collect()
    }
}

pub(crate) fn is_held(state: &State) -> bool {
    held_editor_tile(state).is_some() || held(state).is_some()
}

fn held(state: &State) -> Option<Doc> {
    if !state.window.tiles_in_front() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == holder.desktop)?;
    let leaf = desktop.leaves().into_iter().find(|l| l.id == holder.pane)?;
    match leaf.tile()? {
        ("seed", seed) => Some(crate::garden::tile_doc(&holder.pane, seed)),
        _ => None,
    }
}

pub(crate) fn follow(state: &mut State) {
    let modules = crate::module::places(state);
    let selected = &state.facts.profiles.selected;
    let markdown: std::collections::HashSet<attn_client::TileKey> = (state.facts.desktops.iter())
        .filter(|d| {
            selected.is_empty() || d.profile_id.is_empty() || d.profile_id.as_str() == selected
        })
        .flat_map(|d| d.leaves().into_iter().map(|leaf| (d.id.clone(), leaf)))
        .filter(|(_, leaf)| leaf.tile().is_some_and(|(kind, _)| kind == "markdown"))
        .map(|(desktop, leaf)| attn_client::TileKey {
            desktop,
            tile: leaf.id.clone(),
        })
        .chain(modules)
        .collect();
    state.scripts.forget(&markdown);
    super::ids::keep_screens(state, &markdown);
    state.module_pastes.keep_only(&markdown);
    crate::module::commands::keep_only(state, &markdown);
    let shown: std::collections::HashSet<String> = (state.facts.desktops.iter())
        .flat_map(|d| d.leaves())
        .filter_map(|leaf| match leaf.tile()? {
            ("seed", _) => Some(crate::garden::tile_view(&leaf.id)),
            ("markdown", _) => Some(view(&leaf.id)),
            _ => None,
        })
        .collect();
    (state.readings.finds).retain(|view, _| shown.contains(view) || crate::garden::reads_in(view));
}

pub(crate) fn view(tile: &str) -> String {
    format!("tile.{tile}.document")
}

pub(crate) fn source(tile: &str) -> find::Source {
    let tile = tile.to_owned();
    Rc::new(move |state: &State| {
        let (_, content) =
            (state.facts.tile_contents.tiles.iter()).find(|(key, _)| key.tile == tile)?;
        Some(content.message.content.as_str())
    })
}

fn held_editor_tile(state: &State) -> Option<String> {
    if !state.window.tiles_in_front() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == holder.desktop)?;
    let leaf = desktop.leaves().into_iter().find(|l| l.id == holder.pane)?;
    match leaf.tile()? {
        ("markdown", _) => state
            .notebook
            .tiles
            .contains_key(&holder.pane)
            .then(|| holder.pane.clone()),
        _ => None,
    }
}

pub(crate) fn open_find(state: &mut State, tx: &mut Tx) -> bool {
    if let Some(tile) = held_editor_tile(state) {
        return crate::notebook::open_tile_find(state, &tile, tx);
    }
    let Some(doc) = held(state) else {
        return false;
    };
    find::open(state, &doc.view, tx);
    true
}

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let focused = tx.focused();
    if focused.is_some() && super::diagram_comments::selected(focused).is_none() {
        return false;
    }
    if let Some(tile) = held_editor_tile(state) {
        let viewport = format!("notebook.tile.{tile}.scroll");
        if vim::enabled(&state.facts.settings) {
            if state.window.ephemeral.vim_prefix.is_none()
                && state
                    .keymap
                    .scoped_command(crate::keymap::CommandScope::MarkdownReading, ev, tx)
                    == Some(crate::keymap::ScopedCommand::MarkdownEdit)
            {
                return crate::notebook::focus_tile_editor(state, &tile, tx);
            }
            match vim::step(&mut state.window.ephemeral.vim_prefix, &viewport, ev, tx) {
                Step::Pending => return true,
                Step::Command(command) => {
                    return match command {
                        Command::LineDown => {
                            scroll::by(&viewport, Reading::Text.line_height(), tx);
                            true
                        }
                        Command::LineUp => {
                            scroll::by(&viewport, -Reading::Text.line_height(), tx);
                            true
                        }
                        Command::HalfPageDown => {
                            scroll::by_share(&viewport, 0.5, tx);
                            true
                        }
                        Command::HalfPageUp => {
                            scroll::by_share(&viewport, -0.5, tx);
                            true
                        }
                        Command::Top => {
                            tx.scroll_to_y(&viewport, 0.0);
                            true
                        }
                        Command::Bottom => {
                            tx.scroll_to_bottom_instant(&viewport);
                            true
                        }
                        Command::Search => crate::notebook::open_tile_find(state, &tile, tx),
                        Command::NextMatch => {
                            crate::notebook::step_tile_find(state, &tile, true, tx)
                        }
                        Command::PrevMatch => {
                            crate::notebook::step_tile_find(state, &tile, false, tx)
                        }
                        Command::NextSection => {
                            crate::notebook::step_tile_heading(state, &tile, true, tx);
                            true
                        }
                        Command::PrevSection => {
                            crate::notebook::step_tile_heading(state, &tile, false, tx);
                            true
                        }
                        _ => false,
                    };
                }
                Step::None => {}
            }
        }
        return ev.key == Key::Escape && crate::notebook::close_tile_find(state, &tile, tx);
    }
    let Some(doc) = held(state) else {
        return false;
    };
    match step(state, &doc, ev, tx) {
        Step::Pending => true,
        Step::Command(command) => read(state, &doc, command, tx),
        Step::None => ev.key == Key::Escape && find::close(state, &doc.view, tx),
    }
}

pub(crate) fn step(state: &mut State, doc: &Doc, ev: &KeyEvent, tx: &mut Tx) -> Step {
    if !vim::enabled(&state.facts.settings) {
        return Step::None;
    }
    vim::step(&mut state.window.ephemeral.vim_prefix, &doc.view, ev, tx)
}

pub(crate) fn read(state: &mut State, doc: &Doc, command: Command, tx: &mut Tx) -> bool {
    let view = doc.view.as_str();
    match command {
        Command::LineDown => scroll::by(view, Reading::Text.line_height(), tx),
        Command::LineUp => scroll::by(view, -Reading::Text.line_height(), tx),
        Command::HalfPageDown => scroll::by_share(view, 0.5, tx),
        Command::HalfPageUp => scroll::by_share(view, -0.5, tx),
        Command::Top => tx.scroll_to_y(view, 0.0),
        Command::Bottom => tx.scroll_to_bottom_instant(view),
        Command::Search => find::open(state, view, tx),
        Command::NextMatch | Command::PrevMatch => {
            if find::finding(&state.readings, view).is_none() {
                return false;
            }
            let forward = command == Command::NextMatch;
            find::step(state, view, &doc.source, forward, tx);
        }
        Command::NextSection | Command::PrevSection => {
            let keys =
                (doc.source)(state).map_or_else(|| doc.sections.clone(), |text| doc.headings(text));
            let forward = command == Command::NextSection;
            scroll::to_adjacent(&state.readings.landing, view, keys, forward, tx);
        }
        Command::Left
        | Command::Right
        | Command::ShiftLeft
        | Command::ShiftRight
        | Command::VisualLine
        | Command::GoDefinition
        | Command::GoReferences
        | Command::Hover => return false,
    }
    true
}
