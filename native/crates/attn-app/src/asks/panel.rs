//! The panel beside the question in the full-screen Asks: the seeds, markdown files and, on
//! macOS, web pages and artifacts an ask names, read without leaving the ask, and the terminals
//! its commands open, each in a tab.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use attn_client::{Facts, TileKey};
use attn_protocol::{
    AskAnswerArtifact, AsksViewShowMessage, DesktopShowSessionMessage, SessionPlacement,
    SpawnResultMessage, SpawnSessionMessage, TerminalBinding, TileDocumentReadMessage,
    TileDocumentReadResultMessage, UnregisterMessage,
};
use attn_ui::blocks::{
    Block, CountSide, Inline, MemberState, Place, Prose, Sheet, Shelf, ShelfEntry, ShelfMember,
    ShelfRow, Surface,
};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use attn_ui::{Tokens, glyph};
use rune::{El, ScrollSpec, Tx, col, memo};
use rune_kit::ScrollBar;

use crate::State;
use crate::markdown::links;

/// What a panel tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Reference {
    Seed(String),
    /// A markdown file on the machine `host` names, absent for the home's.
    Markdown {
        host: Option<String>,
        path: String,
    },
    /// An http or https page, shown in the panel's own web page.
    Web(String),
    /// An artifact in the state its link named, shown in the panel's own web page. One tab
    /// holds each artifact, whatever state it shows.
    Artifact {
        id: String,
        state: Option<String>,
    },
    /// A shell the ask holds, by its session.
    Terminal(String),
    /// A view file on the machine `host` names, drawn as a tile draws it, its questions left
    /// to the ask.
    View {
        host: Option<String>,
        path: String,
    },
}

/// One ask's panel: its tabs in the order they opened, and the one it shows.
#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) tabs: Vec<Reference>,
    pub(crate) shown: usize,
    /// The terminal it shows holds the keyboard, until the Asks chord hands it back.
    pub(crate) keys: bool,
    /// The shell each of the ask's commands opened, by the command's place among them.
    commands: HashMap<usize, String>,
    /// The version each artifact tab shows, by artifact, once its page has loaded one.
    pinned: HashMap<String, u32>,
    /// The version each artifact tab's page loaded at the artifact's latest address, before the
    /// tab pinned one.
    at_latest: HashMap<String, u32>,
    /// The version each artifact the person opened last showed, kept after its tab closes.
    seen: HashMap<String, u32>,
    /// The tabs, an artifact or a view, that hold the whole sheet, the question folded into a
    /// strip.
    wide: HashSet<Reference>,
    comments: HashMap<String, super::comments::Comments>,
}

impl Reference {
    /// Whether this tab and `other` are one tab: one artifact, or the same reference.
    fn same_tab(&self, other: &Reference) -> bool {
        match (self, other) {
            (Reference::Artifact { id, .. }, Reference::Artifact { id: other, .. }) => id == other,
            _ => self == other,
        }
    }

    /// The tab as the wide set keeps it: an artifact whatever state it shows.
    fn widens(&self) -> Option<Reference> {
        match self {
            Reference::Artifact { id, .. } => Some(Reference::Artifact {
                id: id.clone(),
                state: None,
            }),
            Reference::View { .. } => Some(self.clone()),
            Reference::Seed(_)
            | Reference::Markdown { .. }
            | Reference::Web(_)
            | Reference::Terminal(_) => None,
        }
    }
}

/// A shell spawned into an ask that no binding shows yet.
enum Spawn {
    /// Not asked for yet: its pane has not been laid out, so it has no size to start at.
    Unsized(Opening),
    Starting,
    Refused(String),
}

/// The command a shell not asked for yet will run.
struct Opening {
    ask: String,
    n: usize,
    text: String,
}

/// A markdown file's text as its machine last answered.
pub(crate) enum Read {
    Reading,
    Text { text: String, revision: u64 },
    Failed(String),
}

/// Every ask's panel, and the markdown their tabs read.
#[derive(Default)]
pub(crate) struct Panels {
    by_ask: HashMap<String, Panel>,
    reads: HashMap<(Option<String>, String), Read>,
    answers: u64,
    spawns: HashMap<String, Spawn>,
    /// The shells closed or moved out of their ask's panel, until no ask holds them.
    let_go: HashSet<String>,
    /// Shells whose tab closed while still starting, to unregister once their binding arrives.
    closing: HashSet<String>,
    drawing: Option<String>,
    /// How wide the tab strip stands, which its tabs fit.
    strip_px: Option<f32>,
    /// The words of the comment being written on the artifact on screen.
    pub(super) comment_words: rune::TextEdit,
    /// The view the home holds as the panel's, and where; a home the app connects to holds none.
    told_view: Option<(TileKey, Option<String>, String)>,
}

/// What `Panels::keep` asks the caller to follow up on.
pub(super) struct Keep {
    pub(super) left_terminal: bool,
    pub(super) unregister: Vec<String>,
}

impl Panels {
    pub(crate) fn of(&self, ask: &str) -> Option<&Panel> {
        self.by_ask.get(ask).filter(|p| !p.tabs.is_empty())
    }

    /// Forgets the panels of asks no longer listed, and what no tab reads any more, and keeps a
    /// tab for each shell a listed ask holds, so a restarted app shows them again.
    pub(super) fn keep(
        &mut self,
        listed: &[String],
        held: &[TerminalBinding],
        shown_ask: Option<&str>,
    ) -> Keep {
        self.by_ask.retain(|ask, _| listed.contains(ask));
        let kept = self.follow_terminals(listed, held, shown_ask);
        self.forget_unread();
        kept
    }

    fn follow_terminals(
        &mut self,
        listed: &[String],
        held: &[TerminalBinding],
        shown_ask: Option<&str>,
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
                | Reference::Web(_)
                | Reference::Artifact { .. }
                | Reference::View { .. } => true,
            });
            panel.shown = shown
                .and_then(|shown| panel.tabs.iter().position(|tab| *tab == shown))
                .unwrap_or_else(|| panel.shown.min(panel.tabs.len().saturating_sub(1)));
            if panel.keys
                && !matches!(
                    panel.shown(),
                    Some(Reference::Terminal(_) | Reference::View { .. })
                )
            {
                panel.keys = false;
                if shown_ask == Some(ask.as_str()) {
                    left_terminal = true;
                }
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
                | Reference::Web(_)
                | Reference::Artifact { .. }
                | Reference::Terminal(_)
                | Reference::View { .. } => None,
            })
            .collect();
        self.reads.retain(|file, _| read.contains(file));
    }

    /// Whether any panel has an artifact tab.
    pub(super) fn has_artifacts(&self) -> bool {
        (self.by_ask.values())
            .flat_map(|p| p.tabs.iter())
            .any(|tab| matches!(tab, Reference::Artifact { .. }))
    }

    /// The artifacts the panels' tabs show.
    pub(super) fn artifacts(&self) -> HashSet<String> {
        (self.by_ask.values())
            .flat_map(|p| p.tabs.iter())
            .filter_map(|tab| match tab {
                Reference::Artifact { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect()
    }
}

impl Panel {
    /// Drops what the panel kept for artifact and view tabs it no longer has.
    fn forget_closed_artifacts(&mut self) {
        let tabs = &self.tabs;
        let open = |id: &String| {
            tabs.iter()
                .any(|tab| matches!(tab, Reference::Artifact { id: shown, .. } if shown == id))
        };
        self.pinned.retain(|id, _| open(id));
        self.at_latest.retain(|id, _| open(id));
        let widened: HashSet<Reference> = tabs.iter().filter_map(Reference::widens).collect();
        self.wide.retain(|tab| widened.contains(tab));
        self.comments.retain(|id, _| open(id));
    }

    pub(crate) fn shown(&self) -> Option<&Reference> {
        self.tabs.get(self.shown)
    }
}

fn shown_ask(state: &State) -> Option<String> {
    super::is_open(state)
        .then(|| state.shown_ask().map(|(id, _)| id))
        .flatten()
}

/// The seed the panel of the ask on screen shows, which the garden then reads.
pub(crate) fn shown_seed(state: &State) -> Option<String> {
    let panels = &state.window.asks.panels;
    match panels.of(&shown_ask(state)?)?.shown()? {
        Reference::Seed(id) => Some(id.clone()),
        Reference::Markdown { .. }
        | Reference::Web(_)
        | Reference::Artifact { .. }
        | Reference::Terminal(_)
        | Reference::View { .. } => None,
    }
}

/// Whether a web page opens in the panel: while Asks is open, where the app runs pages.
pub(crate) fn shows_web(state: &State) -> bool {
    shown_ask(state).is_some() && crate::browser::hosts_pages()
}

/// Whether the panel of the ask on screen has a web or artifact tab, which keeps the panel's
/// page.
pub(crate) fn has_web(state: &State) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    (state.window.asks.panels.of(&ask)).is_some_and(|panel| {
        panel
            .tabs
            .iter()
            .any(|tab| matches!(tab, Reference::Web(_) | Reference::Artifact { .. }))
    })
}

/// The address the panel's page loads for the web or artifact tab the panel of the ask on
/// screen shows.
pub(crate) fn shown_web(state: &State) -> Option<String> {
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    match panel.shown()? {
        Reference::Web(url) => Some(url.clone()),
        Reference::Artifact { id, state: at } => Some(super::artifacts::page_url(
            id,
            panel.pinned.get(id).copied(),
            at.as_deref(),
        )),
        Reference::Seed(_)
        | Reference::Markdown { .. }
        | Reference::Terminal(_)
        | Reference::View { .. } => None,
    }
}

/// The artifact the panel of the ask on screen shows, with the version its page shows.
pub(super) fn shown_artifact(state: &State) -> Option<(String, Option<u32>)> {
    shown_artifact_of_ask(state).map(|(_, id, pinned)| (id, pinned))
}

/// The ask on screen, the artifact its panel shows and the version the artifact's page shows.
pub(super) fn shown_artifact_of_ask(state: &State) -> Option<(String, String, Option<u32>)> {
    let ask = shown_ask(state)?;
    let panel = state.window.asks.panels.of(&ask)?;
    match panel.shown()? {
        Reference::Artifact { id, .. } => {
            let pinned = panel.pinned.get(id).copied();
            Some((ask, id.clone(), pinned))
        }
        _ => None,
    }
}

/// The comments on the artifact the panel of the ask on screen shows, once it has any.
pub(super) fn shown_comments(state: &State) -> Option<&super::comments::Comments> {
    let (ask, id, _) = shown_artifact_of_ask(state)?;
    state.window.asks.panels.of(&ask)?.comments.get(&id)
}

/// The comments on the artifact the panel of the ask on screen shows.
pub(super) fn shown_comments_mut(state: &mut State) -> Option<&mut super::comments::Comments> {
    let (_, id, _) = shown_artifact_of_ask(state)?;
    let panel = shown_artifact_panel(state, &id)?;
    Some(panel.comments.entry(id).or_default())
}

/// The comments on artifact `id` that the panel of `ask` keeps.
pub(super) fn comments_of<'a>(
    state: &'a mut State,
    ask: &str,
    id: &str,
) -> Option<&'a mut super::comments::Comments> {
    state
        .window
        .asks
        .panels
        .by_ask
        .get_mut(ask)?
        .comments
        .get_mut(id)
}

/// Whether the panel of the ask on screen shows an artifact.
pub(crate) fn shows_artifact(state: &State) -> bool {
    shown_artifact(state).is_some()
}

/// Where the panel of `ask` draws the view at `path` on `host`: a place on no desktop, one
/// for each ask and file.
fn view_place(ask: &str, host: Option<&str>, path: &str) -> TileKey {
    let mut hasher = std::hash::DefaultHasher::new();
    (host, path).hash(&mut hasher);
    TileKey {
        desktop: attn_client::ASKS_DESKTOP.to_owned(),
        tile: format!("{ask}-{:x}", hasher.finish()),
    }
}

/// The view the panel of the ask on screen shows: its place, machine and path.
pub(crate) fn shown_view(state: &State) -> Option<(TileKey, Option<String>, String)> {
    let ask = shown_ask(state)?;
    let Reference::View { host, path } = state.window.asks.panels.of(&ask)?.shown()? else {
        return None;
    };
    Some((
        view_place(&ask, host.as_deref(), path),
        host.clone(),
        path.clone(),
    ))
}

/// The places the view tabs of every panel draw at, whose tile state the window keeps.
pub(crate) fn view_places(state: &State) -> Vec<TileKey> {
    (state.window.asks.panels.by_ask.iter())
        .flat_map(|(ask, panel)| panel.tabs.iter().map(move |tab| (ask, tab)))
        .filter_map(|(ask, tab)| match tab {
            Reference::View { host, path } => Some(view_place(ask, host.as_deref(), path)),
            _ => None,
        })
        .collect()
}

/// The ask whose panel draws a view at `place`.
pub(crate) fn ask_at(state: &State, place: &TileKey) -> Option<String> {
    (state.window.asks.panels.by_ask.iter()).find_map(|(ask, panel)| {
        let draws = |tab: &Reference| {
            matches!(tab, Reference::View { host, path } if view_place(ask, host.as_deref(), path) == *place)
        };
        panel.tabs.iter().any(draws).then(|| ask.clone())
    })
}

/// Tells the home which view the panel shows, once that changes or the app connects again, so
/// the home delivers it as it delivers a tile's.
pub(crate) fn follow_view(state: &mut State, tx: &mut Tx) {
    if keys_view(state).is_some() && tx.focused().is_none() {
        tx.focus(VIEW_KEYS, false);
    }
    let shown = shown_view(state);
    let panels = &mut state.window.asks.panels;
    if panels.told_view == shown {
        return;
    }
    let message = match &shown {
        Some((place, host, path)) => AsksViewShowMessage {
            desktop_id: Some(place.desktop.clone()),
            tile_id: Some(place.tile.clone()),
            host: host.clone(),
            path: Some(path.clone()),
            ..AsksViewShowMessage::new()
        },
        None => AsksViewShowMessage::new(),
    };
    if state.daemon.send(&message).is_ok() {
        state.window.asks.panels.told_view = shown;
    }
}

/// A home the app connects to again holds no view for the panel until it is told one.
pub(crate) fn reconnected(state: &mut State) {
    state.window.asks.panels.told_view = None;
}

/// The view the panel of the ask on screen shows while it holds the keyboard.
pub(crate) fn keys_view(state: &State) -> Option<TileKey> {
    if crate::shell::covered(state).asks {
        return None;
    }
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    panel
        .keys
        .then(|| shown_view(state).map(|(place, ..)| place))?
}

/// Gives the keyboard to the view the panel shows; false when it shows none.
pub(crate) fn give_view_keys(state: &mut State, tx: &mut Tx) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) else {
        return false;
    };
    if !matches!(panel.shown(), Some(Reference::View { .. })) {
        return false;
    }
    panel.keys = true;
    let script =
        (shown_view(state)).and_then(|(place, ..)| crate::view::scripted_key(state, &place));
    tx.focus(script.as_deref().unwrap_or(VIEW_KEYS), false);
    true
}

/// The panel's page loaded `url`, an artifact's address, at `version`: the artifact's tab
/// keeps showing that version, though the agent publishes another.
pub(crate) fn served(state: &mut State, url: &str, version: u32) {
    let Some(page) = super::artifacts::page(url) else {
        return;
    };
    if let Some(panel) = shown_artifact_panel(state, &page.id) {
        if page.version.is_none() {
            panel.at_latest.insert(page.id.clone(), version);
        }
        panel.seen.insert(page.id.clone(), version);
        panel.pinned.insert(page.id, version);
    }
}

/// Each artifact the person opened in the panel of `ask`, at the version it last showed, by id.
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

/// The ask on screen while its panel shows the artifact of `page`, a document's address, with
/// the version that document loaded.
pub(super) fn loaded(
    state: &State,
    page: &super::artifacts::Page,
) -> Option<(String, Option<u32>)> {
    let ask = shown_ask(state)?;
    let panel = state.window.asks.panels.of(&ask)?;
    let shows = matches!(panel.shown(), Some(Reference::Artifact { id, .. }) if *id == page.id);
    let version = (page.version).or_else(|| panel.at_latest.get(&page.id).copied());
    shows.then_some((ask, version))
}

/// The panel's page is at `url` now, an artifact's address its own script may change the state
/// of: the artifact's tab keeps that state.
pub(crate) fn located(state: &mut State, url: &str) {
    let Some(page) = super::artifacts::page(url) else {
        return;
    };
    let Some(panel) = shown_artifact_panel(state, &page.id) else {
        return;
    };
    if let Some(Reference::Artifact { state: at, .. }) = panel.tabs.get_mut(panel.shown) {
        *at = page.state;
    }
}

/// The panel of the ask on screen while it shows artifact `id`.
fn shown_artifact_panel<'a>(state: &'a mut State, id: &str) -> Option<&'a mut Panel> {
    let ask = shown_ask(state)?;
    let panel = state.window.asks.panels.by_ask.get_mut(&ask)?;
    matches!(panel.shown(), Some(Reference::Artifact { id: shown, .. }) if shown == id)
        .then_some(panel)
}

/// The later version of the artifact on screen that its agent published, which the panel
/// offers to load.
pub(crate) fn offered(state: &State) -> Option<u32> {
    let (id, pinned) = shown_artifact(state)?;
    let feed = state.window.asks.feeds.of(&id)?;
    let latest = feed.latest.filter(|_| !feed.withdrawn)?;
    (latest > pinned?).then_some(latest)
}

/// Loads the version the panel offers, keeping the artifact's state; false when it offers none.
pub(crate) fn load_offered(state: &mut State) -> bool {
    let (Some(version), Some((id, _))) = (offered(state), shown_artifact(state)) else {
        return false;
    };
    if let Some(panel) = shown_artifact_panel(state, &id) {
        panel.pinned.insert(id, version);
    }
    true
}

/// Whether the artifact or view tab on screen holds the whole sheet: the tab wide, the question
/// a strip.
pub(crate) fn wide(state: &State) -> bool {
    let Some(panel) = shown_ask(state).and_then(|ask| state.window.asks.panels.of(&ask)) else {
        return false;
    };
    (panel.shown().and_then(Reference::widens)).is_some_and(|tab| panel.wide.contains(&tab))
}

/// Gives the artifact or view on screen the whole sheet, or gives the question its column back;
/// whether the tab holds the sheet now.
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

/// The markdown the panel of the ask on screen shows: its machine, path and text.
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

/// Shows `reference` in the panel of the ask on screen, in its tab when one already holds it,
/// reading a markdown file again from its machine.
pub(crate) fn open(state: &mut State, reference: Reference, tx: &mut Tx) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    let panel = state.window.asks.panels.by_ask.entry(ask).or_default();
    let was_keys = panel.keys;
    let was_shown = panel.shown().cloned();
    panel.shown = match panel.tabs.iter().position(|tab| tab.same_tab(&reference)) {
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
        panel.keys = false;
        state.window.asks.take_keyboard = true;
    }
    match reference {
        Reference::Markdown { host, path } => read(state, host, path, tx),
        Reference::Seed(_) => crate::garden::follow(state, tx),
        Reference::Web(_) | Reference::Artifact { .. } | Reference::View { .. } => {}
        Reference::Terminal(_) => {
            if was_shown != Some(reference) {
                crate::follow_terminals(state, tx);
            }
        }
    }
    if left_terminal {
        super::follow(state, tx);
        crate::follow_terminals(state, tx);
    }
}

/// The terminal that runs shell `session`, by the binding its ask holds it with.
fn runtime_of<'f>(facts: &'f Facts, session: &str) -> Option<&'f str> {
    (facts.held_terminals.iter())
        .find(|b| b.session_id == session)
        .map(|b| b.terminal_id.as_str())
}

/// Runs command `n` of ask `ask_id` in a terminal the ask holds, which the home opens on the
/// machine and in the folder the command names, and gives that terminal the keyboard. A command
/// it already opened shows its terminal again and runs nothing.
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
    panel.keys = true;
    tx.focus(TERMINAL, false);
    let refused = (earlier.as_ref())
        .and_then(|session| panels.spawns.get(session))
        .is_some_and(|spawn| matches!(spawn, Spawn::Refused(_)));
    match opened {
        Some(at) if !refused => {
            panel.shown = at;
            crate::follow_terminals(state, tx);
            return;
        }
        Some(at) => {
            panel.tabs.remove(at);
            earlier.map(|session| panels.spawns.remove(&session));
        }
        None => {}
    }
    let session = uuid::Uuid::new_v4().to_string();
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

/// Asks the home for the shell of a command whose pane was just laid out `w`×`h` points, at the
/// grid that fits it, so the home types the command into a shell as wide as the panel shows it.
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

/// Puts the shell the home says still holds command n in place of the one the panel asked for,
/// since the home ran nothing.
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

/// The terminal the panel of the ask on screen shows while it holds the keyboard.
pub(crate) fn keys_terminal(state: &State) -> Option<String> {
    if crate::shell::covered(state).asks {
        return None;
    }
    let panel = state.window.asks.panels.of(&shown_ask(state)?)?;
    let Reference::Terminal(session) = panel.shown().filter(|_| panel.keys)? else {
        return None;
    };
    runtime_of(&state.facts, session).map(str::to_owned)
}

/// Gives the keyboard to the terminal the panel shows, as a press in it does.
fn take_keys(state: &mut State, tx: &mut Tx) {
    let Some(ask) = shown_ask(state) else {
        return;
    };
    if let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) {
        panel.keys = true;
        tx.focus(TERMINAL, false);
        crate::follow_terminals(state, tx);
    }
}

/// The person moved the keyboard into the question, so the panel's terminal no longer holds it.
pub(crate) fn let_keys_go(state: &mut State) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    if let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) {
        return std::mem::take(&mut panel.keys);
    }
    false
}

/// The panel's terminal gives the keyboard back to the question; false when it did not hold it.
pub(crate) fn hand_back(state: &mut State, tx: &mut Tx) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) else {
        return false;
    };
    if !std::mem::take(&mut panel.keys) {
        return false;
    }
    state.window.asks.take_keyboard = true;
    super::follow(state, tx);
    crate::follow_terminals(state, tx);
    true
}

/// Attaches the shells of the ask Asks now shows and lets go of the ones it showed before,
/// once the shown ask changes or Asks opens or closes.
pub(crate) fn follow_drawn(state: &mut State, tx: &mut Tx) -> bool {
    let shown = shown_ask(state);
    if state.window.asks.panels.drawing != shown {
        state.window.asks.panels.drawing = shown;
        crate::follow_terminals(state, tx);
        return true;
    }
    false
}

/// The terminals the ask on screen holds, which the window keeps attached while Asks shows it.
pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f Facts,
) -> Vec<crate::terminal::Drawn<'f>> {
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

/// Whether a command still runs in a terminal `ask` holds, which sending the answer stops.
pub(crate) fn runs_command(state: &State, ask: &str) -> bool {
    (state.facts.held_terminals.iter())
        .filter(|b| b.ask_id.as_deref() == Some(ask))
        .any(|b| state.terminals.runs_command(&b.terminal_id))
}

/// Lets go of the shell the panel of the ask on screen shows, so its tab goes at once: the
/// ask's binding to it ends once the daemon closes it or a tile takes it.
fn let_go_shown(state: &mut State) -> Option<(String, Option<Spawn>)> {
    let ask = shown_ask(state)?;
    let panels = &mut state.window.asks.panels;
    let panel = panels.by_ask.get_mut(&ask)?;
    let Some(Reference::Terminal(session)) = panel.shown().cloned() else {
        return None;
    };
    panel.tabs.remove(panel.shown);
    panel.shown = panel.shown.min(panel.tabs.len().saturating_sub(1));
    panel.keys = false;
    let spawn = panels.spawns.remove(&session);
    if !matches!(spawn, Some(Spawn::Refused(_) | Spawn::Unsized(_))) {
        panels.let_go.insert(session.clone());
    }
    state.window.asks.take_keyboard = true;
    Some((session, spawn))
}

/// Moves the shell the panel shows to a tile beside the asking agent's, or on the current
/// desktop, where it outlives the ask.
pub(crate) fn move_to_desktop(state: &mut State, tx: &mut Tx) {
    let Some((session, _)) = let_go_shown(state) else {
        return;
    };
    super::follow(state, tx);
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

/// Opens seed `id` in the panel, as a link to it in the panel's own pages does.
pub(crate) fn open_seed(state: &mut State, id: &str, tx: &mut Tx) {
    open(state, Reference::Seed(id.to_owned()), tx);
}

fn read(state: &mut State, host: Option<String>, path: String, tx: &mut Tx) {
    let file = (host.clone(), path.clone());
    let reads = &mut state.window.asks.panels.reads;
    if !matches!(reads.get(&file), Some(Read::Text { .. })) {
        reads.insert(file.clone(), Read::Reading);
    }
    state.ask(
        |id| TileDocumentReadMessage {
            host,
            path,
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

/// Moves the panel of the ask on screen `by` tabs, around its ends; false when it has none.
pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_ask(state) else {
        return false;
    };
    let Some(panel) = state.window.asks.panels.by_ask.get_mut(&ask) else {
        return false;
    };
    let count = panel.tabs.len() as isize;
    if count == 0 {
        return false;
    }
    let was_keys = panel.keys;
    let before = panel.shown;
    panel.shown = (panel.shown as isize + by).rem_euclid(count) as usize;
    let after = panel.shown;
    let shown = panel.shown().cloned();
    let left_terminal = was_keys && !matches!(shown, Some(Reference::Terminal(_)));
    if left_terminal {
        panel.keys = false;
        state.window.asks.take_keyboard = true;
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
        super::follow(state, tx);
        crate::follow_terminals(state, tx);
    }
    true
}

/// Closes the tab the panel of the ask on screen shows, showing the one after it, and ends the
/// shell a terminal tab shows; false when it has none.
pub(crate) fn close_tab(state: &mut State, tx: &mut Tx) -> bool {
    if let Some((session, spawn)) = let_go_shown(state) {
        let starting = matches!(spawn, Some(Spawn::Starting));
        let unopened = matches!(spawn, Some(Spawn::Refused(_) | Spawn::Unsized(_)));
        if starting {
            state.window.asks.panels.closing.insert(session.clone());
        }
        super::follow(state, tx);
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
    let left_view = std::mem::take(&mut panel.keys);
    panels.forget_unread();
    crate::garden::follow(state, tx);
    if left_view {
        state.window.asks.take_keyboard = true;
        super::follow(state, tx);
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

/// The panel's tabs drawn as the desktop's shelf draws its entries: the tab shown as the current
/// entry in the frame, the others beside it, and those the strip has no room for folded into a
/// count at their end.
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
                .on_press_tx(move |state: &mut State, tx: &mut Tx| show_tab(state, at, tx))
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
            drawn.on_press_tx(move |state: &mut State, tx: &mut Tx| show_tab(state, at, tx))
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
        Reference::Web(_) | Reference::Artifact { .. } => &attn_ui::icon::BROWSER,
        Reference::Terminal(_) => &attn_ui::icon::TERMINAL,
        Reference::View { .. } => &attn_ui::icon::MARKDOWN,
    }
}

/// A terminal tab works while a command runs in its shell; other tabs have no state.
fn state_of(state: &State, tab: &Reference) -> Option<MemberState> {
    let Reference::Terminal(session) = tab else {
        return None;
    };
    let runtime = runtime_of(&state.facts, session)?;
    (state.terminals.runs_command(runtime)).then_some(MemberState::Working)
}

/// The panel of `ask`, or none while it has no tab open.
pub(crate) fn view(
    state: &State,
    ask: &str,
    (scale, reduced): (f32, bool),
    t: &Tokens,
) -> Option<El> {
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
    .on_press_tx(|state: &mut State, tx: &mut Tx| {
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
                        panel.keys,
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
                        .child(El::from(
                            Button::new("Move to desktop")
                                .size(Size::Compact)
                                .look(Look::Quiet)
                                .on_press_tx(move_to_desktop)
                                .build(t)
                                .key(MOVE),
                        )),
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
            id,
            &crate::garden::TileReads::of(state),
            t,
        )),
        Reference::Markdown { host, path } => {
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
                    host.as_deref(),
                    path,
                    (text, *revision),
                    t,
                )),
                Some(Read::Failed(why)) => sheet.push(
                    Prose::empty("asks.panel.note", format!("Could not read {path}: {why}"))
                        .build(t),
                ),
                None | Some(Read::Reading) => {
                    sheet.push(Prose::empty("asks.panel.note", format!("Reading {path}…")).build(t))
                }
            }
        }
        Reference::Web(_) => sheet.drawing(crate::browser::page_slot(PAGE.to_owned())),
        Reference::View { host, path } => {
            let place = view_place(ask, host.as_deref(), path);
            let content = state.facts.tile_contents.get(&place);
            let sheet =
                match content.map(|c| (c, c.message.view.as_ref(), c.message.error.as_ref())) {
                    Some((_, _, Some(why))) => sheet.push(
                        Prose::empty("asks.panel.note", format!("Could not read {path}: {why}"))
                            .build(t),
                    ),
                    Some((content, Some(view), None)) => sheet.drawing(
                        holding_view_keys(crate::view::body(
                            (&place.tile, panel.keys, &tab_name(state, &machines, shown)),
                            (None, None),
                            (content, view),
                            crate::machine::Machines::of(&state.facts),
                            (&state.views, &state.pictures),
                            (state.window.now_ms, state.window.follow_next_turn, reduced),
                            t,
                        ))
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0),
                    ),
                    Some((content, None, None)) => sheet.fill(markdown(
                        state,
                        &machines,
                        host.as_deref(),
                        path,
                        (&content.message.content, content.revision),
                        t,
                    )),
                    None => sheet
                        .push(Prose::empty("asks.panel.note", format!("Reading {path}…")).build(t)),
                };
            match wide(state) {
                true => sheet.top(question_strip(state, ask, t)),
                false => sheet,
            }
        }
        Reference::Artifact { id, .. } => {
            let sheet = sheet.drawing(crate::browser::page_slot(PAGE.to_owned()));
            let sheet = match super::comments::view(state, t) {
                Some(comments) => sheet.footer(comments),
                None => sheet,
            };
            let sheet = match artifact_bar(state, id, t) {
                Some(bar) => sheet.footer(bar),
                None => sheet,
            };
            match wide(state) {
                true => sheet.top(question_strip(state, ask, t)),
                false => sheet,
            }
        }
    };
    Some(
        sheet
            .build(t)
            .role("region")
            .label("References")
            .border_sides([0.0, 0.0, 0.0, 1.0], t.border_subtle),
    )
}

/// What the artifact tab says under its page: that its agent withdrew it, or the later version
/// the agent published, with the button that loads it.
fn artifact_bar(state: &State, id: &str, t: &Tokens) -> Option<Block> {
    let key_of = |action: &crate::action::Action| {
        (state.keymap.binding(action)).map(|binding| state.keymap.label(binding))
    };
    let said = |words: String, key: &str| {
        attn_ui::system::words(words, attn_ui::system::Type::Body, t.text_secondary)
            .key(key.to_owned())
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    };
    let bar = Inline::joined()
        .key("asks.panel.artifact.bar")
        .w_full()
        .min_h(Size::Regular.height());
    if state.window.asks.feeds.of(id).is_some_and(|f| f.withdrawn) {
        let words = "This artifact was withdrawn.".to_owned();
        let bar = bar.child(said(words, "asks.panel.artifact.withdrawn"));
        return Some(Block::custom("asks.panel.artifact.block", bar));
    }
    let shown = shown_artifact(state).and_then(|(_, pinned)| pinned);
    let newer = offered(state).zip(shown).map(|(version, shown)| {
        let load = match key_of(&crate::action::Action::SessionRefreshPrs) {
            Some(key) => format!("New version {version}  {key}"),
            None => format!("New version {version}"),
        };
        let words = format!("The agent published version {version}; this is version {shown}.");
        let button = Button::new(load)
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press_tx(|state: &mut State, _: &mut Tx| {
                load_offered(state);
            })
            .build(t)
            .key(LOAD_VERSION);
        (words, El::from(button))
    });
    let comment = (super::comments::offered(state) && !super::comments::on(state)).then(|| {
        let label = match super::comments::key_label(state) {
            Some(key) => format!("Comment  {key}"),
            None => "Comment".to_owned(),
        };
        El::from(
            Button::new(label)
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    super::comments::toggle(state, tx);
                })
                .build(t)
                .key(super::comments::COMMENT),
        )
    });
    if newer.is_none() && comment.is_none() {
        return None;
    }
    let (words, load) = newer.unzip();
    let bar = bar
        .child(said(words.unwrap_or_default(), "asks.panel.artifact.said"))
        .children(load)
        .children(comment);
    Some(Block::custom("asks.panel.artifact.block", bar))
}

pub(crate) const LOAD_VERSION: &str = "asks.panel.artifact.load";

/// The question folded into one line over the artifact that holds the whole sheet, with the key
/// that unfolds it.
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

/// Where the shell `session` runs: its machine and folder.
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

/// The element that holds the keyboard for the panel's terminal. The Asks sheet keeps focus
/// inside itself, so the shell takes the keyboard by being focused, from its first frame on.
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

/// The element that holds the keyboard for the panel's view. Asks takes its own chords first;
/// every other key goes to the view, and none on to the sheet behind it.
fn holding_view_keys(shown: El) -> El {
    col()
        .key(VIEW_KEYS)
        .role("group")
        .label("View")
        .focusable(true)
        .no_focus_ring()
        .on_key_preview(|state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            if ev.key != rune::Key::Escape || !crate::view::leave_script(state) {
                return false;
            }
            tx.focus(VIEW_KEYS, false);
            true
        })
        .on_key(|state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            if super::view::panel_key(state, ev, tx) {
                return true;
            }
            if let Some(place) = keys_view(state)
                && crate::view::take_key(state, &place, ev, tx)
            {
                return true;
            }
            if ev.key == rune::Key::Escape {
                hand_back(state, tx);
                return true;
            }
            !matches!(ev.key, rune::Key::Modifier { .. })
        })
        .on_press_within(|state: &mut State, tx: &mut Tx| {
            give_view_keys(state, tx);
        })
        .child(shown)
}

pub(crate) const VIEW_KEYS: &str = "asks.panel.view";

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
        Reference::Markdown { host, path } | Reference::View { host, path } => {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            match machines.away(host.as_deref()) {
                Some(machine) => format!("{name} · {machine}"),
                None => name,
            }
        }
        Reference::Artifact { id, .. } => (state.window.asks.feeds.of(id))
            .and_then(|feed| feed.name.clone())
            .unwrap_or_else(|| id.clone()),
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
    host: Option<&str>,
    path: &str,
    (text, revision): (&str, u64),
    t: &Tokens,
) -> El {
    let kept = state.readings.kept(VIEW);
    let document = links::Document {
        path: path.to_owned(),
        session: None,
        away: links::Away::of(machines, host),
        view: VIEW.into(),
        opens_seed: Some(open_seed),
        seed: None,
        part: None,
        ids: kept.ids.clone(),
        placed: Vec::new(),
        notebook_root: None,
    };
    let (padding, text_width) = crate::markdown::card_fit(kept.width, f32::INFINITY);
    let style = attn_ui::system::laid_out(
        crate::markdown::look(t),
        Some(crate::markdown::PROSE_MEASURE),
        text_width,
    );
    let pictures = state.pictures.of(host);
    let version = (revision, kept.clone(), state.pictures.revision, *t);
    let reading = memo("asks.panel.reading", version, || {
        crate::markdown::reader(text, document, pictures, kept, None, style, t)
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
            col()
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
