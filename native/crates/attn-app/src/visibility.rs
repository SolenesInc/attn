use attn_client::{Desktop, Facts};
use rune::Tx;

use crate::State;
use crate::shell::{Layer, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Covered {
    pub(crate) tiles: bool,
    pub(crate) asks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerCover {
    None,
    Desktop,
    Modal,
    Fullscreen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalVisibilityKey {
    window_visible: bool,
    window_held: bool,
    desktop_id: Option<String>,
    drawn_tiles: Vec<String>,
}

impl TerminalVisibilityKey {
    pub(crate) fn from_visibility(vis: &SurfaceVisibility) -> Self {
        Self {
            window_visible: vis.window_visible,
            window_held: vis.window_held,
            desktop_id: vis.desktop_id.clone(),
            drawn_tiles: vis.drawn_tiles.clone(),
        }
    }

    pub(crate) fn drew(&self, desktop: Option<&str>, leaf: &str) -> bool {
        self.window_visible
            && !self.window_held
            && self.desktop_id.as_deref() == desktop
            && self.drawn_tiles.iter().any(|drawn| drawn == leaf)
    }

    pub(crate) fn matches(&self, vis: &SurfaceVisibility) -> bool {
        self.window_visible == vis.window_visible
            && self.window_held == vis.window_held
            && self.desktop_id == vis.desktop_id
            && self.drawn_tiles == vis.drawn_tiles
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneVisibilityKey {
    window_visible: bool,
    tiles_obscured: bool,
    desktop_id: Option<String>,
    body_leaves: Vec<String>,
}

impl PaneVisibilityKey {
    pub(crate) fn from_visibility(vis: &SurfaceVisibility) -> Self {
        Self {
            window_visible: vis.window_visible,
            tiles_obscured: vis.tiles_obscured,
            desktop_id: vis.desktop_id.clone(),
            body_leaves: vis.body_leaves.clone(),
        }
    }

    pub(crate) fn matches(&self, vis: &SurfaceVisibility) -> bool {
        self.window_visible == vis.window_visible
            && self.tiles_obscured == vis.tiles_obscured
            && self.desktop_id == vis.desktop_id
            && self.body_leaves == vis.body_leaves
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceVisibility {
    pub(crate) window_visible: bool,
    pub(crate) window_held: bool,
    pub(crate) tiles_obscured: bool,
    pub(crate) has_area: bool,
    pub(crate) desktop_id: Option<String>,
    pub(crate) screen_leaves: Vec<String>,
    pub(crate) body_leaves: Vec<String>,
    pub(crate) drawn_tiles: Vec<String>,
    pub(crate) unseen_leaves: Vec<String>,
    /// The tile that shows an ask of its agent instead of the agent.
    pub(crate) ask_leaf: Option<String>,
}

impl SurfaceVisibility {
    pub(crate) fn of(state: &State, tx: &Tx) -> Self {
        Self::compute(state, tx.window_visible())
    }

    pub(crate) fn layout(state: &State) -> Self {
        Self::compute(state, true)
    }

    pub(crate) fn seen_by_the_person(&self) -> Self {
        let mut seen = self.clone();
        for leaf in std::mem::take(&mut seen.unseen_leaves) {
            seen.body_leaves.retain(|shown| *shown != leaf);
            seen.drawn_tiles.retain(|drawn| *drawn != leaf);
        }
        seen
    }

    fn compute(state: &State, window_visible: bool) -> Self {
        let held = window_held(state);
        let obscured = tiles_obscured(state);
        let (desktop_id, has_area, screen_leaves, mut body_leaves, mut drawn_tiles) =
            visible_leaves(state, window_visible, held, obscured);
        let ask_leaf = leaf_of_the_ask(state, desktop_id.as_deref(), &drawn_tiles);
        for shown in [&mut body_leaves, &mut drawn_tiles] {
            shown.retain(|leaf| Some(leaf) != ask_leaf.as_ref());
        }
        let unseen_leaves = if window_visible && !obscured {
            asked_for_out_of_view(state, desktop_id.as_deref(), &body_leaves)
        } else {
            Vec::new()
        };
        body_leaves.extend(unseen_leaves.iter().cloned());
        drawn_tiles.extend(unseen_leaves.iter().cloned());
        Self {
            window_visible,
            window_held: held,
            tiles_obscured: obscured,
            has_area,
            desktop_id,
            screen_leaves,
            body_leaves,
            drawn_tiles,
            unseen_leaves,
            ask_leaf,
        }
    }

    pub(crate) fn desktop<'f>(&self, facts: &'f Facts) -> Option<&'f Desktop> {
        let id = self.desktop_id.as_deref()?;
        facts.desktops.iter().find(|d| d.id == id)
    }

    pub(crate) fn screen<'f>(&self, facts: &'f Facts) -> Option<(&'f Desktop, &[String])> {
        let desktop = self.desktop(facts)?;
        Some((desktop, &self.screen_leaves))
    }

    pub(crate) fn bodies<'f>(&self, facts: &'f Facts) -> Option<(&'f Desktop, &[String])> {
        if !self.window_visible || self.tiles_obscured {
            return None;
        }
        let desktop = self.desktop(facts)?;
        Some((desktop, &self.body_leaves))
    }

    pub(crate) fn shows_tile_kind(&self, facts: &Facts, kind: &str) -> bool {
        if !self.has_area || self.body_leaves.is_empty() {
            return false;
        }
        let Some((desktop, leaves)) = self.bodies(facts) else {
            return false;
        };
        desktop.leaves().into_iter().any(|leaf| {
            leaves.contains(&leaf.id) && leaf.tile().is_some_and(|(tile, _)| tile == kind)
        })
    }

    pub(crate) fn has_drawn_tile_kind(&self, facts: &Facts, kind: &str) -> bool {
        self.has_any_drawn_tile_kind(facts, &[kind])
    }

    pub(crate) fn has_any_drawn_tile_kind(&self, facts: &Facts, kinds: &[&str]) -> bool {
        if !self.window_visible || self.window_held || self.drawn_tiles.is_empty() {
            return false;
        }
        let Some(desktop) = self.desktop(facts) else {
            return false;
        };
        desktop.leaves().into_iter().any(|leaf| {
            self.drawn_tiles.contains(&leaf.id)
                && leaf.tile().is_some_and(|(tile, _)| kinds.contains(&tile))
        })
    }

    pub(crate) fn pop_out_tile_kind<'f>(&self, state: &State, facts: &'f Facts) -> Option<&'f str> {
        let tile = state.window.tile.as_ref().filter(|t| !t.leaf.is_empty())?;
        let desktop = facts.desktops.iter().find(|d| d.id == tile.desktop)?;
        desktop
            .leaves()
            .into_iter()
            .find(|leaf| leaf.id == tile.leaf)
            .and_then(|leaf| leaf.tile().map(|(kind, _)| kind))
    }

    pub(crate) fn drawn_terminal_tiles<'f>(&self, facts: &'f Facts) -> Vec<&'f attn_client::Pane> {
        if self.window_held {
            return Vec::new();
        }
        let Some(desktop) = self.desktop(facts) else {
            return Vec::new();
        };
        self.drawn_tiles
            .iter()
            .filter_map(|tile| desktop.panes.iter().find(|pane| pane.pane_id == *tile))
            .collect()
    }

    pub(crate) fn visible_panes<'f>(&self, facts: &'f Facts) -> Vec<&'f attn_client::Pane> {
        let Some((desktop, leaves)) = self.bodies(facts) else {
            return Vec::new();
        };
        leaves
            .iter()
            .filter_map(|leaf| desktop.panes.iter().find(|pane| pane.pane_id == *leaf))
            .collect()
    }

    pub(crate) fn on_screen_sessions(&self, facts: &Facts) -> Vec<attn_protocol::SessionID> {
        let Some((desktop, leaves)) = self.screen(facts) else {
            return Vec::new();
        };
        desktop
            .panes
            .iter()
            .filter(|p| leaves.contains(&p.pane_id))
            .map(|p| attn_protocol::SessionID::new(&p.session_id))
            .collect()
    }

    pub(crate) fn on_screen_tile(&self, facts: &Facts, session: &str) -> Option<String> {
        let (desktop, leaves) = self.screen(facts)?;
        desktop
            .panes
            .iter()
            .find(|p| p.session_id == session && leaves.contains(&p.pane_id))
            .map(|pane| format!("tile.{}", pane.pane_id))
    }
}

pub(crate) fn window_held(state: &State) -> bool {
    state.window.tile.is_none()
        && (crate::crew::is_open(state)
            || crate::garden::mode(state) == crate::garden::Mode::Full
            || matches!(
                state.window.layer(),
                Some(Layer::Ledger | Layer::Notebook | Layer::Asks)
            ))
}

pub(crate) fn tiles_obscured(state: &State) -> bool {
    state.window.tile.is_none()
        && (window_held(state)
            || matches!(
                state.window.layer(),
                Some(Layer::Overview | Layer::Settings)
            ))
}

pub(crate) fn title_bar_covered(state: &State) -> bool {
    !matches!(
        state.window.layer(),
        None | Some(Layer::Notifications | Layer::Overview | Layer::Arrange)
    ) || crate::garden::mode(state) == crate::garden::Mode::Full
}

pub(crate) fn callout_blocked(state: &State) -> bool {
    state.window.layer().is_some()
}

pub(crate) fn tiles_show(state: &State, window_visible: bool) -> bool {
    window_visible && !tiles_obscured(state)
}

pub(crate) fn covered(state: &State, tx: &Tx) -> Covered {
    covered_with(state, tx.window_visible())
}

/// What a page that the system draws over the window has something of attn's over it.
pub(crate) fn pages_covered(state: &State, tx: &Tx) -> Covered {
    let covered = covered(state, tx);
    let is_filled = state.window.filled.is_some();
    Covered {
        tiles: covered.tiles || is_filled,
        asks: covered.asks || is_filled,
    }
}

pub(crate) fn covered_layout(state: &State) -> Covered {
    covered_with(state, true)
}

pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f Facts,
    vis: &SurfaceVisibility,
) -> Vec<crate::terminal::Drawn<'f>> {
    let window = &state.window;
    let mut visible = vis.drawn_terminal_tiles(facts);
    let fading = window.ephemeral.fading_terminal.as_ref();
    visible.extend(
        vis.desktop(facts)
            .zip(fading.filter(|_| !vis.window_held))
            .and_then(|(desktop, fading)| desktop.panes.iter().find(|p| p.pane_id == fading.leaf)),
    );
    let keyboard = (!vis.window_held && vis.desktop_id.is_some())
        .then(|| window.keyboard_pane(facts))
        .flatten()
        .filter(|pane| crate::asks::tile::ask_of(state, &pane.session_id).is_none())
        .filter(|pane| {
            let popped = window.tile.is_none()
                && window
                    .keyboard
                    .as_ref()
                    .is_some_and(|h| crate::desktop::is_popped(state, &h.desktop, &h.pane));
            !popped && !visible.iter().any(|shown| std::ptr::eq(*shown, *pane))
        });
    let mut drawn: Vec<crate::terminal::Drawn<'f>> = visible
        .into_iter()
        .chain(keyboard)
        .filter_map(|pane| {
            let runtime = crate::desktop::kept_terminal(facts, pane)?;
            Some(crate::terminal::Drawn {
                runtime,
                session: &pane.session_id,
                kind: "agent",
            })
        })
        .collect();
    drawn.extend(crate::asks::panel::drawn_terminals(state, facts, vis));
    drawn.extend(crate::held_shell::drawn_terminals(state, facts, vis));
    drawn
}

fn covered_with(state: &State, window_visible: bool) -> Covered {
    if !window_visible {
        return Covered {
            tiles: true,
            asks: true,
        };
    }
    if state.window.tile.is_some() {
        let tiles = state.window.ephemeral.focus.has_pop_out_covering_overlay()
            || layer_cover(state) != LayerCover::None
            || crate::module::has_popover(state);
        return Covered { tiles, asks: tiles };
    }
    let garden_full = crate::garden::mode(state) == crate::garden::Mode::Full;
    let asks_open = crate::asks::is_open(state);
    let layer = layer_cover(state);
    let module_popover = crate::module::has_popover(state);
    let over_tiles = layer_over_asks(state)
        || state.window.ephemeral.focus.has_covering_overlay()
        || pointer_visual_over_tiles(state)
        || module_popover;
    let over_asks = asks_covered_by_attn(state) || module_popover;
    let tiles = over_tiles || garden_full || asks_open || layer == LayerCover::Desktop;
    let in_a_tile = !asks_open && crate::asks::tile::session(state).is_some();
    Covered {
        tiles,
        asks: over_asks || (in_a_tile && tiles),
    }
}

pub(crate) fn asks_covered_by_attn(state: &State) -> bool {
    layer_over_asks(state)
        || state.window.ephemeral.focus.has_asks_covering_overlay()
        || pointer_visual_over_tiles(state)
}

fn layer_over_asks(state: &State) -> bool {
    match layer_cover(state) {
        LayerCover::Modal => true,
        LayerCover::Fullscreen => !crate::asks::is_open(state),
        LayerCover::Desktop | LayerCover::None => false,
    }
}

/// Whether a module's screen that fills the window covers the ask it is beside, which then hears no
/// key.
pub(crate) fn ask_is_filled_over(state: &State) -> bool {
    crate::module::fill::fills_from_an_ask(state)
}

/// Whether what fills the window from a tile, or from beside an ask, may go on. Overview and Arrange
/// work on the tiles below it, so they end what a tile fills.
pub(crate) fn may_go_on_filling(state: &State, is_beside_an_ask: bool) -> bool {
    is_beside_an_ask || state.window.layer().is_none() || layer_cover(state) == LayerCover::Modal
}

fn layer_cover(state: &State) -> LayerCover {
    let window = &state.window;
    match window.layer() {
        Some(Layer::Ledger | Layer::Notebook | Layer::Asks) => LayerCover::Fullscreen,
        Some(Layer::Overview) => LayerCover::Desktop,
        Some(Layer::Palette(Palette::Search | Palette::Files))
        | Some(Layer::Notifications)
        | Some(Layer::Settings)
        | Some(Layer::Shortcuts)
        | Some(Layer::ShortcutEditor)
        | Some(Layer::ProfileSwitcher)
        | Some(Layer::WhatsNew)
        | Some(Layer::DiagnosticReport) => LayerCover::Modal,
        Some(Layer::NewSession) => bool_modal(window.launching.dialog.is_some()),
        Some(Layer::CloseDesktop) => bool_modal(window.closing_desktop.is_some()),
        Some(Layer::RemoveBot) => bool_modal(window.ephemeral.removing_bot.is_some()),
        Some(Layer::SharedCodex) => bool_modal(crate::harness::codex::is_confirming(state)),
        Some(Layer::BannerDetails(band, shown)) => {
            bool_modal(crate::shell::banner_details_shown(state, band, shown))
        }
        Some(Layer::Crew | Layer::Arrange) | None => LayerCover::None,
    }
}

fn bool_modal(open: bool) -> LayerCover {
    if open {
        LayerCover::Modal
    } else {
        LayerCover::None
    }
}

fn pointer_visual_over_tiles(state: &State) -> bool {
    let desk = &state.window.desk;
    desk.width_control.frame
        || desk.width_control.control
        || desk.width_label.is_some()
        || desk.drag.as_ref().is_some_and(|d| d.active)
}

/// The tiles of `desktop` that an agent's shot or press waits on, outside those `in_view`.
fn asked_for_out_of_view(state: &State, desktop: Option<&str>, in_view: &[String]) -> Vec<String> {
    let Some(desktop) = desktop else {
        return Vec::new();
    };
    let mut asked: Vec<String> = Vec::new();
    for tile in state.window.tile_requests.tiles_on(desktop) {
        if !in_view.iter().chain(&asked).any(|shown| shown == tile) {
            asked.push(tile.to_owned());
        }
    }
    asked
}

fn leaf_of_the_ask(state: &State, desktop: Option<&str>, drawn: &[String]) -> Option<String> {
    let session = crate::asks::tile::session(state)?;
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| Some(d.id.as_str()) == desktop)?;
    let pane = desktop
        .panes
        .iter()
        .find(|p| p.session_id == session.as_str())?;
    drawn.contains(&pane.pane_id).then(|| pane.pane_id.clone())
}

fn visible_leaves(
    state: &State,
    window_visible: bool,
    held: bool,
    obscured: bool,
) -> (Option<String>, bool, Vec<String>, Vec<String>, Vec<String>) {
    if let Some(tile) = &state.window.tile {
        if tile.leaf.is_empty() {
            return (None, true, Vec::new(), Vec::new(), Vec::new());
        }
        let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == tile.desktop) else {
            return (None, true, Vec::new(), Vec::new(), Vec::new());
        };
        let popped = crate::desktop::is_popped(state, &tile.desktop, &tile.leaf);
        let screen: Vec<String> = popped.then(|| tile.leaf.clone()).into_iter().collect();
        let shown = if window_visible {
            screen.clone()
        } else {
            Vec::new()
        };
        return (
            Some(desktop.id.clone()),
            true,
            screen.clone(),
            shown,
            screen,
        );
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return (None, false, Vec::new(), Vec::new(), Vec::new());
    };
    let has_area = state.window.desk.area().is_some();
    let desk = &state.window.desk;
    let Some((tree, plan)) = desk.plan(&state.facts, desktop) else {
        let drawn = if !held && desktop.tree().is_none() {
            desktop.panes.iter().map(|p| p.pane_id.clone()).collect()
        } else {
            Vec::new()
        };
        return (
            Some(desktop.id.clone()),
            has_area,
            Vec::new(),
            Vec::new(),
            drawn,
        );
    };
    let rendered = plan.rendered(&tree, &desk.row(&desktop.id).view, &desktop.active_pane_id);
    let screen: Vec<String> = rendered
        .leaves()
        .into_iter()
        .map(|l| l.id.clone())
        .collect();
    let unfolded = if !obscured || !held {
        let folded = desk.folded(&desktop.id, &rendered);
        screen
            .iter()
            .filter(|leaf| !folded.contains(*leaf))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let bodies = if window_visible && !obscured {
        unfolded.clone()
    } else {
        Vec::new()
    };
    let drawn = if !held { unfolded } else { Vec::new() };
    (Some(desktop.id.clone()), has_area, screen, bodies, drawn)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use attn_client::{Desktop, Facts};
    use attn_protocol::ProfileID;

    use super::*;
    use crate::focus::{FocusReturn, Overlay};

    fn state_with_terminal() -> State {
        let mut state = State::default();
        let desktop = Desktop::from(attn_protocol::Desktop {
            id: "d1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            active_pane_id: "t1".into(),
            panes: vec![attn_protocol::DesktopPane {
                desktop_id: "d1".into(),
                pane_id: "t1".into(),
                runtime_id: attn_protocol::TerminalID::new("r1"),
                session_id: attn_protocol::SessionID::new("s1"),
                title: "Agent t1".into(),
                kind: attn_protocol::LayoutPaneKind::Agent,
            }],
            ..attn_protocol::Desktop::default()
        });
        let mut facts = Facts::default();
        let profiles = Arc::make_mut(&mut facts.profiles);
        profiles.selected = "work".into();
        profiles.all = vec![attn_protocol::Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..attn_protocol::Profile::default()
        }];
        facts.desktops = Arc::new(vec![desktop]);
        state.facts = Arc::new(facts);
        state
    }

    #[test]
    fn occlusion_derives_from_focus_stack_and_layers() {
        let mut state = state_with_terminal();
        assert_eq!(
            covered_layout(&state),
            Covered {
                tiles: false,
                asks: false,
            }
        );

        state
            .window
            .push_overlay(Overlay::Callout, FocusReturn::None);
        assert_eq!(
            covered_layout(&state),
            Covered {
                tiles: true,
                asks: true,
            }
        );
        state.window.leave_overlay(Overlay::Callout);

        state
            .window
            .push_overlay(Overlay::HeaderPopInSheet, FocusReturn::None);
        assert_eq!(
            covered_layout(&state),
            Covered {
                tiles: false,
                asks: false,
            }
        );
        state.window.leave_overlay(Overlay::HeaderPopInSheet);

        state.window.open_layer(Layer::Settings);
        assert_eq!(
            covered_layout(&state),
            Covered {
                tiles: true,
                asks: true,
            }
        );
        assert!(title_bar_covered(&state));
        assert!(callout_blocked(&state));
    }

    #[test]
    fn drawn_terminals_and_visibility_key_follow_surface_visibility() {
        let mut state = state_with_terminal();
        let desk_vis = SurfaceVisibility::layout(&state);
        let drawn = drawn_terminals(&state, &state.facts, &desk_vis);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].runtime, "r1");

        let key = TerminalVisibilityKey::from_visibility(&desk_vis);
        assert!(key.matches(&desk_vis));
        let hidden_vis = SurfaceVisibility::compute(&state, false);
        assert!(!key.matches(&hidden_vis));

        state.window.open_layer(Layer::Asks);
        let held_vis = SurfaceVisibility::layout(&state);
        assert!(held_vis.window_held);
        assert!(!key.matches(&held_vis));
        assert!(drawn_terminals(&state, &state.facts, &held_vis).is_empty());
    }
}
