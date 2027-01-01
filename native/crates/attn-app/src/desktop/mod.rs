mod accordion;
mod actions;
pub(crate) mod agent_card;
pub(crate) mod annotating;
pub(crate) mod arrange;
pub(crate) mod arrival;
pub(crate) mod chain;
mod close;
mod delegates;
mod divider;
pub(crate) mod drag;
pub(crate) mod file_drop;
mod filter_panel;
mod find_bar;
mod fit;
pub(crate) mod header_pop;
pub(crate) mod host;
pub(crate) mod nudge;
pub use attn_client::layout;
pub(crate) mod fork_offer;
mod overview;
mod overview_view;
mod peek;
pub(crate) mod provenance;
pub(crate) mod refusal;
pub(crate) mod role_icon;
mod row_slide;
mod seed_card;
pub(crate) mod seed_chip;
mod shared_conversation;
mod shelf;
mod stale_build;
mod terminal_menu;
pub(crate) mod terminal_reference;
mod tile_look;
pub(crate) mod usage;
mod verdict;
mod view;
pub(crate) use view::{ask_terminal, embedded_terminal};
mod windows;

use std::collections::HashMap;

use attn_client::Desktop;
use attn_client::Facts;
use rune::Tx;

use crate::State;

pub(crate) use actions::{
    Docked, activate, activate_pressed, activate_started, drop_left_behind, escape,
    find as find_in_tile, give_keyboard, goes_to_another, keep_away_active, lost_while_switching,
    move_to_desktop, remove_tile, reveal_leaf, run, show_here, show_leaf, show_or_dock,
    show_unseen, take_back_ahead,
};
pub(crate) use close::{Closing, view as close_confirmation};
pub(crate) use drag::overlay as drag_overlay;
pub(crate) use fit::Widths;
pub(crate) use host::outpost_name;
pub use overview::Overview;
pub(crate) use overview::{
    HOLD_OPENS_OVERVIEW, chord as overview_chord, create as create_desktop,
    follow as follow_overview, held_key as overview_held_key, key as overview_key,
    on_modifiers as overview_modifiers, run_scoped as overview_scoped,
};
pub(crate) use overview_view::{miniatures, view as overview};
pub(crate) use peek::view as peek;
pub(crate) use shelf::{
    SLOT as SHELF_SLOT, columns as shelf_columns, own as own_shelf, settle, slot as shelf_slot,
    title as leaf_title, width_control_layer, width_label,
};
pub(crate) use tile_look::away_veil;
pub use tile_look::{FocusStyle, TileLook};
pub(crate) use view::{Room, area, paint_order_in_row, session_of_leaf};
pub use windows::{
    Opened, Opener, Placement, Setup, TileWindow, on_close as tile_window_closed,
    on_quit as tile_window_quits, tile_window_leaf,
};
pub(crate) use windows::{
    follow as follow_windows, follow_title as follow_window_title, forward as forward_to_main,
    is_popped, on_focus as window_focus, open_main_then, popped_chat, pops_out, run_from, to_main,
    view as windows_view,
};

use layout::{DEFAULT_NARROWEST_COLS, FirstColumn, Measures, Node, RowInput, RowPlan, View};

#[derive(Default)]
pub struct Desk {
    pub(crate) chats: crate::chat::Tiles,
    pub(crate) launch_tiles: crate::launch_tile::LaunchTiles,
    pub(crate) stale_build_dismissed: std::collections::HashSet<attn_protocol::SessionID>,
    pub(crate) reported_area: Option<Area>,
    pub(crate) rows: HashMap<String, RowState>,
    pub(crate) history: History,
    pub(crate) previous_desktop: Option<String>,
    shown: Option<(String, String)>,
    pub(crate) shelf_px: Option<f32>,
    pub(crate) window_w: Option<f32>,
    pub(crate) width_control: shelf::WidthControlHover,
    pub(crate) width_label: Option<shelf::WidthLabel>,
    pub(crate) shown_row: Option<row_slide::ShownRow>,
    pub(crate) column_drag: Option<divider::ColumnDrag>,
    pub(crate) ratio_drag: Option<divider::RatioDrag>,
    pub(crate) dividers: HashMap<String, ([f32; 4], layout::Direction)>,
    pub(crate) ratios: HashMap<String, divider::RatioOverride>,
    pub(crate) flashes: Vec<shelf::Flash>,
    pub(crate) awaited: Option<arrival::Awaited>,
    pub(crate) rings: Vec<arrival::Ring>,
    pub(crate) refusals: refusal::Refusals,
    pub(crate) file_drops: file_drop::FileDrops,
    pub(crate) drag: Option<drag::LeafDrag>,
    pub(crate) rects: HashMap<String, [f32; 4]>,
    pub(crate) peeks: peek::Peeks,
    pub(crate) hold: Option<overview::Hold>,
    pub(crate) arranging: Option<String>,
    pub(crate) nudge: Option<nudge::Nudge>,
    pub(crate) header_pop: header_pop::HeaderPop,
    pub(crate) settling: HashMap<attn_protocol::SessionID, attn_ui::blocks::Countdown>,
    pub(crate) windows: windows::Pool,
    pub(crate) split: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub px_per_col: f32,
}

impl Area {
    pub(crate) fn at([x, y, w, h]: [f32; 4], px_per_col: f32) -> Area {
        Area {
            x,
            y,
            w,
            h,
            px_per_col,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct RowState {
    pub first_column: Option<FirstColumn>,
    pub view: View,
    pub held: Vec<String>,
    pub focus_order: Vec<String>,
    pub pending_widths: Vec<(String, u32)>,
    pub drop: Option<shelf::PendingDrop>,
    pub settled: Option<shelf::Settled>,
    pub swap: Option<drag::Swap>,
    pub unseen: Vec<String>,
    pub returns: Vec<(String, shelf::Return)>,
    pub shown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct History {
    pub entries: Vec<Visit>,
    pub at: usize,
}

/// The bound on a window's tile history.
const HISTORY_LIMIT: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Visit {
    pub desktop: String,
    pub leaf: String,
}

impl History {
    pub fn visit(&mut self, visit: Visit) {
        if self.entries.get(self.at) == Some(&visit) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.at + 1);
        }
        self.entries.push(visit);
        if self.entries.len() > HISTORY_LIMIT {
            self.entries.remove(0);
        }
        self.at = self.entries.len() - 1;
    }
}

pub(crate) fn shows_usage(session: &attn_protocol::Session) -> bool {
    usage::shown(session).is_some()
}

pub(crate) fn shows_pull_requests(session: &attn_protocol::Session) -> bool {
    provenance::pull_request(session).is_some()
}

pub(crate) fn shows_chain(session: &attn_protocol::Session, facts: &attn_client::Facts) -> bool {
    chain::shown(session, facts)
}

pub(crate) fn header_popover(state: &State, t: &attn_ui::Tokens) -> Option<rune::El> {
    let pop = state.window.desk.header_pop.open.as_ref()?;
    match pop.what {
        header_pop::What::Usage => usage::popover(state, pop, t),
        header_pop::What::Details => provenance::popover(state, pop, t),
        header_pop::What::Chain => chain::popover(state, pop, t),
        header_pop::What::Ask => crate::asks::preview(state, pop, t),
        header_pop::What::Seed => seed_chip::popover(state, pop, t),
        header_pop::What::SeedCard => seed_card::popover(state, pop, t),
    }
}

/// Whether the open card belongs in a tile's own window: it opened from a mark or a module's row.
pub(crate) fn shows_card_in_tile_window(state: &State) -> bool {
    let open = state.window.desk.header_pop.open.as_ref();
    open.is_some_and(|pop| {
        matches!(
            pop.host,
            header_pop::Host::Mark(_) | header_pop::Host::Screen { .. }
        )
    })
}

pub(crate) fn expire(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let popped = header_pop::expire(state, now);
    if popped {
        crate::garden::follow(state, tx);
    }
    let switched =
        drag::expire(state, tx) | peek::expire(state, tx) | overview::expire(state, now) | popped;
    let flashes = &mut state.window.desk.flashes;
    let before = flashes.len();
    flashes.retain(|f| f.until > now);
    let flashed = flashes.len() != before;
    switched
        | flashed
        | arrival::expire(state, now)
        | refusal::expire(state, now)
        | crate::chat::question::expire(state, now)
        | nudge::expire(state, tx)
}

impl Desk {
    pub(crate) fn reset_ephemeral(&mut self) {
        self.header_pop = Default::default();
        self.rects.clear();
        self.chats.clear_overlays();
        self.peeks = Default::default();
        self.drag = None;
        self.width_control = Default::default();
        self.width_label = None;
    }

    pub(crate) fn area(&self) -> Option<Area> {
        let reported = self.reported_area?;
        let laid_out = rune::memo::layout(view::TILES).map(|r| Area::at(r, reported.px_per_col));
        laid_out.or(Some(reported))
    }

    pub(crate) fn row(&self, desktop: &str) -> RowState {
        self.rows.get(desktop).cloned().unwrap_or_default()
    }

    pub(crate) fn acting_leaf(&self, desktop: &Desktop) -> String {
        match self.row(&desktop.id).view {
            View::Focused(leaf) => leaf,
            _ => desktop.active_pane_id.clone(),
        }
    }

    pub(crate) fn pick(&mut self, desktop: &str, leaf: &str) -> bool {
        let row = self.row_mut(desktop);
        let gives_way = matches!(&row.view, View::Focused(focused) if focused != leaf);
        if gives_way {
            row.view = View::Normal;
        }
        gives_way
    }

    pub(crate) fn placement(&self, desktop: &str, rendered: &Node) -> layout::Placement {
        self.placement_folding(rendered, &self.folded(desktop, rendered))
    }

    fn placement_folding(&self, rendered: &Node, folded: &[String]) -> layout::Placement {
        let (w, h) = self.area().map_or((0.0, 0.0), |a| (a.w, a.h));
        let mut placed = layout::place(rendered, (w, h), view::DIVIDER_PX, &|split| {
            self.shown_ratio(split)
        });
        accordion::fold(&mut placed, rendered, folded);
        placed
    }

    /// The place `leaf` takes when the person goes to it.
    pub(crate) fn place_once_active(
        &self,
        facts: &Facts,
        desktop: &Desktop,
        leaf: &str,
    ) -> Option<[f32; 4]> {
        let mut row = self.row(&desktop.id);
        row.held.retain(|id| id != leaf);
        row.focus_order.retain(|id| id != leaf);
        row.focus_order.insert(0, leaf.to_owned());
        if matches!(row.view, View::Focused(_)) {
            row.view = View::Normal;
        }
        let (tree, plan) = self.plan_of(facts, desktop, leaf, &row)?;
        let rendered = plan.rendered(&tree, &row.view, leaf);
        let folded = accordion::folded(&rendered, &row.focus_order);
        let placed = self.placement_folding(&rendered, &folded);
        let (_, place) = placed.leaves.into_iter().find(|(id, _)| id == leaf)?;
        Some(place)
    }

    pub(crate) fn folded(&self, desktop: &str, rendered: &Node) -> Vec<String> {
        accordion::folded(rendered, &self.row(desktop).focus_order)
    }

    pub(crate) fn shown_ratio(&self, split: &layout::Split) -> f32 {
        self.ratios.get(&split.id).map_or(split.ratio, |o| o.ratio)
    }

    pub(crate) fn held_split(&self) -> Option<&str> {
        let column = self.column_drag.as_ref().map(|d| d.split.as_str());
        column.or(self.ratio_drag.as_ref().map(|d| d.split.as_str()))
    }

    pub(crate) fn held_divider(
        &self,
        placed: &layout::Placement,
    ) -> Option<(String, layout::Direction, [f32; 4])> {
        let split = self.held_split()?;
        if placed.splits.iter().any(|s| s.id == split) {
            return None;
        }
        let area = self.area()?;
        let ([x, y, w, h], direction) = *self.dividers.get(split)?;
        Some((split.to_owned(), direction, [x - area.x, y - area.y, w, h]))
    }

    pub(crate) fn row_mut(&mut self, desktop: &str) -> &mut RowState {
        self.rows.entry(desktop.to_owned()).or_default()
    }

    pub(crate) fn follow(&mut self, facts: &Facts) {
        self.rows
            .retain(|id, _| facts.desktops.iter().any(|d| &d.id == id));
        for desktop in facts.desktops.iter() {
            let leaves = leaf_ids(desktop);
            let row = self.row_mut(&desktop.id);
            row.focus_order.retain(|id| leaves.contains(id));
            row.held.retain(|id| leaves.contains(id));
            if let View::Focused(leaf) = &row.view
                && !leaves.contains(leaf)
            {
                row.view = View::Normal;
            }
            let active = &desktop.active_pane_id;
            if leaves.contains(active) && row.focus_order.first() != Some(active) {
                row.held.retain(|id| id != active);
                row.focus_order.retain(|id| id != active);
                row.focus_order.insert(0, active.clone());
            }
        }
        self.follow_current(facts);
        if let Some(desktop) = facts.current_desktop()
            && !desktop.active_pane_id.is_empty()
        {
            self.history.visit(Visit {
                desktop: desktop.id.clone(),
                leaf: desktop.active_pane_id.clone(),
            });
        }
    }

    pub(crate) fn shown_desktop(&self) -> Option<&str> {
        self.shown.as_ref().map(|(_, desktop)| desktop.as_str())
    }

    fn follow_current(&mut self, facts: &Facts) {
        let profile = facts.profiles.selected.clone();
        let current = facts.current_desktop().map(|d| d.id.clone());
        let shown = current.clone().map(|c| (profile.clone(), c));
        if let (Some((was_profile, was)), Some((_, now))) = (&self.shown, &shown)
            && was != now
        {
            self.previous_desktop = (*was_profile == profile).then(|| was.clone());
            if let Some(left) = self.rows.get_mut(was)
                && matches!(left.view, View::Focused(_))
            {
                left.view = View::Normal;
            }
        }
        if self.shown.as_ref().is_some_and(|(p, _)| *p != profile) {
            self.previous_desktop = None;
        }
        self.previous_desktop.take_if(|previous| {
            current.as_ref() == Some(previous) || !facts.desktops.iter().any(|d| d.id == *previous)
        });
        if shown.is_some() {
            self.shown = shown;
        }
    }

    pub(crate) fn narrowest_cols(facts: &Facts, desktop: &Desktop) -> u32 {
        desktop
            .narrowest_cols
            .and_then(|cols| u32::try_from(cols).ok())
            .filter(|cols| *cols > 0)
            .unwrap_or_else(|| {
                facts
                    .settings
                    .get("narrowest_tile_cols")
                    .and_then(|v| v.parse().ok())
                    .filter(|cols| *cols > 0)
                    .unwrap_or(DEFAULT_NARROWEST_COLS)
            })
    }

    pub(crate) fn measures(&self, facts: &Facts, desktop: &Desktop) -> Option<Measures> {
        let area = self.area()?;
        Some(Measures::new(
            area.w,
            Self::narrowest_cols(facts, desktop),
            area.px_per_col,
        ))
    }

    pub(crate) fn plan(&self, facts: &Facts, desktop: &Desktop) -> Option<(Node, RowPlan)> {
        let row = self.row(&desktop.id);
        self.plan_of(facts, desktop, &desktop.active_pane_id, &row)
    }

    fn plan_of(
        &self,
        facts: &Facts,
        desktop: &Desktop,
        active: &str,
        row: &RowState,
    ) -> Option<(Node, RowPlan)> {
        let tree = desktop.tree()?.main()?;
        let measures = self.measures(facts, desktop).unwrap_or(Measures {
            area_px: f32::INFINITY,
            narrowest_px: 0.0,
            px_per_col: 1.0,
        });
        let plan = layout::resolve_row(&RowInput {
            tree: &tree,
            active,
            first_column: row.first_column.as_ref(),
            held: &row.held,
            pending: &row.pending_widths,
            measures,
        });
        Some((tree, plan))
    }
}

pub(crate) fn follow_settling(state: &mut State, now_ms: i64) -> bool {
    let settling = &state.window.desk.settling;
    let any = state.facts.sessions.iter().any(|s| {
        s.auto_settle_fires_at
            .as_ref()
            .is_some_and(|at| !at.is_empty())
    });
    if settling.is_empty() && !any {
        return false;
    }
    let on_screen = on_screen_sessions(state);
    let counting: Vec<(attn_protocol::SessionID, String)> = state
        .facts
        .sessions
        .iter()
        .filter(|s| on_screen.contains(&s.id))
        .filter_map(|s| Some((s.id.clone(), s.auto_settle_fires_at.clone()?)))
        .filter(|(_, at)| !at.is_empty())
        .collect();
    let settling = &mut state.window.desk.settling;
    let before = settling.len();
    settling.retain(|id, c| counting.iter().any(|(i, at)| i == id && *at == c.fires_at));
    let mut changed = settling.len() != before;
    for (id, fires_at) in counting {
        settling.entry(id).or_insert_with(|| {
            changed = true;
            crate::sidebar::countdown(fires_at, now_ms)
        });
    }
    changed
}

pub(crate) fn holds_nothing(desktop: &Desktop) -> bool {
    desktop.panes.is_empty() && leaf_ids(desktop).is_empty()
}

fn lays_out_islands(
    desktop: &Desktop,
    settings: &std::collections::BTreeMap<String, String>,
) -> bool {
    TileLook::on(desktop, settings) == TileLook::Islands
        && desktop.leaves().iter().any(|leaf| leaf.window.is_none())
}

pub(crate) fn shows_islands(state: &State) -> bool {
    state.window.view == crate::shell::View::Desktop
        && !crate::visibility::window_held(state)
        && state
            .facts
            .current_desktop()
            .is_some_and(|d| lays_out_islands(d, &state.facts.settings))
}

pub(crate) fn leaf_ids(desktop: &Desktop) -> Vec<String> {
    desktop.leaves().into_iter().map(|l| l.id.clone()).collect()
}

pub(crate) fn tile_session(desktop: &Desktop, tile: &str) -> Option<String> {
    desktop
        .leaves()
        .into_iter()
        .find(|l| l.id == tile)
        .and_then(|l| match &l.kind {
            layout::LeafKind::Tile { session, .. } => session.clone(),
            layout::LeafKind::Pane => None,
        })
}

pub(crate) fn drawn_desktop(state: &crate::State) -> Option<&Desktop> {
    match &state.window.tile {
        Some(tile) => state.facts.desktops.iter().find(|d| d.id == tile.desktop),
        None => state.facts.current_desktop(),
    }
}

pub(crate) fn terminal_panes<'f>(
    facts: &'f Facts,
    window: &crate::Window,
) -> Vec<&'f attn_client::Pane> {
    let popped = |desktop: &Desktop| -> Vec<String> {
        desktop
            .tree()
            .map(|tree| tree.popped().into_iter().map(|l| l.id.clone()).collect())
            .unwrap_or_default()
    };
    match &window.tile {
        Some(tile) => facts
            .desktops
            .iter()
            .find(|d| d.id == tile.desktop)
            .filter(|d| popped(d).contains(&tile.leaf))
            .into_iter()
            .flat_map(|d| d.panes.iter().filter(|p| p.pane_id == tile.leaf))
            .collect(),
        None => facts
            .current_desktop()
            .into_iter()
            .flat_map(|d| {
                let out = popped(d);
                d.panes.iter().filter(move |p| !out.contains(&p.pane_id))
            })
            .collect(),
    }
}

pub(crate) fn kept_terminal<'f>(facts: &Facts, pane: &'f attn_client::Pane) -> Option<&'f str> {
    let failed = crate::launch_tile::launch_of(facts, &pane.session_id)
        .is_some_and(|launch| crate::launch_tile::failed(launch).is_some());
    pane.terminal().filter(|_| !failed)
}

pub(crate) fn started_terminal<'f>(facts: &Facts, pane: &'f attn_client::Pane) -> Option<&'f str> {
    let launching = crate::launch_tile::launch_of(facts, &pane.session_id).is_some();
    pane.terminal().filter(|_| !launching)
}

pub(crate) fn kept_terminals(facts: &Facts) -> impl Iterator<Item = &str> {
    let held = facts.held_terminals.iter().map(|b| b.terminal_id.as_str());
    facts
        .desktops
        .iter()
        .flat_map(|desktop| desktop.panes.iter())
        .filter_map(|pane| kept_terminal(facts, pane))
        .chain(held)
}

pub(crate) fn held_terminals(facts: &Facts) -> impl Iterator<Item = crate::terminal::Drawn<'_>> {
    let held = facts.held_terminals.iter().map(|b| crate::terminal::Drawn {
        runtime: b.terminal_id.as_str(),
        session: b.session_id.as_str(),
        kind: "shell",
    });
    facts
        .desktops
        .iter()
        .flat_map(|desktop| desktop.panes.iter())
        .filter_map(|pane| drawn(pane, pane.terminal()?))
        .chain(held)
}

fn drawn<'f>(pane: &'f attn_client::Pane, runtime: &'f str) -> Option<crate::terminal::Drawn<'f>> {
    Some(crate::terminal::Drawn {
        runtime,
        session: &pane.session_id,
        kind: "agent",
    })
}

pub(crate) fn on_screen_sessions(state: &crate::State) -> Vec<attn_protocol::SessionID> {
    crate::visibility::SurfaceVisibility::layout(state).on_screen_sessions(&state.facts)
}

pub(crate) fn on_screen_tile(state: &State, session: &str) -> Option<String> {
    crate::visibility::SurfaceVisibility::layout(state).on_screen_tile(&state.facts, session)
}

fn request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn shown_alone(state: &State) -> Option<String> {
    let desktop = state.facts.current_desktop()?;
    match &state.window.desk.row(&desktop.id).view {
        View::Focused(leaf) => Some(leaf.clone()),
        _ => None,
    }
}

pub(crate) fn shows_an_agent_alone(state: &State) -> bool {
    let Some((desktop, leaf)) = state.facts.current_desktop().zip(shown_alone(state)) else {
        return false;
    };
    state.window.view == crate::shell::View::Desktop
        && desktop
            .panes
            .iter()
            .any(|p| p.pane_id == leaf && !p.session_id.is_empty())
}

pub(crate) fn moves_tiles(state: &State, next: &Facts) -> bool {
    let (Some(was), Some(is)) = (state.facts.current_desktop(), next.current_desktop()) else {
        return false;
    };
    let desk = &state.window.desk;
    was.id == is.id
        && (was.tree_json != is.tree_json || was.active_pane_id != is.active_pane_id)
        && state.window.view == crate::shell::View::Desktop
        && !matches!(desk.row(&is.id).view, View::Focused(_))
        && desk.column_drag.is_none()
        && desk.ratio_drag.is_none()
}
