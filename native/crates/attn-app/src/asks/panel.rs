use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use attn_client::{Facts, TileKey};
use attn_protocol::{
    AskAnswerArtifact, DesktopShowSessionMessage, SessionPlacement, SpawnResultMessage,
    SpawnSessionMessage, TerminalBinding, TileDocumentReadMessage, TileDocumentReadResultMessage,
    UnregisterMessage,
};
use attn_ui::blocks::{
    Block, CountSide, Inline, MemberState, Place, Prose, Sheet, Shelf, ShelfEntry, ShelfMember,
    ShelfRow, Surface,
};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use attn_ui::{Tokens, glyph};
use rune::{El, ScrollSpec, Tx, col};
use rune_kit::ScrollBar;

use crate::State;
use crate::artifact::Shown;
use crate::browser::PageId;
use crate::files::place::{self, From, Thing};
use crate::files::videos::Recording;
use crate::markdown::links;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Reference {
    Seed(String),
    Markdown { host: Option<String>, path: String },
    Text(TextFile),
    Video(Recording),
    Web(String),
    Artifact(String),
    Terminal(String),
    Surface { id: String },
    Screen(ScreenFile),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextFile {
    pub(crate) host: Option<String>,
    pub(crate) path: String,
}

impl TextFile {
    fn tile(&self, ask: &str) -> String {
        format!("{ask}-text-{:016x}", hash_of(self))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScreenFile {
    pub(crate) opener: String,
    /// The machine that the file is from.
    pub(crate) host: Option<String>,
    pub(crate) path: String,
}

impl ScreenFile {
    pub(crate) fn place(&self, ask: &str) -> TileKey {
        TileKey {
            desktop: attn_client::ASKS_DESKTOP.to_owned(),
            tile: format!("{ask}-screen-{:016x}", hash_of(self)),
        }
    }

    pub(crate) fn params(&self) -> String {
        let (module, screen) = self.opened_in();
        let subject = self.subject();
        serde_json::json!({ "module": module, "screen": screen, "subject": subject }).to_string()
    }

    pub(crate) fn opened_in(&self) -> (&str, &str) {
        self.opener.split_once('/').unwrap_or((&self.opener, ""))
    }

    /// What the screen is opened for: `{ path, machine }`, without a machine for a file at the home.
    pub(crate) fn subject(&self) -> serde_json::Value {
        match &self.host {
            Some(machine) => serde_json::json!({ "path": self.path, "machine": machine }),
            None => serde_json::json!({ "path": self.path }),
        }
    }
}

fn hash_of(file: &impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    hasher.finish()
}

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) tabs: Vec<Reference>,
    pub(crate) shown: usize,
    commands: HashMap<usize, String>,
    artifacts: HashMap<String, Shown>,
    seen: HashMap<String, u32>,
    wide: HashSet<Reference>,
}

impl Reference {
    fn widens(&self) -> Option<Reference> {
        match self {
            Reference::Artifact(_) | Reference::Surface { .. } => Some(self.clone()),
            Reference::Seed(_)
            | Reference::Markdown { .. }
            | Reference::Text(_)
            | Reference::Video(_)
            | Reference::Web(_)
            | Reference::Terminal(_)
            | Reference::Screen(_) => None,
        }
    }
}

enum Spawn {
    Unsized(Opening),
    Starting,
    Refused(String),
}

struct Opening {
    ask: String,
    n: usize,
    text: String,
}

pub(crate) enum Read {
    Reading,
    Text { text: String, revision: u64 },
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Panels {
    by_ask: HashMap<String, Panel>,
    reads: HashMap<(Option<String>, String), Read>,
    answers: u64,
    spawns: HashMap<String, Spawn>,
    let_go: HashSet<String>,
    closing: HashSet<String>,
    drawing: Option<String>,
    strip_px: Option<f32>,
}

pub(super) struct Keep {
    pub(super) left_terminal: bool,
    pub(super) unregister: Vec<String>,
}

impl Panels {
    pub(crate) fn has_drawn(&self) -> bool {
        self.drawing.is_some()
    }

    pub(crate) fn of(&self, ask: &str) -> Option<&Panel> {
        self.by_ask.get(ask).filter(|p| !p.tabs.is_empty())
    }

    pub(super) fn keep(
        &mut self,
        listed: &[String],
        held: &[TerminalBinding],
        shown_ask: Option<&str>,
        panel_has_keys: bool,
    ) -> Keep {
        self.by_ask.retain(|ask, _| listed.contains(ask));
        let kept = self.follow_terminals(listed, held, shown_ask, panel_has_keys);
        self.forget_unread();
        kept
    }

    fn follow_terminals(
        &mut self,
        listed: &[String],
        held: &[TerminalBinding],
        shown_ask: Option<&str>,
        panel_has_keys: bool,
    ) -> Keep {
        let Panels {
            by_ask,
            spawns,
            let_go,
            closing,
            ..
        } = self;
        let_go.retain(|session| held.iter().any(|b| b.session_id == *session));
        let mut unregister = Vec::new();
        for binding in held {
            if closing.remove(&binding.session_id) {
                spawns.remove(&binding.session_id);
                let_go.insert(binding.session_id.clone());
                unregister.push(binding.session_id.clone());
                continue;
            }
            let Some(ask) = binding.ask_id.as_ref().filter(|ask| listed.contains(ask)) else {
                continue;
            };
            spawns.remove(&binding.session_id);
            if let_go.contains(&binding.session_id) {
                continue;
            }
            let panel = by_ask.entry(ask.clone()).or_default();
            let tab = Reference::Terminal(binding.session_id.clone());
            if !panel.tabs.contains(&tab) {
                panel.tabs.push(tab);
            }
        }
        let mut left_terminal = false;
        for (ask, panel) in by_ask.iter_mut() {
            let holds = |session: &String| {
                held.iter()
                    .any(|b| b.session_id == *session && b.ask_id.as_ref() == Some(ask))
            };
            let shown = panel.shown().cloned();
            panel.tabs.retain(|tab| match tab {
                Reference::Terminal(session) => {
                    !let_go.contains(session) && (holds(session) || spawns.contains_key(session))
                }
                Reference::Seed(_)
                | Reference::Markdown { .. }
                | Reference::Text(_)
                | Reference::Video(_)
                | Reference::Web(_)
                | Reference::Artifact(_)
                | Reference::Surface { .. }
                | Reference::Screen(_) => true,
            });
            panel.shown = shown
                .and_then(|shown| panel.tabs.iter().position(|tab| *tab == shown))
                .unwrap_or_else(|| panel.shown.min(panel.tabs.len().saturating_sub(1)));
            if panel_has_keys
                && shown_ask == Some(ask.as_str())
                && !matches!(
                    panel.shown(),
                    Some(Reference::Terminal(_) | Reference::Surface { .. } | Reference::Screen(_))
                )
            {
                left_terminal = true;
            }
            let tabs = &panel.tabs;
            (panel.commands)
                .retain(|_, session| tabs.contains(&Reference::Terminal(session.clone())));
            panel.forget_closed_artifacts();
        }
        spawns.retain(|session, _| {
            by_ask.values().any(|panel| {
                panel
                    .tabs
                    .iter()
                    .any(|tab| matches!(tab, Reference::Terminal(s) if s == session))
            })
        });
        Keep {
            left_terminal,
            unregister,
        }
    }

    fn forget_unread(&mut self) {
        let read: Vec<(Option<String>, String)> = (self.by_ask.values())
            .flat_map(|p| p.tabs.iter())
            .filter_map(|tab| match tab {
                Reference::Markdown { host, path } => Some((host.clone(), path.clone())),
                Reference::Seed(_)
                | Reference::Text(_)
                | Reference::Video(_)
                | Reference::Web(_)
                | Reference::Artifact(_)
                | Reference::Terminal(_)
                | Reference::Surface { .. }
                | Reference::Screen(_) => None,
            })
            .collect();
        self.reads.retain(|file, _| read.contains(file));
    }

    pub(crate) fn has_artifacts(&self) -> bool {
        self.by_ask.values().any(|p| {
            p.tabs
                .iter()
                .any(|tab| matches!(tab, Reference::Artifact(_)))
        })
    }

    pub(crate) fn artifacts(&self) -> HashSet<String> {
        (self.by_ask.values())
            .flat_map(|p| p.tabs.iter())
            .filter_map(|tab| match tab {
                Reference::Artifact(id) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }
}

impl Panel {
    fn forget_closed_artifacts(&mut self) {
        let tabs = &self.tabs;
        let open = |id: &String| {
            tabs.iter()
                .any(|tab| matches!(tab, Reference::Artifact(shown) if shown == id))
        };
        self.artifacts.retain(|id, _| open(id));
        let widened: HashSet<Reference> = tabs.iter().filter_map(Reference::widens).collect();
        self.wide.retain(|tab| widened.contains(tab));
    }

    pub(crate) fn shown(&self) -> Option<&Reference> {
        self.tabs.get(self.shown)
    }
}

pub(crate) fn shown_ask(state: &State) -> Option<String> {
    super::is_open(state)
        .then(|| state.shown_ask().map(|(id, _)| id))
        .flatten()
}

pub(crate) fn shown_seed(state: &State) -> Option<String> {
    let panels = &state.window.asks.panels;
    match panels.of(&shown_ask(state)?)?.shown()? {
        Reference::Seed(id) => Some(id.clone()),
        Reference::Markdown { .. }
        | Reference::Text(_)
        | Reference::Video(_)
        | Reference::Web(_)
        | Reference::Artifact(_)
        | Reference::Terminal(_)
        | Reference::Surface { .. }
        | Reference::Screen(_) => None,
    }
}

pub(crate) fn has_web(state: &State) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    (state.window.asks.panels.of(&ask)).is_some_and(|panel| {
        panel
            .tabs
            .iter()
            .any(|tab| matches!(tab, Reference::Web(_) | Reference::Artifact(_)))
    })
}

pub(crate) fn shown_web(state: &State) -> Option<String> {
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    match panel.shown()? {
        Reference::Web(url) => Some(url.clone()),
        Reference::Artifact(id) => panel.artifacts.get(id).map(Shown::url),
        Reference::Seed(_)
        | Reference::Markdown { .. }
        | Reference::Text(_)
        | Reference::Video(_)
        | Reference::Terminal(_)
        | Reference::Surface { .. }
        | Reference::Screen(_) => None,
    }
}

pub(crate) fn shown_artifact(state: &State) -> Option<&Shown> {
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    let Some(Reference::Artifact(id)) = panel.shown() else {
        return None;
    };
    panel.artifacts.get(id)
}

pub(crate) fn shown_artifact_mut(state: &mut State) -> Option<&mut Shown> {
    let ask = shown_ask(state)?;
    let panel = state.window.asks.panels.by_ask.get_mut(&ask)?;
    let Some(Reference::Artifact(id)) = panel.tabs.get(panel.shown) else {
        return None;
    };
    panel.artifacts.get_mut(id)
}

pub(crate) fn artifact_of<'a>(state: &'a mut State, ask: &str, id: &str) -> Option<&'a mut Shown> {
    (state.window.asks.panels.by_ask.get_mut(ask)?)
        .artifacts
        .get_mut(id)
}

pub(super) fn shown_artifact_of_ask(state: &State) -> Option<(String, String, Option<u32>)> {
    let shown = shown_artifact(state)?;
    Some((shown_ask(state)?, shown.id.clone(), shown.pinned))
}

pub(crate) fn shows_artifact(state: &State) -> bool {
    shown_artifact(state).is_some()
}

fn surface_place(ask: &str, id: &str) -> TileKey {
    TileKey {
        desktop: attn_client::ASKS_DESKTOP.to_owned(),
        tile: format!("{ask}-surface-{id}"),
    }
}

pub(crate) fn shown_surface(state: &State) -> Option<(TileKey, String)> {
    let ask = shown_ask(state)?;
    let Reference::Surface { id } = state.window.asks.panels.of(&ask)?.shown()? else {
        return None;
    };
    Some((surface_place(&ask, id), id.clone()))
}

pub(crate) fn shown_screen(state: &State) -> Option<(TileKey, &ScreenFile)> {
    let ask = shown_ask(state)?;
    let Reference::Screen(file) = state.window.asks.panels.of(&ask)?.shown()? else {
        return None;
    };
    Some((file.place(&ask), file))
}

pub(crate) fn screen_tabs(state: &State) -> impl Iterator<Item = (TileKey, &ScreenFile)> {
    (state.window.asks.panels.by_ask.iter())
        .flat_map(|(ask, panel)| panel.tabs.iter().map(move |tab| (ask, tab)))
        .filter_map(|(ask, tab)| match tab {
            Reference::Screen(file) => Some((file.place(ask), file)),
            _ => None,
        })
}

fn script_place(ask: &str, tab: &Reference) -> Option<TileKey> {
    match tab {
        Reference::Surface { id } => Some(surface_place(ask, id)),
        Reference::Screen(file) => Some(file.place(ask)),
        _ => None,
    }
}

fn shown_script(state: &State) -> Option<TileKey> {
    let ask = shown_ask(state)?;
    script_place(&ask, state.window.asks.panels.of(&ask)?.shown()?)
}

fn runs(state: &State, place: &TileKey) -> bool {
    match shown_screen(state) {
        Some((screen, _)) if screen == *place => crate::module::running_at(state, place).is_some(),
        _ => crate::surface::enabled(&state.facts),
    }
}

pub(crate) fn ask_of_script(state: &State, place: &TileKey) -> Option<String> {
    (state.window.asks.panels.by_ask.iter())
        .find(|(ask, panel)| {
            (panel.tabs.iter()).any(|tab| script_place(ask, tab).as_ref() == Some(place))
        })
        .map(|(ask, _)| ask.clone())
}

pub(crate) fn surface_tabs(state: &State) -> Vec<(TileKey, String)> {
    let mut tabs: Vec<(TileKey, String)> = (state.window.asks.panels.by_ask.iter())
        .flat_map(|(ask, panel)| panel.tabs.iter().map(move |tab| (ask, tab)))
        .filter_map(|(ask, tab)| match tab {
            Reference::Surface { id } => Some((surface_place(ask, id), id.clone())),
            _ => None,
        })
        .collect();
    tabs.sort_by(|a, b| a.0.cmp(&b.0));
    tabs
}

pub(crate) fn surface_places(state: &State) -> Vec<TileKey> {
    surface_tabs(state)
        .into_iter()
        .map(|(place, _)| place)
        .collect()
}

fn keys_place(state: &State) -> Option<TileKey> {
    if crate::visibility::asks_covered_by_attn(state) {
        return None;
    }
    state.window.ephemeral.focus.asks_scripted()?;
    shown_script(state)
}

pub(crate) fn keys_script(state: &State) -> Option<TileKey> {
    keys_place(state).filter(|place| runs(state, place))
}

pub(crate) fn open_script(state: &mut State, ask: &str, tab: Reference, tx: &mut Tx) {
    open_in(state, ask, tab, tx);
    if shown_ask(state).as_deref() == Some(ask) {
        give_script_keys(state, tx);
    }
}

/// The script at `place` has the panel's keys, wherever attn draws it.
pub(crate) fn hold_script_keys(state: &mut State, place: TileKey) {
    let focus = &mut state.window.ephemeral.focus;
    focus.push_asks_panel(
        crate::focus::FocusScope::AsksScripted(place.clone()),
        crate::focus::FocusReturn::None,
    );
    focus.set_scripted_inside(place);
}

pub(crate) fn give_script_keys(state: &mut State, tx: &mut Tx) -> bool {
    let Some(place) = shown_script(state) else {
        return false;
    };
    let runs = runs(state, &place);
    let focus = &mut state.window.ephemeral.focus;
    focus.push_asks_panel(
        crate::focus::FocusScope::AsksScripted(place.clone()),
        crate::focus::FocusReturn::None,
    );
    let script = crate::scripts::key(&place.tile);
    if runs {
        focus.set_scripted_inside(place);
    } else {
        focus.step_out_scripted();
    }
    if tx.focused() == Some(SCRIPT_KEYS) {
        go_inside_once_it_can(state, tx);
    } else if !runs || !tx.focus_within(&script) {
        tx.focus_when_shown_and_reveal(SCRIPT_KEYS, false);
    }
    true
}

fn go_inside_once_it_can(state: &State, tx: &mut Tx) {
    if tx.focused() == Some(SCRIPT_KEYS)
        && let Some(place) = keys_script(state)
        && crate::scripts::inside(state) == Some(place.tile.as_str())
    {
        tx.focus_when_shown_and_reveal(crate::scripts::key(&place.tile), false);
    }
}

pub(crate) fn step_out(state: &mut State, tx: &mut Tx) -> bool {
    let left = crate::scripts::step_out(state);
    if left {
        tx.focus_and_reveal(SCRIPT_KEYS, false);
    }
    left
}

pub(crate) fn saw(state: &mut State, id: String, version: u32) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    if let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) {
        panel.seen.insert(id, version);
    }
}

pub(super) fn seen_artifacts(state: &State, ask: &str) -> Vec<AskAnswerArtifact> {
    let Some(panel) = state.window.asks.panels.by_ask.get(ask) else {
        return Vec::new();
    };
    let mut seen: Vec<AskAnswerArtifact> = (panel.seen.iter())
        .map(|(id, version)| AskAnswerArtifact {
            artifact_id: id.clone(),
            version: i64::from(*version),
        })
        .collect();
    seen.sort_by(|a, b| a.artifact_id.cmp(&b.artifact_id));
    seen
}

pub(super) fn loaded(state: &State, page: &crate::artifact::Page) -> Option<(String, Option<u32>)> {
    let shown = shown_artifact(state).filter(|shown| shown.id == page.id)?;
    Some((shown_ask(state)?, page.version.or(shown.at_latest)))
}

pub(crate) fn wide(state: &State) -> bool {
    let Some(panel) = shown_ask(state).and_then(|ask| state.window.asks.panels.of(&ask)) else {
        return false;
    };
    (panel.shown().and_then(Reference::widens)).is_some_and(|tab| panel.wide.contains(&tab))
}

pub(crate) fn toggle_wide(state: &mut State) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) else {
        return false;
    };
    let Some(tab) = panel.shown().and_then(Reference::widens) else {
        return false;
    };
    if !panel.wide.remove(&tab) {
        panel.wide.insert(tab);
    }
    wide(state)
}

pub(crate) fn shown_markdown(state: &State) -> Option<(Option<String>, String, String)> {
    let panels = &state.window.asks.panels;
    let Reference::Markdown { host, path } = panels.of(&shown_ask(state)?)?.shown()? else {
        return None;
    };
    match panels.reads.get(&(host.clone(), path.clone()))? {
        Read::Text { text, .. } => Some((host.clone(), path.clone(), text.clone())),
        Read::Reading | Read::Failed(_) => None,
    }
}

/// The view a file opened beside the ask scrolls in, and which file it is.
pub(crate) fn shown_document(state: &State) -> Option<(&'static str, String)> {
    let panels = &state.window.asks.panels;
    let Reference::Markdown { host, path } = panels.of(&shown_ask(state)?)?.shown()? else {
        return None;
    };
    let read = panels.reads.get(&(host.clone(), path.clone()))?;
    let host = host.as_deref().unwrap_or_default();
    matches!(read, Read::Text { .. }).then(|| (VIEW, format!("{host}:{path}")))
}

pub(crate) fn open_artifact(
    state: &mut State,
    ask: &str,
    id: String,
    at: Option<String>,
    tx: &mut Tx,
) {
    if !crate::artifact::on(state, tx) {
        return;
    }
    open_in(state, ask, Reference::Artifact(id.clone()), tx);
    if let Some(panel) = state.window.asks.panels.by_ask.get_mut(ask) {
        let key = id.clone();
        panel
            .artifacts
            .entry(key)
            .or_insert_with(|| Shown::new(id))
            .state = at;
    }
}

fn holds_keys(state: &State, tx: &Tx) -> bool {
    state.window.ephemeral.focus.asks_terminal()
        || state.window.ephemeral.focus.asks_scripted().is_some()
        || view_holds_keys(tx)
}

pub(super) fn view_holds_keys(tx: &Tx) -> bool {
    tx.focus_within(crate::files::player::PANEL) || tx.focus_within(TEXT)
}

pub(crate) fn give_view_keys(state: &mut State, tx: &mut Tx) -> bool {
    if shown_screen(state).is_some() {
        return give_script_keys(state, tx);
    }
    if let Some(tile) = shown_text(state) {
        if !crate::notebook::focus_text(state, &tile, tx) {
            tx.focus_when_shown_and_reveal(TEXT, false);
        }
        return true;
    }
    crate::files::player::give_panel_keys(state, tx)
}

pub(crate) fn text_tiles(state: &State) -> Vec<(String, TextFile)> {
    let mut tiles: Vec<(String, TextFile)> = (state.window.asks.panels.by_ask.iter())
        .flat_map(|(ask, panel)| panel.tabs.iter().map(move |tab| (ask, tab)))
        .filter_map(|(ask, tab)| match tab {
            Reference::Text(file) => Some((file.tile(ask), file.clone())),
            _ => None,
        })
        .collect();
    tiles.sort_by(|a, b| a.0.cmp(&b.0));
    tiles
}

pub(crate) fn has_text(state: &State) -> bool {
    (state.window.asks.panels.by_ask.values())
        .any(|panel| (panel.tabs.iter()).any(|tab| matches!(tab, Reference::Text(_))))
}

pub(crate) fn ask_of_text(state: &State, tile: &str) -> Option<String> {
    (state.window.asks.panels.by_ask.iter())
        .find(|(ask, panel)| {
            (panel.tabs.iter())
                .any(|tab| matches!(tab, Reference::Text(file) if file.tile(ask) == tile))
        })
        .map(|(ask, _)| ask.clone())
}

pub(crate) fn shown_text(state: &State) -> Option<String> {
    let ask = shown_ask(state)?;
    let Reference::Text(file) = state.window.asks.panels.of(&ask)?.shown()? else {
        return None;
    };
    Some(file.tile(&ask))
}

pub(crate) fn open_text(
    state: &mut State,
    ask: &str,
    file: TextFile,
    line: Option<u32>,
    tx: &mut Tx,
) {
    let tile = file.tile(ask);
    open_in(state, ask, Reference::Text(file), tx);
    crate::notebook::enter_when_read(state, tile, line);
    if shown_ask(state).as_deref() == Some(ask) {
        tx.focus_when_shown_and_reveal(TEXT, false);
    }
}

pub(crate) fn shown_video(state: &State) -> Option<(String, Recording)> {
    let ask = shown_ask(state)?;
    let Reference::Video(recording) = state.window.asks.panels.of(&ask)?.shown()? else {
        return None;
    };
    Some((ask, recording.clone()))
}

pub(crate) fn holds_video(state: &State, ask: &str, recording: &Recording) -> bool {
    (state.window.asks.panels.of(ask)).is_some_and(|panel| {
        (panel.tabs.iter()).any(|tab| matches!(tab, Reference::Video(held) if held == recording))
    })
}

pub(crate) fn open_in(state: &mut State, ask: &str, reference: Reference, tx: &mut Tx) {
    let in_sight = shown_ask(state).as_deref() == Some(ask);
    let was_keys = in_sight && holds_keys(state, tx);
    let panel = (state.window.asks.panels.by_ask)
        .entry(ask.to_owned())
        .or_default();
    let was_shown = panel.shown().cloned();
    panel.shown = match panel.tabs.iter().position(|tab| *tab == reference) {
        Some(at) => {
            panel.tabs[at] = reference.clone();
            at
        }
        None => {
            panel.tabs.push(reference.clone());
            panel.tabs.len() - 1
        }
    };
    let left_terminal = was_keys
        && was_shown.as_ref() != panel.shown()
        && !matches!(panel.shown(), Some(Reference::Terminal(_)));
    if left_terminal {
        state.window.ephemeral.focus.clear_asks_panel();
    }
    match reference {
        Reference::Markdown { host, path } => read(state, host, path, tx),
        Reference::Text(_) => crate::notebook::read_text_again(state),
        Reference::Seed(_) => crate::garden::follow(state, tx),
        Reference::Video(_)
        | Reference::Web(_)
        | Reference::Artifact(_)
        | Reference::Surface { .. }
        | Reference::Screen(_) => {}
        Reference::Terminal(_) => {
            if was_shown != Some(reference) {
                crate::follow_terminals(state, tx);
            }
        }
    }
    if left_terminal {
        super::focus_active(state, tx);
        crate::follow_terminals(state, tx);
    }
}

fn runtime_of<'f>(facts: &'f Facts, session: &str) -> Option<&'f str> {
    (facts.held_terminals.iter())
        .find(|b| b.session_id == session)
        .map(|b| b.terminal_id.as_str())
}

pub(crate) fn open_command(state: &mut State, ask_id: &str, n: usize, tx: &mut Tx) {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == ask_id) else {
        return;
    };
    let Some(command) = super::commands::of(ask).into_iter().nth(n) else {
        return;
    };
    let panels = &mut state.window.asks.panels;
    let panel = panels.by_ask.entry(ask_id.to_owned()).or_default();
    let earlier = panel.commands.get(&n).cloned();
    let opened = (earlier.clone())
        .map(Reference::Terminal)
        .and_then(|tab| panel.tabs.iter().position(|t| *t == tab));
    let refused = (earlier.as_ref())
        .and_then(|session| panels.spawns.get(session))
        .is_some_and(|spawn| matches!(spawn, Spawn::Refused(_)));
    let already_open = match opened {
        Some(at) if !refused => {
            panel.shown = at;
            true
        }
        Some(at) => {
            panel.tabs.remove(at);
            earlier.map(|session| panels.spawns.remove(&session));
            false
        }
        None => false,
    };
    state.window.ephemeral.focus.push_asks_panel(
        crate::focus::FocusScope::AsksTerminal,
        crate::focus::FocusReturn::None,
    );
    tx.focus_and_reveal(TERMINAL, false);
    if already_open {
        crate::follow_terminals(state, tx);
        return;
    }
    let session = uuid::Uuid::new_v4().to_string();
    let panels = &mut state.window.asks.panels;
    let panel = panels.by_ask.entry(ask_id.to_owned()).or_default();
    panel.commands.insert(n, session.clone());
    panel.tabs.push(Reference::Terminal(session.clone()));
    panel.shown = panel.tabs.len() - 1;
    let opening = Opening {
        ask: ask_id.to_owned(),
        n,
        text: command.text,
    };
    panels.spawns.insert(session, Spawn::Unsized(opening));
}

fn start_sized(state: &mut State, session: &str, (w, h): (f32, f32), scale: f32, tx: &mut Tx) {
    let spawns = &mut state.window.asks.panels.spawns;
    if w <= 0.0 || h <= 0.0 || !matches!(spawns.get(session), Some(Spawn::Unsized(_))) {
        tx.live_only();
        return;
    }
    let Some(Spawn::Unsized(Opening {
        ask: ask_id,
        n,
        text,
    })) = spawns.insert(session.to_owned(), Spawn::Starting)
    else {
        return;
    };
    let (cols, rows) = state.terminals.metrics().fit(w, h, scale);
    let session = session.to_owned();
    let spawn = SpawnSessionMessage {
        id: session.clone(),
        agent: "shell".into(),
        typed: Some(text),
        placement: Some(SessionPlacement {
            ask_id: Some(ask_id.clone()),
            ask_command: i64::try_from(n + 1).ok(),
            ..SessionPlacement::default()
        }),
        cols: cols.into(),
        rows: rows.into(),
        profile_id: state.facts.profiles.selected.clone(),
        ..SpawnSessionMessage::new()
    };
    state.ask_as(
        session.clone(),
        &spawn,
        move |state: &mut State, answer, tx: &mut Tx| {
            let shown = answer.parse::<SpawnResultMessage>().and_then(|r| r.shown);
            if let Err(why) = answer.outcome() {
                let panels = &mut state.window.asks.panels;
                panels.closing.remove(&session);
                if let Some(entry) = panels.spawns.get_mut(&session) {
                    *entry = Spawn::Refused(why);
                }
            } else if let Some(shown) = shown {
                show_open_shell(state, &ask_id, n, &session, shown, tx);
            }
        },
        tx,
    );
}

fn show_open_shell(
    state: &mut State,
    ask_id: &str,
    n: usize,
    asked: &str,
    shown: String,
    tx: &mut Tx,
) {
    let panels = &mut state.window.asks.panels;
    panels.spawns.remove(asked);
    let Some(panel) = panels.by_ask.get_mut(ask_id) else {
        return;
    };
    let asked = Reference::Terminal(asked.to_owned());
    let held = Reference::Terminal(shown.clone());
    panel.tabs.retain(|tab| *tab != asked);
    let at = panel
        .tabs
        .iter()
        .position(|tab| *tab == held)
        .unwrap_or_else(|| {
            panel.tabs.push(held);
            panel.tabs.len() - 1
        });
    panel.shown = at;
    panel.commands.insert(n, shown);
    crate::follow_terminals(state, tx);
}

pub(crate) fn keys_terminal(state: &State) -> Option<String> {
    if crate::visibility::covered_layout(state).asks
        || !state.window.ephemeral.focus.asks_terminal()
    {
        return None;
    }
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    let Reference::Terminal(session) = panel.shown()? else {
        return None;
    };
    runtime_of(&state.facts, session).map(str::to_owned)
}

fn take_keys(state: &mut State, tx: &mut Tx) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    if state.window.asks.panels.by_ask.contains_key(&ask) {
        state.window.ephemeral.focus.push_asks_panel(
            crate::focus::FocusScope::AsksTerminal,
            crate::focus::FocusReturn::None,
        );
        tx.focus_and_reveal(TERMINAL, false);
        crate::follow_terminals(state, tx);
    }
}

pub(crate) fn let_keys_go(state: &mut State) -> bool {
    state.window.ephemeral.focus.clear_asks_panel()
}

pub(crate) fn hand_back(state: &mut State, tx: &mut Tx) -> bool {
    if state.window.ephemeral.focus.pop_asks_panel().is_none() {
        return false;
    }
    super::focus_active(state, tx);
    crate::follow_terminals(state, tx);
    true
}

pub(crate) fn follow_drawn(state: &mut State, tx: &mut Tx) -> bool {
    let shown = shown_ask(state);
    if state.window.asks.panels.drawing != shown {
        state.window.asks.panels.drawing = shown;
        crate::follow_terminals(state, tx);
        return true;
    }
    false
}

pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f Facts,
    _vis: &crate::visibility::SurfaceVisibility,
) -> Vec<crate::terminal::Drawn<'f>> {
    if state.window.tile.is_some() {
        return Vec::new();
    }
    let Some(shown) = shown_ask(state) else {
        return Vec::new();
    };
    (facts.held_terminals.iter())
        .filter(|b| b.ask_id.as_deref() == Some(shown.as_str()))
        .map(|b| crate::terminal::Drawn {
            runtime: &b.terminal_id,
            session: &b.session_id,
            kind: "shell",
        })
        .collect()
}

pub(crate) fn runs_command(state: &State, ask: &str) -> bool {
    (state.facts.held_terminals.iter())
        .filter(|b| b.ask_id.as_deref() == Some(ask))
        .any(|b| state.terminals.runs_command(&b.terminal_id))
}

fn let_go_shown(state: &mut State) -> Option<(String, Option<Spawn>)> {
    let ask = shown_ask(state)?;
    let panels = &mut state.window.asks.panels;
    let panel = panels.by_ask.get_mut(&ask)?;
    let Some(Reference::Terminal(session)) = panel.shown().cloned() else {
        return None;
    };
    panel.tabs.remove(panel.shown);
    panel.shown = panel.shown.min(panel.tabs.len().saturating_sub(1));
    let spawn = panels.spawns.remove(&session);
    if !matches!(spawn, Some(Spawn::Refused(_) | Spawn::Unsized(_))) {
        panels.let_go.insert(session.clone());
    }
    state.window.ephemeral.focus.clear_asks_panel();
    Some((session, spawn))
}

pub(crate) fn move_to_desktop(state: &mut State, tx: &mut Tx) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    let panel = state.window.asks.panels.of(&ask);
    let Some(shown) = panel.and_then(Panel::shown).cloned() else {
        return;
    };
    match shown {
        Reference::Terminal(_) => move_terminal(state, tx),
        Reference::Text(file) if crate::notebook::unsaved(state, &file.tile(&ask)) => {
            move_unsaved(state, ask, file, tx);
        }
        shown => {
            let Some(thing) = thing_of(state, &ask, shown) else {
                return;
            };
            close_tab(state, tx);
            place::move_out(state, thing, tx);
        }
    }
}

fn thing_of(state: &State, ask: &str, tab: Reference) -> Option<Thing> {
    Some(match tab {
        Reference::Seed(id) => Thing::Seed(id),
        Reference::Markdown { host, path } => Thing::Markdown {
            host,
            path,
            session: None,
        },
        Reference::Text(TextFile { host, path }) => Thing::Text {
            host,
            path,
            line: None,
        },
        Reference::Video(recording) => Thing::Video {
            start: crate::files::player::position_in_ask(state, ask, &recording),
            recording,
        },
        Reference::Web(url) => Thing::Web(url),
        Reference::Artifact(id) => Thing::Artifact {
            at: (state.window.asks.panels.of(ask))
                .and_then(|panel| panel.artifacts.get(&id)?.state.clone()),
            id,
        },
        Reference::Surface { id } => Thing::Surface(id),
        Reference::Screen(file) => Thing::ModuleScreen {
            start: crate::files::parts::position(state, &file.place(ask), &file),
            file,
        },
        Reference::Terminal(_) => return None,
    })
}

fn move_unsaved(state: &mut State, ask: String, file: TextFile, tx: &mut Tx) {
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return;
    };
    let in_panel = file.tile(&ask);
    let on_desktop = crate::notebook::new_tile();
    crate::notebook::hand_over(state, &in_panel, &on_desktop, tx);
    close_tab(state, tx);
    crate::shell::uncover_tiles(state, tx);
    let docked = TileKey {
        desktop,
        tile: on_desktop.clone(),
    };
    let params = crate::notebook::file_params(file.host.clone(), &file.path);
    crate::notebook::dock_tile(
        state,
        docked,
        params,
        move |state, tx| {
            crate::notebook::hand_over(state, &on_desktop, &in_panel, tx);
            if !From::Ask(ask.clone()).is_gone(state) {
                open_in(state, &ask, Reference::Text(file), tx);
            }
        },
        tx,
    );
}

fn move_terminal(state: &mut State, tx: &mut Tx) {
    let Some((session, _)) = let_go_shown(state) else {
        return;
    };
    super::focus_active(state, tx);
    let session_id = session.clone();
    state.ask(
        |request_id| DesktopShowSessionMessage {
            request_id,
            session_id,
            ..DesktopShowSessionMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            if let Err(why) = answer.outcome() {
                state.window.asks.panels.let_go.remove(&session);
                state
                    .window
                    .notify(format!("Could not move that terminal: {why}"), tx);
            }
        },
        tx,
    );
}

fn open_seed(state: &mut State, id: &str, from: &From, tx: &mut Tx) {
    place::show(state, Thing::Seed(id.to_owned()), from.clone(), tx);
}

fn read(state: &mut State, host: Option<String>, path: String, tx: &mut Tx) {
    let file = (host.clone(), path.clone());
    let reads = &mut state.window.asks.panels.reads;
    if !matches!(reads.get(&file), Some(Read::Text { .. })) {
        reads.insert(file.clone(), Read::Reading);
    }
    let profile_id = state.facts.profiles.selected.clone();
    state.ask(
        |id| TileDocumentReadMessage {
            host,
            path,
            profile_id,
            request_id: Some(id),
            ..TileDocumentReadMessage::new()
        },
        move |state, answer, _| {
            let panels = &mut state.window.asks.panels;
            panels.answers += 1;
            let revision = panels.answers;
            let read = match answer
                .outcome()
                .map(|reply| reply.parse::<TileDocumentReadResultMessage>())
            {
                Ok(Some(result)) if result.success => Read::Text {
                    text: result.content.unwrap_or_default(),
                    revision,
                },
                Ok(Some(result)) => Read::Failed(
                    result
                        .error
                        .unwrap_or_else(|| "the file could not be read".to_owned()),
                ),
                Ok(None) => Read::Failed("the daemon did not answer".to_owned()),
                Err(why) => Read::Failed(why),
            };
            if panels.reads.contains_key(&file) {
                panels.reads.insert(file, read);
            }
        },
        tx,
    );
}

pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let was_keys = holds_keys(state, tx);
    let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) else {
        return false;
    };
    let count = panel.tabs.len() as isize;
    if count == 0 {
        return false;
    }
    let before = panel.shown;
    panel.shown = (panel.shown as isize + by).rem_euclid(count) as usize;
    let after = panel.shown;
    let shown = panel.shown().cloned();
    let left_terminal = was_keys && !matches!(shown, Some(Reference::Terminal(_)));
    if left_terminal {
        state.window.ephemeral.focus.clear_asks_panel();
    }
    match shown {
        Some(Reference::Markdown { host, path }) => read(state, host, path, tx),
        Some(Reference::Terminal(_)) => {
            if after != before {
                crate::follow_terminals(state, tx);
            }
        }
        _ => crate::garden::follow(state, tx),
    }
    if left_terminal {
        super::focus_active(state, tx);
        crate::follow_terminals(state, tx);
    }
    true
}

pub(crate) fn close_tab(state: &mut State, tx: &mut Tx) -> bool {
    if let Some((session, spawn)) = let_go_shown(state) {
        let starting = matches!(spawn, Some(Spawn::Starting));
        let unopened = matches!(spawn, Some(Spawn::Refused(_) | Spawn::Unsized(_)));
        if starting {
            state.window.asks.panels.closing.insert(session.clone());
        }
        super::focus_active(state, tx);
        crate::follow_terminals(state, tx);
        if !unopened
            && state
                .daemon
                .send(&UnregisterMessage {
                    id: session,
                    ..UnregisterMessage::new()
                })
                .is_err()
        {
            state.window.notify(
                "Could not end that terminal: not connected to the daemon".into(),
                tx,
            );
        }
        return true;
    }
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let panels = &mut state.window.asks.panels;
    let Some(panel) = panels.by_ask.get_mut(&ask).filter(|p| !p.tabs.is_empty()) else {
        return false;
    };
    panel.tabs.remove(panel.shown);
    panel.shown = panel.shown.min(panel.tabs.len().saturating_sub(1));
    panel.forget_closed_artifacts();
    panels.forget_unread();
    crate::markdown::keys::follow(state);
    let left_view = state.window.ephemeral.focus.clear_asks_panel() || view_holds_keys(tx);
    crate::garden::follow(state, tx);
    if left_view {
        super::focus_active(state, tx);
    }
    true
}

pub(crate) const PANEL: &str = "asks.panel";
/// Where the panel's web page shows.
pub(crate) const PAGE: &str = "asks.panel.page";

fn tab_key(at: usize) -> String {
    format!("asks.panel.tab.{at}")
}

const TABS: &str = "asks.panel.tabs";
const SHELF: &str = "asks.panel.shelf";
const FRAME: &str = "asks.panel.frame";

fn count_key(side: CountSide) -> &'static str {
    match side {
        CountSide::Before => "asks.panel.count.before",
        CountSide::After => "asks.panel.count.after",
    }
}

fn strip(state: &State, panel: &Panel, machines: &crate::machine::Machines, t: &Tokens) -> El {
    let mut entries: Vec<(usize, ShelfEntry)> = (panel.tabs.iter().enumerate())
        .map(|(at, tab)| {
            let member = ShelfMember {
                name: tab_name(state, machines, tab),
                icon: icon_of(tab).into(),
                state: state_of(state, tab),
            };
            let place = if at == panel.shown {
                Place::Current
            } else {
                Place::OffScreen
            };
            (at, ShelfEntry::new(vec![member], 0, place, 0))
        })
        .collect();
    let after = entries.split_off(panel.shown + 1);
    let screen = entries.split_off(panel.shown);
    let room = state.window.asks.panels.strip_px.unwrap_or(f32::INFINITY);
    let row = ShelfRow::fit(entries, screen, after, room);
    let (x, width) = row.framed();
    let count = |side: CountSide| {
        let nearest = match side {
            CountSide::Before => row.folded(side).last().map(|e| e.of),
            CountSide::After => row.folded(side).first().map(|e| e.of),
        };
        row.count(side).zip(nearest).map(|(count, at)| {
            let label = format!("{} more this way", count.columns);
            count
                .build(count_key(side), label, t)
                .on_press(move |state: &mut State, tx: &mut Tx| show_tab(state, at, tx))
        })
    };
    let entries = row.shown().map(|e| {
        let at = e.of;
        let member = &e.drawn.members()[0];
        let current = e.drawn.place() == Place::Current;
        let said = (current.then_some("current"))
            .into_iter()
            .chain((member.state == Some(MemberState::Working)).then_some("running a command"))
            .collect::<Vec<_>>()
            .join(", ");
        let drawn = (e.drawn.build(&tab_key(at), &member.name, e.name_px, t)).a11y_value(said);
        if current {
            drawn
        } else {
            drawn.on_press(move |state: &mut State, tx: &mut Tx| show_tab(state, at, tx))
        }
    });
    let shelf = Shelf::row(SHELF)
        .role("navigation")
        .label("Open references")
        .child(Shelf::frame(FRAME, x, width, t))
        .child(Shelf::frame_edge(FRAME, x, width, t))
        .children(count(CountSide::Before))
        .children(entries)
        .children(count(CountSide::After));
    rune::row()
        .key(TABS)
        .items_center()
        .on_layout_tx(|state: &mut State, [_, _, w, _], tx: &mut Tx| {
            let strip = &mut state.window.asks.panels.strip_px;
            if *strip == Some(w) {
                tx.live_only();
                return;
            }
            *strip = Some(w);
        })
        .child(shelf)
}

fn icon_of(tab: &Reference) -> &'static rune::Icon {
    match tab {
        Reference::Seed(_) => &attn_ui::icon::GARDEN,
        Reference::Markdown { .. } => &attn_ui::icon::MARKDOWN,
        Reference::Text(_) => &attn_ui::icon::NOTEBOOK,
        Reference::Video(_) => &attn_ui::icon::VIDEO,
        Reference::Web(_) | Reference::Artifact(_) => &attn_ui::icon::BROWSER,
        Reference::Terminal(_) => &attn_ui::icon::TERMINAL,
        Reference::Surface { .. } => &attn_ui::icon::BOARD,
        Reference::Screen(_) => &attn_ui::icon::BOARD,
    }
}

fn state_of(state: &State, tab: &Reference) -> Option<MemberState> {
    let Reference::Terminal(session) = tab else {
        return None;
    };
    let runtime = runtime_of(&state.facts, session)?;
    (state.terminals.runs_command(runtime)).then_some(MemberState::Working)
}

pub(crate) fn view(state: &State, ask: &str, scale: f32, t: &Tokens) -> Option<El> {
    let panel = state.window.asks.panels.of(ask)?;
    let shown = panel.shown()?;
    let machines = crate::machine::Machines::of(&state.facts);
    let tabs = strip(state, panel, &machines, t);
    let close = icon_button(
        "asks.panel.close-tab",
        "Close this tab",
        glyph::TIMES,
        IconSize::Large,
    )
    .on_press(|state: &mut State, tx: &mut Tx| {
        close_tab(state, tx);
    })
    .build(t);
    let sheet = Sheet::new(PANEL, "References").strip(tabs).close(close);
    let sheet = match shown {
        Reference::Terminal(session) => match runtime_of(&state.facts, session) {
            Some(runtime) => sheet
                .drawing(
                    holding_keys(crate::desktop::ask_terminal(
                        state,
                        (runtime, session),
                        state.window.ephemeral.focus.asks_terminal(),
                        scale,
                        t,
                    ))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0),
                )
                .footer(Block::custom(
                    "asks.panel.terminal.bar.block",
                    Inline::joined()
                        .key("asks.panel.terminal.bar")
                        .w_full()
                        .min_h(Size::Regular.height())
                        .child(
                            attn_ui::system::words(
                                place(state, &machines, session),
                                attn_ui::system::Type::Mono,
                                t.text_tertiary,
                            )
                            .key("asks.panel.terminal.place")
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                        )
                        .child(move_button(t)),
                )),
            None => match state.window.asks.panels.spawns.get(session) {
                Some(Spawn::Refused(why)) => sheet.fill(
                    col().w_full().grow(1.0).min_h(0.0).child(holding_keys(
                        Prose::empty(
                            "asks.panel.note",
                            format!("Could not open the terminal: {why}"),
                        )
                        .el(t),
                    )),
                ),
                Some(Spawn::Unsized(_) | Spawn::Starting) | None => {
                    let starting = session.clone();
                    let pane = col()
                        .key(format!("asks.panel.terminal.starting.{session}"))
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .on_layout_tx(move |state: &mut State, [_, _, w, h], tx: &mut Tx| {
                            start_sized(state, &starting, (w, h), scale, tx);
                        })
                        .child(Prose::empty("asks.panel.note", "Starting a shell…").el(t));
                    sheet
                        .drawing(holding_keys(pane).w_full().grow(1.0).min_h(0.0))
                        .footer(Block::custom(
                            "asks.panel.terminal.bar.block",
                            Inline::joined()
                                .key("asks.panel.terminal.bar")
                                .w_full()
                                .min_h(Size::Regular.height()),
                        ))
                }
            },
        },
        Reference::Seed(id) => sheet.fill(crate::garden::panel_body(
            ask,
            id,
            &crate::garden::TileReads::of(state),
            t,
        )),
        Reference::Markdown { host, path } => {
            let named = crate::files::brought_name(path).unwrap_or(path);
            match state
                .window
                .asks
                .panels
                .reads
                .get(&(host.clone(), path.clone()))
            {
                Some(Read::Text { text, revision }) => sheet.fill(markdown(
                    state,
                    &machines,
                    (ask, host.as_deref(), path),
                    (text, *revision),
                    t,
                )),
                Some(Read::Failed(why)) => sheet.push(
                    Prose::empty("asks.panel.note", format!("Could not read {named}: {why}"))
                        .build(t),
                ),
                None | Some(Read::Reading) => sheet
                    .push(Prose::empty("asks.panel.note", format!("Reading {named}…")).build(t)),
            }
        }
        Reference::Text(file) => sheet.drawing(
            holding_text_keys(
                tab_name(state, &machines, shown),
                crate::notebook::tile_body(
                    &state.notebook,
                    &state.facts,
                    (&state.drafts, &state.readings),
                    &file.tile(ask),
                    (
                        &crate::notebook::Keys::of(&state.keymap),
                        crate::notebook::agent::Shown::default(),
                    ),
                    state.window.now_ms,
                    t,
                ),
            )
            .w_full()
            .grow(1.0)
            .min_h(0.0),
        ),
        Reference::Web(_) => sheet.drawing(crate::browser::page_slot(PAGE.to_owned())),
        Reference::Artifact(_) => {
            let sheet = sheet.drawing(crate::browser::page_slot(PAGE.to_owned()));
            let sheet = match crate::artifact::comments::view(state, &PageId::Asks, t) {
                Some(comments) => sheet.footer(comments),
                None => sheet,
            };
            let sheet = match crate::artifact::bar::view(state, &PageId::Asks, t) {
                Some(bar) => sheet.footer(bar),
                None => sheet,
            };
            match wide(state) {
                true => sheet.top(question_strip(state, ask, t)),
                false => sheet,
            }
        }
        Reference::Video(recording) => sheet.drawing(
            crate::files::player::panel_body(state, ask, recording, t)
                .w_full()
                .grow(1.0)
                .min_h(0.0),
        ),
        Reference::Surface { id } => {
            let place = surface_place(ask, id);
            let sheet = sheet.drawing(
                holding_surface_keys(crate::surface::panel_body(state, &place, id, t))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0),
            );
            match wide(state) {
                true => sheet.top(question_strip(state, ask, t)),
                false => sheet,
            }
        }
        Reference::Screen(file) => {
            let body = crate::module::panel_body(state, &file.place(ask), &file.params(), t);
            let shown = holding_script_keys(tab_name(state, &machines, shown), body);
            sheet.drawing(shown.w_full().grow(1.0).min_h(0.0))
        }
    };
    let sheet = match shown {
        Reference::Terminal(_) => sheet,
        _ => sheet.footer(Block::custom(
            "asks.panel.bar.block",
            Inline::joined()
                .key("asks.panel.bar")
                .w_full()
                .justify_end()
                .child(move_button(t)),
        )),
    };
    Some(
        sheet
            .build(t)
            .role("region")
            .label("References")
            .border_sides([0.0, 0.0, 0.0, 1.0], t.border_subtle),
    )
}

fn move_button(t: &Tokens) -> El {
    El::from(
        Button::new("Move to desktop")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move_to_desktop)
            .build(t)
            .key(MOVE),
    )
}

fn question_strip(state: &State, ask: &str, t: &Tokens) -> El {
    let subject = (state.facts.asks.iter())
        .find(|a| a.id == ask)
        .map(|a| a.subject.clone())
        .unwrap_or_default();
    let back = (state.keymap)
        .binding(&crate::action::Action::TerminalToggleMaximize)
        .map(|binding| format!("{} shows the question", state.keymap.label(binding)));
    Inline::joined()
        .key(QUESTION_STRIP)
        .w_full()
        .min_h(Size::Regular.height())
        .child(
            attn_ui::system::words(subject, attn_ui::system::Type::Name, t.text_primary)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .children(super::proposals::holds_any(state, ask).then(|| {
            attn_ui::system::words(
                super::view::PROPOSED,
                attn_ui::system::Type::Small,
                t.warning,
            )
            .key(QUESTION_STRIP_PROPOSED)
        }))
        .children(back.map(|back| {
            attn_ui::system::words(back, attn_ui::system::Type::Small, t.text_secondary)
        }))
}

pub(crate) const QUESTION_STRIP: &str = "asks.panel.question";

pub(crate) const QUESTION_STRIP_PROPOSED: &str = "asks.panel.question.proposed";

fn place(state: &State, machines: &crate::machine::Machines, session: &str) -> String {
    (state.facts.sessions.iter())
        .find(|s| s.id == session)
        .map(|s| {
            format!(
                "{} · {}",
                machines.name(s.host.as_deref().filter(|h| !h.is_empty())),
                s.directory
            )
        })
        .unwrap_or_default()
}

fn holding_keys(shown: El) -> El {
    col()
        .key(TERMINAL)
        .role("group")
        .label("Terminal")
        .focusable(true)
        .no_focus_ring()
        .on_key(|state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            crate::keys::on_key(state, ev, tx) || !matches!(ev.key, rune::Key::Modifier { .. })
        })
        .on_press_within(take_keys)
        .child(shown)
}

pub(crate) const TERMINAL: &str = "asks.panel.terminal";

fn holding_surface_keys(shown: El) -> El {
    holding_script_keys("Surface".to_owned(), shown).on_key_preview(
        |state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            ev.key == rune::Key::Escape && step_out(state, tx)
        },
    )
}

fn holding_script_keys(name: String, shown: El) -> El {
    col()
        .key(SCRIPT_KEYS)
        .role("group")
        .label(name)
        .focusable(true)
        .no_focus_ring()
        .on_focus_change(|state: &mut State, _, tx: &mut Tx| go_inside_once_it_can(state, tx))
        .on_key(|state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            if super::view::panel_key(state, ev, tx) {
                return true;
            }
            if !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt)
                && let Some(place) = keys_place(state)
                && crate::scripts::enter(state, &place.tile, ev, tx)
            {
                return true;
            }
            if ev.key == rune::Key::Escape {
                hand_back(state, tx);
                return true;
            }
            go_inside_once_it_can(state, tx);
            !matches!(ev.key, rune::Key::Modifier { .. } | rune::Key::Tab)
        })
        .on_press_within(|state: &mut State, tx: &mut Tx| {
            give_script_keys(state, tx);
        })
        .child(shown)
}

pub(crate) const SCRIPT_KEYS: &str = "asks.panel.script";

fn holding_text_keys(name: String, shown: El) -> El {
    col()
        .key(TEXT)
        .role("group")
        .label(name)
        .focusable(true)
        .no_focus_ring()
        .on_focus_change(|state: &mut State, focused: bool, tx: &mut Tx| {
            if focused && let Some(tile) = shown_text(state) {
                crate::notebook::focus_text(state, &tile, tx);
            }
        })
        .on_key(|_: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
            matches!(ev.key, rune::Key::Text(_)) && !ev.mods.cmd && !ev.mods.ctrl
        })
        .child(shown)
}

pub(crate) const TEXT: &str = "asks.panel.text";

pub(crate) const MOVE: &str = "asks.panel.move";

fn show_tab(state: &mut State, at: usize, tx: &mut Tx) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    let Some(shown) = state.window.asks.panels.of(&ask).map(|p| p.shown) else {
        return;
    };
    step(state, at as isize - shown as isize, tx);
}

fn tab_name(state: &State, machines: &crate::machine::Machines, tab: &Reference) -> String {
    match tab {
        Reference::Seed(id) => crate::garden::seeds(state)
            .iter()
            .find(|s| s.id == *id)
            .map(|s| s.title.clone())
            .or_else(|| {
                crate::garden::reading(&state.window.garden, id)
                    .0
                    .map(|d| d.seed.title.clone())
            })
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| id.clone()),
        Reference::Terminal(session) => (state.facts.sessions.iter())
            .find(|s| s.id == *session)
            .map(|s| {
                let folder = s.directory.trim_end_matches('/');
                let folder = folder
                    .rsplit('/')
                    .next()
                    .filter(|f| !f.is_empty())
                    .unwrap_or("/");
                match machines.away(s.host.as_deref().filter(|h| !h.is_empty())) {
                    Some(machine) => format!("{folder} · {machine}"),
                    None => folder.to_owned(),
                }
            })
            .unwrap_or_else(|| "Terminal".to_owned()),
        Reference::Markdown { host, path }
        | Reference::Text(TextFile { host, path })
        | Reference::Video(Recording { host, path })
        | Reference::Screen(ScreenFile { host, path, .. }) => {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            match machines.away(host.as_deref()) {
                Some(machine) => format!("{name} · {machine}"),
                None => name,
            }
        }
        Reference::Artifact(id) => state.shared.artifact_name(id).unwrap_or_else(|| id.clone()),
        Reference::Surface { id } => {
            crate::surface::title_of(&state.facts, id).unwrap_or_else(|| id.clone())
        }
        Reference::Web(url) => {
            let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
            rest.split(['/', '?', '#'])
                .next()
                .unwrap_or(rest)
                .to_owned()
        }
    }
}

const VIEW: &str = "asks.panel.document";

fn markdown(
    state: &State,
    machines: &crate::machine::Machines,
    (ask, host, path): (&str, Option<&str>, &str),
    (text, revision): (&str, u64),
    t: &Tokens,
) -> El {
    let kept = state.readings.kept(VIEW);
    let document = links::Document {
        path: path.to_owned(),
        session: None,
        host: host.map(str::to_owned),
        away: machines.away(host),
        view: VIEW.into(),
        opens_seed: Some(open_seed),
        seed: None,
        part: None,
        ids: kept.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: None,
        from: From::Ask(ask.to_owned()),
    };
    let (padding, text_width) = crate::markdown::bare_fit(kept.width);
    let style = attn_ui::system::laid_out_as_set(
        crate::markdown::look(t),
        attn_ui::blocks::DOCUMENT,
        text_width,
        t,
    );
    let pictures = state.pictures.of(host);
    let version = (revision, kept.clone(), state.pictures.revision, *t);
    let key = "asks.panel.reading".to_owned();
    let reading = crate::markdown::memo_reading(key, &document, version, |document| {
        crate::markdown::reader(text, document.clone(), pictures, kept, None, style, t)
    });
    col()
        .key("asks.panel.gutter")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(|state: &mut State, [_, _, w, _], tx: &mut Tx| {
            state
                .readings
                .measured(VIEW, &crate::markdown::Shows::Panel, w, tx)
        })
        .child(
            crate::places::keeps_place(col(), VIEW)
                .scroll_anchor()
                .key(VIEW)
                .role("document")
                .label(path.to_owned())
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .items_center()
                .child(Surface::bare_document(reading, padding))
                .scroll_bar_styled(attn_ui::document_scroll_bar(t)),
        )
}
