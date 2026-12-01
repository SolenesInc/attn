//! Dragging the divider between two tiles: between screen columns it sets their widths,
//! anywhere else the share the split gives its first tile. Arrange mode's resize keys move the
//! active tile's divider one step at a time, as a drag would.

use attn_protocol::{DesktopSetSplitRatioMessage, DesktopSetWantedColsMessage};
use attn_ui::blocks::TileHeader;
use rune::{Drag, Phase, Tx};

use super::Desk;
use super::layout::{self, ColumnDragStart, Direction, FirstColumn, Node, Toward};
use crate::State;
use crate::action::Resize;

/// How far the pointer travels across a column divider before the press becomes a drag.
const ACTIVATION: f32 = 4.0;
/// How close the daemon's ratio has to be to the dragged one to count as the same.
const RATIO_SAME: f32 = 0.005;
/// How far one resize key moves a stacked tile's edge, as a share of its column's height.
/// Measured on 2026-11-29 in a 1600×1000 window: a 960pt column steps 120pt, so a tile of three
/// even 320pt tiles reaches its neighbour's floor in three steps.
const HEIGHT_STEP: f32 = 1.0 / 8.0;
/// How far one resize key moves a column's edge, in terminal columns. Measured on 2026-11-29 in
/// a 1600×1000 window: a 680pt column of two grows 86pt, to 85 columns beside 66.
const WIDTH_STEP_COLS: f32 = 10.0;

/// A column divider being dragged, and what the row was when it started, to put back on a
/// cancel.
#[derive(Clone, Debug)]
pub(crate) struct ColumnDrag {
    pub desktop: String,
    /// The split whose divider the pointer took.
    pub split: String,
    divider: usize,
    start: ColumnDragStart,
    start_x: f32,
    pending: Vec<(String, u32)>,
    first_column: Option<FirstColumn>,
    active: bool,
}

impl ColumnDrag {
    /// Takes the divider right of screen column `divider` of `desktop`, over the widths this
    /// window already asked for.
    fn new(
        state: &State,
        desktop: String,
        split: &str,
        divider: usize,
        start: ColumnDragStart,
    ) -> ColumnDrag {
        let row = state.window.desk.row(&desktop);
        ColumnDrag {
            desktop,
            split: split.to_owned(),
            divider,
            start,
            start_x: 0.0,
            pending: row.pending_widths,
            first_column: row.first_column,
            active: false,
        }
    }
}

/// A split's ratio this window shows ahead of the daemon: while its divider is dragged, and
/// after, until the daemon's ratio is the same or changes from `base`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RatioOverride {
    pub ratio: f32,
    base: f32,
    dragging: bool,
}

/// The screen column a `row:<first leaf>` split divides from the next, or None for a split
/// inside a column.
fn column_divider(state: &State, desktop: &str, split: &str) -> Option<(usize, ColumnDragStart)> {
    let leaf = split.strip_prefix("row:")?;
    let start = column_start(state, desktop)?;
    let at = start.screen[..start.screen.len().saturating_sub(1)]
        .iter()
        .position(|c| c.first() == leaf)?;
    Some((at, start))
}

/// The columns `desktop` shows and their widths, as a column divider would start moving them.
fn column_start(state: &State, desktop: &str) -> Option<ColumnDragStart> {
    let facts = &state.facts;
    let d = facts.desktops.iter().find(|d| d.id == desktop)?;
    let (_, plan) = state.window.desk.plan(facts, d)?;
    Some(ColumnDragStart {
        screen: plan.screen,
        widths: plan.widths,
        first_column: plan.first_column,
    })
}

/// A split divider being dragged.
#[derive(Clone, Debug)]
pub(crate) struct RatioDrag {
    desktop: String,
    /// The split whose divider the pointer took.
    pub split: String,
    direction: Direction,
}

/// Runs a drag on the divider of `split`, which holds the drag to its end.
pub(crate) fn gesture(
    state: &mut State,
    d: &mut Drag,
    tx: &mut Tx,
    split: &str,
    direction: Direction,
) {
    if d.phase == Phase::Down {
        let desk = &mut state.window.desk;
        desk.column_drag = None;
        desk.ratio_drag = None;
        let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
            return;
        };
        match column_divider(state, &desktop, split) {
            Some((divider, start)) => {
                let drag = ColumnDrag::new(state, desktop, split, divider, start);
                state.window.desk.column_drag = Some(ColumnDrag {
                    start_x: d.window_point()[0],
                    ..drag
                });
                tx.live_only();
            }
            None => {
                let drag = RatioDrag {
                    desktop,
                    split: split.to_owned(),
                    direction,
                };
                ratio_gesture(state, d, tx, &drag);
                state.window.desk.ratio_drag = Some(drag);
            }
        }
        return;
    }
    if state.window.desk.column_drag.is_some() {
        column_gesture(state, d, tx);
    } else if let Some(drag) = state.window.desk.ratio_drag.clone() {
        ratio_gesture(state, d, tx, &drag);
        if d.phase == Phase::Up {
            state.window.desk.ratio_drag = None;
        }
    }
}

fn column_gesture(state: &mut State, d: &mut Drag, tx: &mut Tx) {
    let x = d.window_point()[0];
    match d.phase {
        Phase::Down => {}
        Phase::Move => {
            let Some(mut drag) = state.window.desk.column_drag.take() else {
                return;
            };
            drag.active |= (x - drag.start_x).abs() >= ACTIVATION;
            if drag.active {
                follow_column(state, &drag, x - drag.start_x);
            } else {
                tx.live_only();
            }
            state.window.desk.column_drag = Some(drag);
        }
        Phase::Up => {
            let Some(drag) = state.window.desk.column_drag.take() else {
                return;
            };
            if d.cancelled() {
                if drag.active {
                    let row = state.window.desk.row_mut(&drag.desktop);
                    row.pending_widths = drag.pending;
                    row.first_column = drag.first_column;
                }
                return;
            }
            if !drag.active {
                if d.clicks == 2 {
                    clear_beside(state, &drag, tx);
                }
                return;
            }
            let wanted = follow_column(state, &drag, x - drag.start_x);
            save_widths(state, &drag.desktop, &drag.pending, wanted, tx);
        }
    }
}

/// Asks the daemon to keep the widths a divider asked for on `desktop`, putting back the
/// widths this window asked for `before` for any column it refuses.
fn save_widths(
    state: &mut State,
    desktop: &str,
    before: &[(String, u32)],
    wanted: Vec<(String, u32)>,
    tx: &mut Tx,
) {
    let area_cols = state
        .window
        .desk
        .area()
        .map_or(0, |a| (a.w / a.px_per_col).floor() as i64);
    for (leaf, cols) in wanted {
        let (desktop, before) = (desktop.to_owned(), before.to_vec());
        let target = desktop.clone();
        let refused = leaf.clone();
        state.ask(
            |id| DesktopSetWantedColsMessage {
                request_id: id,
                desktop_id: target,
                leaf_id: leaf,
                cols: cols as i64,
                area_cols: if cols > 0 { area_cols } else { 0 },
                ..DesktopSetWantedColsMessage::new()
            },
            move |state: &mut State, answer, tx: &mut Tx| {
                if let Err(error) = answer.outcome() {
                    let row = state.window.desk.row_mut(&desktop);
                    row.pending_widths.retain(|(l, _)| *l != refused);
                    row.pending_widths
                        .extend(before.into_iter().filter(|(l, _)| *l == refused));
                    state
                        .window
                        .notify(format!("Could not save that width: {error}"), tx);
                }
            },
            tx,
        );
    }
}

/// Lays the row out as the column divider `drag` holds asks when moved `distance` points,
/// returning the widths it asks for.
fn follow_column(state: &mut State, drag: &ColumnDrag, distance: f32) -> Vec<(String, u32)> {
    let facts = &state.facts;
    let desk = &state.window.desk;
    let Some(desktop) = facts.desktops.iter().find(|d| d.id == drag.desktop) else {
        return vec![];
    };
    let Some(measures) = desk.measures(facts, desktop) else {
        return vec![];
    };
    let result = layout::apply_column_drag(
        &drag.start,
        drag.divider,
        distance,
        &desktop.active_pane_id,
        &measures,
    );
    let row = state.window.desk.row_mut(&drag.desktop);
    row.pending_widths = drag
        .pending
        .iter()
        .cloned()
        .chain(result.wanted.iter().cloned())
        .collect();
    row.first_column = Some(result.first_column);
    result.wanted
}

/// A double click on a column divider forgets the dragged widths of the columns either side.
fn clear_beside(state: &mut State, drag: &ColumnDrag, tx: &mut Tx) {
    let leaves: Vec<String> = drag.start.screen[drag.divider..=drag.divider + 1]
        .iter()
        .filter(|c| c.wanted_cols.is_some())
        .map(|c| c.first().to_owned())
        .collect();
    super::shelf::clear_widths(state, &drag.desktop, &leaves, tx);
}

/// Where split `split` of `desktop`'s screen lies in the window.
fn split_rect(state: &State, desktop: &str, split: &str) -> Option<[f32; 4]> {
    let facts = &state.facts;
    let desk = &state.window.desk;
    let area = desk.area()?;
    let shown = facts.desktops.iter().find(|d| d.id == desktop)?;
    let (tree, plan) = desk.plan(facts, shown)?;
    let view = desk.row(desktop).view;
    let rendered = plan.rendered(&tree, &view, &shown.active_pane_id);
    let placed = desk.placement(desktop, &rendered);
    let [x, y, w, h] = placed.splits.into_iter().find(|s| s.id == split)?.rect;
    Some([area.x + x, area.y + y, w, h])
}

/// The shortest a divider leaves a stacked tile: room for the tallest tile header, an agent's,
/// inside the gap the softer look draws around a tile, so every tile's title, Focus and close
/// stay in reach. Measured on 2026-11-28: a view's header 37pt, an agent's 41pt, and a tile in
/// the softer look 8pt shorter than its place.
fn stacked_floor() -> f32 {
    TileHeader::height(true) + super::tile_look::SOFT_GAP
}

/// How far the divider of `split` on `desktop`, `span` points long, can move as the share of
/// its first child: far enough to leave a column its narrowest width, or every tile stacked on
/// either side its floor, and never past where it is toward a floor it already breaks.
fn divider_bounds(
    state: &State,
    desktop: &str,
    split: &str,
    direction: Direction,
    span: f32,
) -> Option<(f32, f32)> {
    if direction == Direction::Vertical {
        return Some(layout::ratio_bounds(layout::TILE_MIN_WIDTH, span));
    }
    let d = state.facts.desktops.iter().find(|d| d.id == desktop)?;
    let shown = d.tree()?.main()?;
    let split = shown.split(split)?;
    let desk = &state.window.desk;
    let [first, second] = &*split.children;
    let (above, below) = (stacked_need(desk, first), stacked_need(desk, second));
    let now = desk.shown_ratio(split);
    Some(((above / span).min(now), (1.0 - below / span).max(now)))
}

/// The shortest `node` can be with every tile in it keeping the stacked floor, at the ratios
/// this window shows.
fn stacked_need(desk: &Desk, node: &Node) -> f32 {
    let Node::Split(split) = node else {
        return stacked_floor();
    };
    let [first, second] = &*split.children;
    let (first, second) = (stacked_need(desk, first), stacked_need(desk, second));
    match split.direction {
        Direction::Horizontal => {
            let ratio = desk.shown_ratio(split);
            (first / ratio).max(second / (1.0 - ratio))
        }
        Direction::Vertical => first.max(second),
    }
}

fn ratio_gesture(state: &mut State, d: &mut Drag, tx: &mut Tx, drag: &RatioDrag) {
    let (desktop, split, direction) = (drag.desktop.as_str(), drag.split.as_str(), drag.direction);
    let Some(rect) = split_rect(state, desktop, split) else {
        if d.phase == Phase::Up {
            state.window.desk.ratios.remove(split);
        }
        return;
    };
    let base = daemon_ratio(state, desktop, split).unwrap_or(0.5);
    let [px, py] = d.window_point();
    let (offset, span) = match direction {
        Direction::Vertical => (px - rect[0], rect[2]),
        Direction::Horizontal => (py - rect[1], rect[3]),
    };
    let Some((min, max)) = divider_bounds(state, desktop, split, direction, span) else {
        return;
    };
    let ratio = if span > 0.0 {
        (offset / span).clamp(min, max)
    } else {
        0.5
    };
    let overrides = &mut state.window.desk.ratios;
    match d.phase {
        Phase::Down => tx.live_only(),
        Phase::Move => {
            overrides.insert(
                split.to_owned(),
                RatioOverride {
                    ratio,
                    base,
                    dragging: true,
                },
            );
        }
        Phase::Up if d.cancelled() => {
            overrides.remove(split);
        }
        Phase::Up if !overrides.get(split).is_some_and(|o| o.dragging) => {
            if d.clicks == 2 {
                share_again(state, desktop, &[split.to_owned()]);
            }
        }
        Phase::Up => hold_ratio(state, desktop, split, ratio, base),
    }
}

/// Shows `ratio` on `split` of `desktop` at once, ahead of the daemon's `base`, and asks
/// the daemon to keep it.
fn hold_ratio(state: &mut State, desktop: &str, split: &str, ratio: f32, base: f32) {
    state.window.desk.ratios.insert(
        split.to_owned(),
        RatioOverride {
            ratio,
            base,
            dragging: false,
        },
    );
    let _ = state.daemon.send(&DesktopSetSplitRatioMessage {
        request_id: super::request_id(),
        desktop_id: desktop.to_owned(),
        split_id: split.to_owned(),
        ratio: ratio as f64,
        ..DesktopSetSplitRatioMessage::new()
    });
}

/// Resizes the active tile one step, as dragging its divider that far would.
pub(crate) fn resize(state: &mut State, step: Resize, tx: &mut Tx) {
    if super::shown_alone(state).is_some() {
        return;
    }
    match step {
        Resize::Taller => step_height(state, true, tx),
        Resize::Shorter => step_height(state, false, tx),
        Resize::Wider => step_width(state, true, tx),
        Resize::Narrower => step_width(state, false, tx),
    }
}

/// Moves the active tile's edge in its stack one step: its lower edge, or for the bottom tile
/// its upper edge, so a taller step always grows the tile. At the stacked floor, or alone in
/// its column, the tile nudges.
fn step_height(state: &mut State, taller: bool, tx: &mut Tx) {
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let desktop_id = desktop.id.clone();
    let edge = desktop
        .tree()
        .and_then(|tree| tree.main())
        .and_then(|tree| {
            let row = layout::read_row(&tree);
            let column = &row[layout::column_index(&row, &leaf)?];
            let Node::Split(top) = &column.node else {
                return None;
            };
            Some((top.id.clone(), stack_edge(&column.node, &leaf)?))
        });
    let next = edge.and_then(|(column, (split, above))| {
        let column_height = split_rect(state, &desktop_id, &column)?[3];
        let span = split_rect(state, &desktop_id, &split)?[3];
        if span <= 0.0 {
            return None;
        }
        let base = daemon_ratio(state, &desktop_id, &split).unwrap_or(0.5);
        let shown = state
            .window
            .desk
            .ratios
            .get(&split)
            .map_or(base, |o| o.ratio);
        let step = column_height * HEIGHT_STEP / span;
        let (min, max) = divider_bounds(state, &desktop_id, &split, Direction::Horizontal, span)?;
        let ratio = if taller == above {
            shown + step
        } else {
            shown - step
        }
        .clamp(min, max);
        ((ratio - shown).abs() > RATIO_SAME).then_some((split, ratio, base))
    });
    match next {
        Some((split, ratio, base)) => hold_ratio(state, &desktop_id, &split, ratio, base),
        None => {
            let toward = if taller { Toward::Down } else { Toward::Up };
            super::nudge::nudge(state, &leaf, toward, tx);
        }
    }
}

/// The split whose divider is `leaf`'s lower edge in the stack `node`, or its upper edge when
/// it is the bottom tile, and whether `leaf` lies above that divider.
fn stack_edge(node: &Node, leaf: &str) -> Option<(String, bool)> {
    let mut path = Vec::new();
    let mut at = node;
    while let Node::Split(split) = at
        && split.direction == Direction::Horizontal
    {
        let above = split.children[0].has_leaf(leaf);
        path.push((split.id.clone(), above));
        at = &split.children[usize::from(!above)];
    }
    let lower = path.iter().rev().find(|(_, above)| *above);
    lower.or_else(|| path.last()).cloned()
}

/// Moves the active tile's column edge one step: its right edge, or for the last column on
/// screen its left edge. A wider step takes room from the columns past that edge down to their
/// narrowest and no further, so no column leaves the screen. At a floor, or alone on screen,
/// the tile nudges.
fn step_width(state: &mut State, wider: bool, tx: &mut Tx) {
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let desktop_id = desktop.id.clone();
    let measures = state.window.desk.measures(&state.facts, desktop);
    let step = column_start(state, &desktop_id)
        .zip(measures)
        .and_then(|(start, m)| {
            let at = start.screen.iter().position(|c| c.holds(&leaf))?;
            let divider = if at + 1 < start.screen.len() {
                at
            } else {
                at.checked_sub(1)?
            };
            let spare = |i: usize| (start.widths[i] - m.narrowest_px).max(0.0);
            let beyond: f32 = if divider == at {
                (at + 1..start.screen.len()).map(spare).sum()
            } else {
                (0..at).map(spare).sum()
            };
            let room = if wider { beyond } else { spare(at) };
            let amount = (WIDTH_STEP_COLS * m.px_per_col).min(room);
            let outward = if divider == at { amount } else { -amount };
            let distance = if wider { outward } else { -outward };
            (amount >= m.px_per_col).then_some((start, divider, distance))
        });
    let Some((start, divider, distance)) = step else {
        let toward = if wider { Toward::Right } else { Toward::Left };
        super::nudge::nudge(state, &leaf, toward, tx);
        return;
    };
    let drag = ColumnDrag::new(state, desktop_id, "", divider, start);
    let wanted = follow_column(state, &drag, distance);
    save_widths(state, &drag.desktop, &drag.pending, wanted, tx);
}

/// Shares the active tile's stack evenly again, forgetting every height dragged in it, and
/// unfolds it.
pub(crate) fn equalize_stack(state: &mut State, tx: &mut Tx) {
    if super::shown_alone(state).is_some() {
        return;
    }
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let (splits, accordion) = desktop
        .tree()
        .and_then(|tree| tree.main())
        .and_then(|tree| {
            let row = layout::read_row(&tree);
            let column = &row[layout::column_index(&row, &leaf)?];
            Some((stack_splits(&column.node), column.accordion))
        })
        .unwrap_or_default();
    if splits.is_empty() {
        state
            .window
            .notify("This tile is not in a stack.".into(), tx);
        return;
    }
    let desktop = desktop.id.clone();
    share_again(state, &desktop, &splits);
    if accordion {
        super::accordion::set(state, &desktop, &leaf, false, tx);
    }
}

pub(super) fn stack_splits(node: &Node) -> Vec<String> {
    match node {
        Node::Split(split) if split.direction == Direction::Horizontal => {
            std::iter::once(split.id.clone())
                .chain(split.children.iter().flat_map(stack_splits))
                .collect()
        }
        _ => vec![],
    }
}

/// Clears the ratios dragged on `splits` of `desktop`, so each shares its stack again.
fn share_again(state: &mut State, desktop: &str, splits: &[String]) {
    for split in splits {
        state.window.desk.ratios.remove(split);
        let _ = state.daemon.send(&DesktopSetSplitRatioMessage {
            request_id: super::request_id(),
            desktop_id: desktop.to_owned(),
            split_id: split.clone(),
            ratio: 0.0,
            ..DesktopSetSplitRatioMessage::new()
        });
    }
}

fn daemon_ratio(state: &State, desktop: &str, split: &str) -> Option<f32> {
    let d = state.facts.desktops.iter().find(|d| d.id == desktop)?;
    d.tree()?.split_ratio(split)
}

/// Forgets each ratio override the daemon caught up with or changed under, unless its divider
/// is still held.
pub(crate) fn settle_ratios(state: &mut State) {
    let trees: Vec<&Node> = state
        .facts
        .desktops
        .iter()
        .filter_map(|d| d.tree())
        .collect();
    state.window.desk.ratios.retain(|split, o| {
        if o.dragging {
            return true;
        }
        match trees.iter().find_map(|t| t.split_ratio(split)) {
            None => false,
            Some(now) => (now - o.ratio).abs() > RATIO_SAME && (now - o.base).abs() <= RATIO_SAME,
        }
    });
}
