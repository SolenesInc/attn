//! Desktops and their tiles: the row the daemon arranges, which part of it this window shows,
//! and what the window does to it.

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
    activate, activate_started, drop_left_behind, escape, find as find_in_tile, give_keyboard,
    keep_away_active, lost_while_switching, move_to_desktop, remove_tile, reveal_leaf, run,
    show_here, show_leaf, show_unseen, take_back_ahead,
};
pub(crate) use close::{Closing, view as close_confirmation};
pub(crate) use drag::{DesktopMark, overlay as drag_overlay};
pub(crate) use fit::Widths;
pub(crate) use host::outpost_name;
pub use overview::Overview;
pub(crate) use overview::{
    HOLD_OPENS_OVERVIEW, chord as overview_chord, create as create_desktop,
    follow as follow_overview, held_key as overview_held_key, key as overview_key,
    on_modifiers as overview_modifiers,
};
pub(crate) use overview_view::{miniatures, view as overview};
pub(crate) use peek::view as peek;
pub(crate) use shelf::{
    columns as shelf_columns, settle, slot as shelf_slot, title as leaf_title, width_control_layer,
    width_label,
};
pub use tile_look::{FocusStyle, TileLook};
pub(crate) use view::{Room, area, paint_order_in_row, session_of_leaf};
pub use windows::{
    Deliver, Opened, Opener, Placement, Setup, TileWindow, on_close as tile_window_closed,
    on_quit as tile_window_quits, tile_window_leaf,
};
pub(crate) use windows::{
    follow as follow_windows, follow_title as follow_window_title, forward as forward_to_main,
    is_popped, on_focus as window_focus, pops_out, run_from, to_main, view as windows_view,
};

use layout::{DEFAULT_NARROWEST_COLS, FirstColumn, Measures, Node, RowInput, RowPlan, View};

/// How this window shows each desktop's row. The daemon owns the row, the active tile and
/// the current desktop; this is what one window adds: where its screen sits along each row,
/// how its active tile shows, and the order it used tiles in.
#[derive(Default)]
pub struct Desk {
    /// The chats this window's tiles show: what each lists, has open and has the keyboard on.
    pub(crate) chats: crate::chat::Tiles,
    /// The launch tiles this window drew, and when.
    pub(crate) launch_tiles: crate::launch_tile::LaunchTiles,
    /// Sessions whose older-terminal notice the person dismissed, for the rest of the run.
    pub(crate) stale_build_dismissed: std::collections::HashSet<String>,
    /// The tile area in points and a terminal cell's width, as the last layout reported it.
    pub(crate) reported_area: Option<Area>,
    pub(crate) rows: HashMap<String, RowState>,
    /// Tiles this window showed, oldest first, for ⌘[ and ⌘].
    pub(crate) history: History,
    /// The desktop shown before the current one, where the current desktop's digit goes.
    pub(crate) previous_desktop: Option<String>,
    shown: Option<(String, String)>,
    /// The title bar's room for the shelf, in points.
    pub(crate) shelf_px: Option<f32>,
    pub(crate) window_w: Option<f32>,
    pub(crate) width_control: shelf::WidthControlHover,
    pub(crate) width_label: Option<shelf::WidthLabel>,
    /// The row the tile area last laid out, which its next layout slides from.
    pub(crate) shown_row: Option<row_slide::ShownRow>,
    /// A column divider being dragged.
    pub(crate) column_drag: Option<divider::ColumnDrag>,
    /// A split divider being dragged.
    pub(crate) ratio_drag: Option<divider::RatioDrag>,
    /// Where each divider on screen is in the window, and which way it splits, by split id.
    pub(crate) dividers: HashMap<String, ([f32; 4], layout::Direction)>,
    /// Split ratios this window shows ahead of the daemon, by split id.
    pub(crate) ratios: HashMap<String, divider::RatioOverride>,
    /// Entries that flash for a moment: a tile that arrived or went off screen.
    pub(crate) flashes: Vec<shelf::Flash>,
    /// A show this window asked for that has not landed on screen yet.
    pub(crate) awaited: Option<arrival::Awaited>,
    /// Tiles that ring for a moment because they arrived on screen.
    pub(crate) rings: Vec<arrival::Ring>,
    pub(crate) refusals: refusal::Refusals,
    /// A tile or shelf column being dragged.
    pub(crate) drag: Option<drag::LeafDrag>,
    /// Where shelf entries, counts and the shelf are in the window, by element key, for drops.
    pub(crate) rects: HashMap<String, [f32; 4]>,
    pub(crate) peeks: peek::Peeks,
    pub(crate) hold: Option<overview::Hold>,
    /// The desktop Arrange mode arranges, which counts only while `Layer::Arrange` is the
    /// window's layer.
    pub(crate) arranging: Option<String>,
    /// The tile nudging toward an edge, for a move with nowhere to go.
    pub(crate) nudge: Option<nudge::Nudge>,
    pub(crate) header_pop: header_pop::HeaderPop,
    /// The drain under each tile header whose agent's turn counts down to settling, by session.
    pub(crate) settling: HashMap<String, crate::sidebar::Countdown>,
    pub(crate) windows: windows::Pool,
    /// The session a split here spawned, whose tile takes the keyboard when the daemon places
    /// it.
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
    /// Leaves sent to the shelf while they would have fit.
    pub held: Vec<String>,
    /// Leaves in the order this window last used them, newest first.
    pub focus_order: Vec<String>,
    /// Columns, by first leaf, whose dragged width this window asked the daemon to forget.
    pub pending_widths: Vec<(String, u32)>,
    /// A column brought beside the active tile that the daemon has not yet moved.
    pub drop: Option<shelf::PendingDrop>,
    pub settled: Option<shelf::Settled>,
    /// A tile an entry took the place of, held off screen until the moves land.
    pub swap: Option<drag::Swap>,
    /// Documents that arrived off screen, not yet seen.
    pub unseen: Vec<String>,
    /// Where the screen goes back to when a document that arrived leaves the row, by leaf.
    pub returns: Vec<(String, shelf::Return)>,
    /// Whether this window has shown the desktop, so its screen is one someone saw.
    pub shown: bool,
}

/// A walk back and forward through the tiles a window showed, as a browser's history.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct History {
    pub entries: Vec<Visit>,
    /// The entry the window shows; entries after it are forward.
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
    /// Records that the window shows `visit`, dropping the forward entries when it differs
    /// from the entry it shows.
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

/// Whether `session`'s tile header shows its usage.
pub(crate) fn shows_usage(session: &attn_protocol::Session) -> bool {
    usage::shown(session).is_some()
}

/// Whether `session`'s tile header shows its pull requests.
pub(crate) fn shows_pull_requests(session: &attn_protocol::Session) -> bool {
    provenance::pull_request(session).is_some()
}

pub(crate) fn shows_chain(session: &attn_protocol::Session, facts: &attn_client::Facts) -> bool {
    chain::shown(session, facts)
}

/// The open tile header popover.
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

/// Whether the card of an id in a terminal is open.
pub(crate) fn shows_mark_card(state: &State) -> bool {
    state.window.desk.header_pop.marking().is_some()
}

/// Lets the moments the desktops keep lapse when their time is up: entries' flashes, tiles' rings
/// and refusal flashes, the rest a
/// drag takes on a sidebar desktop before the window switches to it, the delays of the peek,
/// the held walk chord and the header popover, and the peek's reads. Returns whether anything changed.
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
        | nudge::expire(state, tx)
}

impl Desk {
    /// The tile area. A view gets where this commit's layout puts the tiles, so what it builds
    /// from the area lands in the frame of whatever moved them; a handler gets where the last
    /// layout put them.
    pub(crate) fn area(&self) -> Option<Area> {
        let reported = self.reported_area?;
        let laid_out = rune::memo::layout(view::TILES).map(|r| Area::at(r, reported.px_per_col));
        laid_out.or(Some(reported))
    }

    pub(crate) fn row(&self, desktop: &str) -> RowState {
        self.rows.get(desktop).cloned().unwrap_or_default()
    }

    pub(crate) fn row_ref(&self, desktop: &str) -> Option<&RowState> {
        self.rows.get(desktop)
    }

    /// The tile the person acts on with the active tile's keys: the one `desktop` shows alone,
    /// or else its active tile.
    pub(crate) fn acting_leaf(&self, desktop: &Desktop) -> String {
        match self.row(&desktop.id).view {
            View::Focused(leaf) => leaf,
            _ => desktop.active_pane_id.clone(),
        }
    }

    /// The person picked `leaf` on `desktop`: a tile shown alone there gives way to it.
    /// Whether one did.
    pub(crate) fn pick(&mut self, desktop: &str, leaf: &str) -> bool {
        let row = self.row_mut(desktop);
        let gives_way = matches!(&row.view, View::Focused(focused) if focused != leaf);
        if gives_way {
            row.view = View::Normal;
        }
        gives_way
    }

    /// Where the tile area lays out `rendered`, the screen `desktop` shows, from the area's top
    /// left corner: each split at the ratio this window shows, and each accordion stack folded.
    pub(crate) fn placement(&self, desktop: &str, rendered: &Node) -> layout::Placement {
        let (w, h) = self.area().map_or((0.0, 0.0), |a| (a.w, a.h));
        let mut placed = layout::place(rendered, (w, h), view::DIVIDER_PX, &|split| {
            self.shown_ratio(split)
        });
        let folded = self.folded(desktop, rendered);
        accordion::fold(&mut placed, rendered, &folded);
        placed
    }

    /// The tiles of `rendered`, the screen `desktop` shows, folded in an accordion stack.
    pub(crate) fn folded(&self, desktop: &str, rendered: &Node) -> Vec<String> {
        accordion::folded(rendered, &self.row(desktop).focus_order)
    }

    /// The share `split` gives its first child in this window: a ratio it shows ahead of the
    /// daemon, else the daemon's.
    pub(crate) fn shown_ratio(&self, split: &layout::Split) -> f32 {
        self.ratios.get(&split.id).map_or(split.ratio, |o| o.ratio)
    }

    /// The split whose divider a drag holds.
    pub(crate) fn held_split(&self) -> Option<&str> {
        let column = self.column_drag.as_ref().map(|d| d.split.as_str());
        column.or(self.ratio_drag.as_ref().map(|d| d.split.as_str()))
    }

    /// The divider a drag holds after the screen stops showing it, where it was last drawn
    /// from the area's top left corner, so it stays under the hand until the release.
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

    /// Keeps the window's record of each desktop in step with the daemon's: the active tile
    /// heads the focus order, and leaves that went drop out of it.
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
        self.header_pop.follow(facts);
        if let Some(desktop) = facts.current_desktop()
            && !desktop.active_pane_id.is_empty()
        {
            self.history.visit(Visit {
                desktop: desktop.id.clone(),
                leaf: desktop.active_pane_id.clone(),
            });
        }
    }

    /// The desktop the window showed when the facts last named one.
    pub(crate) fn shown_desktop(&self) -> Option<&str> {
        self.shown.as_ref().map(|(_, desktop)| desktop.as_str())
    }

    /// The current desktop the window last saw becomes the previous desktop when the profile
    /// moves to another one, and stops showing a tile alone; a previous desktop that went, or
    /// that is current again, is gone.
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

    /// The narrowest tile width `desktop` asks for, in terminal columns: its own, or else the
    /// home's setting.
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

    /// What this window's screen shows of `desktop`'s row; None for an empty desktop.
    pub(crate) fn plan(&self, facts: &Facts, desktop: &Desktop) -> Option<(Node, RowPlan)> {
        let tree = desktop.tree()?.main()?;
        let row = self.row(&desktop.id);
        let measures = self.measures(facts, desktop).unwrap_or(Measures {
            area_px: f32::INFINITY,
            narrowest_px: 0.0,
            px_per_col: 1.0,
        });
        let plan = layout::resolve_row(&RowInput {
            tree: &tree,
            active: &desktop.active_pane_id,
            first_column: row.first_column.as_ref(),
            held: &row.held,
            pending: &row.pending_widths,
            measures,
        });
        Some((tree, plan))
    }
}

/// Keeps a drain for each agent on screen whose turn counts down to settling. True when one
/// began or ended.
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
    let counting: Vec<(String, String)> = state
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
            crate::sidebar::Countdown::seen(fires_at, now_ms)
        });
    }
    changed
}

/// A desktop with no tiles of any kind, neither agents nor documents: the launcher's place.
pub(crate) fn holds_nothing(desktop: &Desktop) -> bool {
    desktop.panes.is_empty() && leaf_ids(desktop).is_empty()
}

/// `desktop` lays out tiles, and in the island look.
fn lays_out_islands(
    desktop: &Desktop,
    settings: &std::collections::BTreeMap<String, String>,
) -> bool {
    TileLook::on(desktop, settings) == TileLook::Islands
        && desktop.leaves().iter().any(|leaf| leaf.window.is_none())
}

/// The window shows island tiles beside the sidebar: a desktop that lays them out, with nothing
/// holding the window in its place. The panels around the tiles then draw no line against them,
/// as the tiles stand apart on the panels' own ground.
pub(crate) fn shows_islands(state: &State) -> bool {
    state.window.view == crate::shell::View::Desktop
        && !crate::shell::holds_the_window(state)
        && state
            .facts
            .current_desktop()
            .is_some_and(|d| lays_out_islands(d, &state.facts.settings))
}

pub(crate) fn leaf_ids(desktop: &Desktop) -> Vec<String> {
    desktop.leaves().into_iter().map(|l| l.id.clone()).collect()
}

/// The session tile `tile` on `desktop` is bound to.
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

/// The desktop this window draws tiles of, with the tiles it draws: a tile window's one leaf on
/// its own desktop while it is out, else the current desktop's tiles on screen.
pub(crate) fn drawn_leaves(state: &crate::State) -> Option<(&Desktop, Vec<String>)> {
    let desktop = drawn_desktop(state)?;
    let leaves = match &state.window.tile {
        Some(tile) => windows::is_popped(state, &tile.desktop, &tile.leaf)
            .then(|| tile.leaf.clone())
            .into_iter()
            .collect(),
        None => on_screen_leaves(state),
    };
    Some((desktop, leaves))
}

/// The tiles whose bodies a person sees in this window: `drawn_leaves` while the window is on
/// screen and no surface holds it, but those folded to their header in an accordion stack.
pub(crate) fn bodies_on_screen<'s>(
    state: &'s crate::State,
    tx: &Tx,
) -> Option<(&'s Desktop, Vec<String>)> {
    if !tx.window_visible() || crate::shell::holds_the_window(state) {
        return None;
    }
    let (desktop, mut leaves) = drawn_leaves(state)?;
    if state.window.tile.is_none() {
        let desk = &state.window.desk;
        if let Some((tree, plan)) = desk.plan(&state.facts, desktop) {
            let rendered =
                plan.rendered(&tree, &desk.row(&desktop.id).view, &desktop.active_pane_id);
            let folded = desk.folded(&desktop.id, &rendered);
            leaves.retain(|leaf| !folded.contains(leaf));
        }
    }
    Some((desktop, leaves))
}

/// The desktop this window draws tiles of: a tile window's own desktop, else the current one.
pub(crate) fn drawn_desktop(state: &crate::State) -> Option<&Desktop> {
    match &state.window.tile {
        Some(tile) => state.facts.desktops.iter().find(|d| d.id == tile.desktop),
        None => state.facts.current_desktop(),
    }
}

/// The panes whose terminals this window keeps: a tile window's own pane while it is out,
/// else the current desktop's panes that are not out in windows of their own.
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

/// The terminals this window keeps, from the panes it keeps, and the terminal the keyboard went
/// ahead to, which holds what is typed until its tile draws it.
pub(crate) fn drawn_terminals<'f>(
    facts: &'f Facts,
    window: &crate::Window,
) -> Vec<crate::terminal::Drawn<'f>> {
    let ahead = window
        .keyboard_ahead(facts)
        .then(|| window.keyboard_pane(facts))
        .flatten();
    terminal_panes(facts, window)
        .into_iter()
        .chain(ahead)
        .filter_map(|pane| drawn(pane, kept_terminal(facts, pane)?))
        .collect()
}

/// The terminal `pane` holds, started or still starting: none for a pane that holds no terminal,
/// or whose session's launch failed. A starting terminal holds what is typed until it runs.
pub(crate) fn kept_terminal<'f>(facts: &Facts, pane: &'f attn_client::Pane) -> Option<&'f str> {
    let failed = crate::launch_tile::launch_of(facts, &pane.session_id)
        .is_some_and(|launch| crate::launch_tile::failed(launch).is_some());
    pane.terminal().filter(|_| !failed)
}

/// The terminal `pane` shows once it runs: none for a pane that holds no terminal, or whose
/// session's launch has not started it yet.
pub(crate) fn started_terminal<'f>(facts: &Facts, pane: &'f attn_client::Pane) -> Option<&'f str> {
    let launching = crate::launch_tile::launch_of(facts, &pane.session_id).is_some();
    pane.terminal().filter(|_| !launching)
}

/// Every terminal a desktop keeps, started or still starting, or an ask or a move check holds,
/// drawn in this window or not.
pub(crate) fn kept_terminals(facts: &Facts) -> impl Iterator<Item = &str> {
    let held = facts.held_terminals.iter().map(|b| b.terminal_id.as_str());
    facts
        .desktops
        .iter()
        .flat_map(|desktop| desktop.panes.iter())
        .filter_map(|pane| kept_terminal(facts, pane))
        .chain(held)
}

/// Every terminal a desktop, an ask or a move check holds, drawn in this window or not.
pub(crate) fn held_terminals(facts: &Facts) -> impl Iterator<Item = crate::terminal::Drawn<'_>> {
    let held = facts.held_terminals.iter().map(|b| crate::terminal::Drawn {
        runtime: &b.terminal_id,
        session: &b.session_id,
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

/// The tiles this window shows: none at home, else the current desktop's columns on screen,
/// or its one focused tile.
pub(crate) fn on_screen_leaves(state: &crate::State) -> Vec<String> {
    if state.window.view == crate::shell::View::Home {
        return Vec::new();
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return Vec::new();
    };
    match state.window.desk.row(&desktop.id).view {
        View::Focused(leaf) => vec![leaf],
        _ => state
            .window
            .desk
            .plan(&state.facts, desktop)
            .map(|(_, plan)| plan.screen.into_iter().flat_map(|c| c.leaf_ids).collect())
            .unwrap_or_default(),
    }
}

pub(crate) fn shows_tile_body(state: &State, desktop: &Desktop, kind: &str) -> bool {
    let is_kind = |leaf: &layout::Leaf| leaf.tile().is_some_and(|(tile, _)| tile == kind);
    let desk = &state.window.desk;
    if state.window.view != crate::shell::View::Desktop
        || desk.area().is_none()
        || !desktop.leaves().into_iter().any(is_kind)
    {
        return false;
    }
    let Some((tree, plan)) = desk.plan(&state.facts, desktop) else {
        return false;
    };
    let row = desk.row(&desktop.id);
    let shows = |column: &layout::Column| {
        if accordion::folds(column) {
            let open = column.last_used(&row.focus_order);
            return column
                .node
                .leaves()
                .into_iter()
                .any(|leaf| leaf.id == open && is_kind(leaf));
        }
        column.node.leaves().into_iter().any(is_kind)
    };
    if let View::Focused(leaf) = &row.view {
        return match tree.find_leaf(leaf) {
            Some(Node::Leaf(leaf)) => is_kind(leaf),
            _ => layout::read_row(&tree).iter().any(shows),
        };
    }
    plan.screen.iter().any(shows)
}

pub(crate) fn shown_panes<'f>(
    facts: &'f Facts,
    window: &crate::Window,
) -> Vec<&'f attn_client::Pane> {
    let panes = terminal_panes(facts, window);
    if window.tile.is_some() {
        return panes;
    }
    if window.view != crate::shell::View::Desktop {
        return Vec::new();
    }
    let Some(desktop) = facts.current_desktop() else {
        return Vec::new();
    };
    let Some((tree, plan)) = window.desk.plan(facts, desktop) else {
        return Vec::new();
    };
    let view = window.desk.row(&desktop.id).view;
    let rendered = plan.rendered(&tree, &view, &desktop.active_pane_id);
    let folded = window.desk.folded(&desktop.id, &rendered);
    rendered
        .leaves()
        .into_iter()
        .filter(|leaf| !folded.contains(&leaf.id))
        .filter_map(|leaf| panes.iter().copied().find(|pane| pane.pane_id == leaf.id))
        .collect()
}

/// The agents whose tiles this window shows.
pub(crate) fn on_screen_sessions(state: &crate::State) -> Vec<String> {
    let Some(desktop) = state.facts.current_desktop() else {
        return Vec::new();
    };
    let leaves = on_screen_leaves(state);
    desktop
        .panes
        .iter()
        .filter(|p| leaves.contains(&p.pane_id))
        .map(|p| p.session_id.clone())
        .collect()
}

/// The key of the tile of agent `session`, while the window shows it.
pub(crate) fn on_screen_tile(state: &State, session: &str) -> Option<String> {
    let desktop = state.facts.current_desktop()?;
    let leaves = on_screen_leaves(state);
    desktop
        .panes
        .iter()
        .find(|p| p.session_id == session && leaves.contains(&p.pane_id))
        .map(|pane| format!("tile.{}", pane.pane_id))
}

fn request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The tile the current desktop shows alone.
pub(crate) fn shown_alone(state: &State) -> Option<String> {
    let desktop = state.facts.current_desktop()?;
    match &state.window.desk.row(&desktop.id).view {
        View::Focused(leaf) => Some(leaf.clone()),
        _ => None,
    }
}

/// Whether the window shows an agent alone, which hides the sidebar; a document shown alone
/// keeps it.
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

/// Whether `next` changes the tiles of the desktop the window shows, which then move: on the
/// same desktop, with no tile shown alone and no divider dragged.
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
