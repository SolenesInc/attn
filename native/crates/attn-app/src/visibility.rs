use attn_client::{Desktop, Facts};
use rune::Tx;

use crate::State;
use crate::shell::{Layer, Palette, View};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceVisibility {
    pub(crate) window_visible: bool,
    pub(crate) window_held: bool,
    pub(crate) tiles_obscured: bool,
    pub(crate) has_area: bool,
    pub(crate) desktop_id: Option<String>,
    pub(crate) screen_leaves: Vec<String>,
    pub(crate) body_leaves: Vec<String>,
}

impl SurfaceVisibility {
    pub(crate) fn of(state: &State, tx: &Tx) -> Self {
        Self::compute(state, tx.window_visible())
    }

    pub(crate) fn layout(state: &State) -> Self {
        Self::compute(state, true)
    }

    fn compute(state: &State, window_visible: bool) -> Self {
        let held = window_held(state);
        let obscured = tiles_obscured(state);
        let (desktop_id, has_area, screen_leaves, body_leaves) =
            visible_leaves(state, window_visible, obscured);
        Self {
            window_visible,
            window_held: held,
            tiles_obscured: obscured,
            has_area,
            desktop_id,
            screen_leaves,
            body_leaves,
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
        if !self.has_area {
            return false;
        }
        let Some((desktop, leaves)) = self.bodies(facts) else {
            return false;
        };
        desktop.leaves().into_iter().any(|leaf| {
            leaves.contains(&leaf.id) && leaf.tile().is_some_and(|(tile, _)| tile == kind)
        })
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

    pub(crate) fn on_screen_sessions(&self, facts: &Facts) -> Vec<String> {
        let Some((desktop, leaves)) = self.screen(facts) else {
            return Vec::new();
        };
        desktop
            .panes
            .iter()
            .filter(|p| leaves.contains(&p.pane_id))
            .map(|p| p.session_id.clone())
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
                state.window.layer,
                Some(Layer::Ledger | Layer::Notebook | Layer::Asks)
            ))
}

pub(crate) fn tiles_obscured(state: &State) -> bool {
    state.window.tile.is_none()
        && (window_held(state)
            || matches!(state.window.layer, Some(Layer::Overview | Layer::Settings)))
}

pub(crate) fn tiles_show(state: &State, window_visible: bool) -> bool {
    window_visible
        && !tiles_obscured(state)
        && (state.window.tile.is_some() || state.window.view == View::Desktop)
}

pub(crate) fn covered(state: &State, tx: &Tx) -> Covered {
    covered_with(state, tx.window_visible())
}

pub(crate) fn covered_layout(state: &State) -> Covered {
    covered_with(state, true)
}

pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f Facts,
) -> Vec<crate::terminal::Drawn<'f>> {
    let window = &state.window;
    let ahead = window
        .keyboard_ahead(facts)
        .then(|| window.keyboard_pane(facts))
        .flatten();
    let mut drawn: Vec<crate::terminal::Drawn<'f>> = crate::desktop::terminal_panes(facts, window)
        .into_iter()
        .chain(ahead)
        .filter_map(|pane| {
            let runtime = crate::desktop::kept_terminal(facts, pane)?;
            Some(crate::terminal::Drawn {
                runtime,
                session: &pane.session_id,
                kind: "agent",
            })
        })
        .collect();
    drawn.extend(crate::asks::panel::drawn_terminals(state, facts));
    drawn.extend(crate::held_shell::drawn_terminals(state, facts));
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
        let tiles = pop_out_covered(state);
        return Covered { tiles, asks: tiles };
    }
    let callout = crate::callouts::is_shown(state);
    let garden_full = crate::garden::mode(state) == crate::garden::Mode::Full;
    let asks_open = crate::asks::is_open(state);
    let layer = layer_cover(state);
    let layer_over_asks = match layer {
        LayerCover::Modal => true,
        LayerCover::Fullscreen => !asks_open,
        LayerCover::Desktop | LayerCover::None => false,
    };
    let over =
        callout || layer_over_asks || floating_over_tiles(state) || state.pictures.has_overlay();
    Covered {
        tiles: over || garden_full || asks_open || layer == LayerCover::Desktop,
        asks: over,
    }
}

fn layer_cover(state: &State) -> LayerCover {
    let window = &state.window;
    match window.layer {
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
        Some(Layer::RemoveBot) => bool_modal(window.bots.removing.is_some()),
        Some(Layer::Crew) => bool_modal(
            window.settings.route_picker.is_some() || crate::launch_desktop::has_overlay(state),
        ),
        Some(Layer::SharedCodex) => bool_modal(crate::harness::codex::is_confirming(state)),
        Some(Layer::BannerDetails(band, shown)) => {
            bool_modal(crate::shell::banner_details_shown(state, band, shown))
        }
        None => bool_modal(window.settings.route_picker.is_some()),
        Some(Layer::Arrange) => LayerCover::None,
    }
}

fn bool_modal(open: bool) -> LayerCover {
    if open {
        LayerCover::Modal
    } else {
        LayerCover::None
    }
}

fn shared_overlays(state: &State) -> bool {
    let window = &state.window;
    (crate::garden::v2::enabled(state)
        && (window.garden.bed_form.is_some() || window.garden.bed_picker.is_some()))
        || crate::garden::state_menu_open(state)
        || window.settings.route_picker.is_some()
        || window.desk.chats.has_overlay()
        || state.pictures.has_overlay()
        || crate::module::is_confirming(state)
}

fn pop_out_covered(state: &State) -> bool {
    shared_overlays(state)
        || crate::callouts::is_shown(state)
        || crate::desktop::shows_mark_card(state)
}

fn floating_over_tiles(state: &State) -> bool {
    let window = &state.window;
    shared_overlays(state)
        || window.pull_requests.is_merging()
        || state.views.confirming.is_some()
        || state.notebook.root_picker.is_some()
        || crate::automations::form::has_overlay(state)
        || window.desk.width_control.frame
        || window.desk.width_control.control
        || window.desk.peeks.open.is_some()
        || (!crate::desktop::header_pop::is_in_sheet(state)
            && window.desk.header_pop.open.is_some())
        || crate::sidebar::bar_peek::is_open(state)
        || crate::module::has_popover(state)
        || crate::machines::card_open(state)
        || window.snooze.is_some()
        || window.harness_menu.is_some()
        || window.session_menu.is_some()
        || window.crew_rows.has_menu()
        || window.chief.draft.is_some()
        || window.rename.is_some()
        || window.context_cap.is_some()
        || window.desk.width_label.is_some()
        || window.desk.drag.as_ref().is_some_and(|d| d.active)
        || state.facts.sender_pairing.is_some()
}

fn visible_leaves(
    state: &State,
    window_visible: bool,
    obscured: bool,
) -> (Option<String>, bool, Vec<String>, Vec<String>) {
    if let Some(tile) = &state.window.tile {
        let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == tile.desktop) else {
            return (None, true, Vec::new(), Vec::new());
        };
        let popped = crate::desktop::is_popped(state, &tile.desktop, &tile.leaf);
        let screen: Vec<String> = popped.then(|| tile.leaf.clone()).into_iter().collect();
        let bodies = if window_visible {
            screen.clone()
        } else {
            Vec::new()
        };
        return (Some(desktop.id.clone()), true, screen, bodies);
    }
    if state.window.view != View::Desktop {
        return (None, false, Vec::new(), Vec::new());
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return (None, false, Vec::new(), Vec::new());
    };
    let has_area = state.window.desk.area().is_some();
    let desk = &state.window.desk;
    let Some((tree, plan)) = desk.plan(&state.facts, desktop) else {
        return (Some(desktop.id.clone()), has_area, Vec::new(), Vec::new());
    };
    let rendered = plan.rendered(&tree, &desk.row(&desktop.id).view, &desktop.active_pane_id);
    let screen: Vec<String> = rendered
        .leaves()
        .into_iter()
        .map(|l| l.id.clone())
        .collect();
    let bodies = if window_visible && !obscured {
        let folded = desk.folded(&desktop.id, &rendered);
        screen
            .iter()
            .filter(|leaf| !folded.contains(*leaf))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    (Some(desktop.id.clone()), has_area, screen, bodies)
}
